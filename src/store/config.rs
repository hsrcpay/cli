//! `config.json`: choices per API origin. Holds no secret.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::fs;
use crate::error::CliError;

/// Where the login of an origin is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoreKind {
    Keychain,
    File,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OriginConfig {
    /// Set while signed in.
    pub store: Option<StoreKind>,
    /// The chosen live account.
    pub account: Option<String>,
    /// Its name, for the question before a live change.
    pub account_name: Option<String>,
    /// Live account id to its sandbox account id.
    pub sandboxes: BTreeMap<String, String>,
    /// Origin of the dashboard, the only place approval links are opened.
    pub dashboard: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub origins: BTreeMap<String, OriginConfig>,
}

#[derive(Clone, Debug)]
pub struct ConfigFile {
    dir: PathBuf,
}

impl ConfigFile {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn path(&self) -> PathBuf {
        self.dir.join("config.json")
    }

    pub fn load(&self) -> Result<Config, CliError> {
        read_json(&self.path())
    }

    pub fn origin(&self, origin: &str) -> Result<OriginConfig, CliError> {
        Ok(self.load()?.origins.remove(origin).unwrap_or_default())
    }

    /// Read, change and write under a lock, so parallel processes do not undo each other.
    pub fn update(&self, origin: &str, change: impl FnOnce(&mut OriginConfig)) -> Result<(), CliError> {
        let _lock = fs::lock(&self.dir.join("config.lock"))?;
        let mut config = self.load()?;
        let entry = config.origins.entry(origin.to_owned()).or_default();
        change(entry);
        if *entry == OriginConfig::default() {
            config.origins.remove(origin);
        }
        write_json(&self.path(), &config, false)
    }
}

/// A missing file is the default value. A damaged one is an error that names it, without its content.
pub(super) fn read_json<T: Default + for<'de> Deserialize<'de>>(path: &Path) -> Result<T, CliError> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(T::default()),
        Err(error) => {
            return Err(CliError::failed("config_unreadable", format!("Cannot read {}: {error}", path.display())));
        }
    };
    serde_json::from_slice(&bytes).map_err(|_| {
        CliError::failed("config_damaged", format!("{} is damaged; delete it and sign in again", path.display()))
    })
}

pub(super) fn write_json<T: Serialize>(path: &Path, value: &T, private: bool) -> Result<(), CliError> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|error| CliError::failed("io_error", error.to_string()))?;
    let written = path.parent().map_or(Ok(()), fs::create_dir).and_then(|()| fs::write_atomic(path, &bytes, private));
    written.map_err(|error| CliError::failed("config_unwritable", format!("Cannot write {}: {error}", path.display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_origins_apart_and_drops_empty_ones() {
        let dir = tempfile::tempdir().unwrap();
        let file = ConfigFile::new(dir.path().join("new"));
        assert_eq!(file.load().unwrap(), Config::default());
        file.update("https://a.example", |o| o.account = Some("ac_1".into())).unwrap();
        file.update("https://b.example", |o| o.account = Some("ac_2".into())).unwrap();
        assert_eq!(file.origin("https://a.example").unwrap().account.as_deref(), Some("ac_1"));
        file.update("https://a.example", |o| *o = OriginConfig::default()).unwrap();
        assert_eq!(file.load().unwrap().origins.len(), 1);
    }

    #[test]
    fn a_damaged_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config.json"), "{").unwrap();
        assert_eq!(ConfigFile::new(dir.path().into()).load().unwrap_err().code, "config_damaged");
    }
}
