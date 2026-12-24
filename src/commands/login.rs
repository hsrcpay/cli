use clap::{ArgMatches, Command};
use serde_json::json;

use crate::accounts::{self, Account};
use crate::api::ApiUrl;
use crate::api::client::http_client;
use crate::auth::tokens::{self, Login};
use crate::auth::{discovery, refresh, sign_in};
use crate::context::Context;
use crate::error::CliError;
use crate::output::{Format, sanitize};
use crate::router;
use crate::store::config::{ConfigFile, OriginConfig, StoreKind};
use crate::store::{blocking, credentials};

#[derive(clap::Args)]
struct Args {
    /// Keep the sign-in in a file instead of the system keychain
    #[arg(long)]
    insecure_storage: bool,
}

pub fn command() -> Command {
    router::command::<Args>("Sign in with your browser")
}

pub async fn run(matches: &ArgMatches, ctx: &Context) -> Result<(), CliError> {
    let args: Args = router::args(matches)?;
    let api = ctx.api_url()?;
    let config = ctx.config()?;
    let kind = if args.insecure_storage { StoreKind::File } else { StoreKind::Keychain };

    // A keychain that does not answer must show before the person signs in, not after.
    let (probe, origin) = (credentials::open(kind, config.dir().to_owned()), api.origin());
    blocking(move || probe.load(&origin)).await?;
    // So must a damaged config.json.
    config.origin(&api.origin())?;

    let http = http_client(&api)?;
    let server = discovery::discover(&http, &api).await?;
    let open_browser = !ctx.global.no_browser;
    let login = sign_in::sign_in(&http, &server, ctx.terminal.as_ref(), ctx.clock.as_ref(), open_browser).await?;

    let dashboard = server.authorization_endpoint.origin().ascii_serialization();
    let old = match save(config.clone(), api.origin(), kind, login.clone(), dashboard).await {
        Ok(old) => old,
        Err(error) => {
            // Nothing keeps the new connection, so it ends; the save error is the one to report.
            let _ = tokens::revoke(&http, &api, &login).await;
            return Err(error);
        }
    };
    let account = choose_account(ctx, &config, &api).await;

    // The earlier connection ends only now that the new one has worked.
    if let Some(old) = old.filter(|old| old.connection_id != login.connection_id)
        && tokens::revoke(&http, &api, &old).await.is_err()
    {
        ctx.terminal.note("The earlier sign-in could not be ended; see Connected apps in the dashboard.");
    }

    let account = account.map_err(|mut error| {
        let why = error.message.trim_end_matches('.');
        error.message = format!("Signed in, but the accounts could not be read: {why}. Run `hsrcpay accounts use`.");
        error
    })?;

    match &account {
        Some(account) => {
            let (name, id) = (sanitize::line(account.name()), sanitize::line(&account.id));
            ctx.terminal.note(&format!("Signed in. Account: {name} ({id})"));
        }
        None => ctx.terminal.note("Signed in. Choose an account with `hsrcpay accounts use`."),
    }
    if ctx.uses_api_key() {
        ctx.terminal.note("HSRCPAY_API_KEY is set and is used instead of this sign-in.");
    }
    if ctx.global.output == Format::Json {
        ctx.output().print(&json!({ "signed_in": true, "account_id": account.map(|a| a.id) }), &[])?;
    }
    Ok(())
}

/// Saves the new login under the lock of the refresh and returns the one it replaces.
async fn save(
    config: ConfigFile,
    origin: String,
    kind: StoreKind,
    login: Login,
    dashboard: String,
) -> Result<Option<Login>, CliError> {
    blocking(move || {
        let _lock = refresh::lock(&config, &origin)?;
        let before = config.origin(&origin)?.store;
        let old_store = before.map(|kind| credentials::open(kind, config.dir().to_owned()));
        // An old store that no longer answers must not stop the new sign-in.
        let old = old_store.as_ref().and_then(|store| store.load(&origin).ok().flatten());
        credentials::open(kind, config.dir().to_owned()).save(&origin, &login)?;
        if let Some(store) = old_store.filter(|_| before != Some(kind)) {
            // A leftover copy is harmless: its connection is revoked below.
            let _ = store.delete(&origin);
        }
        config.update(&origin, |entry| {
            let account = entry.account.take();
            *entry = OriginConfig { store: Some(kind), account, dashboard: Some(dashboard), ..Default::default() };
        })?;
        Ok(old)
    })
    .await
}

/// Keeps the chosen account when the new sign-in reaches it, else takes the only live one.
async fn choose_account(ctx: &Context, config: &ConfigFile, api: &ApiUrl) -> Result<Option<Account>, CliError> {
    // With an API key in the environment this run would use it, so ask with the new token.
    let mut env = ctx.env.clone();
    env.api_key = None;
    let signed_in = Context::new(ctx.global.clone(), env, ctx.terminal.clone(), ctx.clock.clone());
    let (list, _) = accounts::fetch(signed_in.api().await?).await?;

    let origin = api.origin();
    let live = accounts::live_accounts(&list);
    let kept = config.origin(&origin)?.account.and_then(|id| live.iter().find(|a| a.id == id).copied());
    let only = if let [only] = live.as_slice() { Some(*only) } else { None };
    let chosen = kept.or(only);
    let (id, name) = (chosen.map(|a| a.id.clone()), chosen.map(|a| a.name().to_owned()));
    config.update(&origin, |entry| (entry.account, entry.account_name) = (id, name))?;
    Ok(chosen.cloned())
}
