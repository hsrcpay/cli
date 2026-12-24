//! The environment variables the CLI reads, taken once so that everything below is deterministic.

use std::path::PathBuf;

use crate::secret::Secret;

#[derive(Clone, Debug, Default)]
pub struct Env {
    pub api_key: Option<Secret>,
    pub account: Option<String>,
    pub api_url: Option<String>,
    pub config_dir: Option<PathBuf>,
}

impl Env {
    /// An empty variable counts as unset.
    pub fn from_process() -> Self {
        let text = |name: &str| std::env::var(name).ok().map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
        Self {
            api_key: text("HSRCPAY_API_KEY").map(Secret::new),
            account: text("HSRCPAY_ACCOUNT"),
            api_url: text("HSRCPAY_API_URL"),
            config_dir: std::env::var_os("HSRCPAY_CONFIG_DIR").filter(|v| !v.is_empty()).map(PathBuf::from),
        }
    }
}
