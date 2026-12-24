use clap::{ArgMatches, Command};

use crate::completions::{self, Shell};
use crate::context::Context;
use crate::error::CliError;
use crate::router;

#[derive(clap::Args)]
struct Args {
    /// Default: your login shell (`SHELL`), PowerShell on Windows
    #[arg(long, value_enum)]
    shell: Option<Shell>,
}

pub fn command() -> Command {
    router::command::<Args>("Remove completion from your shell profile")
}

pub async fn run(matches: &ArgMatches, ctx: &Context) -> Result<(), CliError> {
    let args: Args = router::args(matches)?;
    let (_, path) = completions::target(args.shell)?;
    let what = if completions::uninstall(&path)? { "Removed completion from" } else { "No completion in" };
    ctx.terminal.note(&format!("{what} {}", path.display()));
    Ok(())
}
