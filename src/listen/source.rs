//! The event stream of the API: open it, read it, open it again when it ends.

use std::time::Duration;

use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use reqwest::Url;
use serde::Deserialize;
use tokio::sync::mpsc::Sender;
use tokio::sync::mpsc::error::TrySendError;

use super::backoff::pause;
use super::sse::{Item, Parser};
use crate::api::{ApiClient, Request};
use crate::error::{CliError, Exit, cause};
use crate::output::sanitize;

/// One webhook event; `body` is what is signed and sent on, byte for byte.
#[derive(Debug, Deserialize)]
pub struct Event {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub body: String,
}

/// The path of the stream with its query.
pub fn stream_path(account: Option<&str>, events: &[String]) -> Result<String, CliError> {
    let events: Vec<&str> = events.iter().map(|event| event.trim()).filter(|event| !event.is_empty()).collect();
    let mut url = Url::parse("http://path/v1/webhooks/events")
        .map_err(|error| CliError::failed("internal", error.to_string()))?;
    if let Some(account) = account {
        url.query_pairs_mut().append_pair("account_id", account);
    }
    if !events.is_empty() {
        url.query_pairs_mut().append_pair("events", &events.join(","));
    }
    Ok(match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_owned(),
    })
}

/// How one connection ended.
enum End {
    /// Closed by the server after it was ready: it does so every ten minutes.
    Closed,
    Lost {
        was_ready: bool,
        why: String,
    },
}

pub struct Source<'a> {
    client: &'a ApiClient,
    path: String,
    /// Said when the stream is ready for the first time; then taken.
    ready: Option<String>,
    queue: Sender<Event>,
    /// The pause after a normal end, which the server may set.
    retry: Duration,
}

impl<'a> Source<'a> {
    pub fn new(client: &'a ApiClient, path: String, ready: String, queue: Sender<Event>) -> Self {
        Self { client, path, ready: Some(ready), queue, retry: Duration::from_secs(1) }
    }

    /// Ends only with a refusal that asking again cannot change.
    pub async fn run(mut self) -> Result<(), CliError> {
        let mut failures = 0;
        loop {
            // Every opening takes a token with life left; the client renews it.
            let request = Request::get(self.path.clone(), "Listen for webhook events");
            let why = match self.client.stream(request).await {
                Ok(response) => match self.read(response).await {
                    End::Closed => {
                        failures = 0;
                        self.client.clock.sleep(self.retry).await;
                        continue;
                    }
                    End::Lost { was_ready, why } => {
                        if was_ready {
                            failures = 0;
                        }
                        why
                    }
                },
                Err(error) if passing(&error) => error.message,
                Err(error) => return Err(error),
            };
            let wait = pause(failures, random()?);
            failures = failures.saturating_add(1);
            let (why, seconds) = (sanitize::line(why.trim_end_matches('.')), wait.as_secs_f32());
            self.client.terminal.note(&format!("No event stream: {why}. Trying again in {seconds:.0} s."));
            self.client.clock.sleep(wait).await;
        }
    }

    async fn read(&mut self, mut response: reqwest::Response) -> End {
        let mut parser = Parser::default();
        let mut was_ready = false;
        let why = loop {
            let chunk = match response.chunk().await {
                Ok(Some(chunk)) => chunk,
                Ok(None) if was_ready => return End::Closed,
                Ok(None) => break "the stream ended before it was ready".to_owned(),
                Err(error) => break cause(error),
            };
            let Ok(items) = parser.push(&chunk) else { break "an event was too large".to_owned() };
            for item in items {
                match item {
                    Item::Retry(wanted) => {
                        self.retry = wanted.clamp(Duration::from_millis(100), Duration::from_secs(30));
                    }
                    Item::Event { name, data } => match name.as_str() {
                        "ready" => {
                            was_ready = true;
                            if let Some(line) = self.ready.take() {
                                self.client.terminal.note(&line);
                            }
                        }
                        "webhook" => self.take(&data),
                        _ => {}
                    },
                }
            }
        };
        End::Lost { was_ready, why }
    }

    /// Never waits, so that a slow target does not stop the reading.
    fn take(&self, data: &str) {
        let Ok(event) = serde_json::from_str::<Event>(data) else {
            self.client.terminal.note("An event could not be read and was left out.");
            return;
        };
        if let Err(TrySendError::Full(event)) = self.queue.try_send(event) {
            let (kind, id) = (sanitize::line(&event.kind), sanitize::line(&event.id));
            let waiting = self.queue.max_capacity();
            self.client.terminal.note(&format!("Dropped {kind} {id}: {waiting} events are already waiting."));
        }
    }
}

/// A failure that may be over at the next try: no answer, a server error, too many requests.
fn passing(error: &CliError) -> bool {
    let status = error.details.get("status").and_then(serde_json::Value::as_u64);
    error.exit == Exit::Failed
        && (["no_answer", "sign_in_failed"].contains(&error.code.as_str()) || matches!(status, Some(408 | 429 | 500..)))
}

fn random() -> Result<u64, CliError> {
    let mut bytes = [0; 8];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| CliError::failed("no_randomness", "The system gave no random bytes"))?;
    Ok(u64::from_le_bytes(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_query_is_encoded() {
        assert_eq!(stream_path(None, &[]).unwrap(), "/v1/webhooks/events");
        let events = [" payment.succeeded".to_owned(), "a&b".to_owned()];
        let path = stream_path(Some("ac_test_1"), &events).unwrap();
        assert_eq!(path, "/v1/webhooks/events?account_id=ac_test_1&events=payment.succeeded%2Ca%26b");
        assert_eq!(stream_path(None, &[String::new()]).unwrap(), "/v1/webhooks/events");
    }

    #[test]
    fn only_passing_failures_are_tried_again() {
        let status = |status: u16| CliError::failed("x", "m").with("status", status);
        assert!(passing(&CliError::failed("no_answer", "m")) && passing(&status(503)) && passing(&status(429)));
        for status_code in [400, 401, 403, 404] {
            assert!(!passing(&status(status_code)), "{status_code}");
        }
        assert!(!passing(&CliError::failed("session_ended", "m")));
        assert!(!passing(&CliError::needs_person("permission_required", "m")));
    }
}
