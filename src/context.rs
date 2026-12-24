//! What every command gets: flags, output, the person, the credential and the account.

use std::io::IsTerminal;
use std::sync::{Arc, OnceLock};

use tokio::sync::{Mutex, OnceCell};

use crate::accounts::{self, is_sandbox_id};
use crate::api::ApiUrl;
use crate::api::client::{ApiClient, Auth, Options, http_client};
use crate::api::url::DEFAULT_API;
use crate::auth::Mode;
use crate::auth::credential::check_key;
use crate::auth::refresh::{TokenSource, signed_out};
use crate::clock::Clock;
use crate::env::Env;
use crate::error::CliError;
use crate::global_args::GlobalArgs;
use crate::output::Output;
use crate::store::config::ConfigFile;
use crate::store::{blocking, credentials};
use crate::terminal::Terminal;

pub struct Context {
    pub global: GlobalArgs,
    pub env: Env,
    pub terminal: Arc<dyn Terminal>,
    pub clock: Arc<dyn Clock>,
    client: OnceCell<ApiClient>,
    account_label: Arc<OnceLock<(String, String)>>,
}

impl Context {
    pub fn new(global: GlobalArgs, env: Env, terminal: Arc<dyn Terminal>, clock: Arc<dyn Clock>) -> Self {
        Self { global, env, terminal, clock, client: OnceCell::new(), account_label: Arc::default() }
    }

    pub fn output(&self) -> Output {
        Output { format: self.global.output, stdout_terminal: std::io::stdout().is_terminal() }
    }

    pub fn mode(&self) -> Mode {
        Mode::of_flag(self.global.live)
    }

    pub fn api_url(&self) -> Result<ApiUrl, CliError> {
        ApiUrl::parse(self.env.api_url.as_deref().unwrap_or(DEFAULT_API))
    }

    pub fn config(&self) -> Result<ConfigFile, CliError> {
        let dir = self.env.config_dir.clone().or_else(|| dirs::config_dir().map(|d| d.join("hsrcpay")));
        dir.map(ConfigFile::new)
            .ok_or_else(|| CliError::failed("no_config_dir", "No config folder found; set HSRCPAY_CONFIG_DIR"))
    }

    pub fn uses_api_key(&self) -> bool {
        self.env.api_key.is_some()
    }

    /// The API client with the credential of this run: the API key, else the saved sign-in of this API.
    pub async fn api(&self) -> Result<&ApiClient, CliError> {
        self.client.get_or_try_init(|| self.connect()).await
    }

    async fn connect(&self) -> Result<ApiClient, CliError> {
        let api = self.api_url()?;
        let (auth, dashboard) = match &self.env.api_key {
            Some(key) => {
                check_key(key, self.global.live)?;
                if self.global.account.is_some() {
                    let message = "An API key names its account; --account cannot be used with it";
                    return Err(CliError::usage("account_with_api_key", message));
                }
                (Auth::Key(key.clone()), None)
            }
            None => {
                let config = self.config()?;
                let entry = config.origin(&api.origin())?;
                let store = credentials::open(entry.store.ok_or_else(signed_out)?, config.dir().to_owned());
                let (reader, origin) = (store.clone(), api.origin());
                let login = blocking(move || reader.load(&origin)).await?.ok_or_else(signed_out)?;
                let tokens = TokenSource {
                    http: http_client(&api)?,
                    api: api.clone(),
                    store,
                    config,
                    clock: self.clock.clone(),
                    cached: Mutex::new(Some(login)),
                };
                (Auth::Login(Arc::new(tokens)), entry.dashboard)
            }
        };
        Ok(ApiClient {
            http: http_client(&api)?,
            api,
            auth,
            options: Options { live: self.global.live, yes: self.global.yes, no_browser: self.global.no_browser },
            terminal: self.terminal.clone(),
            clock: self.clock.clone(),
            dashboard,
            account_label: self.account_label.clone(),
        })
    }

    /// The account a request is about: `None` with an API key, which names its own. Else `--account`,
    /// `HSRCPAY_ACCOUNT` or the chosen one; without `--live` that account's sandbox.
    pub async fn account_id(&self) -> Result<Option<String>, CliError> {
        let client = self.api().await?;
        if self.uses_api_key() {
            return Ok(None);
        }
        let config = self.config()?;
        let origin = client.api.origin();
        let entry = config.origin(&origin)?;
        let chosen = entry.account.clone();
        let wanted = self.global.account.clone().or_else(|| self.env.account.clone()).or(entry.account);
        let Some(wanted) = wanted else {
            return Err(CliError::failed("no_account", "No account is chosen. Run `hsrcpay accounts use`."));
        };
        accounts::check_id(&wanted)?;

        if is_sandbox_id(&wanted) {
            if self.global.live {
                return Err(CliError::usage("sandbox_account_with_live", "That is a sandbox account; drop --live"));
            }
            return Ok(Some(wanted));
        }
        if self.global.live {
            if let Some(name) = entry.account_name.filter(|_| chosen.as_ref() == Some(&wanted)) {
                // The first name stays; one run works on one account.
                let _ = self.account_label.set((wanted.clone(), name));
            }
            return Ok(Some(wanted));
        }
        if let Some(sandbox) = entry.sandboxes.get(&wanted) {
            return Ok(Some(sandbox.clone()));
        }
        let (list, _) = accounts::fetch(client).await?;
        let sandbox = accounts::sandbox_of(&list, &wanted).map(|account| account.id.clone()).ok_or_else(|| {
            let message =
                format!("Account {wanted} has no sandbox. Make one in the dashboard, or pass --live for live data.");
            CliError::failed("no_sandbox", message)
        })?;
        accounts::check_id(&sandbox)?;
        let found = sandbox.clone();
        config.update(&origin, |entry| {
            entry.sandboxes.insert(wanted, found);
        })?;
        Ok(Some(sandbox))
    }
}
