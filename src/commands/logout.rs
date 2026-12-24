use clap::{ArgMatches, Command};

use crate::api::client::http_client;
use crate::auth::{refresh, tokens};
use crate::context::Context;
use crate::error::CliError;
use crate::store::config::OriginConfig;
use crate::store::{blocking, credentials, webhook_secrets};

pub fn command() -> Command {
    Command::default().about("Sign out and end the connection")
}

pub async fn run(_matches: &ArgMatches, ctx: &Context) -> Result<(), CliError> {
    let api = ctx.api_url()?;
    let origin = api.origin();
    let config = ctx.config()?;
    let Some(kind) = config.origin(&origin)?.store else {
        ctx.terminal.note("Not signed in.");
        return Ok(());
    };
    let store = credentials::open(kind, config.dir().to_owned());
    // Held across the revocation, so no refresh of another process runs in between.
    let (held, held_origin) = (config.clone(), origin.clone());
    let _lock = blocking(move || refresh::lock(&held, &held_origin)).await?;

    let (reader, read_origin) = (store.clone(), origin.clone());
    let revoked = match blocking(move || reader.load(&read_origin)).await? {
        Some(login) => tokens::revoke(&http_client(&api)?, &api, &login).await,
        None => Ok(()),
    };
    blocking(move || {
        store.delete(&origin)?;
        let forgotten = webhook_secrets::delete(kind, config.dir(), &origin);
        config.update(&origin, |entry| *entry = OriginConfig::default())?;
        forgotten
    })
    .await?;

    revoked.map_err(|error| {
        let message = format!(
            "Signed out on this computer, but the server could not end the connection: {}. It may still be listed \
             under Connected apps in the dashboard.",
            error.message
        );
        CliError::failed(error.code, message)
    })?;
    ctx.terminal.note("Signed out.");
    Ok(())
}
