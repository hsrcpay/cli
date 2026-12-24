//! The signing secret of `webhooks listen`, one per API origin, kept where the sign-in is kept.

use std::collections::BTreeMap;
use std::path::Path;

use super::config::{StoreKind, read_json, write_json};
use super::{credentials, fs};
use crate::error::CliError;
use crate::secret::Secret;

/// Apart from the logins, so that signing in again does not change the secret an app was given.
const SERVICE: &str = "hsrcpay-cli-webhooks";

/// The saved secret of `origin`, else the one `make` gives, saved. Blocks the thread.
pub fn load_or_create(
    kind: StoreKind,
    config_dir: &Path,
    origin: &str,
    make: impl FnOnce() -> Result<Secret, CliError>,
) -> Result<Secret, CliError> {
    // Two listeners starting at once must end up with the same one.
    let _lock = lock(config_dir)?;
    match kind {
        StoreKind::Keychain => {
            let entry = keyring::Entry::new(SERVICE, origin).map_err(credentials::unavailable)?;
            match entry.get_password() {
                Ok(saved) => Ok(Secret::new(saved)),
                Err(keyring::Error::NoEntry) => {
                    let made = make()?;
                    entry.set_password(made.expose()).map_err(credentials::unavailable)?;
                    Ok(made)
                }
                Err(error) => Err(credentials::unavailable(error)),
            }
        }
        StoreKind::File => {
            let path = file(config_dir);
            let mut saved: BTreeMap<String, Secret> = read_json(&path)?;
            if let Some(secret) = saved.remove(origin) {
                return Ok(secret);
            }
            let made = make()?;
            saved.insert(origin.to_owned(), made.clone());
            write_json(&path, &saved, true)?;
            Ok(made)
        }
    }
}

/// Forgets the secret of `origin`. Blocks the thread.
pub fn delete(kind: StoreKind, config_dir: &Path, origin: &str) -> Result<(), CliError> {
    let _lock = lock(config_dir)?;
    match kind {
        StoreKind::Keychain => {
            let entry = keyring::Entry::new(SERVICE, origin).map_err(credentials::unavailable)?;
            match entry.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(error) => Err(credentials::unavailable(error)),
            }
        }
        StoreKind::File => {
            let path = file(config_dir);
            let mut saved: BTreeMap<String, Secret> = read_json(&path)?;
            match saved.remove(origin) {
                Some(_) => write_json(&path, &saved, true),
                None => Ok(()),
            }
        }
    }
}

fn lock(config_dir: &Path) -> Result<std::fs::File, CliError> {
    Ok(fs::lock(&config_dir.join("webhook-secrets.lock"))?)
}

fn file(config_dir: &Path) -> std::path::PathBuf {
    config_dir.join("webhook-secrets.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn made_once_per_origin() {
        let dir = tempfile::tempdir().unwrap();
        let get = |origin: &str, value: &str| {
            let made = || Ok(Secret::new(value));
            load_or_create(StoreKind::File, dir.path(), origin, made).unwrap()
        };
        assert_eq!(get("https://a.example", "one_example").expose(), "one_example");
        assert_eq!(get("https://a.example", "two_example").expose(), "one_example");
        assert_eq!(get("https://b.example", "two_example").expose(), "two_example");

        delete(StoreKind::File, dir.path(), "https://a.example").unwrap();
        assert_eq!(get("https://a.example", "three_example").expose(), "three_example");
        assert_eq!(get("https://b.example", "three_example").expose(), "two_example");
    }
}
