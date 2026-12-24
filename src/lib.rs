//! `hsrcpay`, the command line tool for HSRCPay. `hpy` is its short name.

pub mod accounts;
pub mod api;
pub mod auth;
pub mod clock;
pub mod completions;
pub mod context;
pub mod env;
pub mod error;
pub mod global_args;
pub mod listen;
pub mod output;
pub mod router;
pub mod secret;
pub mod store;
pub mod terminal;

use std::ffi::OsString;
use std::process::ExitCode;
use std::sync::Arc;

use clap::FromArgMatches;

use crate::context::Context;
use crate::error::CliError;
use crate::global_args::GlobalArgs;
use crate::output::Format;

/// The whole program, behind both `hsrcpay` and `hpy`.
#[tokio::main]
pub async fn start() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().collect();
    // Answers the shell on Tab and exits; must run before anything prints.
    clap_complete::CompleteEnv::with_factory(router::root_command).shells(completions::names::SHELLS).complete();

    run(args, env::Env::from_process(), Arc::new(terminal::SystemTerminal)).await
}

/// Parses `args` (with the program name first), runs the command, prints its error and gives the exit code.
pub async fn run(args: Vec<OsString>, env: env::Env, terminal: Arc<dyn terminal::Terminal>) -> ExitCode {
    let matches = match router::root_command().try_get_matches_from(&args) {
        Ok(matches) => matches,
        Err(error) => return usage_exit(error, &args),
    };
    let global = match GlobalArgs::from_arg_matches(&matches) {
        Ok(global) => global,
        Err(error) => return usage_exit(error, &args),
    };
    let format = global.output;
    let ctx = Context::new(global, env, terminal, Arc::new(clock::SystemClock));
    match router::dispatch(&matches, &ctx).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => report(&error, format),
    }
}

fn report(error: &CliError, format: Format) -> ExitCode {
    terminal::stderr_line(&error.render(format));
    error.exit_code()
}

/// Help and version go to stdout with 0; wrong usage exits with 2, as JSON when JSON was asked for.
fn usage_exit(error: clap::Error, args: &[OsString]) -> ExitCode {
    if error.use_stderr() && wants_json(args) {
        return report(&CliError::from(error), Format::Json);
    }
    // Printing can only fail when the stream is gone.
    let _ = error.print();
    ExitCode::from(u8::try_from(error.exit_code()).unwrap_or(2))
}

/// For errors found before the arguments could be read.
fn wants_json(args: &[OsString]) -> bool {
    let args: Vec<&str> = args.iter().filter_map(|arg| arg.to_str()).collect();
    args.iter().any(|arg| ["--output=json", "-ojson", "-o=json"].contains(arg))
        || args.windows(2).any(|pair| (pair[0] == "--output" || pair[0] == "-o") && pair[1] == "json")
}
