use clap::{ArgMatches, Command};

use crate::accounts;
use crate::api::Request;
use crate::context::Context;
use crate::error::CliError;
use crate::router;

#[derive(clap::Args)]
struct Args {
    /// Account id; default: the account in use
    id: Option<String>,
}

pub fn command() -> Command {
    router::command::<Args>("Show one account")
}

pub async fn run(matches: &ArgMatches, ctx: &Context) -> Result<(), CliError> {
    let args: Args = router::args(matches)?;
    let client = ctx.api().await?;
    let id = match args.id {
        Some(id) => id,
        None => ctx.account_id().await?.ok_or_else(|| {
            CliError::usage("account_required", "With an API key name the account: `hsrcpay accounts get <id>`")
        })?,
    };
    accounts::check_id(&id)?;
    let answer = client.call(Request::get(format!("/v1/accounts/{id}"), format!("Read account {id}"))).await?;
    ctx.output().print_answer(&answer, &[])
}
