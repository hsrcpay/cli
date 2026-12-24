use clap::{ArgMatches, Command};
use serde_json::{Map, Value, json};

use crate::accounts;
use crate::api::Request;
use crate::context::Context;
use crate::error::CliError;

pub fn command() -> Command {
    Command::default().about("Show how you are signed in, the mode and the account")
}

pub async fn run(_matches: &ArgMatches, ctx: &Context) -> Result<(), CliError> {
    let client = ctx.api().await?;
    let mut status = Map::new();
    let mut put = |key: &str, value: Value| {
        status.insert(key.to_owned(), value);
    };
    put("mode", ctx.mode().name().into());
    if !client.api.is_default() {
        put("api_url", client.api.origin().into());
    }

    if ctx.uses_api_key() {
        put("signed_in_with", "api_key".into());
        // Any answer but a 401 proves the key; 403 only says this key may not read payments.
        let checked = client.call(Request::get("/v1/payments?limit=1", "Check the API key")).await;
        if let Err(error) = checked
            && error.details.get("status") != Some(&json!(403))
        {
            return Err(error);
        }
        ctx.terminal.note("The account is the one the API key names.");
    } else {
        put("signed_in_with", "login".into());
        let (list, _) = accounts::fetch(client).await?;
        match ctx.account_id().await {
            Ok(id) => {
                let name = list.iter().find(|a| Some(&a.id) == id.as_ref()).map(|a| a.name().to_owned());
                put("account_name", name.into());
                put("account_id", id.into());
            }
            // Status still says what it knows.
            Err(error) if ["no_account", "no_sandbox"].contains(&error.code.as_str()) => {
                put("account_id", Value::Null);
                ctx.terminal.note(&error.message);
            }
            Err(error) => return Err(error),
        }
    }
    ctx.output().print(&Value::Object(status), &[])
}
