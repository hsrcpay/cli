//! What is kept on this computer.

pub mod config;
pub mod credentials;
pub mod fs;
pub mod webhook_secrets;

use crate::error::CliError;

/// Runs blocking store work (keychain, locks) off the async threads.
pub async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, CliError> + Send + 'static,
) -> Result<T, CliError> {
    tokio::task::spawn_blocking(work).await.map_err(|error| CliError::failed("internal", error.to_string()))?
}
