//! `webhooks listen`: reads the event stream of the account and forwards every event to a local address.

mod backoff;
mod forward;
mod report;
mod secret;
mod signature;
mod source;
mod sse;
mod target;

use std::pin::pin;

use tokio::sync::{mpsc, watch};

use crate::api::url::is_loopback;
use crate::context::Context;
use crate::error::CliError;
use crate::output::sanitize;
use forward::Forwarder;
use source::Source;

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
        ctx.terminal.note(&format!("Note: events are forwarded to {host}, which is not this computer."));
    }
    ctx.terminal.note(&secret::announcement(&secret, origin));

    let forwarder = Forwarder::new(target.clone(), secret, ctx)?;
    let account = account.map_or_else(|| "of your API key".to_owned(), |id| sanitize::line(&id));
    let ready = format!(
        "Ready. Forwarding {} events of account {account} to {} (Ctrl-C to stop).",
        ctx.mode().name(),
        sanitize::line(target.as_str()),
    );
    let (queue, waiting) = mpsc::channel(QUEUE);
    let (stop, stopped) = watch::channel(false);
    let source = Source::new(client, path, ready, queue);

    let mut reading = pin!(source.run());
    let mut forwarding = pin!(forwarder.run(waiting, stopped));
    // The forwarder ends on its own only when the reader is gone, so it is first awaited after the other two.
    let ended = tokio::select! {
        ended = &mut reading => ended,
        signal = tokio::signal::ctrl_c() => signal.map_err(CliError::from),
        () = &mut forwarding => return Ok(()),
    };
    // Gone only when the forwarder is, and then nobody has to be told.
    let _ = stop.send(true);
    tokio::select! {
        () = &mut forwarding => {}
        // A second Ctrl-C does not wait for the running forward.
        _ = tokio::signal::ctrl_c() => {}
    }
    ended
}
