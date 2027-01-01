//! Le compte en ligne qu'une extension demande : sa connexion, par le navigateur
//! d'un administrateur, et son jeton, que l'extension ne voit jamais.

use std::collections::BTreeMap;
use std::pin::Pin;
use std::sync::{Arc, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use genkano_extension::{Account, ExtensionId, Invitation, Keeper, LinkError, LinkedAccount, Linking, Manifest};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use crate::Hub;
use crate::extensions::ExtensionRefused;
use crate::store::{Store, StoreError};

/// Le temps de retrouver un mot de passe et de recevoir un code.
const PATIENCE: Duration = Duration::from_secs(15 * 60);
/// Le temps de balayer un code QR, avant d'en demander un autre.
const SCAN_PATIENCE: Duration = Duration::from_secs(5 * 60);

/// Les comptes reliés et les connexions commencées, par extension.
#[derive(Default)]
pub(crate) struct Accounts {
    linked: std::sync::Mutex<BTreeMap<ExtensionId, LinkedAccount>>,
    begun: std::sync::Mutex<BTreeMap<ExtensionId, (Started, Instant)>>,
}

/// Une connexion commencée.
#[derive(Clone)]
enum Started {
    Page(Arc<Linking>),
    /// Avec le compte que demandait la fiche.
    Scan(Arc<Invitation>, Account),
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
    #[error("Cette connexion a expiré. Recommence du début.")]
    Forgotten,
    #[error("Ce compte se relie sans page de connexion.")]
    NoPage,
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
#[derive(Debug, Serialize)]
#[serde(tag = "way", rename_all = "snake_case")]
pub(crate) enum Begun {
    /// Se connecter sur cette page.
    Page { url: String },
    /// Balayer un code QR qui porte ce texte.
    Scan { text: String },
}

/// Ce que la personne donne avant de commencer, pour un code QR. Il ne s'écrit jamais
/// dans le journal.
#[derive(Deserialize)]
pub(crate) struct Asked {
    /// Le code que montre l'application du service.
    user_code: String,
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
    /// Rien : elle a peut-être balayé le code QR.
    Scan {},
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
    pub(crate) async fn begin_account(&self, id: &ExtensionId, asked: Option<Asked>) -> Result<Begun, AccountRefused> {
        let account = self.wanted(id)?;
        if account.is_form() {
            return Err(AccountRefused::NoPage);
        }
        if account.is_scanned() {
            let asked = asked.ok_or(LinkError::UserCode)?;
            let invitation = account.invite(&asked.user_code).await?;
            let text = invitation.scanned();
            let begun = (Started::Scan(Arc::new(invitation), account), Instant::now() + SCAN_PATIENCE);
            locked(&self.extensions.accounts.begun).insert(id.clone(), begun);
            return Ok(Begun::Scan { text });
        }
        let linking = account.begin().ok_or(AccountRefused::NoRandom)?;
        let url = linking.url().to_owned();
        locked(&self.extensions.accounts.begun)
            .insert(id.clone(), (Started::Page(Arc::new(linking)), Instant::now() + PATIENCE));
        Ok(Begun::Page { url })
    }

    /// Finit une connexion, garde le compte et relance l'extension avec lui. Rend faux
    /// si la personne n'a pas encore balayé le code QR.
    pub(crate) async fn finish_account(
        self: &Arc<Self>,
        id: &ExtensionId,
        finished: Finished,
    ) -> Result<bool, AccountRefused> {
        let account = self.wanted(id)?;
        let begun = || {
            let begun = locked(&self.extensions.accounts.begun).get(id).cloned();
            begun.filter(|(_, until)| *until > Instant::now()).map(|(started, _)| started)
        };
        let refresh = match finished {
            Finished::Page { address } => match begun() {
                Some(Started::Page(linking)) if *linking.account() == account => {
                    linking.finish(&address).await?.refresh().map(str::to_owned)
                }
                _ => return Err(AccountRefused::Forgotten),
            },
            Finished::Form { fields } => account.sign_in(&fields).await?.refresh().map(str::to_owned),
            Finished::Scan {} => match begun() {
                Some(Started::Scan(invitation, asked)) if asked == account => match invitation.check().await? {
                    Some(refresh) => Some(refresh),
                    None => return Ok(false),
                },
                _ => return Err(AccountRefused::Forgotten),
            },
        };
        self.store().save_account(id.clone(), account.issuer(), refresh).await?;
        self.forget_account(id);
        self.restart(id).await?;
        Ok(true)
    }

    /// Oublie le compte d'une extension, qui redémarre sans lui.
    pub(crate) async fn unlink_account(self: &Arc<Self>, id: &ExtensionId) -> Result<(), AccountRefused> {
        self.store().remove_account(id.clone()).await?;
        self.forget_account(id);
        Ok(self.restart(id).await?)
    }

    /// Ce qui est en mémoire ne vaut plus.
    pub(crate) fn forget_account(&self, id: &ExtensionId) {
        locked(&self.extensions.accounts.linked).remove(id);
        locked(&self.extensions.accounts.begun).remove(id);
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
