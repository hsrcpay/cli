//! The secret that signs forwarded events: from the environment, else made once and kept on this computer.

use crate::auth::pkce::random_token;
use crate::context::Context;
use crate::error::CliError;
use crate::output::sanitize;
use crate::secret::Secret;
use crate::store::{blocking, webhook_secrets};

/// The variable the SDKs and apps read, and the one that replaces the secret here.
const VARIABLE: &str = "HSRCPAY_WEBHOOK_SECRET";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Environment,
    Saved,
    /// Nothing keeps it.
    ThisRun,
}

pub async fn signing_secret(ctx: &Context) -> Result<(Secret, Origin), CliError> {
    if let Some(secret) = &ctx.env.webhook_secret {
        return Ok((secret.clone(), Origin::Environment));
    }
    let origin = ctx.api_url()?.origin();
    // With an API key there may be no sign-in, and then no store was chosen.
    let store = ctx.config().and_then(|config| Ok((config.origin(&origin)?.store, config)));
    if let Ok((Some(kind), config)) = store {
        let dir = config.dir().to_owned();
        match blocking(move || webhook_secrets::load_or_create(kind, &dir, &origin, generate)).await {
            Ok(secret) => return Ok((secret, Origin::Saved)),
            Err(error) => {
                let why = sanitize::line(&error.message);
                ctx.terminal.note(&format!("The signing secret cannot be kept: {why}"));
            }
        }
    }
    Ok((generate()?, Origin::ThisRun))
}

fn generate() -> Result<Secret, CliError> {
    Ok(Secret::new(format!("whsec_{}", random_token()?)))
}

/// What is said at the start. The only place a secret is shown: a made one has to reach the person's app. One from the
/// environment is theirs already and is not repeated.
pub fn announcement(secret: &Secret, origin: Origin) -> String {
    let lasts = match origin {
        Origin::Environment => return format!("Events are signed with {VARIABLE}."),
        Origin::Saved => "It stays the same on this computer until you sign out.",
        Origin::ThisRun => "It is new on every run; set HSRCPAY_WEBHOOK_SECRET here to keep one.",
    };
    format!(
        "Webhook signing secret: {}\nSet it as {VARIABLE} in your app, so that it can verify the events. {lasts}",
        secret.expose()
    )
}
