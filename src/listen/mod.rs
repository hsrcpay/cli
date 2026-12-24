//! `webhooks listen`: reads the event stream of the account and forwards every event to a local address.

mod backoff;
mod forward;
mod report;
mod secret;
mod signature;
mod source;
mod sse;
mod target;

use std::cell::Cell;
use std::pin::pin;

use tokio::sync::mpsc::Receiver;
use tokio::sync::watch;

use crate::api::url::is_loopback;
use crate::context::Context;
use crate::error::CliError;
use crate::output::sanitize;
use forward::Forwarder;
use source::{QUEUE_BYTES, Queue, Source, Waiting};

/// Events that may wait for a slow target.
const QUEUE: usize = 1000;

/// Runs until Ctrl-C, or until the API refuses the stream.
pub async fn listen(ctx: &Context, forward_to: &str, events: &[String]) -> Result<(), CliError> {
    let target = target::parse(forward_to)?;
    let client = ctx.api().await?;
    let account = ctx.account_id().await?;
    let path = source::stream_path(account.as_deref(), events)?;
    let (secret, origin) = secret::signing_secret(ctx).await?;

    if !is_loopback(&target) {
        let host = sanitize::line(target.host_str().unwrap_or_default());
        let plain = if target.scheme() == "http" { ", without encryption" } else { "" };
        ctx.terminal.note(&format!("Note: events are forwarded to {host}, which is not this computer{plain}."));
    }

    let announcement = secret::announcement(&secret, origin);
    let forwarder = Forwarder::new(target.clone(), secret, ctx)?;
    let account = account
        .map_or_else(|| "the account of your API key".to_owned(), |id| format!("account {}", sanitize::line(&id)));
    // The secret is said together with the first ready line, once the stream is open.
    let ready = format!(
        "{announcement}\nReady. Forwarding {} events of {account} to {} (Ctrl-C to stop).",
        ctx.mode().name(),
        sanitize::line(target.as_str()),
    );
    let (queue, mut waiting) = Queue::new(QUEUE, QUEUE_BYTES);
    let ended = read_and_forward(ctx, Source::new(client, path, ready, queue), &forwarder, &mut waiting).await;
    if !waiting.is_empty() {
        let count = waiting.len();
        let events = if count == 1 { "event was" } else { "events were" };
        ctx.terminal.note(&format!("{count} waiting {events} not forwarded."));
    }
    ended
}

/// Until Ctrl-C or a refusal of the stream. The running forward is then finished, unless Ctrl-C is pressed again.
async fn read_and_forward(
    ctx: &Context,
    source: Source<'_>,
    forwarder: &Forwarder,
    waiting: &mut Receiver<Waiting>,
) -> Result<(), CliError> {
    let (stop, stopped) = watch::channel(false);
    let busy = Cell::new(false);
    let mut reading = pin!(source.run());
    let mut forwarding = pin!(forwarder.run(waiting, stopped, &busy));
    // The forwarder ends on its own only when the reader is gone, so it is first awaited after the other two.
    let (ended, interrupted) = tokio::select! {
        ended = &mut reading => (ended, false),
        signal = tokio::signal::ctrl_c() => (signal.map_err(CliError::from), true),
        () = &mut forwarding => return Ok(()),
    };
    // Gone only when the forwarder is, and then nobody has to be told.
    let _ = stop.send(true);
    tokio::select! {
        // In this order: the second Ctrl-C is listened for before it is asked for.
        biased;
        _ = tokio::signal::ctrl_c() => {}
        () = &mut forwarding => {}
        () = async {
            if interrupted && busy.get() {
                ctx.terminal.note("Stopping after the running forward; press Ctrl-C again to stop now.");
            }
            std::future::pending::<()>().await;
        } => {}
    }
    ended
}
