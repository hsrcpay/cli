//! One request on the wire: the headers, the retries and what a failure says.

use std::future::Future;
use std::time::Duration;

use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue, RETRY_AFTER};
use reqwest::{Method, Url};
use serde_json::Value;

use super::answer::ApiError;
use super::client::ApiClient;
use super::retry::{Failure, delay};
use crate::error::{CliError, cause};
use crate::secret::Secret;

const IDEMPOTENCY_HEADER: &str = "Idempotency-Key";

/// One request as it goes over the wire; every repeat is byte for byte the same.
pub(super) struct Wire {
    pub http: reqwest::Client,
    pub method: Method,
    pub url: Url,
    pub body: Option<Vec<u8>>,
    /// Of the body.
    pub content_type: String,
    pub idempotency_key: Option<String>,
}

/// What a successful answer is handed back as.
pub(super) trait Payload: Sized {
    fn read(response: reqwest::Response) -> impl Future<Output = reqwest::Result<Self>>;
}

impl Payload for Vec<u8> {
    async fn read(response: reqwest::Response) -> reqwest::Result<Self> {
        Ok(response.bytes().await?.to_vec())
    }
}

/// A stream, which the caller reads.
impl Payload for reqwest::Response {
    async fn read(response: reqwest::Response) -> reqwest::Result<Self> {
        Ok(response)
    }
}

pub(super) enum Refusal {
    Api(Box<ApiError>),
    /// Ends the call as it is.
    Fatal(Box<CliError>),
}

impl From<CliError> for Refusal {
    fn from(error: CliError) -> Self {
        Self::Fatal(Box::new(error))
    }
}

/// What one attempt brought besides success.
pub(super) struct Failed {
    failure: Failure,
    retry_after: Option<Duration>,
    /// The API's refusal, or why there was none.
    outcome: Result<Box<ApiError>, String>,
}

impl ApiClient {
    /// Sends with the retries of [`delay`] and gives a successful answer.
    pub(super) async fn send<P: Payload>(&self, wire: &Wire, token: &Secret) -> Result<P, Refusal> {
        let mut authorization = HeaderValue::from_str(&format!("Bearer {}", token.expose())).map_err(|_| {
            CliError::failed("invalid_credential", "The credential has characters a header cannot carry")
        })?;
        authorization.set_sensitive(true);

        // Once an attempt may have reached the server, later failures cannot say that nothing happened.
        let mut may_have_run = false;
        let mut done = 0;
        let failed = loop {
            let failed = match self.attempt(wire, authorization.clone()).await {
                Ok(answer) => return Ok(answer),
                Err(failed) => failed,
            };
            may_have_run |= matches!(failed.failure, Failure::NoAnswer | Failure::Status(500..));
            let Some(wait) = delay(&wire.method, failed.failure, done, failed.retry_after) else { break failed };
            self.clock.sleep(wait).await;
            done += 1;
        };

        let unknown = may_have_run && wire.method != Method::GET;
        Err(match failed.outcome {
            Ok(error) if unknown => may_have_run_error(self.api_failure(wire, &error), wire).into(),
            Ok(error) => Refusal::Api(error),
            Err(cause) => {
                let message = format!("No answer from {} ({cause}).", self.api.origin());
                let error = CliError::failed("no_answer", message);
                if unknown { may_have_run_error(error, wire) } else { error }.into()
            }
        })
    }

    async fn attempt<P: Payload>(&self, wire: &Wire, authorization: HeaderValue) -> Result<P, Failed> {
        let mut builder = wire.http.request(wire.method.clone(), wire.url.clone()).header(AUTHORIZATION, authorization);
        if let Some(key) = &wire.idempotency_key {
            builder = builder.header(IDEMPOTENCY_HEADER, key);
        }
        if let Some(body) = &wire.body {
            builder = builder.header(CONTENT_TYPE, &wire.content_type).body(body.clone());
        }

        let no_answer = |error: reqwest::Error| {
            let failure = if error.is_connect() { Failure::NotConnected } else { Failure::NoAnswer };
            Failed { failure, retry_after: None, outcome: Err(cause(error)) }
        };
        let response = builder.send().await.map_err(no_answer)?;
        let status = response.status().as_u16();
        let retry_after = response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|value| value.to_str().ok()?.trim().parse().ok())
            .map(Duration::from_secs);
        if (200..300).contains(&status) {
            return P::read(response).await.map_err(no_answer);
        }
        let bytes = response.bytes().await.map_err(no_answer)?;
        let mut error = ApiError::parse(status, &parse_body(&bytes));
        error.retry_after = retry_after.map(|after| after.as_secs());
        Err(Failed { failure: Failure::Status(status), retry_after, outcome: Ok(Box::new(error)) })
    }
}

fn may_have_run_error(mut error: CliError, wire: &Wire) -> CliError {
    error.message.push_str(" The change MAY have run: check before you send it again.");
    if let Some(key) = &wire.idempotency_key {
        error.message.push_str(&format!(" Idempotency key: {key}"));
        error = error.with("idempotency_key", key.clone());
    }
    error.with("may_have_run", true)
}

pub(super) fn parse_body(bytes: &[u8]) -> Value {
    if bytes.is_empty() {
        return Value::Null;
    }
    serde_json::from_slice(bytes).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(bytes).into_owned()))
}
