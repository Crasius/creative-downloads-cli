//! Where a sign-in rests between runs: one entry per profile in the OS credential store.
//!
//! The entry (service `cdl`, account = profile name) holds a small JSON record with the refresh
//! token and the issuer and client it was issued for, so a token is never sent to a different
//! provider after a profile changed. Access tokens are never stored; they live only in memory.
//! There is no file fallback: without an OS store, pipelines pass `CDL_REFRESH_TOKEN` instead.
//!
//! [`CredentialStore`] is synchronous because the platform stores are; [`CredentialVault`] moves
//! the calls to the blocking pool, since a store may wait for an unlock prompt. Tests use
//! [`MemoryStore`] and never touch the real store.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Deserializer};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use url::Url;

use cdl_core::{CliError, Result, Secret};

/// The service name of every entry in the OS credential store.
const SERVICE: &str = "cdl";
const CI_HINT: &str = "in pipelines and on systems without one, set CDL_REFRESH_TOKEN instead";

/// A stored sign-in.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredCredential {
    #[serde(deserialize_with = "secret_from_string")]
    pub refresh_token: Secret,
    pub issuer: String,
    pub client_id: String,
    #[serde(with = "time::serde::rfc3339")]
    pub saved_at: OffsetDateTime,
}

impl StoredCredential {
    pub fn new(refresh_token: Secret, issuer: &Url, client_id: &str) -> Self {
        Self {
            refresh_token,
            issuer: issuer.as_str().to_owned(),
            client_id: client_id.to_owned(),
            saved_at: OffsetDateTime::now_utc(),
        }
    }

    /// The record as the store keeps it. Written by hand so that no `Serialize` type holds the
    /// raw token (RS-DO-04).
    pub fn to_json(&self) -> Result<String> {
        let saved_at = self.saved_at.format(&Rfc3339).map_err(|error| {
            CliError::CredentialStore(format!("cannot format the sign-in time: {error}"))
        })?;
        let record = serde_json::json!({
            "refreshToken": self.refresh_token.expose(),
            "issuer": self.issuer,
            "clientId": self.client_id,
            "savedAt": saved_at,
        });
        Ok(record.to_string())
    }

    pub fn from_json(text: &str) -> Result<Self> {
        serde_json::from_str(text).map_err(|error| {
            CliError::CredentialStore(format!(
                "the stored sign-in is damaged ({error}); run 'cdl auth login' again"
            ))
        })
    }

    /// Refuses a token that was issued for another issuer or client than the profile uses now.
    pub fn ensure_belongs_to(&self, issuer: &Url, client_id: &str) -> Result<()> {
        let same_issuer =
            self.issuer.trim_end_matches('/') == issuer.as_str().trim_end_matches('/');
        if same_issuer && self.client_id == client_id {
            return Ok(());
        }
        Err(CliError::Unauthenticated(format!(
            "the stored sign-in belongs to {} (client '{}'), not to {issuer} (client '{client_id}'); run 'cdl auth login'",
            self.issuer, self.client_id
        )))
    }
}

fn secret_from_string<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Secret, D::Error> {
    String::deserialize(deserializer).map(Secret::new)
}

/// A place for sign-ins, keyed by profile name.
pub trait CredentialStore: Send + Sync {
    fn load(&self, account: &str) -> Result<Option<StoredCredential>>;
    fn save(&self, account: &str, credential: &StoredCredential) -> Result<()>;
    /// Returns whether an entry existed.
    fn delete(&self, account: &str) -> Result<bool>;
}

/// The OS credential store: Windows Credential Manager, the macOS Keychain or the Secret Service.
#[derive(Debug, Default, Clone, Copy)]
pub struct KeyringStore;

impl KeyringStore {
    fn entry(account: &str) -> Result<keyring::Entry> {
        keyring::Entry::new(SERVICE, account).map_err(store_failure)
    }
}

impl CredentialStore for KeyringStore {
    fn load(&self, account: &str) -> Result<Option<StoredCredential>> {
        // The secret API, not the password API: Windows stores passwords as UTF-16, which halves
        // the 2560-byte blob limit, and a refresh token is a JWT of up to about a kilobyte.
        match Self::entry(account)?.get_secret() {
            Ok(bytes) => {
                let text = String::from_utf8(bytes).map_err(|_| {
                    CliError::CredentialStore(
                        "the stored sign-in is not UTF-8; run 'cdl auth login' again".to_owned(),
                    )
                })?;
                StoredCredential::from_json(&text).map(Some)
            }
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(store_failure(error)),
        }
    }

    fn save(&self, account: &str, credential: &StoredCredential) -> Result<()> {
        let json = credential.to_json()?;
        Self::entry(account)?.set_secret(json.as_bytes()).map_err(store_failure)
    }

    fn delete(&self, account: &str) -> Result<bool> {
        match Self::entry(account)?.delete_credential() {
            Ok(()) => Ok(true),
            Err(keyring::Error::NoEntry) => Ok(false),
            Err(error) => Err(store_failure(error)),
        }
    }
}

fn store_failure(error: keyring::Error) -> CliError {
    let message = match error {
        keyring::Error::NoDefaultStore => {
            "no OS credential store is available on this system".to_owned()
        }
        keyring::Error::NoStorageAccess(cause) => {
            format!("the OS credential store is locked or refused access ({cause})")
        }
        other => format!("the OS credential store failed: {other}"),
    };
    CliError::CredentialStore(format!("{message}; {CI_HINT}"))
}

/// An in-memory store for tests. It keeps the JSON text, so the record format is exercised too.
#[derive(Debug, Default)]
pub struct MemoryStore {
    entries: Mutex<HashMap<String, String>>,
}

impl MemoryStore {
    fn entries(&self) -> Result<std::sync::MutexGuard<'_, HashMap<String, String>>> {
        self.entries
            .lock()
            .map_err(|_| CliError::CredentialStore("the in-memory store is poisoned".to_owned()))
    }
}

impl CredentialStore for MemoryStore {
    fn load(&self, account: &str) -> Result<Option<StoredCredential>> {
        self.entries()?.get(account).map(|text| StoredCredential::from_json(text)).transpose()
    }

    fn save(&self, account: &str, credential: &StoredCredential) -> Result<()> {
        let json = credential.to_json()?;
        self.entries()?.insert(account.to_owned(), json);
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<bool> {
        Ok(self.entries()?.remove(account).is_some())
    }
}

/// The store entry of one profile, with async calls that run on the blocking pool.
#[derive(Clone)]
pub struct CredentialVault {
    store: Arc<dyn CredentialStore>,
    account: Arc<str>,
}

impl std::fmt::Debug for CredentialVault {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CredentialVault")
            .field("account", &self.account)
            .finish_non_exhaustive()
    }
}

impl CredentialVault {
    pub fn new(store: Arc<dyn CredentialStore>, account: &str) -> Self {
        Self { store, account: Arc::from(account) }
    }

    pub async fn load(&self) -> Result<Option<StoredCredential>> {
        let (store, account) = (Arc::clone(&self.store), Arc::clone(&self.account));
        run_blocking(move || store.load(&account)).await
    }

    pub async fn save(&self, credential: StoredCredential) -> Result<()> {
        let (store, account) = (Arc::clone(&self.store), Arc::clone(&self.account));
        run_blocking(move || store.save(&account, &credential)).await
    }

    pub async fn delete(&self) -> Result<bool> {
        let (store, account) = (Arc::clone(&self.store), Arc::clone(&self.account));
        run_blocking(move || store.delete(&account)).await
    }
}

async fn run_blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(work).await.map_err(|error| {
        CliError::CredentialStore(format!("the credential store call did not finish: {error}"))
    })?
}

#[cfg(test)]
mod tests {
    use url::Url;

    use super::{CredentialStore, MemoryStore, StoredCredential};
    use cdl_core::{CliError, Secret};

    fn issuer() -> Url {
        Url::parse("https://auth.example.test/realms/CreativeDownloads").unwrap()
    }

    #[test]
    fn a_record_round_trips_through_the_store() {
        let store = MemoryStore::default();
        let credential = StoredCredential::new(Secret::new("refresh-1"), &issuer(), "cli");
        store.save("production", &credential).unwrap();
        let loaded = store.load("production").unwrap().unwrap();
        assert_eq!(loaded, credential);
        assert_eq!(loaded.refresh_token.expose(), "refresh-1");
        assert!(store.load("local").unwrap().is_none());
        assert!(store.delete("production").unwrap());
        assert!(!store.delete("production").unwrap());
    }

    #[test]
    fn reads_the_documented_record_format() {
        let text = r#"{"refreshToken":"r","issuer":"https://auth.example.test/realms/CreativeDownloads","clientId":"cli","savedAt":"2026-10-01T12:00:00Z","later":1}"#;
        let credential = StoredCredential::from_json(text).unwrap();
        assert_eq!(credential.refresh_token.expose(), "r");
        assert_eq!(credential.saved_at.unix_timestamp(), 1_790_856_000);
        credential.ensure_belongs_to(&issuer(), "cli").unwrap();
    }

    #[test]
    fn refuses_a_token_of_another_issuer_or_client() {
        let credential = StoredCredential::new(Secret::new("r"), &issuer(), "cli");
        let other = Url::parse("http://localhost:8080/realms/CreativeDownloads").unwrap();
        assert!(matches!(
            credential.ensure_belongs_to(&other, "cli"),
            Err(CliError::Unauthenticated(_))
        ));
        assert!(matches!(
            credential.ensure_belongs_to(&issuer(), "other"),
            Err(CliError::Unauthenticated(_))
        ));
    }

    #[test]
    fn a_damaged_record_is_a_store_error() {
        assert!(matches!(
            StoredCredential::from_json("not json"),
            Err(CliError::CredentialStore(_))
        ));
    }
}
