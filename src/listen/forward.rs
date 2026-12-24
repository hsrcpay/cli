//! Sends the waiting events to the target, one at a time and in order.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use reqwest::Url;
use reqwest::header::CONTENT_TYPE;
use tokio::sync::{mpsc, watch};

use super::report::{self, Delivery};
use super::signature;
use super::source::Event;
use crate::api::url::is_loopback;
use crate::clock::Clock;
use crate::context::Context;
use crate::error::{CliError, cause};
use crate::output::Format;
use crate::secret::Secret;
use crate::terminal::Terminal;

const TIMEOUT: Duration = Duration::from_secs(30);

pub struct Forwarder {
    http: reqwest::Client,
    target: Url,
    secret: Secret,
    format: Format,
    clock: Arc<dyn Clock>,
    terminal: Arc<dyn Terminal>,
}

impl Forwarder {
    pub fn new(target: Url, secret: Secret, ctx: &Context) -> Result<Self, CliError> {
        let mut builder = reqwest::Client::builder()
            .user_agent(concat!("hsrcpay-cli/", env!("CARGO_PKG_VERSION")))
            .timeout(TIMEOUT)
            .redirect(reqwest::redirect::Policy::none());
        // A system proxy cannot reach this machine.
        if is_loopback(&target) {
            builder = builder.no_proxy();
        }
        let http = builder
            .build()
            .map_err(|error| CliError::failed("tls_unavailable", format!("Cannot set up HTTPS: {error}")))?;
        let (clock, terminal) = (ctx.clock.clone(), ctx.terminal.clone());
        Ok(Self { http, target, secret, format: ctx.global.output, clock, terminal })
    }

    /// Until `stopped` says so; the forward under way is finished first.
    pub async fn run(self, mut waiting: mpsc::Receiver<Event>, mut stopped: watch::Receiver<bool>) {
        loop {
            let event = tokio::select! {
                biased;
                _ = stopped.wait_for(|stop| *stop) => break,
                event = waiting.recv() => event,
            };
            let Some(event) = event else { break };
            let delivery = self.forward(event).await;
            report::print(self.format, self.clock.now(), &delivery);
        }
        if !waiting.is_empty() {
            self.terminal.note(&format!("{} waiting events were not forwarded.", waiting.len()));
        }
    }

    async fn forward(&self, event: Event) -> Delivery {
        let started = self.clock.now();
        let timestamp = self.clock.unix_seconds();
        let request = self
            .http
            .post(self.target.clone())
            .header(CONTENT_TYPE, "application/json")
            .header(signature::HEADER, signature::header(&self.secret, &event.body, timestamp))
            .header(signature::LEGACY_HEADER, signature::legacy_header(&self.secret, &event.body))
            .body(event.body);
        let answer = request.send().await;
        let (status, error) = match answer {
            Ok(response) => (Some(response.status().as_u16()), None),
            Err(error) => (None, Some(cause(error))),
        };
        Delivery { event_id: event.id, kind: event.kind, status, duration: since(started, self.clock.now()), error }
    }
}

fn since(start: SystemTime, end: SystemTime) -> Duration {
    end.duration_since(start).unwrap_or_default()
}
