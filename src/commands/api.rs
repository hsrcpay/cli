use clap::parser::ValueSource;
use clap::{ArgMatches, Command};
use reqwest::Method;
use serde_json::{Map, Value};

use crate::api::Request;
use crate::api::catalog::request::{mark_sandbox, push_query};
use crate::api::catalog::values::read_data;
use crate::api::catalog::{self, Operation, Place};
use crate::context::Context;
use crate::error::CliError;
use crate::output::{Format, Output};
use crate::router;

#[derive(clap::Args)]
struct Args {
    /// GET, POST, PUT, PATCH or DELETE
    #[arg(value_parser = method, ignore_case = true)]
    method: Method,
    /// Path of the API, for example /v1/payments
    path: String,
    /// The body as JSON, @file or - for stdin
    #[arg(long, value_name = "JSON")]
    data: Option<String>,
    /// A query parameter; may be given several times
    #[arg(long, value_name = "KEY=VALUE", value_parser = pair)]
    query: Vec<(String, String)>,
    /// Repeat a POST safely: the same key never runs it twice
    #[arg(long, value_name = "KEY", allow_hyphen_values = true)]
    idempotency_key: Option<String>,
}

pub fn command() -> Command {
    router::command::<Args>("Send a request to any route of the API")
}

fn method(text: &str) -> Result<Method, String> {
    let methods = [Method::GET, Method::POST, Method::PUT, Method::PATCH, Method::DELETE];
    methods
        .into_iter()
        .find(|method| method.as_str().eq_ignore_ascii_case(text))
        .ok_or_else(|| "expected GET, POST, PUT, PATCH or DELETE".to_owned())
}

fn pair(text: &str) -> Result<(String, String), String> {
    let (key, value) = text.split_once('=').ok_or("expected KEY=VALUE")?;
    if key.is_empty() {
        return Err("expected KEY=VALUE".to_owned());
    }
    Ok((key.to_owned(), value.to_owned()))
}

pub async fn run(matches: &ArgMatches, ctx: &Context) -> Result<(), CliError> {
    let args: Args = router::args(matches)?;
    if args.method == Method::GET && args.data.is_some() {
        return Err(CliError::usage("usage", "A GET has no body; use --query"));
    }
    let mut body = args.data.as_deref().map(read_data).transpose()?;
    let mut target = args.path.clone();
    for (key, value) in &args.query {
        push_query(&mut target, key, value);
    }

    let client = ctx.api().await?;
    let url = client.api.join(&target)?;
    // Not in the catalog while unreleased, and `/v1/webhooks/{id}` would take its place.
    if args.method == Method::GET && url.path().trim_end_matches('/') == WEBHOOK_STREAM {
        return Err(event_stream("; use `hsrcpay webhooks listen`"));
    }
    let operation = catalog::route(args.method.as_str(), url.path());
    if operation.as_ref().is_some_and(|operation| operation.stream) {
        return Err(event_stream(""));
    }
    if operation.as_ref().is_some_and(|operation| operation.download) {
        let message = "This route answers with a file; use its command (see --help of that group)";
        return Err(CliError::usage("binary_answer", message));
    }
    if operation.as_ref().is_some_and(Operation::uploads) {
        let message = "This route takes a file; use its command (see --help of that group)";
        return Err(CliError::usage("file_upload", message));
    }
    if let Some(operation) = &operation {
        add_account(ctx, operation, &url, &mut target, &mut body).await?;
    }

    let action = match &operation {
        Some(operation) => format!("{} ({} {})", operation.summary, args.method, url.path()),
        None => format!("{} {}", args.method, url.path()),
    };
    let takes_amount = operation.as_ref().is_some_and(|operation| operation.field(Place::Body, "amount").is_some());
    let request = Request {
        takes_amount,
        method: args.method,
        target,
        body: body.map(Value::Object),
        idempotency_key: args.idempotency_key,
        action,
    };
    let answer = client.call(request).await?;
    // JSON unless another format was asked for.
    let asked = matches.value_source("output") == Some(ValueSource::CommandLine);
    let format = if asked { ctx.global.output } else { Format::Json };
    Output { format, ..ctx.output() }.print_answer(&answer, &[])
}

const WEBHOOK_STREAM: &str = "/v1/webhooks/events";

fn event_stream(instead: &str) -> CliError {
    CliError::usage("event_stream", format!("This route is an event stream, which `api` cannot show{instead}"))
}

/// Adds the account where the operation takes one and none was given.
async fn add_account(
    ctx: &Context,
    operation: &Operation,
    url: &reqwest::Url,
    target: &mut String,
    body: &mut Option<Map<String, Value>>,
) -> Result<(), CliError> {
    let in_query = operation.field(Place::Query, "account_id").is_some();
    let in_body = operation.field(Place::Body, "account_id").is_some();
    let in_data = body.as_ref().and_then(|body| body.get("account_id")).and_then(Value::as_str);
    // Where the account is a query parameter, one in the body does not name it.
    let in_data = in_data.filter(|_| in_body);
    let named = url.query_pairs().any(|(key, _)| key == "account_id" || key == "sandbox_mode");
    let mut account = in_data.map(str::to_owned);
    if (in_query || in_body) && !named && in_data.is_none() {
        let Some(resolved) = ctx.account_id().await? else { return Ok(()) };
        if in_query {
            push_query(target, "account_id", &resolved);
        } else {
            body.get_or_insert_default().insert("account_id".to_owned(), resolved.clone().into());
        }
        account = Some(resolved);
    }
    mark_sandbox(target, account.as_deref());
    Ok(())
}
