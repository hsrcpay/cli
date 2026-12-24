mod cli;
mod commands;
mod error;

use std::process::ExitCode;

use clap::{CommandFactory, Parser};

use crate::cli::Cli;

#[tokio::main]
async fn main() -> ExitCode {
    // Answers the shell on Tab and exits; must run before anything prints.
    clap_complete::CompleteEnv::with_factory(Cli::command).complete();

    match commands::run(Cli::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            error.exit_code()
        }
    }
}
