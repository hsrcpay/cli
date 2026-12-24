use crate::cli::{ApiArgs, GlobalArgs};
use crate::error::CliError;

pub async fn run(args: ApiArgs, _global: &GlobalArgs) -> Result<(), CliError> {
    let ApiArgs {
        method: _,
        path: _,
        data: _,
    } = args;
    // TODO: ask for confirmation when `--live` is set and the method is not GET.
    Err(CliError::NotBuilt("api"))
}
