use crate::cli::{GlobalArgs, PaymentsCommand};
use crate::error::CliError;

pub async fn run(command: PaymentsCommand, _global: &GlobalArgs) -> Result<(), CliError> {
    // TODO: call `hsrcpay::Client::payments()`, then print by `global.output`.
    match command {
        PaymentsCommand::List { limit: _ } => Err(CliError::NotBuilt("payments list")),
        PaymentsCommand::Get { id: _ } => Err(CliError::NotBuilt("payments get")),
    }
}
