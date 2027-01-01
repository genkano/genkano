//! Le compte en ligne qu'une extension demande : sa connexion, par le navigateur
//! d'un administrateur, et son jeton, que l'extension ne voit jamais. Une extension qui
//! mène elle-même son compte garde elle-même sa session : le serveur montre ses étapes.

use std::collections::BTreeMap;
use std::pin::Pin;
use std::sync::{Arc, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use genkano_extension::{
    Account, ExtensionId, Keeper, LinkError, LinkStep, LinkSteps, LinkedAccount, Linking, Manifest,
};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use tokio::task::AbortHandle;
use tokio::time::{Instant, sleep_until, timeout};

use crate::Hub;
use crate::extensions::ExtensionRefused;
use crate::store::{Store, StoreError};

/// Le temps de retrouver un mot de passe et de recevoir un code.
const PATIENCE: Duration = Duration::from_secs(15 * 60);
/// Le temps qu'a une extension pour montrer un code ou répondre.
const ANSWER: Duration = Duration::from_secs(30);
/// Sans question de l'écran pendant ce temps, la personne est partie. Un navigateur
/// caché n'en pose qu'une par minute.
const AWAY: Duration = Duration::from_secs(2 * 60);
const TOO_LATE: &str = "La connexion a pris trop de temps. Recommence du début.";

/// Les comptes reliés et les connexions commencées, par extension.
#[derive(Default)]
pub(crate) struct Accounts {
    linked: std::sync::Mutex<BTreeMap<ExtensionId, LinkedAccount>>,
    begun: std::sync::Mutex<BTreeMap<ExtensionId, Pending>>,
}

/// Une connexion commencée.
#[derive(Clone)]
enum Pending {
    /// Dans le navigateur de la personne, jusqu'à ce moment.
    Page(Arc<Linking>, Instant),
    /// Par l'extension elle-même.
    Own(Arc<Led>),
}

/// Une connexion que mène l'extension. Elle s'arrête avec cette valeur.
struct Led {
    stage: watch::Receiver<Stage>,
    /// Quand l'écran a demandé des nouvelles pour la dernière fois.
    asked: watch::Sender<Instant>,
    task: AbortHandle,
}

impl Drop for Led {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Où en est une connexion que mène l'extension.
#[derive(Clone)]
enum Stage {
    Begun,
    Scan(String),
    Linked,
    Failed(String),
}

fn locked<T>(all: &std::sync::Mutex<T>) -> MutexGuard<'_, T> {
    all.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Où en est le compte d'une extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AccountState {
    /// Aucun compte n'est relié.
    Missing,
    Linked,
    /// Le service ne veut plus de ce compte : il faut le relier de nouveau.
    Expired,
}

impl From<Option<&LinkedAccount>> for AccountState {
    fn from(linked: Option<&LinkedAccount>) -> Self {
        match linked {
            None => Self::Missing,
            Some(linked) if linked.is_expired() => Self::Expired,
            Some(_) => Self::Linked,
        }
    }
}

/// Le compte n'a pas été relié.
#[derive(Debug, thiserror::Error)]
pub(crate) enum AccountRefused {
    #[error("La maison simulée ne relie pas de vrai compte.")]
    Simulated,
    #[error("Cette extension est arrêtée, ou ne demande pas de compte.")]
    Stopped,
    #[error("Cette connexion a expiré. Ouvre de nouveau la page du service.")]
    Forgotten,
    #[error("Ce compte se relie sans page de connexion.")]
    NoPage,
    #[error("Remplis chaque champ.")]
    Incomplete,
    /// L'extension dit pourquoi.
    #[error("{0}")]
    Service(String),
    #[error("La connexion n'a pas pu commencer. Recommence.")]
    NoRandom,
    #[error(transparent)]
    Link(#[from] LinkError),
    #[error(transparent)]
    Extension(#[from] ExtensionRefused),
    #[error("Le changement n'a pas pu être enregistré sur le disque.")]
    Store(#[from] StoreError),
}

/// Ce que la personne doit faire ensuite, selon la façon de relier ce compte.
pub(crate) enum Begun {
    /// Se connecter sur cette page.
    Page(String),
    /// Balayer un code QR qui porte ce texte. Il ne s'écrit jamais dans le journal.
    Scan(String),
    /// Rien : le compte est déjà relié.
    Linked,
}

/// Ce que la personne donne pour relier le compte. Rien de cela ne s'écrit jamais dans
/// le journal.
#[derive(Deserialize)]
#[serde(untagged)]
pub(crate) enum Finished {
    /// L'adresse de la dernière page, qui porte un code.
    Page { address: String },
    /// Ce qu'elle a écrit dans chaque champ, oublié ensuite.
    Form { fields: BTreeMap<String, String> },
    /// Rien : l'extension continue seule.
    Waiting { waiting: bool },
}

impl Hub {
    /// Le compte que demande une extension en marche.
    fn wanted(&self, id: &ExtensionId) -> Result<Account, AccountRefused> {
        if self.world().is_simulated() {
            return Err(AccountRefused::Simulated);
        }
        self.extensions.account(id).ok_or(AccountRefused::Stopped)
    }

    /// Prépare le compte qu'une extension reçoit, s'il est déjà relié.
    pub(crate) async fn linked(&self, manifest: &Manifest) -> Result<Option<LinkedAccount>, StoreError> {
        let (id, account) = (manifest.id(), manifest.permissions().account());
        let Some(account) = account.filter(|_| !self.world().is_simulated()) else { return Ok(None) };
        let known = locked(&self.extensions.accounts.linked).get(id).cloned();
        // Le même tant que la fiche n'a pas changé : un renouvellement en cours s'y finit.
        if let Some(known) = known.filter(|known| known.suits(account)) {
            return Ok(Some(known));
        }
        let Some(refresh) = self.store().account(id.clone(), account.issuer()).await? else { return Ok(None) };
        let disk = Arc::new(Disk { store: Arc::downgrade(self.store()), id: id.clone() });
        let linked = LinkedAccount::known(account.clone(), refresh, disk);
        if let Some(linked) = &linked {
            locked(&self.extensions.accounts.linked).insert(id.clone(), linked.clone());
        }
        Ok(linked)
    }

    /// Commence une connexion. La précédente ne peut plus se finir.
    /// L'extension qui mène elle-même son compte reçoit ce que la personne a écrit.
    pub(crate) async fn begin_account(
        self: &Arc<Self>,
        id: &ExtensionId,
        fields: BTreeMap<String, String>,
    ) -> Result<Begun, AccountRefused> {
        let account = self.wanted(id)?;
        if account.is_own() {
            return self.lead(id, account, fields).await;
        }
        if account.is_form() {
            return Err(AccountRefused::NoPage);
        }
        let linking = account.begin().ok_or(AccountRefused::NoRandom)?;
        let url = linking.url().to_owned();
        locked(&self.extensions.accounts.begun)
            .insert(id.clone(), Pending::Page(Arc::new(linking), Instant::now() + PATIENCE));
        Ok(Begun::Page(url))
    }

    /// Laisse l'extension mener la connexion, et attend ce qu'elle montre d'abord.
    async fn lead(
        self: &Arc<Self>,
        id: &ExtensionId,
        account: Account,
        fields: BTreeMap<String, String>,
    ) -> Result<Begun, AccountRefused> {
        if !account.is_answered_by(&fields) {
            return Err(AccountRefused::Incomplete);
        }
        // L'essai d'avant s'arrête d'abord.
        self.cancel_account(id);
        let linker = self.extensions.linker(id).ok_or(AccountRefused::Stopped)?;
        let steps = linker.link(fields).ok_or(ExtensionRefused::Busy)?;
        let (sender, mut stage) = watch::channel(Stage::Begun);
        let (asked, seen) = watch::channel(Instant::now());
        let leading = Leading { hub: Arc::downgrade(self), id: id.clone(), account, steps, seen };
        let task = tokio::spawn(async move {
            let last = leading.run(&sender).await;
            sender.send_replace(last);
        });
        let led = Led { stage: stage.clone(), asked, task: task.abort_handle() };
        locked(&self.extensions.accounts.begun).insert(id.clone(), Pending::Own(Arc::new(led)));
        let shown = timeout(ANSWER, stage.wait_for(|stage| !matches!(stage, Stage::Begun))).await;
        let shown = match shown {
            Ok(Ok(stage)) => stage.clone(),
            _ => Stage::Failed("L'extension n'a pas répondu. Recommence.".into()),
        };
        match shown {
            Stage::Scan(text) => Ok(Begun::Scan(text)),
            Stage::Linked => {
                self.cancel_account(id);
                Ok(Begun::Linked)
            }
            Stage::Begun => Err(AccountRefused::Forgotten),
            Stage::Failed(reason) => {
                self.cancel_account(id);
                Err(AccountRefused::Service(reason))
            }
        }
    }

    /// La personne renonce à relier le compte. Celui d'avant reste.
    pub(crate) fn cancel_account(&self, id: &ExtensionId) {
        locked(&self.extensions.accounts.begun).remove(id);
    }

    /// Le compte que mène une extension est relié : rien de ce qu'elle vient de garder ne
    /// se perd, et elle repart avec lui.
    async fn adopt(self: &Arc<Self>, id: &ExtensionId, account: &Account) -> Result<(), AccountRefused> {
        self.keep_memory(&id.into()).await?;
        self.store().save_account(id.clone(), account.issuer(), Some(String::new())).await?;
        locked(&self.extensions.accounts.linked).remove(id);
        Ok(self.restart(id).await?)
    }

    /// Finit une connexion, garde le compte et relance l'extension avec lui. Rend faux si
    /// l'extension attend encore la personne.
    pub(crate) async fn finish_account(
        self: &Arc<Self>,
        id: &ExtensionId,
        finished: Finished,
    ) -> Result<bool, AccountRefused> {
        let account = self.wanted(id)?;
        let tokens = match finished {
            Finished::Page { address } => {
                let begun = locked(&self.extensions.accounts.begun).get(id).cloned();
                let linking = match begun {
                    Some(Pending::Page(linking, until)) if until > Instant::now() => linking,
                    _ => return Err(AccountRefused::Forgotten),
                };
                if *linking.account() != account {
                    return Err(AccountRefused::Forgotten);
                }
                linking.finish(&address).await?
            }
            Finished::Form { fields } => account.sign_in(&fields).await?,
            Finished::Waiting { waiting: true } => return self.follow_account(id),
            Finished::Waiting { waiting: false } => return Err(AccountRefused::Forgotten),
        };
        let refresh = tokens.refresh().map(str::to_owned);
        self.store().save_account(id.clone(), account.issuer(), refresh).await?;
        self.forget_account(id);
        self.restart(id).await?;
        Ok(true)
    }

    /// Où en est la connexion que mène l'extension.
    fn follow_account(&self, id: &ExtensionId) -> Result<bool, AccountRefused> {
        let begun = locked(&self.extensions.accounts.begun).get(id).cloned();
        let Some(Pending::Own(led)) = begun else { return Err(AccountRefused::Forgotten) };
        led.asked.send_replace(Instant::now());
        let stage = led.stage.borrow().clone();
        match stage {
            Stage::Begun | Stage::Scan(_) => Ok(false),
            Stage::Linked => {
                self.cancel_account(id);
                Ok(true)
            }
            Stage::Failed(reason) => {
                self.cancel_account(id);
                Err(AccountRefused::Service(reason))
            }
        }
    }

    /// Oublie le compte d'une extension, qui redémarre sans lui. Ce qu'elle gardait
    /// elle-même d'un compte qu'elle mène s'en va aussi.
    pub(crate) async fn unlink_account(self: &Arc<Self>, id: &ExtensionId) -> Result<(), AccountRefused> {
        let own = self.extensions.keeps_account(id);
        self.store().remove_account(id.clone()).await?;
        self.forget_account(id);
        if own {
            return Ok(self.restart_blank(id).await?);
        }
        Ok(self.restart(id).await?)
    }

    /// Ce qui est en mémoire ne vaut plus.
    pub(crate) fn forget_account(&self, id: &ExtensionId) {
        locked(&self.extensions.accounts.linked).remove(id);
        locked(&self.extensions.accounts.begun).remove(id);
    }
}

/// Suit une connexion que mène l'extension, jusqu'à sa fin.
struct Leading {
    hub: Weak<Hub>,
    id: ExtensionId,
    account: Account,
    steps: LinkSteps,
    /// Quand l'écran a demandé des nouvelles pour la dernière fois.
    seen: watch::Receiver<Instant>,
}

impl Leading {
    async fn run(self, stage: &watch::Sender<Stage>) -> Stage {
        let Self { hub, id, account, mut steps, seen } = self;
        let failed = |reason: String| Stage::Failed(reason);
        let end = Instant::now() + PATIENCE;
        loop {
            let until = end.min(*seen.borrow() + AWAY);
            let step = tokio::select! {
                step = steps.next() => step,
                () = sleep_until(until) => {
                    if Instant::now() < end.min(*seen.borrow() + AWAY) {
                        continue;
                    }
                    return failed(TOO_LATE.into());
                }
            };
            match step {
                Some(LinkStep::Scan(text)) => drop(stage.send_replace(Stage::Scan(text))),
                Some(LinkStep::Failed(reason)) => return failed(reason),
                Some(LinkStep::Done) => {
                    let Some(hub) = hub.upgrade() else { return failed(AccountRefused::Stopped.to_string()) };
                    // À part : la personne peut renoncer pendant que l'extension redémarre.
                    let adopting = tokio::spawn(async move {
                        hub.adopt(&id, &account).await.map_err(|error| {
                            tracing::error!(extension = id.as_str(), %error, "compte relié, mais non enregistré");
                            error.to_string()
                        })
                    });
                    return match adopting.await {
                        Ok(Ok(())) => Stage::Linked,
                        Ok(Err(reason)) => failed(reason),
                        Err(_) => failed(AccountRefused::Stopped.to_string()),
                    };
                }
                None => return failed(AccountRefused::Stopped.to_string()),
            }
        }
    }
}

/// Écrit chaque nouveau jeton durable. Il ne retient pas la base d'une maison qui s'arrête.
struct Disk {
    store: Weak<Store>,
    id: ExtensionId,
}

impl Keeper for Disk {
    fn keep(&self, old: String, new: Option<String>) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        let (store, id) = (self.store.upgrade(), self.id.clone());
        Box::pin(async move {
            let Some(store) = store else { return };
            if let Err(error) = store.renew_account(id.clone(), old, new).await {
                tracing::error!(extension = id.as_str(), %error, "nouveau jeton d'un compte non enregistré");
            }
        })
    }
}

impl Store {
    /// Le jeton durable d'un compte, absent si le service n'en veut plus. Rend `None`
    /// sans compte, ou si ce compte est celui d'un autre service.
    async fn account(
        self: &Arc<Self>,
        extension: ExtensionId,
        issuer: String,
    ) -> Result<Option<Option<String>>, StoreError> {
        self.run(move |connection| {
            let query = "SELECT refresh FROM online_account WHERE extension = ?1 AND issuer = ?2";
            Ok(connection.query_row(query, (extension.as_str(), issuer), |row| row.get(0)).optional()?)
        })
        .await
    }

    async fn save_account(
        self: &Arc<Self>,
        extension: ExtensionId,
        issuer: String,
        refresh: Option<String>,
    ) -> Result<(), StoreError> {
        self.run(move |connection| {
            connection.execute(
                "INSERT OR REPLACE INTO online_account (extension, issuer, refresh) VALUES (?1, ?2, ?3)",
                (extension.as_str(), issuer, refresh),
            )?;
            Ok(())
        })
        .await
    }

    /// Remplace un jeton, sauf si la personne a relié un autre compte entre-temps.
    async fn renew_account(
        self: &Arc<Self>,
        extension: ExtensionId,
        old: String,
        new: Option<String>,
    ) -> Result<(), StoreError> {
        self.run(move |connection| {
            let query = "UPDATE online_account SET refresh = ?3 WHERE extension = ?1 AND refresh = ?2";
            connection.execute(query, (extension.as_str(), old, new))?;
            Ok(())
        })
        .await
    }

    async fn remove_account(self: &Arc<Self>, extension: ExtensionId) -> Result<(), StoreError> {
        self.run(move |connection| {
            connection.execute("DELETE FROM online_account WHERE extension = ?1", [extension.as_str()])?;
            Ok(())
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_token_follows_its_account() {
        let store = Arc::new(Store::open(":memory:".as_ref()).unwrap());
        let id = ExtensionId::try_from("essai".to_owned()).unwrap();
        let known = async |issuer: &str| store.account(id.clone(), issuer.into()).await.unwrap();
        assert_eq!(known("a").await, None);
        store.save_account(id.clone(), "a".into(), Some("un".into())).await.unwrap();
        // Un autre service ne reçoit jamais ce jeton.
        assert_eq!(known("b").await, None);
        let renew = async |old: &str, new: Option<&str>| {
            store.renew_account(id.clone(), old.into(), new.map(Into::into)).await.unwrap();
        };
        renew("un", Some("deux")).await;
        assert_eq!(known("a").await, Some(Some("deux".into())));
        // Un vieux renouvellement ne touche pas au compte suivant.
        renew("un", None).await;
        assert_eq!(known("a").await, Some(Some("deux".into())));
        renew("deux", None).await;
        assert_eq!(known("a").await, Some(None));
        store.remove_extension(&id).await.unwrap();
        assert_eq!(known("a").await, None);
    }
}
