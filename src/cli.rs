//! The command line: definitions only, no logic. Doc comments are the help and the completion texts.

use clap::{Args, Parser, Subcommand, ValueEnum};

/// HSRCPay from the command line
#[derive(Debug, Parser)]
#[command(name = "hsrcpay", version, disable_help_subcommand = true)]
pub struct Cli {
    #[command(flatten)]
    pub global: GlobalArgs,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Args)]
pub struct GlobalArgs {
    /// Use the live key; the default is the sandbox
    #[arg(long, global = true)]
    pub live: bool,
    /// Output format
    #[arg(long, global = true, value_enum, default_value_t = Output::Table)]
    pub output: Output,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Output {
    /// For people
    Table,
    /// For scripts
    Json,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Save an API key for this computer
    Login,
    /// Remove the saved API keys
    Logout,
    /// Show the account and mode in use
    Status,
    /// Read payments
    #[command(subcommand)]
    Payments(PaymentsCommand),
    /// Work with webhooks on your computer
    #[command(subcommand)]
    Webhooks(WebhooksCommand),
    /// Call any API route
    Api(ApiArgs),
    /// Set up Tab completion
    #[command(subcommand)]
    Completions(CompletionsCommand),
}

#[derive(Debug, Subcommand)]
pub enum PaymentsCommand {
    /// List payments, newest first
    List {
        /// Number of rows
        #[arg(long, default_value_t = 20)]
        limit: u32,
    },
    /// Show one payment
    Get {
        /// Payment id (pmt_...)
        id: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum WebhooksCommand {
    /// Forward webhook events to a local URL
    Listen {
        /// Where to send the events, for example http://localhost:3000/webhooks
        #[arg(long)]
        forward_to: String,
    },
}

#[derive(Debug, Args)]
pub struct ApiArgs {
    /// HTTP method
    #[arg(value_enum, ignore_case = true)]
    pub method: Method,
    /// Route, for example /v1/payments
    pub path: String,
    /// JSON request body
    #[arg(long)]
    pub data: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

#[derive(Debug, Subcommand)]
pub enum CompletionsCommand {
    /// Add completion to your shell profile
    Install,
}

#[cfg(test)]
mod tests {
    use clap::{CommandFactory, Parser};

    use super::*;

    #[test]
    fn definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn sandbox_is_the_default() {
        let cli = Cli::try_parse_from(["hsrcpay", "payments", "list"]).unwrap();
        assert!(!cli.global.live);
        assert_eq!(cli.global.output, Output::Table);
    }

    #[test]
    fn global_flags_work_after_the_command() {
        let cli = Cli::try_parse_from([
            "hsrcpay", "payments", "get", "pmt_1", "--live", "--output", "json",
        ])
        .unwrap();
        assert!(cli.global.live);
        assert_eq!(cli.global.output, Output::Json);
    }
}
