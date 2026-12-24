//! Flags every command takes. Doc comments are the help texts.

use crate::output::Format;

#[derive(Clone, Debug, Default, clap::Args)]
#[command(next_help_heading = "Global options")]
pub struct GlobalArgs {
    /// Work on live data; the default is the sandbox
    #[arg(long, global = true)]
    pub live: bool,
    /// Account to work on (with a saved sign-in)
    #[arg(long, global = true, value_name = "ID")]
    pub account: Option<String>,
    /// Output format
    #[arg(short, long, global = true, value_enum, default_value_t)]
    pub output: Format,
    /// Do not ask for confirmation
    #[arg(short, long, global = true)]
    pub yes: bool,
    /// Print links instead of opening the browser
    #[arg(long, global = true)]
    pub no_browser: bool,
}
