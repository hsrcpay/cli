//! Sends the waiting events to the target, one at a time and in order.

use std::cell::Cell;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use reqwest::Url;
use reqwest::header::CONTENT_TYPE;
use tokio::sync::{mpsc, watch};

use super::report::{self, Delivery};
use super::signature;
use super::source::{Event, Waiting};
use crate::api::url::is_loopback;
use crate::clock::Clock;
use crate::context::Context;
use crate::error::{CliError, cause};
use crate::output::Format;
use crate::secret::Secret;

const TIMEOUT: Duration = Duration::from_secs(30);

pub struct Forwarder {
    http: reqwest::Client,
    target: Url,
    secret: Secret,
    format: Format,
    clock: Arc<dyn Clock>,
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
        Ok(Self { http, target, secret, format: ctx.global.output, clock: ctx.clock.clone() })
    }

    /// Until `stopped` says so; the forward under way, which `busy` tells of, is finished first.
    pub async fn run(
        &self,
        waiting: &mut mpsc::Receiver<Waiting>,
        mut stopped: watch::Receiver<bool>,
        busy: &Cell<bool>,
    ) {
        loop {
            let next = tokio::select! {
                biased;
                _ = stopped.wait_for(|stop| *stop) => break,
                next = waiting.recv() => next,
            };
            // The room of the event is taken until the target answered.
            let Some(Waiting { event, _room }) = next else { break };
            busy.set(true);
            let delivery = self.forward(event).await;
            busy.set(false);
            report::print(self.format, self.clock.now(), &delivery);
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
