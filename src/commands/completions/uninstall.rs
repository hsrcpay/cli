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
    let paths = completions::installed(args.shell)?;
    let (mut removed, mut failed) = (false, None);
    for (index, path) in paths.iter().enumerate() {
        match completions::uninstall(path) {
            Ok(true) => {
                removed = true;
                ctx.terminal.note(&format!("Removed completion from {}", path.display()));
            }
            Ok(false) => {}
            // The usual profile decides the outcome; another one that cannot be edited is only said.
            Err(error) if index == 0 => failed = Some(error),
            Err(error) => ctx.terminal.note(&error.message),
        }
    }
    if let Some(error) = failed {
        return Err(error);
    }
    if let (false, Some(path)) = (removed, paths.first()) {
        ctx.terminal.note(&format!("No completion in {}", path.display()));
    }
    Ok(())
}
