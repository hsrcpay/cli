//! The one way to the API: [`ApiClient::call`].

use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use reqwest::{Method, Url};
use serde_json::Value;

use super::answer::{Answer, ApiError};
use super::form::Form;
use super::pending::{POLL, Pending};
use super::transport::{Payload, Refusal, Wire, parse_body};
use super::url::ApiUrl;
use super::{guard, links};
use crate::accounts::is_sandbox_id;
use crate::auth::pkce::random_token;
use crate::auth::refresh::TokenSource;
use crate::clock::Clock;
use crate::error::CliError;
use crate::output::sanitize;
use crate::secret::Secret;
use crate::terminal::Terminal;

/// What a command asks of the API.
#[derive(Clone, Debug)]
pub struct Request {
    pub method: Method,
    /// Path with its query, already percent encoded: `/v1/payments?limit=1`.
    pub target: String,
    pub body: Option<Value>,
    /// For a POST; a random one is made when absent.
    pub idempotency_key: Option<String>,
    /// What this does, for the person: `Refund payment pmt_1`.
    pub action: String,
    /// The operation has an `amount`, so a question without one says so.
    pub takes_amount: bool,
}

impl Request {
    pub fn get(target: impl Into<String>, action: impl Into<String>) -> Self {
        let (target, action) = (target.into(), action.into());
        Self { method: Method::GET, target, body: None, idempotency_key: None, action, takes_amount: false }
    }
}

pub enum Auth {
    Key(Secret),
    Login(Arc<TokenSource>),
}

/// How the person wants writes and links handled.
#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    pub live: bool,
    pub yes: bool,
    pub no_browser: bool,
}

pub struct ApiClient {
    pub http: reqwest::Client,
    pub api: ApiUrl,
    pub auth: Auth,
    pub options: Options,
    pub terminal: Arc<dyn Terminal>,
    pub clock: Arc<dyn Clock>,
    /// Origin of the dashboard, where approval links may be opened.
    pub dashboard: Option<String>,
    /// Id and name of the resolved account, shown before a live write.
    pub account_label: OnceLock<(String, String)>,
}

/// Pins the shapes of the answers: the tables and the API catalog were made from this version.
const API_VERSION: &str = "2026-12-19";

/// The HTTP client of every request: no redirects, so credentials stay on the address they were meant for.
pub fn http_client(api: &ApiUrl) -> Result<reqwest::Client, CliError> {
    finish(client_builder(api).timeout(Duration::from_secs(60)))
}

const EVENT_STREAM: &str = "text/event-stream";

/// A stream stays open for minutes, so only silence ends it; heartbeats come every 15 seconds.
const STREAM_SILENCE: Duration = Duration::from_secs(45);

fn client_builder(api: &ApiUrl) -> reqwest::ClientBuilder {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let version = (HeaderName::from_static("hsrcpay-version"), HeaderValue::from_static(API_VERSION));
    let mut builder = reqwest::Client::builder()
        .default_headers(HeaderMap::from_iter([version]))
        .user_agent(format!("hsrcpay-cli/{} ({os}; {arch})", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none());
    // A proxy would see plain http.
    if api.loopback() {
        builder = builder.no_proxy();
    }
    builder
}

fn finish(builder: reqwest::ClientBuilder) -> Result<reqwest::Client, CliError> {
    builder.build().map_err(|error| CliError::failed("tls_unavailable", format!("Cannot set up HTTPS: {error}")))
}

/// 1 to 255 visible ASCII characters.
pub fn valid_idempotency_key(key: &str) -> bool {
    (1..=255).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_graphic())
}

impl ApiClient {
    /// Sends `request` with everything around it: the confirmation of a live write, retries, token refresh, and the
    /// wait for an approval or a permission.
    pub async fn call(&self, request: Request) -> Result<Answer, CliError> {
        let bytes: Vec<u8> = self.run(request, None, self.http.clone()).await?;
        Ok(Answer { body: parse_body(&bytes) })
    }

    /// Like [`Self::call`] with a `multipart/form-data` body in place of the JSON one.
    pub async fn upload(&self, request: Request, form: &Form) -> Result<Answer, CliError> {
        let encoded = Some(form.encode(&random_token()?));
        let bytes: Vec<u8> = self.run(request, encoded, self.http.clone()).await?;
        Ok(Answer { body: parse_body(&bytes) })
    }

    /// Like [`Self::call`] for an answer that is a file.
    pub async fn download(&self, request: Request) -> Result<Vec<u8>, CliError> {
        self.run(request, None, self.http.clone()).await
    }

    /// Like [`Self::call`] for server-sent events: the open answer, which the caller reads. It has no total timeout
    /// and fails after [`STREAM_SILENCE`] without a byte.
    pub async fn stream(&self, request: Request) -> Result<reqwest::Response, CliError> {
        let accept = (ACCEPT, HeaderValue::from_static(EVENT_STREAM));
        let builder = client_builder(&self.api).read_timeout(STREAM_SILENCE);
        let http = finish(builder.default_headers(HeaderMap::from_iter([accept])))?;
        let response: reqwest::Response = self.run(request, None, http).await?;
        let kind = response.headers().get(CONTENT_TYPE).and_then(|value| value.to_str().ok());
        if !kind.is_some_and(|kind| kind.to_ascii_lowercase().starts_with(EVENT_STREAM)) {
            return Err(CliError::failed("not_event_stream", "the answer is not an event stream"));
        }
        Ok(response)
    }

    /// `encoded` is a body that is not the request's JSON: its content type and bytes.
    async fn run<P: Payload>(
        &self,
        request: Request,
        encoded: Option<(String, Vec<u8>)>,
        http: reqwest::Client,
    ) -> Result<P, CliError> {
        let url = self.api.join(&request.target)?;
        if let Some(key) = &request.idempotency_key
            && !valid_idempotency_key(key)
        {
            let message = "An idempotency key is 1 to 255 visible ASCII characters";
            return Err(CliError::usage("invalid_idempotency_key", message));
        }
        let write = ![Method::GET, Method::HEAD, Method::OPTIONS].contains(&request.method);
        self.check_mode(&url, request.body.as_ref(), write)?;
        if write && self.options.live && !self.options.yes {
            self.confirm(&request, &url)?;
        }
        let idempotency_key = match request.idempotency_key {
            None if request.method == Method::POST => Some(random_token()?),
            given => given,
        };
        let (content_type, body) = match (encoded, &request.body) {
            (Some((content_type, body)), _) => (content_type, Some(body)),
            (None, Some(body)) => {
                let body = serde_json::to_vec(body).map_err(|e| CliError::failed("internal", e.to_string()))?;
                ("application/json".to_owned(), Some(body))
            }
            (None, None) => ("application/json".to_owned(), None),
        };
        let wire = Wire { http, method: request.method, url, body, content_type, idempotency_key };

        match self.send_authorized(&wire).await {
            Ok(answer) => Ok(answer),
            Err(Refusal::Fatal(error)) => Err(*error),
            Err(Refusal::Api(error)) => match Pending::of(&error) {
                Some(pending) => self.wait(&wire, pending).await,
                None => Err(self.api_failure(&wire, &error)),
            },
        }
    }

    /// A key decides its own mode. A sign-in reaches both, so what the request names decides: without `--live`
    /// nothing live is read or written, and with it nothing of the sandbox is written.
    fn check_mode(&self, url: &Url, body: Option<&Value>, write: bool) -> Result<(), CliError> {
        if !matches!(self.auth, Auth::Login(_)) {
            return Ok(());
        }
        let sandbox = guard::is_sandbox_target(url);
        if !self.options.live {
            let live_account = guard::named_accounts(url, body).iter().any(|id| !is_sandbox_id(id));
            // A read that names nothing is about the person, such as the list of accounts.
            if live_account || (!sandbox && (write || guard::path_id(url).is_some())) {
                let message = if write {
                    "This would change live data; pass --live, or name something of the sandbox"
                } else {
                    "That is live data; pass --live, or name something of the sandbox"
                };
                return Err(CliError::usage("live_flag_required", message));
            }
        } else if write && sandbox {
            return Err(CliError::usage("sandbox_target_with_live", "This is sandbox data; drop --live"));
        }
        Ok(())
    }

    /// The question before live data changes.
    fn confirm(&self, request: &Request, url: &Url) -> Result<(), CliError> {
        if !self.terminal.interactive() {
            return Err(CliError::usage(
                "confirmation_required",
                "A live change needs a confirmation; pass --yes when there is no terminal. Nothing was sent.",
            ));
        }
        let named = guard::named_accounts(url, request.body.as_ref());
        let account = self.describe(&named);
        let amount = match guard::amount(request.body.as_ref()) {
            Some(amount) => Some(format!("{} (in minor units, such as cents)", sanitize::line(&amount))),
            None => request.takes_amount.then(|| "not given; see --help for what the API does then".to_owned()),
        };
        let question = guard::question(&sanitize::line(&request.action), &sanitize::line(&account), amount.as_deref());
        if guard::is_yes(&self.terminal.ask(&question)?) {
            Ok(())
        } else {
            Err(CliError::failed("cancelled", "Cancelled. Nothing was sent."))
        }
    }

    /// Every distinct account the request names, with the name of the resolved one; else whose data it is.
    fn describe(&self, named: &[String]) -> String {
        let label = self.account_label.get();
        let mut shown: Vec<String> = Vec::new();
        for id in named {
            let text = match label {
                Some((known, name)) if id == known => format!("{name} ({id})"),
                _ => id.clone(),
            };
            if !shown.contains(&text) {
                shown.push(text);
            }
        }
        if !shown.is_empty() {
            return shown.join(", ");
        }
        match (label, &self.auth) {
            (Some((id, name)), _) => format!("{name} ({id})"),
            (None, Auth::Key(_)) => "the account of your API key".to_owned(),
            (None, Auth::Login(_)) => "not named in the request".to_owned(),
        }
    }

    /// Adds the credential; with a sign-in a 401 is answered by one refresh.
    async fn send_authorized<P: Payload>(&self, wire: &Wire) -> Result<P, Refusal> {
        match &self.auth {
            Auth::Key(key) => self.send(wire, key).await,
            Auth::Login(tokens) => {
                let token = tokens.access_token(None).await?;
                match self.send(wire, &token).await {
                    Err(Refusal::Api(error)) if error.status == 401 => {
                        let token = tokens.access_token(Some(&token)).await?;
                        self.send(wire, &token).await
                    }
                    other => other,
                }
            }
        }
    }

    /// Without a terminal: exit 3 with the link. With one: show the link and send the same request until it passes.
    async fn wait<P: Payload>(&self, wire: &Wire, mut pending: Pending) -> Result<P, CliError> {
        if !self.terminal.interactive() {
            // Only a POST has `--idempotency-key`. The same key gives the same body, which the approval is bound to.
            return Err(match &wire.idempotency_key {
                Some(key) if wire.method == Method::POST => pending
                    .refusal(&format!("to decide, then run the same command again with --idempotency-key {key}"))
                    .with("idempotency_key", key.clone()),
                _ => pending.refusal("to decide, then run the same command again."),
            });
        }
        let mut deadline = self.show(&pending);
        loop {
            self.clock.sleep(POLL).await;
            let error = match self.send_authorized(wire).await {
                Ok(answer) => return Ok(answer),
                Err(Refusal::Fatal(error)) => return Err(*error),
                Err(Refusal::Api(error)) => error,
            };
            match Pending::of(&error) {
                Some(next) if pending.same_as(&next) => {}
                // A new approval for the same request means the old one ran out.
                Some(next @ Pending::Approval { .. }) if matches!(pending, Pending::Approval { .. }) => {
                    return Err(next.refusal("to decide; the earlier link expired."));
                }
                Some(next) => {
                    pending = next;
                    deadline = self.show(&pending);
                    continue;
                }
                // Too many requests at once; the next round asks again.
                None if error.status == 429 => {}
                None => return Err(self.api_failure(wire, &error)),
            }
            if self.clock.now() >= deadline {
                return Err(pending.refusal("to decide, then run the command again: the wait ran out."));
            }
        }
    }

    /// Prints the link, opens it when it leads to the dashboard, and returns until when to wait.
    fn show(&self, pending: &Pending) -> SystemTime {
        self.terminal.note(&pending.what());
        match links::safe(pending.url()) {
            Some(url) => {
                let host = url.host_str().unwrap_or_default();
                self.terminal.note(&format!("Open this link (on {host}):\n  {url}"));
                if !self.options.no_browser && links::may_open(&url, self.dashboard.as_deref()) {
                    self.terminal.open(url.as_str());
                }
            }
            None => self.terminal.note("The server sent a link that is not safe to open; use the dashboard."),
        }
        self.terminal.note("Waiting (Ctrl-C to stop)...");
        pending.deadline(self.clock.now())
    }

    pub(super) fn api_failure(&self, wire: &Wire, error: &ApiError) -> CliError {
        let message = match error.code.as_str() {
            "approval_denied" => "You refused this request.".to_owned(),
            _ if error.status == 401 && matches!(self.auth, Auth::Key(_)) => {
                format!("The API key was refused: {} (HTTP 401)", error.message)
            }
            _ => format!("{} (HTTP {}, {})", error.message, error.status, error.code),
        };
        let mut failure = CliError::failed(error.code.clone(), message)
            .with("status", error.status)
            .with("param", error.param.clone())
            .with("request_id", error.request_id.clone())
            .with("retry_after", error.retry_after);
        // A conflict is often about the key itself.
        if error.status == 409 {
            failure = failure.with("idempotency_key", wire.idempotency_key.clone());
        }
        failure
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idempotency_keys_are_visible_ascii() {
        assert!(valid_idempotency_key("refund-1"));
        assert!(!valid_idempotency_key("") && !valid_idempotency_key("a b") && !valid_idempotency_key("é"));
        assert!(!valid_idempotency_key(&"a".repeat(256)));
    }
}
