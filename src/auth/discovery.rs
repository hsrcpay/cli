//! RFC 8414 metadata of the API: where to sign in, checked before anything is sent there.

use reqwest::Url;
use serde_json::Value;

use crate::api::{ApiUrl, links};
use crate::error::{CliError, cause};

const METADATA_PATH: &str = "/.well-known/oauth-authorization-server";

#[derive(Debug, PartialEq, Eq)]
pub struct Server {
    pub issuer: String,
    /// The consent page of the dashboard.
    pub authorization_endpoint: Url,
    pub token_endpoint: Url,
}

fn not_offered() -> CliError {
    CliError::failed("sign_in_unavailable", "This server does not offer browser sign-in yet. Use HSRCPAY_API_KEY.")
}

/// `None` unless the document is for this API, with its token endpoint on it and PKCE S256.
pub fn read(api: &ApiUrl, body: &Value) -> Option<Server> {
    let issuer = body["issuer"].as_str()?;
    if issuer != api.origin() {
        return None;
    }
    body["code_challenge_methods_supported"].as_array()?.iter().find(|method| *method == "S256")?;
    let token_endpoint = Url::parse(body["token_endpoint"].as_str()?).ok()?;
    if token_endpoint.origin().ascii_serialization() != api.origin() {
        return None;
    }
    Some(Server {
        issuer: issuer.to_owned(),
        authorization_endpoint: links::safe(body["authorization_endpoint"].as_str()?)?,
        token_endpoint,
    })
}

pub async fn discover(http: &reqwest::Client, api: &ApiUrl) -> Result<Server, CliError> {
    let unreachable = |error: reqwest::Error| {
        CliError::failed("no_answer", format!("No answer from {} ({})", api.origin(), cause(error)))
    };
    let response = http.get(api.join(METADATA_PATH)?).send().await.map_err(unreachable)?;
    if !response.status().is_success() {
        return Err(not_offered());
    }
    let bytes = response.bytes().await.map_err(unreachable)?;
    serde_json::from_slice(&bytes).ok().and_then(|body| read(api, &body)).ok_or_else(not_offered)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn document() -> Value {
        json!({
            "issuer": "https://api.example",
            "authorization_endpoint": "https://dashboard.example/oauth/authorize",
            "token_endpoint": "https://api.example/v1/oauth/token",
            "code_challenge_methods_supported": ["S256"],
        })
    }

    #[test]
    fn accepts_a_matching_document() {
        let api = ApiUrl::parse("https://api.example").unwrap();
        let server = read(&api, &document()).unwrap();
        assert_eq!(server.authorization_endpoint.host_str(), Some("dashboard.example"));
    }

    #[test]
    fn refuses_another_issuer_endpoint_or_method() {
        let api = ApiUrl::parse("https://api.example").unwrap();
        for (key, value) in [
            ("issuer", json!("https://other.example")),
            ("token_endpoint", json!("https://other.example/v1/oauth/token")),
            ("code_challenge_methods_supported", json!(["plain"])),
            ("authorization_endpoint", json!("http://dashboard.example/oauth/authorize")),
        ] {
            let mut body = document();
            body[key] = value;
            assert_eq!(read(&api, &body), None, "{key}");
        }
    }
}
