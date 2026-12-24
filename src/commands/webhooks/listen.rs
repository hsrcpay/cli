use clap::{ArgMatches, Command};

use crate::context::Context;
use crate::error::CliError;
use crate::{listen, router};

#[derive(clap::Args)]
struct Args {
    /// Where to send the events: a URL, localhost:3000/hooks, or a port of this computer
    #[arg(long, value_name = "URL")]
    forward_to: String,
    /// Only these event types, for example payment.succeeded,refund.created (default: all)
    #[arg(long, value_name = "TYPES", value_delimiter = ',', value_parser = clap::builder::NonEmptyStringValueParser::new())]
    events: Vec<String>,
}

pub fn command() -> Command {
    let about = "Forward webhook events to your app while you develop, signed like real deliveries";
    router::command::<Args>(about).long_about(format!("{about}.\n\nEvents that happen while the stream reconnects are not forwarded."))
}

pub async fn run(matches: &ArgMatches, ctx: &Context) -> Result<(), CliError> {
    let args: Args = router::args(matches)?;
    listen::listen(ctx, &args.forward_to, &args.events).await
}
