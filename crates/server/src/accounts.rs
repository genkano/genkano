//! Les comptes locaux, leurs sessions et leurs rôles.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::{Argon2, Params};
use rusqlite::{Connection, ErrorCode, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::{Semaphore, watch};

use crate::history::now_s;
use crate::store::{Store, StoreError};
use crate::totp::Secret;

const DAY_S: i64 = 24 * 60 * 60;
/// Une session inutilisée pendant ce temps se ferme.
const SESSION_S: i64 = 90 * DAY_S;
const NAME_MAX: usize = 50;
const PASSWORD_MIN: usize = 8;
/// Au-delà, un mot de passe ne sert qu'à occuper le serveur.
const PASSWORD_MAX: usize = 1000;
/// Essais ratés avant d'imposer une attente à une adresse.
const FREE_ATTEMPTS: u32 = 5;
const PENALTY: Duration = Duration::from_secs(30);
/// Qui essaie des codes connaît déjà le mot de passe : l'attente double à chaque
/// échec, jusqu'à une journée.
const LONGEST_PENALTY: Duration = Duration::from_secs(24 * 60 * 60);
/// Le temps de lire le code QR et d'écrire le premier code.
const PAIRING: Duration = Duration::from_secs(10 * 60);
/// Le coût d'un mot de passe : 46 Mio en un passage, une des recommandations de
/// l'OWASP. Au-delà de 32 Mio, Linux reprend la mémoire dès la fin du calcul.
const PASSWORD_COST: Params = match Params::new(46 * 1024, 1, 1, None) {
    Ok(params) => params,
    Err(_) => Params::DEFAULT,
};
/// Sans lettres ni chiffres faciles à confondre.
const CODE_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// Ce qu'un compte peut faire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Role {
    /// Pilote la maison, dessine le plan et gère les comptes.
    Admin,
    /// Pilote la maison.
    Member,
}

impl Role {
    fn as_str(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Member => "member",
        }
    }
}

/// Un compte, sans son mot de passe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Account {
    pub id: i64,
    pub name: String,
    pub role: Role,
    /// Un code en plus du mot de passe, hors de la maison.
    pub second_factor: bool,
}

/// Un nouveau compte, tel que reçu.
#[derive(Deserialize)]
pub(crate) struct NewAccount {
    pub name: String,
    pub password: String,
    pub role: Role,
}

/// Une opération sur les comptes est refusée.
#[derive(Debug, thiserror::Error)]
pub(crate) enum AccountError {
    #[error("Nom ou mot de passe incorrect.")]
    WrongPassword,
    #[error("Code incorrect. Il s'affiche dans la fenêtre où Genkano a été lancé.")]
    WrongCode,
    #[error("Trop d'essais. Attends 30 secondes.")]
    TooManyAttempts,
    #[error("Écris aussi le code de ton application d'authentification.")]
    FactorNeeded,
    #[error(
        "Hors de la maison, il faut la double authentification. Active-la dans « Comptes » depuis le réseau de la maison."
    )]
    FactorMissing,
    #[error("Code incorrect, ou déjà utilisé. Attends le suivant.")]
    WrongFactor,
    #[error("Trop de codes faux pour ce compte. Connecte-toi depuis la maison, ou réessaie plus tard.")]
    TooManyFactors,
    #[error("Cette demande a expiré. Recommence.")]
    PairingGone,
    #[error("Le premier compte existe déjà. Connecte-toi.")]
    AlreadySetUp,
    #[error("Le nom doit avoir de 1 à 50 caractères.")]
    InvalidName,
    #[error("Le mot de passe doit avoir au moins 8 caractères.")]
    InvalidPassword,
    #[error("Ce nom est déjà pris.")]
    NameTaken,
    #[error("Tu ne peux pas supprimer ton propre compte.")]
    OwnAccount,
    #[error("Le serveur n'a pas pu enregistrer la demande.")]
    Store(#[from] StoreError),
    #[error("Le serveur n'a pas pu vérifier le mot de passe.")]
    Crypto,
}

impl From<rusqlite::Error> for AccountError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Store(error.into())
    }
}

/// D'où quelqu'un se connecte.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Place<'a> {
    /// Le mot de passe suffit.
    Home,
    /// Il faut aussi le code du téléphone.
    Outside { code: Option<&'a str> },
}

/// Le secret gardé par le navigateur. Seule son empreinte est enregistrée.
#[derive(Clone)]
pub(crate) struct Token(String);

impl Token {
    fn random() -> Result<Self, AccountError> {
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes).map_err(|_| AccountError::Crypto)?;
        Ok(Self(bytes.iter().map(|byte| format!("{byte:02x}")).collect()))
    }

    pub fn received(text: &str) -> Self {
        Self(text.to_owned())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn digest(&self) -> Vec<u8> {
        Sha256::digest(self.0.as_bytes()).to_vec()
    }
}

/// Les comptes de la maison.
pub struct Accounts {
    store: Arc<Store>,
    /// À saisir pour créer le premier compte.
    code: String,
    attempts: Mutex<HashMap<IpAddr, (u32, Instant)>>,
    /// Les codes faux de chaque compte, d'où qu'ils viennent.
    factors: Mutex<HashMap<i64, (u32, Instant)>>,
    /// Les secrets montrés, qu'un premier code n'a pas encore confirmés.
    pairings: Mutex<HashMap<i64, (Secret, Instant)>>,
    /// Le hachage occupe un cœur et 46 Mio : un seul à la fois.
    hashing: Semaphore,
    /// Prévient les connexions en direct qu'une session a pu se fermer.
    revoked: watch::Sender<()>,
}

impl Accounts {
    /// Ouvre les comptes de cette sauvegarde.
    pub fn new(store: Arc<Store>) -> Result<Self, getrandom::Error> {
        let mut bytes = [0; 8];
        getrandom::fill(&mut bytes)?;
        let code = bytes.iter().map(|byte| char::from(CODE_ALPHABET[usize::from(byte % 32)])).collect();
        let (hashing, revoked) = (Semaphore::new(1), watch::Sender::new(()));
        let (attempts, factors, pairings) = Default::default();
        Ok(Self { store, code, attempts, factors, pairings, hashing, revoked })
    }

    /// Le code à saisir pour créer le premier compte, ou `None` s'il existe.
    pub async fn setup_code(&self) -> Result<Option<&str>, StoreError> {
        let exists = self.store.run(|connection| Ok(has_account(connection)?)).await?;
        Ok((!exists).then_some(&self.code))
    }

    /// Crée le premier compte, administrateur, et le connecte.
    pub(crate) async fn set_up(
        &self,
        address: IpAddr,
        code: &str,
        name: &str,
        password: String,
    ) -> Result<Token, AccountError> {
        self.begin_attempt(address)?;
        if !code.trim().eq_ignore_ascii_case(&self.code) {
            return Err(AccountError::WrongCode);
        }
        self.forgive_attempt(address);
        let name = checked_name(name)?;
        let hash = self.hash(password).await?;
        let token = Token::random()?;
        let digest = token.digest();
        let created = self
            .store
            .run(move |connection| {
                let change = connection.transaction()?;
                if has_account(&change)? {
                    return Ok(false);
                }
                change.execute("INSERT INTO account (name, password, role) VALUES (?1, ?2, 'admin')", (name, hash))?;
                open_session(&change, digest, change.last_insert_rowid(), false)?;
                change.commit()?;
                Ok(true)
            })
            .await?;
        if created { Ok(token) } else { Err(AccountError::AlreadySetUp) }
    }

    /// Ouvre une session.
    pub(crate) async fn log_in(
        &self,
        address: IpAddr,
        name: &str,
        password: String,
        place: Place<'_>,
    ) -> Result<Token, AccountError> {
        self.begin_attempt(address)?;
        let name = name.trim().to_owned();
        let known: Option<(i64, String)> = self
            .store
            .run(move |connection| {
                let mut query = connection.prepare("SELECT id, password FROM account WHERE name = ?1")?;
                Ok(query.query_row([name], |row| Ok((row.get(0)?, row.get(1)?))).optional()?)
            })
            .await?;
        // Un nom inconnu coûte le même temps, pour ne pas révéler les comptes.
        let (id, hash) = known.map_or((None, None), |(id, hash)| (Some(id), Some(hash)));
        let valid = self.verify(password, hash).await?;
        let Some(id) = id.filter(|_| valid) else {
            return Err(AccountError::WrongPassword);
        };
        self.forgive_attempt(address);
        let outside = match place {
            Place::Home => false,
            Place::Outside { code } => {
                self.check_factor(id, code).await?;
                true
            }
        };
        let token = Token::random()?;
        let digest = token.digest();
        self.store.run(move |connection| Ok(open_session(connection, digest, id, outside)?)).await?;
        Ok(token)
    }

    /// Vérifie le code d'un compte dont le mot de passe est déjà bon.
    async fn check_factor(&self, id: i64, code: Option<&str>) -> Result<(), AccountError> {
        let known = self.store.run(move |connection| {
            let query = "SELECT secret, step FROM second_factor WHERE account = ?1";
            Ok(connection.query_row(query, [id], |row| Ok((row.get(0)?, row.get(1)?))).optional()?)
        });
        let (secret, last): (Vec<u8>, i64) = known.await?.ok_or(AccountError::FactorMissing)?;
        let code = code.filter(|code| !code.trim().is_empty()).ok_or(AccountError::FactorNeeded)?;
        self.begin_factor(id)?;
        let step = Secret::known(secret).check(code, now_s(), last).ok_or(AccountError::WrongFactor)?;
        // Deux demandes au même moment : une seule fait avancer la marque.
        let query = "UPDATE second_factor SET step = ?2 WHERE account = ?1 AND step < ?2";
        let first = self.store.run(move |connection| Ok(connection.execute(query, (id, step))?)).await? == 1;
        if !first {
            return Err(AccountError::WrongFactor);
        }
        if let Some((count, _)) = locked(&self.factors).get_mut(&id) {
            *count = count.saturating_sub(1);
        }
        Ok(())
    }

    /// Compte le code avant de le vérifier, comme un mot de passe.
    fn begin_factor(&self, id: i64) -> Result<(), AccountError> {
        let mut factors = locked(&self.factors);
        factors.retain(|_, (_, last)| last.elapsed() < LONGEST_PENALTY);
        let (count, last) = factors.entry(id).or_insert((0, Instant::now()));
        if let Some(over) = count.checked_sub(FREE_ATTEMPTS)
            && last.elapsed() < (PENALTY * (1 << over.min(12))).min(LONGEST_PENALTY)
        {
            return Err(AccountError::TooManyFactors);
        }
        *count = count.saturating_add(1);
        *last = Instant::now();
        Ok(())
    }

    /// Cette session a été ouverte avec un code.
    pub(crate) async fn verified(&self, token: &Token) -> Result<bool, StoreError> {
        let digest = token.digest();
        let query = "SELECT EXISTS (SELECT 1 FROM session WHERE token = ?1 AND verified)";
        self.store.run(move |connection| Ok(connection.query_row(query, [digest], |row| row.get(0))?)).await
    }

    /// Prépare un nouveau secret. Il ne sert qu'après un premier code juste.
    pub(crate) async fn begin_pairing(
        &self,
        address: IpAddr,
        account: &Account,
        password: String,
    ) -> Result<Secret, AccountError> {
        self.confirm(address, account, password).await?;
        let secret = Secret::random().map_err(|_| AccountError::Crypto)?;
        let mut pairings = locked(&self.pairings);
        pairings.retain(|_, (_, since)| since.elapsed() < PAIRING);
        pairings.insert(account.id, (secret.clone(), Instant::now()));
        Ok(secret)
    }

    /// Active la double authentification, ou change de téléphone.
    pub(crate) async fn finish_pairing(
        &self,
        account: &Account,
        token: &Token,
        code: &str,
    ) -> Result<(), AccountError> {
        let id = account.id;
        let known = locked(&self.pairings).get(&id).filter(|(_, since)| since.elapsed() < PAIRING).cloned();
        let (secret, _) = known.ok_or(AccountError::PairingGone)?;
        let step = secret.check(code, now_s(), 0).ok_or(AccountError::WrongFactor)?;
        self.set_factor(id, token, Some((secret, step))).await?;
        locked(&self.pairings).remove(&id);
        Ok(())
    }

    /// Retire la double authentification : ce compte ne s'ouvre plus que de la maison.
    pub(crate) async fn remove_factor(
        &self,
        address: IpAddr,
        account: &Account,
        token: &Token,
        password: String,
    ) -> Result<(), AccountError> {
        self.confirm(address, account, password).await?;
        self.set_factor(account.id, token, None).await
    }

    /// Change le secret d'un compte, et ferme ce que l'ancien avait ouvert.
    async fn set_factor(&self, id: i64, token: &Token, factor: Option<(Secret, i64)>) -> Result<(), AccountError> {
        let digest = token.digest();
        self.store
            .run(move |connection| {
                let change = connection.transaction()?;
                change.execute("DELETE FROM second_factor WHERE account = ?1", [id])?;
                if let Some((secret, step)) = factor {
                    let query = "INSERT INTO second_factor (account, secret, step) VALUES (?1, ?2, ?3)";
                    change.execute(query, (id, secret.bytes(), step))?;
                }
                change.execute("DELETE FROM session WHERE account = ?1 AND verified AND token <> ?2", (id, digest))?;
                change.execute("UPDATE session SET verified = 0 WHERE account = ?1", [id])?;
                Ok(change.commit()?)
            })
            .await?;
        self.revoked.send_replace(());
        Ok(())
    }

    /// Redemande son mot de passe à une personne déjà connectée.
    async fn confirm(&self, address: IpAddr, account: &Account, password: String) -> Result<(), AccountError> {
        self.begin_attempt(address)?;
        let id = account.id;
        let hash: String = self
            .store
            .run(move |connection| {
                Ok(connection.query_row("SELECT password FROM account WHERE id = ?1", [id], |row| row.get(0))?)
            })
            .await?;
        if !self.verify(password, Some(hash)).await? {
            return Err(AccountError::WrongPassword);
        }
        self.forgive_attempt(address);
        Ok(())
    }

    /// Le compte de cette session, si elle est toujours ouverte.
    pub(crate) async fn session(&self, token: &Token) -> Result<Option<Account>, StoreError> {
        let digest = token.digest();
        self.store
            .run(move |connection| {
                let now = now_s();
                let found = connection
                    .query_row(
                        &format!(
                            "SELECT {ACCOUNT}, used_at_s FROM session JOIN account ON account.id = session.account
                             WHERE token = ?1 AND used_at_s > ?2"
                        ),
                        (&digest, now - SESSION_S),
                        |row| Ok((account(row)?, row.get::<_, i64>("used_at_s")?)),
                    )
                    .optional()?;
                let Some((account, used_at)) = found else { return Ok(None) };
                // Une écriture par jour suffit et ménage la carte SD.
                if now - used_at > DAY_S {
                    connection.execute("UPDATE session SET used_at_s = ?2 WHERE token = ?1", (&digest, now))?;
                }
                Ok(Some(account))
            })
            .await
    }

    /// Ferme cette session.
    pub(crate) async fn log_out(&self, token: &Token) -> Result<(), StoreError> {
        let digest = token.digest();
        self.store
            .run(move |connection| Ok(connection.execute("DELETE FROM session WHERE token = ?1", [digest])?))
            .await?;
        self.revoked.send_replace(());
        Ok(())
    }

    /// Tous les comptes, par nom.
    pub(crate) async fn list(&self) -> Result<Vec<Account>, StoreError> {
        self.store
            .run(|connection| {
                let mut query = connection.prepare(&format!("SELECT {ACCOUNT} FROM account ORDER BY name"))?;
                Ok(query.query_map([], account)?.collect::<Result<_, _>>()?)
            })
            .await
    }

    /// Crée un compte.
    pub(crate) async fn create(&self, new: NewAccount) -> Result<(), AccountError> {
        let name = checked_name(&new.name)?;
        let hash = self.hash(new.password).await?;
        let created = self
            .store
            .run(move |connection| {
                let row = (name, hash, new.role.as_str());
                Ok(connection.execute("INSERT INTO account (name, password, role) VALUES (?1, ?2, ?3)", row)?)
            })
            .await;
        match created {
            Err(StoreError::Sqlite(error)) if error.sqlite_error_code() == Some(ErrorCode::ConstraintViolation) => {
                Err(AccountError::NameTaken)
            }
            other => Ok(other.map(drop)?),
        }
    }

    /// Supprime un autre compte et ferme ses sessions. Il reste ainsi toujours
    /// un administrateur : celui qui supprime.
    pub(crate) async fn delete(&self, by: &Account, id: i64) -> Result<(), AccountError> {
        if by.id == id {
            return Err(AccountError::OwnAccount);
        }
        // Deux administrateurs peuvent se supprimer au même moment : le second
        // n'existe déjà plus.
        let query = "DELETE FROM account WHERE id = ?1
                     AND EXISTS (SELECT 1 FROM account WHERE id = ?2 AND role = 'admin')";
        let by = by.id;
        self.store.run(move |connection| Ok(connection.execute(query, (id, by))?)).await?;
        self.revoked.send_replace(());
        Ok(())
    }

    pub(crate) fn store(&self) -> &Arc<Store> {
        &self.store
    }

    /// Cette personne se dit à la maison.
    pub(crate) async fn is_home(&self, id: i64) -> Result<bool, StoreError> {
        let query = "SELECT home FROM account WHERE id = ?1";
        self.store.run(move |connection| Ok(connection.query_row(query, [id], |row| row.get(0))?)).await
    }

    /// Note le retour ou le départ d'une personne.
    pub(crate) async fn set_home(&self, id: i64, home: bool) -> Result<(), StoreError> {
        let query = "UPDATE account SET home = ?2 WHERE id = ?1";
        self.store.run(move |connection| Ok(connection.execute(query, (id, home))?)).await?;
        Ok(())
    }

    /// Quelqu'un est à la maison, ou `None` sans aucun compte.
    pub(crate) fn occupied(&self) -> Result<Option<bool>, StoreError> {
        self.store.occupied()
    }

    /// Change le mot de passe et ferme les autres sessions du compte.
    pub(crate) async fn change_password(
        &self,
        address: IpAddr,
        account: &Account,
        token: &Token,
        current: String,
        new: String,
    ) -> Result<(), AccountError> {
        self.confirm(address, account, current).await?;
        let id = account.id;
        let hash = self.hash(new).await?;
        let digest = token.digest();
        self.store
            .run(move |connection| {
                let change = connection.transaction()?;
                change.execute("UPDATE account SET password = ?2 WHERE id = ?1", (id, hash))?;
                change.execute("DELETE FROM session WHERE account = ?1 AND token <> ?2", (id, digest))?;
                Ok(change.commit()?)
            })
            .await?;
        self.revoked.send_replace(());
        Ok(())
    }

    /// Signale chaque fermeture possible d'une session.
    pub(crate) fn revocations(&self) -> watch::Receiver<()> {
        self.revoked.subscribe()
    }

    async fn hash(&self, password: String) -> Result<String, AccountError> {
        if password.chars().count() < PASSWORD_MIN || password.len() > PASSWORD_MAX {
            return Err(AccountError::InvalidPassword);
        }
        self.compute(move || {
            Argon2::from(PASSWORD_COST).hash_password(password.as_bytes()).ok().map(|hash| hash.to_string())
        })
        .await
    }

    /// Vérifie un mot de passe. Sans hachage, fait le même travail et refuse.
    async fn verify(&self, password: String, hash: Option<String>) -> Result<bool, AccountError> {
        if password.len() > PASSWORD_MAX {
            return Ok(false);
        }
        self.compute(move || {
            let argon2 = Argon2::from(PASSWORD_COST);
            let Some(hash) = hash else {
                return argon2.hash_password(password.as_bytes()).ok().map(|_| false);
            };
            let hash = PasswordHash::new(&hash).ok()?;
            Some(argon2.verify_password(password.as_bytes(), &hash).is_ok())
        })
        .await
    }

    async fn compute<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> Option<T> + Send + 'static,
    ) -> Result<T, AccountError> {
        let _permit = self.hashing.acquire().await.map_err(|_| AccountError::Crypto)?;
        tokio::task::spawn_blocking(work).await.ok().flatten().ok_or(AccountError::Crypto)
    }

    /// Compte l'essai avant de le vérifier : des essais simultanés comptent tous.
    fn begin_attempt(&self, address: IpAddr) -> Result<(), AccountError> {
        let mut attempts = locked(&self.attempts);
        // Les vieux échecs s'oublient, la liste ne grandit donc pas sans fin.
        attempts.retain(|_, (_, last)| last.elapsed() < PENALTY * 20);
        let (count, last) = attempts.entry(network(address)).or_insert((0, Instant::now()));
        if *count >= FREE_ATTEMPTS && last.elapsed() < PENALTY {
            return Err(AccountError::TooManyAttempts);
        }
        *count = count.saturating_add(1);
        *last = Instant::now();
        Ok(())
    }

    /// Retire l'essai réussi. Les échecs d'avant restent : sinon un membre qui
    /// ouvre son propre compte pourrait essayer sans fin le mot de passe d'un autre.
    fn forgive_attempt(&self, address: IpAddr) {
        if let Some((count, _)) = locked(&self.attempts).get_mut(&network(address)) {
            *count = count.saturating_sub(1);
        }
    }
}

fn locked<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Une machine choisit elle-même la fin de son adresse IPv6 : tout son réseau
/// compte pour un seul visiteur.
fn network(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(address) => Ipv6Addr::from_bits(address.to_bits() >> 64 << 64).into(),
        address => address,
    }
}

fn has_account(connection: &Connection) -> rusqlite::Result<bool> {
    connection.query_row("SELECT EXISTS (SELECT 1 FROM account)", [], |row| row.get(0))
}

fn open_session(connection: &Connection, digest: Vec<u8>, account: i64, verified: bool) -> rusqlite::Result<()> {
    let now = now_s();
    connection.execute("DELETE FROM session WHERE used_at_s <= ?1", [now - SESSION_S])?;
    let query = "INSERT INTO session (token, account, used_at_s, verified) VALUES (?1, ?2, ?3, ?4)";
    connection.execute(query, (digest, account, now, verified))?;
    Ok(())
}

/// Ce que [`account`] lit, dans cet ordre.
const ACCOUNT: &str = "account.id, name, role,
    EXISTS (SELECT 1 FROM second_factor WHERE second_factor.account = account.id)";

fn account(row: &rusqlite::Row<'_>) -> rusqlite::Result<Account> {
    // La table n'accepte que ces deux rôles.
    let role = if row.get_ref(2)?.as_str()? == "admin" { Role::Admin } else { Role::Member };
    Ok(Account { id: row.get(0)?, name: row.get(1)?, role, second_factor: row.get(3)? })
}

fn checked_name(name: &str) -> Result<String, AccountError> {
    let name = name.trim();
    let length = name.chars().count();
    if length == 0 || length > NAME_MAX || name.chars().any(char::is_control) {
        return Err(AccountError::InvalidName);
    }
    Ok(name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: IpAddr = IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);

    fn accounts() -> Accounts {
        Accounts::new(Arc::new(Store::open(":memory:".as_ref()).unwrap())).unwrap()
    }

    async fn with_admin() -> (Accounts, Token, Account) {
        let accounts = accounts();
        let code = accounts.setup_code().await.unwrap().unwrap().to_lowercase();
        let token = accounts.set_up(HOME, &code, " Alice ", "mot de passe".into()).await.unwrap();
        let admin = accounts.session(&token).await.unwrap().unwrap();
        (accounts, token, admin)
    }

    fn member(name: &str) -> NewAccount {
        NewAccount { name: name.into(), password: "autre secret".into(), role: Role::Member }
    }

    #[tokio::test]
    async fn the_first_account_needs_the_code() {
        let accounts = accounts();
        let wrong = accounts.set_up(HOME, "", "Alice", "mot de passe".into()).await;
        assert!(matches!(wrong, Err(AccountError::WrongCode)));
        let (accounts, _, admin) = with_admin().await;
        assert_eq!((admin.name.as_str(), admin.role), ("Alice", Role::Admin));
        assert_eq!(accounts.setup_code().await.unwrap(), None);
        let code = accounts.code.clone();
        let again = accounts.set_up(HOME, &code, "Mallory", "mot de passe".into()).await;
        assert!(matches!(again, Err(AccountError::AlreadySetUp)));
    }

    #[tokio::test]
    async fn a_session_opens_and_closes() {
        let (accounts, _, _) = with_admin().await;
        for (name, password) in [("alice", "faux"), ("bob", "mot de passe")] {
            let refused = accounts.log_in(HOME, name, password.into(), Place::Home).await;
            assert!(matches!(refused, Err(AccountError::WrongPassword)));
        }
        let token = accounts.log_in(HOME, "alice", "mot de passe".into(), Place::Home).await.unwrap();
        assert!(accounts.session(&token).await.unwrap().is_some());
        accounts.log_out(&token).await.unwrap();
        assert!(accounts.session(&token).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_password_keeps_its_own_cost() {
        let (accounts, _, _) = with_admin().await;
        let old = Argon2::default().hash_password(b"ancien secret").unwrap().to_string();
        accounts
            .store
            .run(|connection| Ok(connection.execute("UPDATE account SET password = ?1", [old])?))
            .await
            .unwrap();
        assert!(accounts.log_in(HOME, "Alice", "ancien secret".into(), Place::Home).await.is_ok());
    }

    #[tokio::test]
    async fn repeated_failures_must_wait() {
        let (accounts, _, _) = with_admin().await;
        for _ in 0..FREE_ATTEMPTS {
            let _ = accounts.log_in(HOME, "alice", "faux".into(), Place::Home).await;
        }
        let blocked = accounts.log_in(HOME, "alice", "mot de passe".into(), Place::Home).await;
        assert!(matches!(blocked, Err(AccountError::TooManyAttempts)));
        let elsewhere = IpAddr::from([192, 168, 1, 5]);
        assert!(accounts.log_in(elsewhere, "alice", "mot de passe".into(), Place::Home).await.is_ok());
    }

    #[tokio::test]
    async fn a_success_does_not_hide_other_failures() {
        let (accounts, _, _) = with_admin().await;
        accounts.create(member("Bob")).await.unwrap();
        for _ in 0..FREE_ATTEMPTS {
            assert!(accounts.log_in(HOME, "Bob", "autre secret".into(), Place::Home).await.is_ok());
            let guess = accounts.log_in(HOME, "Alice", "essai".into(), Place::Home).await;
            assert!(matches!(guess, Err(AccountError::WrongPassword)));
        }
        let blocked = accounts.log_in(HOME, "Bob", "autre secret".into(), Place::Home).await;
        assert!(matches!(blocked, Err(AccountError::TooManyAttempts)));
    }

    #[test]
    fn an_ipv6_network_is_one_visitor() {
        let of = |text: &str| network(text.parse().unwrap());
        assert_eq!(of("fd00::1:2"), of("fd00::ffff:3"));
        assert_ne!(of("fd00:0:0:1::1"), of("fd00:0:0:2::1"));
        assert_ne!(of("::ffff:192.168.1.4"), of("::ffff:192.168.1.5"));
        assert_eq!(of("::ffff:192.168.1.4"), of("192.168.1.4"));
    }

    #[tokio::test]
    async fn one_administrator_always_remains() {
        let (accounts, _, alice) = with_admin().await;
        accounts.create(NewAccount { role: Role::Admin, ..member("Bob") }).await.unwrap();
        let bob = accounts.list().await.unwrap().into_iter().find(|account| account.name == "Bob").unwrap();
        accounts.delete(&alice, bob.id).await.unwrap();
        accounts.delete(&bob, alice.id).await.unwrap();
        assert_eq!(accounts.list().await.unwrap(), [alice]);
    }

    #[tokio::test]
    async fn a_deleted_account_loses_its_sessions() {
        let (accounts, _, admin) = with_admin().await;
        accounts.create(member("Bob")).await.unwrap();
        assert!(matches!(accounts.create(member("bob")).await, Err(AccountError::NameTaken)));
        assert!(matches!(accounts.create(member(" ")).await, Err(AccountError::InvalidName)));
        let token = accounts.log_in(HOME, "Bob", "autre secret".into(), Place::Home).await.unwrap();
        let bob = accounts.session(&token).await.unwrap().unwrap();
        assert_eq!(bob.role, Role::Member);
        let revocations = accounts.revocations();
        accounts.delete(&admin, bob.id).await.unwrap();
        assert!(revocations.has_changed().unwrap());
        assert!(accounts.session(&token).await.unwrap().is_none());
        assert!(matches!(accounts.delete(&admin, admin.id).await, Err(AccountError::OwnAccount)));
        assert_eq!(accounts.list().await.unwrap(), [admin]);
    }

    #[tokio::test]
    async fn a_new_password_closes_the_other_sessions() {
        let (accounts, token, admin) = with_admin().await;
        let other = accounts.log_in(HOME, "Alice", "mot de passe".into(), Place::Home).await.unwrap();
        let change = |current: &str, new: &str| {
            accounts.change_password(HOME, &admin, &token, current.to_owned(), new.to_owned())
        };
        assert!(matches!(change("faux", "nouveau secret").await, Err(AccountError::WrongPassword)));
        assert!(matches!(change("mot de passe", "court").await, Err(AccountError::InvalidPassword)));
        change("mot de passe", "nouveau secret").await.unwrap();
        assert!(accounts.session(&token).await.unwrap().is_some());
        assert!(accounts.session(&other).await.unwrap().is_none());
        assert!(accounts.log_in(HOME, "Alice", "nouveau secret".into(), Place::Home).await.is_ok());
    }

    /// Active la double authentification d'Alice et rend son téléphone.
    async fn with_phone() -> (Accounts, Token, Account, Secret) {
        let (accounts, token, admin) = with_admin().await;
        let phone = accounts.begin_pairing(HOME, &admin, "mot de passe".into()).await.unwrap();
        accounts.finish_pairing(&admin, &token, &phone.shown(now_s() - 30)).await.unwrap();
        (accounts, token, admin, phone)
    }

    async fn from_outside(accounts: &Accounts, password: &str, code: Option<&str>) -> Result<Token, AccountError> {
        let away = IpAddr::from([203, 0, 113, 4]);
        accounts.log_in(away, "Alice", password.into(), Place::Outside { code }).await
    }

    #[tokio::test]
    async fn outside_a_password_is_not_enough() {
        let (accounts, _, _) = with_admin().await;
        assert!(matches!(from_outside(&accounts, "mot de passe", None).await, Err(AccountError::FactorMissing)));

        let (accounts, home, admin, phone) = with_phone().await;
        assert!(accounts.session(&home).await.unwrap().unwrap().second_factor);
        assert!(!accounts.verified(&home).await.unwrap());
        // Un mauvais mot de passe ne dit rien du code.
        assert!(matches!(from_outside(&accounts, "faux", None).await, Err(AccountError::WrongPassword)));
        assert!(matches!(from_outside(&accounts, "mot de passe", None).await, Err(AccountError::FactorNeeded)));
        assert!(matches!(from_outside(&accounts, "mot de passe", Some("x")).await, Err(AccountError::WrongFactor)));
        let code = phone.shown(now_s());
        let away = from_outside(&accounts, "mot de passe", Some(&code)).await.unwrap();
        assert!(accounts.verified(&away).await.unwrap());
        // Le même code ne sert pas deux fois.
        assert!(matches!(from_outside(&accounts, "mot de passe", Some(&code)).await, Err(AccountError::WrongFactor)));
        // À la maison, le mot de passe suffit.
        assert!(accounts.log_in(HOME, "Alice", "mot de passe".into(), Place::Home).await.is_ok());

        let refused = accounts.remove_factor(HOME, &admin, &home, "faux".into()).await;
        assert!(matches!(refused, Err(AccountError::WrongPassword)));
        accounts.remove_factor(HOME, &admin, &home, "mot de passe".into()).await.unwrap();
        assert!(accounts.session(&away).await.unwrap().is_none());
        assert!(accounts.session(&home).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn guessed_codes_wait_longer_and_longer() {
        let (accounts, _, admin, phone) = with_phone().await;
        for _ in 0..FREE_ATTEMPTS {
            assert!(matches!(
                from_outside(&accounts, "mot de passe", Some("000")).await,
                Err(AccountError::WrongFactor)
            ));
        }
        let code = phone.shown(now_s());
        let blocked = from_outside(&accounts, "mot de passe", Some(&code)).await;
        assert!(matches!(blocked, Err(AccountError::TooManyFactors)));
        let ago = |seconds| Instant::now().checked_sub(Duration::from_secs(seconds)).unwrap();
        locked(&accounts.factors).insert(admin.id, (FREE_ATTEMPTS + 3, ago(200)));
        assert!(matches!(accounts.begin_factor(admin.id), Err(AccountError::TooManyFactors)));
        locked(&accounts.factors).insert(admin.id, (FREE_ATTEMPTS + 3, ago(250)));
        assert!(accounts.begin_factor(admin.id).is_ok());
        // Un compteur énorme attend une journée, pas plus.
        locked(&accounts.factors).insert(admin.id, (u32::MAX, Instant::now()));
        assert!(matches!(accounts.begin_factor(admin.id), Err(AccountError::TooManyFactors)));
    }

    #[tokio::test]
    async fn a_phone_is_paired_with_its_first_code() {
        let (accounts, token, admin) = with_admin().await;
        assert!(matches!(accounts.finish_pairing(&admin, &token, "1").await, Err(AccountError::PairingGone)));
        let refused = accounts.begin_pairing(HOME, &admin, "faux".into()).await;
        assert!(matches!(refused, Err(AccountError::WrongPassword)));
        accounts.begin_pairing(HOME, &admin, "mot de passe".into()).await.unwrap();
        assert!(matches!(accounts.finish_pairing(&admin, &token, "1").await, Err(AccountError::WrongFactor)));
        assert!(!accounts.list().await.unwrap()[0].second_factor);
    }
}
