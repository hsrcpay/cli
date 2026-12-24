use clap::{ArgMatches, Command};
use serde_json::json;

use crate::accounts::{self, Account};
use crate::context::Context;
use crate::error::CliError;
use crate::output::{Format, sanitize};
use crate::router;

#[derive(clap::Args)]
struct Args {
    /// Account id or exact name; asked for when left out
    #[arg(value_name = "ID|NAME")]
    id: Option<String>,
}

pub fn command() -> Command {
    router::command::<Args>("Choose the account to work on")
}

pub async fn run(matches: &ArgMatches, ctx: &Context) -> Result<(), CliError> {
    let args: Args = router::args(matches)?;
    if ctx.uses_api_key() {
        let message = "An API key names its account; there is nothing to choose";
        return Err(CliError::usage("account_with_api_key", message));
    }
    if args.id.is_none() && !ctx.terminal.interactive() {
        return Err(CliError::usage("account_required", "Name the account: `hsrcpay accounts use <id>`"));
    }
    let client = ctx.api().await?;
    let (list, _) = accounts::fetch(client).await?;
    let chosen = match &args.id {
        Some(wanted) => accounts::find_live(&list, wanted)?,
        None => ask(ctx, &list)?,
    };
    accounts::check_id(&chosen.id)?;

    let (id, name) = (chosen.id.clone(), chosen.name().to_owned());
    ctx.config()?.update(&client.api.origin(), |entry| {
        // The sandbox is looked up again.
        entry.sandboxes.remove(&id);
        entry.account = Some(id);
        entry.account_name = Some(name);
    })?;
    ctx.terminal.note(&format!("Using {} ({})", sanitize::line(chosen.name()), chosen.id));
    if ctx.global.output == Format::Json {
        ctx.output().print(&json!({ "account_id": chosen.id }), &[])?;
    }
    Ok(())
}

/// A numbered choice of the live accounts.
fn ask<'a>(ctx: &Context, list: &'a [Account]) -> Result<&'a Account, CliError> {
    let live = accounts::live_accounts(list);
    if live.is_empty() {
        return Err(CliError::failed("no_account", "This sign-in reaches no account"));
    }
    for (number, account) in (1..).zip(&live) {
        let (name, id) = (sanitize::line(account.name()), sanitize::line(&account.id));
        ctx.terminal.note(&format!("{number:>3}. {name} ({id})"));
    }
    let answer = ctx.terminal.ask("Number: ")?;
    answer
        .parse::<usize>()
        .ok()
        .and_then(|number| number.checked_sub(1))
        .and_then(|index| live.get(index).copied())
        .ok_or_else(|| CliError::usage("invalid_choice", "Not one of the numbers"))
}
