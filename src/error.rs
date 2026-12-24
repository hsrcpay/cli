use std::fmt;
use std::process::ExitCode;

#[derive(Debug)]
pub enum CliError {
    /// The command is defined but has no code yet.
    NotBuilt(&'static str),
}

impl CliError {
    /// 1 = the command failed. clap itself exits with 2 on wrong usage.
    pub fn exit_code(&self) -> ExitCode {
        match self {
            Self::NotBuilt(_) => ExitCode::from(1),
        }
    }
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotBuilt(command) => write!(f, "`hsrcpay {command}` is not built yet"),
        }
    }
}

impl std::error::Error for CliError {}
