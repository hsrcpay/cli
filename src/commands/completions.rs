use crate::cli::CompletionsCommand;
use crate::error::CliError;

pub fn run(command: CompletionsCommand) -> Result<(), CliError> {
    match command {
        // TODO: write one marked block to the shell profile, replaced in place on a second install.
        CompletionsCommand::Install => Err(CliError::NotBuilt("completions install")),
    }
}
