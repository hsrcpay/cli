use crate::cli::GlobalArgs;
use crate::error::CliError;

pub async fn login(_global: &GlobalArgs) -> Result<(), CliError> {
    // TODO: read the key without echo, check it with one API call, save it in the system keychain.
    Err(CliError::NotBuilt("login"))
}

pub async fn logout() -> Result<(), CliError> {
    Err(CliError::NotBuilt("logout"))
}

pub async fn status(_global: &GlobalArgs) -> Result<(), CliError> {
    Err(CliError::NotBuilt("status"))
}
