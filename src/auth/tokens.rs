//! The saved login and the token endpoints of the OAuth server.

use reqwest::Url;
use reqwest::header::CONTENT_TYPE;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::api::{ApiError, ApiUrl};
use crate::error::CliError;
use crate::secret::Secret;

pub const CLIENT_ID: &str = "hsrcpay_cli";
pub const TOKEN_PATH: &str = "/v1/oauth/token";
pub const REVOKE_PATH: &str = "/v1/oauth/revoke";

/// What the credential store keeps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Login {
    pub access_token: Secret,
    pub refresh_token: Secret,
    /// Unix seconds.
    pub expires_at: u64,
    pub connection_id: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum TokenError {
    /// The code or refresh token is over.
    InvalidGrant,
    Other(String),
}

impl From<TokenError> for CliError {
    fn from(error: TokenError) -> Self {
        match error {
            TokenError::InvalidGrant => {
                Self::failed("invalid_grant", "The sign-in was refused. Run `hsrcpay login` again.")
            }
            TokenError::Other(message) => Self::failed("sign_in_failed", message),
        }
    }
}

#[derive(Deserialize)]
struct TokenAnswer {
    access_token: Secret,
    refresh_token: Secret,
    expires_in: u64,
    #[serde(default)]
    connection_id: String,
}

fn form(fields: &[(&str, &str)]) -> String {
    // The url crate does the encoding; the base is never used.
    let Ok(mut url) = Url::parse("form:/") else { return String::new() };
    url.query_pairs_mut().extend_pairs(fields);
    url.query().unwrap_or_default().to_owned()
}

async fn post(http: &reqwest::Client, url: Url, fields: &[(&str, &str)]) -> Result<(u16, Value), String> {
    let response = http
        .post(url)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(form(fields))
        .send()
        .await
        .map_err(|error| error.without_url().to_string())?;
    let status = response.status().as_u16();
    let bytes = response.bytes().await.map_err(|error| error.without_url().to_string())?;
    Ok((status, serde_json::from_slice(&bytes).unwrap_or(Value::Null)))
}

/// A token request. It is never repeated: a refresh token sent twice closes the connection.
pub async fn request_tokens(
    http: &reqwest::Client,
    endpoint: Url,
    fields: &[(&str, &str)],
    now: u64,
) -> Result<Login, TokenError> {
    let (status, body) = post(http, endpoint, fields)
        .await
        .map_err(|cause| TokenError::Other(format!("The sign-in server did not answer ({cause})")))?;
    if status != 200 {
        let error = ApiError::parse(status, &body);
        return Err(if error.code == "invalid_grant" {
            TokenError::InvalidGrant
        } else {
            TokenError::Other(format!("The sign-in server refused: {} (HTTP {status})", error.code))
        });
    }
    // The body holds tokens, so a parse error must not quote it.
    let answer: TokenAnswer = serde_json::from_value(body)
        .map_err(|_| TokenError::Other("The sign-in server sent an unexpected answer".to_owned()))?;
    Ok(Login {
        access_token: answer.access_token,
        refresh_token: answer.refresh_token,
        expires_at: now.saturating_add(answer.expires_in),
        connection_id: answer.connection_id,
    })
}

/// Ends the connection of `login` (RFC 7009).
pub async fn revoke(http: &reqwest::Client, api: &ApiUrl, login: &Login) -> Result<(), CliError> {
    let fields = [("token", login.refresh_token.expose()), ("client_id", CLIENT_ID)];
    let failed = |message: String| CliError::failed("revoke_failed", message);
    match post(http, api.join(REVOKE_PATH)?, &fields).await {
        Ok((200, _)) => Ok(()),
        Ok((status, _)) => Err(failed(format!("the server answered HTTP {status}"))),
        Err(cause) => Err(failed(format!("the server did not answer ({cause})"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_fields_are_encoded() {
        assert_eq!(form(&[("a", "x y&z"), ("b", "http://h/c")]), "a=x+y%26z&b=http%3A%2F%2Fh%2Fc");
    }

    #[test]
    fn a_login_never_shows_its_tokens() {
        let login = Login {
            access_token: Secret::new("access_example"),
            refresh_token: Secret::new("refresh_example"),
            expires_at: 0,
            connection_id: "con_1".into(),
        };
        assert!(!format!("{login:?}").contains("example"));
    }
}
