//! The access token of a saved login, refreshed once across all processes.

use std::fs::File;
use std::sync::Arc;

use tokio::sync::Mutex;

use super::pkce::fingerprint;
use super::tokens::{CLIENT_ID, Login, TOKEN_PATH, TokenError, request_tokens, revoke};
use crate::api::ApiUrl;
use crate::clock::Clock;
use crate::error::CliError;
use crate::secret::Secret;
use crate::store::config::ConfigFile;
use crate::store::credentials::CredentialStore;
use crate::store::{blocking, fs};

/// A token with less life than this is renewed first.
const MARGIN_SECONDS: u64 = 60;

pub fn signed_out() -> CliError {
    CliError::failed("not_signed_in", "Not signed in. Run `hsrcpay login`, or set HSRCPAY_API_KEY.")
}

pub fn session_ended() -> CliError {
    CliError::failed("session_ended", "Your sign-in ended. Run `hsrcpay login` again.")
}

/// Whether `login` can still be used, given the token that was just refused.
fn usable(login: &Login, refused: Option<&Secret>, now: u64) -> bool {
    login.expires_at > now.saturating_add(MARGIN_SECONDS) && refused != Some(&login.access_token)
}

/// The lock every change of an origin's login runs under. Blocks the thread.
pub fn lock(config: &ConfigFile, origin: &str) -> Result<File, CliError> {
    Ok(fs::lock(&config.dir().join(format!("refresh-{}.lock", fingerprint(origin))))?)
}

pub struct TokenSource {
    pub http: reqwest::Client,
    pub api: ApiUrl,
    pub store: Arc<dyn CredentialStore>,
    pub config: ConfigFile,
    pub clock: Arc<dyn Clock>,
    /// Saves reading the keychain before every request.
    pub cached: Mutex<Option<Login>>,
}

impl TokenSource {
    async fn load(&self) -> Result<Login, CliError> {
        let (store, origin) = (self.store.clone(), self.api.origin());
        blocking(move || store.load(&origin)).await?.ok_or_else(signed_out)
    }

    /// A token with time left that is not `refused` (the one that just got a 401).
    pub async fn access_token(&self, refused: Option<&Secret>) -> Result<Secret, CliError> {
        let mut cached = self.cached.lock().await;
        let login = match cached.take() {
            Some(login) => login,
            None => self.load().await?,
        };
        let login =
            if usable(&login, refused, self.clock.unix_seconds()) { login } else { self.renew(refused).await? };
        let token = login.access_token.clone();
        *cached = Some(login);
        Ok(token)
    }

    async fn renew(&self, refused: Option<&Secret>) -> Result<Login, CliError> {
        let (config, origin) = (self.config.clone(), self.api.origin());
        let _lock = blocking(move || lock(&config, &origin)).await?;
        // Another process may have renewed it while this one waited.
        let login = self.load().await?;
        let now = self.clock.unix_seconds();
        if usable(&login, refused, now) {
            return Ok(login);
        }
        let fields = [
            ("grant_type", "refresh_token"),
            ("client_id", CLIENT_ID),
            ("refresh_token", login.refresh_token.expose()),
        ];
        let answer = request_tokens(&self.http, self.api.join(TOKEN_PATH)?, &fields, now).await;
        let (store, config, origin) = (self.store.clone(), self.config.clone(), self.api.origin());
        match answer {
            Ok(mut renewed) => {
                if renewed.connection_id.is_empty() {
                    renewed.connection_id = login.connection_id;
                }
                // Saved before it is used: the old refresh token is spent.
                let saved = renewed.clone();
                if let Err(error) = blocking(move || store.save(&origin, &saved)).await {
                    // Nothing keeps the new pair, so its connection ends; the save error is the one to report.
                    let _ = revoke(&self.http, &self.api, &renewed).await;
                    let why = error.message.trim_end_matches('.');
                    let message = format!("The renewed sign-in could not be saved: {why}. Run `hsrcpay login` again.");
                    return Err(CliError::failed(error.code, message));
                }
                Ok(renewed)
            }
            Err(TokenError::InvalidGrant) => {
                // The chosen account stays for the next sign-in.
                blocking(move || {
                    store.delete(&origin)?;
                    config.update(&origin, |entry| entry.store = None)
                })
                .await?;
                Err(session_ended())
            }
            Err(error) => Err(error.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renewed_shortly_before_the_end_or_when_refused() {
        let login = Login {
            access_token: Secret::new("access_example"),
            refresh_token: Secret::new("refresh_example"),
            expires_at: 1000,
            connection_id: String::new(),
        };
        assert!(usable(&login, None, 939));
        assert!(!usable(&login, None, 940));
        assert!(!usable(&login, Some(&login.access_token), 0));
        assert!(usable(&login, Some(&Secret::new("older_example")), 0));
    }
}
