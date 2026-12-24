//! One file per command group. `run` only routes.

mod api;
mod auth;
mod completions;
mod payments;
mod webhooks;

use crate::cli::{Cli, Command};
use crate::error::CliError;

pub async fn run(cli: Cli) -> Result<(), CliError> {
    let global = &cli.global;
    match cli.command {
        Command::Login => auth::login(global).await,
        Command::Logout => auth::logout().await,
        Command::Status => auth::status(global).await,
        Command::Payments(command) => payments::run(command, global).await,
        Command::Webhooks(command) => webhooks::run(command, global).await,
        Command::Api(args) => api::run(args, global).await,
        Command::Completions(command) => completions::run(command),
    }
}
