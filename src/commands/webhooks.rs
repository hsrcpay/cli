use crate::cli::{GlobalArgs, WebhooksCommand};
use crate::error::CliError;

pub async fn run(command: WebhooksCommand, _global: &GlobalArgs) -> Result<(), CliError> {
    match command {
        // TODO: needs an event stream for secret keys in the backend first.
        WebhooksCommand::Listen { forward_to: _ } => Err(CliError::NotBuilt("webhooks listen")),
    }
}
