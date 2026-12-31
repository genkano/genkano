//! Le magasin d'extensions : ce qu'il propose, et l'installation d'une offre.
//!
//! Le catalogue et les programmes sont publiés sur GitHub. Un programme n'est
//! installé que s'il est exactement celui que le catalogue annonce.

use std::sync::{Arc, Weak};

use rusty_home_extension::{ExtensionId, MAX_PROGRAM, Manifest, Offer, download, offers};
use serde::Serialize;
use tokio::time::sleep;

use crate::Hub;
use crate::extensions::{ExtensionRefused, Shown, is_shipped};
use crate::updates::{DAY, SETTLE};

/// Le magasin de Rusty Home.
pub const STORE: &str = "https://github.com/vtalbot/rusty-home/releases/download/extensions";
const MAX_CATALOG: usize = 4 * 1024 * 1024;

/// Une offre du magasin, comparée à ce qui est installé.
#[derive(Debug, Serialize)]
pub(crate) struct Offered {
    #[serde(flatten)]
    manifest: Manifest,
    /// La taille du programme, en octets.
    size: usize,
    shipped: bool,
    /// La version en place, ou rien.
    installed: Option<String>,
    /// Une version plus récente que celle en place.
    newer: bool,
}

impl Hub {
    /// Les dernières offres lues, ou rien avant la première recherche.
    pub(crate) fn offered(&self) -> Option<Vec<Offered>> {
        let known = self.extensions.offers().clone()?;
        let compared = known.into_iter().map(|offer| {
            let id = offer.manifest().id();
            let installed = self.extensions.version(id);
            Offered {
                manifest: offer.manifest().clone(),
                size: offer.size(),
                shipped: is_shipped(id.as_str()),
                newer: installed.as_deref().is_some_and(|version| offer.newer_than(version)),
                installed,
            }
        });
        Some(compared.collect())
    }

    /// Lit le catalogue du magasin, et le retient.
    pub(crate) async fn look_in_store(&self) -> Result<(), ExtensionRefused> {
        let written = self.read_store("catalog.json", MAX_CATALOG).await?;
        let found = offers(&written).ok_or_else(|| {
            tracing::warn!("catalogue du magasin illisible");
            ExtensionRefused::NoStore
        })?;
        *self.extensions.offers() = Some(found);
        Ok(())
    }

    /// Installe la version que propose le magasin, ou met l'extension à jour.
    pub(crate) async fn install_offer(self: &Arc<Self>, id: &ExtensionId) -> Result<Shown, ExtensionRefused> {
        let wanted = |known: &Option<Vec<Offer>>| known.iter().flatten().find(|o| o.manifest().id() == id).cloned();
        let offer = wanted(&self.extensions.offers()).ok_or(ExtensionRefused::NotOffered)?;
        let written = self.read_store(&offer.file(), MAX_PROGRAM).await?;
        if !offer.matches(&written) {
            tracing::warn!(extension = id.as_str(), "programme différent de celui annoncé");
            return Err(ExtensionRefused::NotAsOffered);
        }
        self.put_in_place(written, Some(&offer)).await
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
