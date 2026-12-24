//! Running the command of an operation: account, request, pages and printing.

use std::collections::HashSet;

use clap::ArgMatches;
use serde_json::Value;

use super::args::{field_id, flag, has_flag, path_id};
use super::files;
use super::request::{Built, Input, build};
use super::values::{parse_field, read_data, refuse_secrets};
use super::{Field, Kind, Operation, Paging, Place, find};
use crate::accounts;
use crate::api::{Answer, ApiClient};
use crate::auth::pkce::random_token;
use crate::context::Context;
use crate::error::CliError;
use crate::output::{Format, sanitize};

/// Pages are clamped by the server to its own maximum.
const PAGE_SIZE: u64 = 100;

/// How a command shows its answer.
#[derive(Clone, Copy, Debug, Default)]
pub struct Display {
    pub columns: &'static [&'static str],
    /// The field of a single answer that holds its list.
    pub rows: Option<&'static str>,
}

/// The values of the arguments made by [`super::command`].
fn read_input(operation: &Operation, matches: &ArgMatches) -> Result<Input, CliError> {
    let mut input = Input::default();
    for name in operation.path_params() {
        if let Some(value) = matches.get_one::<String>(&path_id(name)) {
            input.path.insert(name.to_owned(), value.clone());
        }
    }
    for field in operation.fields.iter().filter(|field| has_flag(field)) {
        if let Some(value) = read_field(field, matches)? {
            refuse_secrets(&field.name, &value)?;
            input.fields.insert(field.name.clone(), value);
        }
    }
    if operation.body
        && let Some(data) = matches.get_one::<String>("data")
    {
        input.data = Some(read_data(data)?);
    }
    if operation.method == "POST" {
        input.idempotency_key = matches.get_one::<String>("idempotency-key").cloned();
    }
    Ok(input)
}

/// The value of a field's flag. JSON comes as typed text and its error never repeats it.
fn read_field(field: &Field, matches: &ArgMatches) -> Result<Option<Value>, CliError> {
    let id = field_id(&field.name);
    let expected = match field.kind {
        Kind::Object => "object",
        Kind::Array => "array",
        _ => return Ok(matches.get_one::<Value>(&id).cloned()),
    };
    let read = |text: &String| {
        parse_field(field.kind, field.nullable, text).map_err(|_| {
            let message = format!("--{} expects a JSON {expected}; the value given is not one", flag(field));
            CliError::usage("invalid_argument", message)
        })
    };
    matches.get_one::<String>(&id).map(read).transpose()
}

/// The account of the request, when it takes one that was not given.
async fn resolve_account(ctx: &Context, operation: &Operation, input: &Input) -> Result<Option<String>, CliError> {
    ctx.api().await?;
    if let Some(name) = operation.account_path_param() {
        return match input.path.get(name) {
            Some(id) => accounts::check_id(id).map(|()| None),
            None => ctx.account_id().await,
        };
    }
    let takes = operation.fields.iter().any(|field| field.place != Place::Path && field.name == "account_id");
    // Only a body that has the field can name the account.
    let named = operation.field(Place::Body, "account_id").is_some()
        && input.data.as_ref().is_some_and(|data| data.contains_key("account_id"));
    if !takes || named {
        return Ok(None);
    }
    ctx.account_id().await
}

/// The command of the operation `id`.
pub async fn run(id: &str, display: Display, matches: &ArgMatches, ctx: &Context) -> Result<(), CliError> {
    let operation = find(id).ok_or_else(|| CliError::failed("internal", format!("Unknown operation {id}")))?;
    let mut input = read_input(&operation, matches)?;
    input.account = resolve_account(ctx, &operation, &input).await?;
    // Both places of the key need the same one.
    if operation.field(Place::Body, "idempotency_key").is_some() && input.idempotency_key.is_none() {
        let given = input.data.as_ref().is_some_and(|data| data.contains_key("idempotency_key"));
        if !given {
            input.idempotency_key = Some(random_token()?);
        }
    }
    // Only downloads and exports have the argument; asking clap for an unknown one is an error.
    let output_file = matches.try_get_one::<String>("output-file").ok().flatten();
    let all = operation.paging.is_some() && matches.get_flag("all");
    execute(ctx, &operation, input, display, output_file.map(String::as_str), all).await
}

/// Sends the operation with `input` and prints what comes back.
async fn execute(
    ctx: &Context,
    operation: &Operation,
    input: Input,
    display: Display,
    output_file: Option<&str>,
    all: bool,
) -> Result<(), CliError> {
    let client = ctx.api().await?;
    if all {
        let rows = every_page(client, operation, input).await?;
        return ctx.output().print(&Value::Array(rows), display.columns);
    }
    let Built { request, file } = build(operation, &input)?;
    if operation.download {
        let target = output_file.ok_or_else(|| CliError::usage("missing_field", "Missing --output-file"))?;
        return files::download(ctx, client, request, target).await;
    }
    if let Some(target) = output_file {
        files::check_target(target)?;
    }
    let answer = match file {
        Some((field, path)) => {
            let form = files::form(&field, &path, request.body.as_ref())?;
            client.upload(request, &form).await?
        }
        None => client.call(request).await?,
    };
    if operation.export {
        return files::export(ctx, &answer, output_file);
    }
    print(ctx, &answer, display)
}

fn print(ctx: &Context, answer: &Answer, display: Display) -> Result<(), CliError> {
    let data = answer.data();
    let rows_field = display.rows.or_else(|| data.get("entries").map(|_| "entries"));
    let rows = rows_field.and_then(|field| data.get(field)).filter(|rows| rows.is_array());
    match rows {
        Some(rows) if ctx.global.output == Format::Table => {
            ctx.output().print(rows, display.columns)?;
            if let Some(cursor) = next_cursor(data) {
                ctx.terminal.note(&format!("More: --starting-after {}", sanitize::line(cursor)));
            }
            Ok(())
        }
        _ => ctx.output().print_answer(answer, display.columns),
    }
}

/// What `starting_after` takes next: `next_cursor`, or with `has_more` the id of the last entry.
fn next_cursor(data: &Value) -> Option<&str> {
    let after_last = || data["entries"].as_array()?.last()?["id"].as_str();
    data["next_cursor"].as_str().or_else(|| if data["has_more"] == true { after_last() } else { None })
}

/// The rows of every page, from the one asked for to the last. A row is listed once, and a list that would not end
/// is an error.
async fn every_page(client: &ApiClient, operation: &Operation, mut input: Input) -> Result<Vec<Value>, CliError> {
    let failed = |message: &str| CliError::failed("unexpected_answer", message);
    let mut page = input.fields.get("page").and_then(Value::as_u64).unwrap_or(1);
    let mut last_page = None;
    if operation.field(Place::Query, "limit").is_some() {
        input.fields.entry("limit".to_owned()).or_insert(PAGE_SIZE.into());
    }
    // Cursors asked for so far.
    let mut seen = HashSet::new();
    seen.extend(input.fields.get("starting_after").and_then(Value::as_str).map(str::to_owned));
    let mut ids = HashSet::new();
    let mut rows = Vec::new();
    loop {
        if operation.paging == Some(Paging::Page) {
            input.fields.insert("page".to_owned(), page.into());
        }
        let answer = client.call(build(operation, &input)?.request).await?;
        let result = answer.result();
        let (found, next) = match operation.paging {
            Some(Paging::Cursor) => (result["entries"].as_array(), next_cursor(&result)),
            _ => (result["data"].as_array(), None),
        };
        let found = found.ok_or_else(|| failed("The API sent no list to page through"))?;
        rows.extend(found.iter().filter(|row| row["id"].as_str().is_none_or(|id| ids.insert(id.to_owned()))).cloned());
        match operation.paging {
            Some(Paging::Cursor) => {
                let Some(next) = next else { break };
                if !seen.insert(next.to_owned()) {
                    return Err(failed("The API repeated a page; the list is not complete"));
                }
                input.fields.insert("starting_after".to_owned(), next.into());
            }
            _ => {
                // The count of the first answer: a list that grows meanwhile still ends.
                let pages = *last_page.get_or_insert_with(|| result["pages"].as_u64().unwrap_or(0));
                if found.is_empty() || page >= pages {
                    break;
                }
                page += 1;
            }
        }
    }
    Ok(rows)
}
