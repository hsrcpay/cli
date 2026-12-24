use clap::{ArgMatches, Command};

use crate::accounts;
use crate::context::Context;
use crate::error::CliError;

pub fn command() -> Command {
    Command::new("list").about("List your accounts and their sandboxes")
}

pub async fn run(_matches: &ArgMatches, ctx: &Context) -> Result<(), CliError> {
    let (_, answer) = accounts::fetch(ctx.api().await?).await?;
    ctx.output().print_answer(&answer, &["id", "name", "prod_account_id", "created_at"])
}
