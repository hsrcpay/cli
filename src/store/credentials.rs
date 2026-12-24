//! Where a login is kept, keyed by API origin: the system keychain, or a file when the person asks for it.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use super::config::{StoreKind, read_json, write_json};
use super::fs;
use crate::auth::tokens::Login;
use crate::error::CliError;

/// Name of the entries in the system keychain.
const SERVICE: &str = "hsrcpay-cli";

/// Every call may block (keychain prompts, file locks).
pub trait CredentialStore: Send + Sync {
    fn load(&self, origin: &str) -> Result<Option<Login>, CliError>;
    fn save(&self, origin: &str, login: &Login) -> Result<(), CliError>;
    fn delete(&self, origin: &str) -> Result<(), CliError>;
}

pub fn open(kind: StoreKind, config_dir: PathBuf) -> Arc<dyn CredentialStore> {
    match kind {
        StoreKind::Keychain => Arc::new(Keychain),
        StoreKind::File => Arc::new(FileStore { dir: config_dir }),
    }
}

/// macOS Keychain, Windows Credential Manager, Linux Secret Service.
pub struct Keychain;

impl Keychain {
    fn entry(origin: &str) -> Result<keyring::Entry, CliError> {
        keyring::Entry::new(SERVICE, origin).map_err(unavailable)
    }
}

/// keyring errors carry no secret for the calls made here.
pub(super) fn unavailable(error: keyring::Error) -> CliError {
    // `NoDefaultStore` hides why the store could not be set up.
    let why = match (&error, keyring::Entry::store_status()) {
        (keyring::Error::NoDefaultStore, Err(cause)) => cause.to_string(),
        _ => error.to_string(),
    };
    CliError::failed(
        "keychain_unavailable",
        format!(
            "The system keychain does not answer ({why}). On a machine without one (headless Linux), run \
             `hsrcpay login --insecure-storage` to keep the sign-in in a file only your user can read."
        ),
    )
}

impl CredentialStore for Keychain {
    fn load(&self, origin: &str) -> Result<Option<Login>, CliError> {
        match Self::entry(origin)?.get_secret() {
            // A damaged entry is no login; signing in replaces it.
            Ok(bytes) => Ok(serde_json::from_slice(&bytes).ok()),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(unavailable(error)),
        }
    }

    fn save(&self, origin: &str, login: &Login) -> Result<(), CliError> {
        let bytes = serde_json::to_vec(login).map_err(|error| CliError::failed("io_error", error.to_string()))?;
        Self::entry(origin)?.set_secret(&bytes).map_err(unavailable)
    }

    fn delete(&self, origin: &str) -> Result<(), CliError> {
        match Self::entry(origin)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(unavailable(error)),
        }
    }
}

/// `credentials.json` in the config folder, owner only.
pub struct FileStore {
    dir: PathBuf,
}

impl FileStore {
    fn path(&self) -> PathBuf {
        self.dir.join("credentials.json")
    }

    fn read(&self) -> Result<BTreeMap<String, Login>, CliError> {
        read_json(&self.path())
    }

    fn change(&self, change: impl FnOnce(&mut BTreeMap<String, Login>)) -> Result<(), CliError> {
        let _lock = fs::lock(&self.dir.join("credentials.lock"))?;
        let mut logins = self.read()?;
        change(&mut logins);
        write_json(&self.path(), &logins, true)
    }
}

impl CredentialStore for FileStore {
    fn load(&self, origin: &str) -> Result<Option<Login>, CliError> {
        Ok(self.read()?.remove(origin))
    }

    fn save(&self, origin: &str, login: &Login) -> Result<(), CliError> {
        self.change(|logins| {
            logins.insert(origin.to_owned(), login.clone());
        })
    }

    fn delete(&self, origin: &str) -> Result<(), CliError> {
        self.change(|logins| {
            logins.remove(origin);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secret::Secret;

    #[test]
    fn a_file_login_is_kept_per_origin() {
        let dir = tempfile::tempdir().unwrap();
        let store = open(StoreKind::File, dir.path().into());
        let login = Login {
            access_token: Secret::new("access_example"),
            refresh_token: Secret::new("refresh_example"),
            expires_at: 7,
            connection_id: "con_1".into(),
        };
        assert_eq!(store.load("https://a.example").unwrap(), None);
        store.save("https://a.example", &login).unwrap();
        assert_eq!(store.load("https://a.example").unwrap(), Some(login));
        assert_eq!(store.load("https://b.example").unwrap(), None);
        store.delete("https://a.example").unwrap();
        assert_eq!(store.load("https://a.example").unwrap(), None);
    }
}
