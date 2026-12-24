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
    router::command::<Args>("Add completion to your shell profile")
}

pub async fn run(matches: &ArgMatches, ctx: &Context) -> Result<(), CliError> {
    let args: Args = router::args(matches)?;
    let (shell, path) = completions::target(args.shell)?;
    let changed = completions::install(shell, &path)?;
    let what = if changed { "Added completion to" } else { "Completion is already in" };
    ctx.terminal.note(&format!("{what} {}. Open a new shell to use it.", path.display()));
    if cfg!(windows) && shell == Shell::Powershell {
        ctx.terminal.note(
            "PowerShell loads a profile only when script execution is allowed: \
             Set-ExecutionPolicy -Scope CurrentUser RemoteSigned",
        );
    }
    Ok(())
}
