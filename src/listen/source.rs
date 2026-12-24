//! The event stream of the API: open it, read it, open it again when it ends.

use std::sync::Arc;
use std::time::Duration;

use reqwest::Url;
use serde::Deserialize;
use tokio::sync::mpsc::{self, Receiver, Sender};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::backoff::{after_close, failures, pause};
use super::sse::{Item, Parser};
use crate::api::{ApiClient, Request};
use crate::auth::pkce::random_u64;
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

/// Bytes of event bodies that may wait for a slow target.
pub const QUEUE_BYTES: usize = 32 * 1024 * 1024;
/// A longer `Retry-After` is not waited for in full.
const LONGEST_RETRY_AFTER: u64 = 5 * 60;

/// An event on its way to the target; its room is free again when this is dropped.
pub struct Waiting {
    pub event: Event,
    pub _room: OwnedSemaphorePermit,
}

/// The events that wait, limited by their number and by their bytes.
pub struct Queue {
    sender: Sender<Waiting>,
    room: Arc<Semaphore>,
}

impl Queue {
    pub fn new(events: usize, bytes: usize) -> (Self, Receiver<Waiting>) {
        let (sender, receiver) = mpsc::channel(events);
        (Self { sender, room: Arc::new(Semaphore::new(bytes)) }, receiver)
    }

    /// Never waits, so that a slow target does not stop the reading. Gives the event back when there is no room.
    fn offer(&self, event: Event) -> Result<(), Event> {
        let room =
            u32::try_from(event.body.len()).ok().and_then(|size| self.room.clone().try_acquire_many_owned(size).ok());
        let Some(_room) = room else { return Err(event) };
        self.sender.try_send(Waiting { event, _room }).or_else(|error| match error {
            mpsc::error::TrySendError::Full(waiting) => Err(waiting.event),
            // The forwarder is gone, and then nobody has to be told.
            mpsc::error::TrySendError::Closed(_) => Ok(()),
        })
    }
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
    Lost(String),
}

pub struct Source<'a> {
    client: &'a ApiClient,
    path: String,
    /// Said when the stream is ready for the first time; then taken.
    ready: Option<String>,
    queue: Queue,
    /// The pause after a short connection, which the server may set.
    retry: Duration,
    /// Since the last ready, the stream was lost.
    lost: bool,
}

impl<'a> Source<'a> {
    pub fn new(client: &'a ApiClient, path: String, ready: String, queue: Queue) -> Self {
        Self { client, path, ready: Some(ready), queue, retry: Duration::from_secs(1), lost: false }
    }

    /// Ends only with a refusal that asking again cannot change.
    pub async fn run(mut self) -> Result<(), CliError> {
        let mut short = 0;
        loop {
            // Every opening takes a token with life left; the client renews it.
            let request = Request::get(self.path.clone(), "Listen for webhook events");
            let mut retry_after = Duration::ZERO;
            let (end, lived) = match self.client.stream(request).await {
                Ok(response) => {
                    let opened = self.client.clock.now();
                    let end = self.read(response).await;
                    (end, self.client.clock.now().duration_since(opened).unwrap_or_default())
                }
                Err(error) if error.details.get("status").and_then(serde_json::Value::as_u64) == Some(404) => {
                    let message = "This API does not offer the webhook event stream yet.";
                    return Err(CliError::failed("stream_unavailable", message).with("status", 404));
                }
                Err(error) if passing(&error) => {
                    let seconds = error.details.get("retry_after").and_then(serde_json::Value::as_u64);
                    retry_after = Duration::from_secs(seconds.unwrap_or_default().min(LONGEST_RETRY_AFTER));
                    (End::Lost(error.message), Duration::ZERO)
                }
                Err(error) => return Err(error),
            };
            short = failures(short, lived);
            let wait = match end {
                End::Closed => after_close(short, self.retry, random_u64()?),
                End::Lost(why) => {
                    self.lost = true;
                    let wait = pause(short.saturating_sub(1), random_u64()?).max(retry_after);
                    let (why, seconds) = (sanitize::line(why.trim_end_matches('.')), wait.as_secs_f32());
                    self.client.terminal.note(&format!("No event stream: {why}. Trying again in {seconds:.0} s."));
                    wait
                }
            };
            self.client.clock.sleep(wait).await;
        }
    }

    async fn read(&mut self, mut response: reqwest::Response) -> End {
        let mut parser = Parser::default();
        let mut items = Vec::new();
        let mut was_ready = false;
        let why = loop {
            let chunk = match response.chunk().await {
                Ok(Some(chunk)) => chunk,
                Ok(None) if was_ready => return End::Closed,
                Ok(None) => break "the stream ended before it was ready".to_owned(),
                Err(error) => break cause(error),
            };
            let parsed = parser.push(&chunk, &mut items);
            for item in items.drain(..) {
                match item {
                    Item::Retry(wanted) => {
                        self.retry = wanted.clamp(Duration::from_millis(100), Duration::from_secs(30));
                    }
                    Item::Event { name, data } => match name.as_str() {
                        "ready" => {
                            was_ready = true;
                            self.ready();
                        }
                        "webhook" => self.take(&data),
                        _ => {}
                    },
                }
            }
            if parsed.is_err() {
                break "an event was too large".to_owned();
            }
        };
        End::Lost(why)
    }

    fn ready(&mut self) {
        let lost = std::mem::take(&mut self.lost);
        if let Some(line) = self.ready.take() {
            self.client.terminal.note(&line);
        } else if lost {
            self.client.terminal.note("Connected again. Events from the meantime are not sent again.");
        }
    }

    fn take(&self, data: &str) {
        let Ok(event) = serde_json::from_str::<Event>(data) else {
            self.client.terminal.note("An event could not be read and was left out.");
            return;
        };
        if let Err(event) = self.queue.offer(event) {
            let (kind, id) = (sanitize::line(&event.kind), sanitize::line(&event.id));
            let message = format!("Dropped {kind} {id}: the target is too slow and too much is waiting.");
            self.client.terminal.note(&message);
        }
    }
}

/// A failure that may be over at the next try: no answer, a server error, too many requests.
fn passing(error: &CliError) -> bool {
    let status = error.details.get("status").and_then(serde_json::Value::as_u64);
    error.exit == Exit::Failed
        && (["no_answer", "sign_in_failed", "not_event_stream"].contains(&error.code.as_str())
            || matches!(status, Some(408 | 429 | 500..)))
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

    fn event(id: &str, size: usize) -> Event {
        Event { id: id.into(), kind: "k".into(), body: "a".repeat(size) }
    }

    #[test]
    fn the_waiting_events_are_limited_by_their_bytes_and_their_number() {
        let (queue, mut waiting) = Queue::new(10, 8);
        assert!(queue.offer(event("1", 5)).is_ok());
        assert_eq!(queue.offer(event("2", 4)).unwrap_err().id, "2");
        assert!(queue.offer(event("3", 3)).is_ok());
        // Room is free only once the event was forwarded, not when it left the queue.
        let first = waiting.try_recv().unwrap();
        assert!(queue.offer(event("4", 1)).is_err());
        drop(first);
        assert!(queue.offer(event("5", 5)).is_ok());

        let (queue, _waiting) = Queue::new(10, 8);
        assert!(queue.offer(event("larger than everything", 9)).is_err());
        let (queue, _waiting) = Queue::new(1, 8);
        assert!(queue.offer(event("1", 1)).is_ok());
        assert!(queue.offer(event("2", 1)).is_err());
        // The room of the refused one was given back.
        assert_eq!(queue.room.available_permits(), 7);
    }
}
