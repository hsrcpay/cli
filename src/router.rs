//! Turns the generated command tree (`src/commands`, see `build.rs`) into the clap command line and runs it.
//!
//! Every command file has `pub fn command() -> clap::Command` and
//! `pub async fn run(matches: &ArgMatches, ctx: &Context) -> Result<(), CliError>`.

use std::future::Future;
use std::pin::Pin;

use clap::{ArgMatches, Args, Command, FromArgMatches};

use crate::context::Context;
use crate::error::CliError;
use crate::global_args::GlobalArgs;

/// A command that only calls one operation of the API catalog: its arguments, help and request come from there.
/// `about` replaces the summary of the document; `columns` choose the table columns of a list; `rows` names the list
/// inside a single answer.
#[macro_export]
macro_rules! api_command {
    ($id:literal $(, about: $about:literal)? $(, columns: [$($column:literal),* $(,)?])? $(, rows: $rows:literal)?) => {
        pub fn command() -> clap::Command {
            $crate::api::catalog::command($id)$(.about($about).long_about(None))?
        }

        pub async fn run(
            matches: &clap::ArgMatches,
            ctx: &$crate::context::Context,
        ) -> Result<(), $crate::error::CliError> {
            let display = $crate::api::catalog::Display {
                columns: &[$($($column),*)?],
                rows: None::<&str>$(.or(Some($rows)))?,
            };
            $crate::api::catalog::run($id, display, matches, ctx).await
        }
    };
}

pub type RunFuture<'a> = Pin<Box<dyn Future<Output = Result<(), CliError>> + 'a>>;

/// A route of the generated tree.
pub enum Node {
    Group {
        name: &'static str,
        about: &'static str,
        children: Vec<Node>,
    },
    Command {
        name: &'static str,
        command: fn() -> Command,
        run: for<'a> fn(&'a ArgMatches, &'a Context) -> RunFuture<'a>,
    },
}

impl Node {
    fn name(&self) -> &'static str {
        match self {
            Self::Group { name, .. } | Self::Command { name, .. } => name,
        }
    }

    fn build(&self, command: Command) -> Command {
        match self {
            Self::Command { command, name, .. } => command().name(*name),
            Self::Group { about, children, .. } => command
                .about(*about)
                .subcommand_required(true)
                .arg_required_else_help(true)
                .disable_help_subcommand(true)
                .subcommands(children.iter().map(|child| child.build(Command::new(child.name())))),
        }
    }
}

mod generated {
    use super::Node;

    include!(concat!(env!("OUT_DIR"), "/routes.rs"));
}

/// The whole command line. Also what shell completion asks, so it must not have side effects.
pub fn root_command() -> Command {
    let command = generated::tree().build(Command::new("hsrcpay").bin_name("hsrcpay"));
    // The derive would replace the about text with the doc comment of the struct.
    GlobalArgs::augment_args(command)
        .about(generated::root::group::ABOUT)
        .long_about(None)
        .version(env!("CARGO_PKG_VERSION"))
}

/// Runs the command `matches` (of [`root_command`]) names.
pub async fn dispatch(matches: &ArgMatches, ctx: &Context) -> Result<(), CliError> {
    let tree = generated::tree();
    let mut node = &tree;
    let mut matches = matches;
    loop {
        match node {
            Node::Command { run, .. } => return run(matches, ctx).await,
            Node::Group { children, .. } => {
                let found = matches
                    .subcommand()
                    .and_then(|(wanted, inner)| Some((children.iter().find(|c| c.name() == wanted)?, inner)));
                let Some((child, inner)) = found else {
                    return Err(CliError::usage("usage", "Name a command; see --help"));
                };
                (node, matches) = (child, inner);
            }
        }
    }
}

/// `command()` of a hand written command whose arguments are a `#[derive(clap::Args)]` struct.
pub fn command<A: Args>(about: &'static str) -> Command {
    A::augment_args(Command::default()).about(about).long_about(None)
}

/// The arguments struct of a hand written command, inside its `run()`.
pub fn args<A: FromArgMatches>(matches: &ArgMatches) -> Result<A, CliError> {
    A::from_arg_matches(matches).map_err(CliError::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_is_valid() {
        root_command().debug_assert();
    }

    #[test]
    fn folders_are_groups_and_files_are_commands() {
        let root = root_command();
        let completions = root.find_subcommand("completions").unwrap();
        let names: Vec<_> = completions.get_subcommands().map(Command::get_name).collect();
        assert_eq!(names, ["install", "uninstall"]);
        assert!(root.find_subcommand("login").unwrap().get_about().is_some());
    }

    #[test]
    fn global_flags_work_after_the_command() {
        let matches = root_command()
            .try_get_matches_from(["hsrcpay", "accounts", "list", "--live", "-o", "json", "-y", "--account", "ac_1"])
            .unwrap();
        let global = GlobalArgs::from_arg_matches(&matches).unwrap();
        assert!(global.live && global.yes && !global.no_browser);
        assert_eq!(global.account.as_deref(), Some("ac_1"));
        assert_eq!(global.output, crate::output::Format::Json);
    }

    #[test]
    fn sandbox_and_table_are_the_defaults() {
        let matches = root_command().try_get_matches_from(["hsrcpay", "status"]).unwrap();
        let global = GlobalArgs::from_arg_matches(&matches).unwrap();
        assert!(!global.live);
        assert_eq!(global.output, crate::output::Format::Table);
    }
}
