//! Le magasin d'extensions : ce qu'il propose, et l'installation d'une offre.
//!
//! Le catalogue et les programmes sont publiés sur GitHub. Un programme n'est
//! installé que s'il est exactement celui que le catalogue annonce.

use std::sync::{Arc, Weak};

use genkano_extension::{Badge, ExtensionId, MAX_PROGRAM, Manifest, Offer, Shelves, download, shelves};
use serde::Serialize;
use tokio::time::sleep;

use crate::Hub;
use crate::extensions::{ExtensionRefused, Shown, is_shipped};
use crate::updates::{DAY, SETTLE};

/// Le magasin de Genkano.
pub const STORE: &str = "https://github.com/Genkano/store/releases/download/catalog";
const MAX_CATALOG: usize = 4 * 1024 * 1024;

/// Une offre du magasin, comparée à ce qui est installé.
#[derive(Debug, Serialize)]
pub(crate) struct Offered {
    #[serde(flatten)]
    manifest: Manifest,
    /// Ce que le magasin a vérifié, ou rien pour un autre magasin.
    badge: Option<Badge>,
    /// La taille du programme, en octets.
    size: usize,
    shipped: bool,
    /// La version en place, ou rien.
    installed: Option<String>,
    /// Une version plus récente que celle en place, ou la seule qui démarre.
    newer: bool,
}

impl Hub {
    /// Les dernières offres lues, ou rien avant la première recherche.
    pub(crate) fn offered(&self) -> Option<Vec<Offered>> {
        let known = self.extensions.shelves().as_ref()?.offers.clone();
        let compared = known.into_iter().map(|offer| {
            let id = offer.manifest().id();
            let (installed, newer) = self.extensions.compared(&offer).unzip();
            Offered {
                manifest: offer.manifest().clone(),
                badge: offer.badge(),
                size: offer.size(),
                shipped: is_shipped(id.as_str()),
                newer: newer.unwrap_or(false),
                installed,
            }
        });
        Some(compared.collect())
    }

    /// Lit le catalogue du magasin, le retient, et arrête ce qu'il a retiré.
    pub(crate) async fn look_in_store(self: &Arc<Self>) -> Result<(), ExtensionRefused> {
        let written = self.read_store("catalog.json", MAX_CATALOG).await?;
        let found = shelves(&written).ok_or_else(|| {
            tracing::warn!("catalogue du magasin illisible");
            ExtensionRefused::NoStore
        })?;
        *self.extensions.shelves() = Some(found);
        self.stop_withdrawn().await
    }

    /// Installe la version que propose le magasin, ou met l'extension à jour.
    pub(crate) async fn install_offer(self: &Arc<Self>, id: &ExtensionId) -> Result<Shown, ExtensionRefused> {
        let wanted = |known: &Option<Shelves>| {
            known.iter().flat_map(|known| &known.offers).find(|offer| offer.manifest().id() == id).cloned()
        };
        let offer = wanted(&self.extensions.shelves()).ok_or(ExtensionRefused::NotOffered)?;
        // L'interface montre ces messages pendant le travail.
        self.replace_with(&offer).await.inspect_err(|error| {
            tracing::warn!(extension = id.as_str(), "installation arrêtée : {error}");
        })
    }

    async fn replace_with(self: &Arc<Self>, offer: &Offer) -> Result<Shown, ExtensionRefused> {
        let id = offer.manifest().id().as_str();
        let size = offer.size().div_ceil(1024);
        tracing::info!(extension = id, "téléchargement de la version {} ({size} Ko)", offer.manifest().version());
        let written = self.read_store(&offer.file(), MAX_PROGRAM).await?;
        if !offer.matches(&written) {
            return Err(ExtensionRefused::NotAsOffered);
        }
        tracing::info!(extension = id, "programme reçu et vérifié, préparation pour cette machine");
        self.put_in_place(written, Some(offer)).await
    }

    async fn read_store(&self, file: &str, max: usize) -> Result<Vec<u8>, ExtensionRefused> {
        let address = self.extensions.address().ok_or(ExtensionRefused::NoStore)?;
        download(&format!("{address}/{file}"), max).await.map_err(|reason| {
            tracing::warn!(file, reason, "magasin d'extensions injoignable");
            ExtensionRefused::NoStore
        })
    }
}

/// Cherche de nouvelles versions chaque jour, tant que la maison existe. Le
/// magasin ne reçoit que l'adresse de la connexion, rien sur la maison.
pub async fn look_in_store_daily(hub: Weak<Hub>) {
    sleep(SETTLE).await;
    loop {
        let Some(hub) = hub.upgrade() else { return };
        // Déjà dans le journal, et un écran le redira à qui cherche lui-même.
        let _ = hub.look_in_store().await;
        drop(hub);
        sleep(DAY).await;
    }
}
