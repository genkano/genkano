use std::sync::Arc;
use std::time::Duration;

use rusty_home_model::{Event, EventKind};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, sleep_until};

use crate::runtime::Instance;
use crate::{CardId, Failure, Grant, House, Program, Runtime};

/// Évènements gardés pour une extension lente. Au-delà, elle en perd.
const BACKLOG: usize = 256;
const FIRST_RETRY: Duration = Duration::from_secs(1);
const LONGEST_RETRY: Duration = Duration::from_secs(5 * 60);
/// Après ce temps sans échec, l'attente repart de zéro.
const HEALTHY: Duration = Duration::from_secs(10 * 60);

/// L'état d'une extension, à montrer à la personne.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Health {
    /// Elle se prépare.
    Starting,
    /// Elle reçoit les évènements.
    Running,
    /// Elle est tombée et sera relancée.
    Waiting {
        /// Pourquoi elle est tombée.
        failure: Failure,
        /// L'attente avant le prochain essai.
        delay: Duration,
    },
}

/// Ce que l'extension attend dans l'ordre.
enum Incoming {
    Home(Event),
    Tapped { card: CardId, button: CardId },
}

/// Une extension surveillée. Elle s'arrête quand cette valeur disparaît.
pub struct Extension {
    grant: Arc<Grant>,
    events: mpsc::Sender<Incoming>,
    health: watch::Receiver<Health>,
    task: JoinHandle<()>,
}

impl Extension {
    /// Lance une extension et la relance si elle tombe.
    ///
    /// Rend `None` si elle demande plus que ce qui a été accepté.
    pub fn spawn(runtime: Runtime, program: Program, grant: Grant, house: Arc<dyn House>) -> Option<Self> {
        let manifest = program.manifest();
        if !manifest.permissions().within(&grant.permissions) {
            return None;
        }
        // Une mise à jour qui demande moins perd le reste.
        let grant = Arc::new(Grant { permissions: manifest.permissions().clone(), devices: grant.devices });
        let label = Arc::from(manifest.id().as_str());
        let (events, received) = mpsc::channel(BACKLOG);
        let (report, health) = watch::channel(Health::Starting);
        let life = Life { runtime, program, label, grant: Arc::clone(&grant), house, report };
        Some(Self { grant, events, health, task: tokio::spawn(life.run(received)) })
    }

    /// Transmet un évènement sans jamais attendre l'extension.
    pub fn notify(&self, event: &Event) {
        // Un tri avant la file : une maison bavarde ne la remplit pas pour rien.
        let wanted = match &event.kind {
            EventKind::StateChanged(state) => self.grant.may_read(&event.device, state.capability()),
            EventKind::ActionTriggered(_) => true,
            EventKind::AvailabilityChanged(_) | EventKind::CommandUpdated { .. } => false,
        };
        if wanted && self.events.try_send(Incoming::Home(event.clone())).is_err() {
            tracing::debug!("évènement perdu par une extension trop lente");
        }
    }

    /// Transmet un appui sur le bouton d'une carte. Rend faux si l'extension est trop occupée.
    pub fn tap(&self, card: CardId, button: CardId) -> bool {
        self.events.try_send(Incoming::Tapped { card, button }).is_ok()
    }

    /// Suit l'état de l'extension.
    pub fn health(&self) -> watch::Receiver<Health> {
        self.health.clone()
    }
}

impl Drop for Extension {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Life {
    runtime: Runtime,
    program: Program,
    label: Arc<str>,
    grant: Arc<Grant>,
    house: Arc<dyn House>,
    report: watch::Sender<Health>,
}

impl Life {
    async fn run(self, mut events: mpsc::Receiver<Incoming>) {
        let mut delay = FIRST_RETRY;
        loop {
            self.report.send_replace(Health::Starting);
            let since = Instant::now();
            let Err(failure) = self.live(&mut events).await else { return };
            // Ses cartes ne sont plus à jour, et leurs boutons ne font plus rien.
            self.house.show(Vec::new());
            if since.elapsed() >= HEALTHY {
                delay = FIRST_RETRY;
            }
            tracing::warn!(extension = %self.label, %failure, ?delay, "extension arrêtée, nouvel essai plus tard");
            self.report.send_replace(Health::Waiting { failure, delay });
            sleep(delay).await;
            delay = (delay * 2).min(LONGEST_RETRY);
            // Elle relira la maison en démarrant : ces évènements sont périmés.
            while events.try_recv().is_ok() {}
        }
    }

    /// Fait vivre l'extension jusqu'à son échec, ou jusqu'à la fin de la maison.
    async fn live(&self, events: &mut mpsc::Receiver<Incoming>) -> Result<(), Failure> {
        let (label, grant, house) = (Arc::clone(&self.label), Arc::clone(&self.grant), Arc::clone(&self.house));
        let mut instance: Instance = self.runtime.launch(&self.program, label, grant, house).await?;
        self.report.send_replace(Health::Running);
        loop {
            let wake = instance.wake();
            tokio::select! {
                event = events.recv() => match event {
                    Some(Incoming::Home(event)) => instance.event(event).await?,
                    Some(Incoming::Tapped { card, button }) => instance.tapped(card, button).await?,
                    None => return Ok(()),
                },
                Some(answer) = instance.answer() => instance.answered(answer).await?,
                () = sleep_until(wake.unwrap_or_else(Instant::now)), if wake.is_some() => instance.timer().await?,
            }
        }
    }
}
