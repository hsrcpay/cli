//! The browser sign-in: authorization code with PKCE and a loopback redirect.

use super::discovery::Server;
use super::loopback::{Expected, Loopback, WAIT};
use super::pkce::{challenge, random_token};
use super::tokens::{CLIENT_ID, Login, request_tokens};
use crate::clock::Clock;
use crate::error::CliError;
use crate::terminal::Terminal;

/// Shows the link, waits for the person and trades the code for tokens.
pub async fn sign_in(
    http: &reqwest::Client,
    server: &Server,
    terminal: &dyn Terminal,
    clock: &dyn Clock,
    open_browser: bool,
) -> Result<Login, CliError> {
    let loopback = Loopback::bind().await?;
    let redirect_uri = loopback.redirect_uri.clone();
    let (state, verifier) = (random_token()?, random_token()?);

    let mut link = server.authorization_endpoint.clone();
    link.query_pairs_mut().extend_pairs([
        ("response_type", "code"),
        ("client_id", CLIENT_ID),
        ("redirect_uri", &redirect_uri),
        ("state", &state),
        ("code_challenge", &challenge(&verifier)),
        ("code_challenge_method", "S256"),
    ]);
    terminal.note(&format!("Open this link to sign in (on {}):\n{link}", link.host_str().unwrap_or_default()));
    if open_browser && terminal.interactive() {
        terminal.open(link.as_str());
    }
    terminal.note("Waiting for the browser (Ctrl-C to stop)...");

    let code = loopback.wait(Expected { state, issuer: server.issuer.clone() }, WAIT).await?;
    let fields = [
        ("grant_type", "authorization_code"),
        ("client_id", CLIENT_ID),
        ("code", &code),
        ("redirect_uri", &redirect_uri),
        ("code_verifier", &verifier),
    ];
    Ok(request_tokens(http, server.token_endpoint.clone(), &fields, clock.unix_seconds()).await?)
}
