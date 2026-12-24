//! What was typed to one API request. Pure: the same input gives the same request, so a repeat after an approval is
//! identical.

use std::collections::BTreeMap;
use std::path::PathBuf;

use reqwest::Method;
use serde_json::{Map, Value};

use super::values::is_secret;
use super::{Kind, Operation, Place};
use crate::accounts::is_sandbox_id;
use crate::api::Request;
use crate::error::CliError;
use crate::output::sanitize;

const KEY_FIELD: &str = "idempotency_key";

#[derive(Clone, Debug, Default)]
pub struct Input {
    pub path: BTreeMap<String, String>,
    /// Values of query and body flags by field name.
    pub fields: BTreeMap<String, Value>,
    /// `--data`.
    pub data: Option<Map<String, Value>>,
    /// The resolved account; `None` with an API key, which names its own.
    pub account: Option<String>,
    pub idempotency_key: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Built {
    pub request: Request,
    /// The file to upload, with the field it goes in. The request then has the other body fields.
    pub file: Option<(String, PathBuf)>,
}

pub fn build(operation: &Operation, input: &Input) -> Result<Built, CliError> {
    let mut body = input.data.clone().unwrap_or_default();
    let mut query: Vec<(String, String)> = Vec::new();
    let mut file = None;
    let mut missing = Vec::new();

    for field in operation.fields.iter().filter(|field| field.place != Place::Path) {
        let name = field.name.as_str();
        let mut value = input.fields.get(name).cloned();
        if name == "account_id" && value.is_none() && !body.contains_key(name) {
            value = input.account.clone().map(Value::String);
        }
        if name == KEY_FIELD && field.place == Place::Body {
            value = input.idempotency_key.clone().map(Value::String).or(value);
        }
        match (field.place, value) {
            (Place::Body, Some(Value::String(path))) if field.kind == Kind::File => {
                file = Some((field.name.clone(), PathBuf::from(path)));
                continue;
            }
            (Place::Body, Some(value)) => {
                body.insert(field.name.clone(), value);
            }
            (Place::Query, Some(value)) => query.push((field.name.clone(), single(name, &value)?)),
            _ => {}
        }
        let given = match field.place {
            Place::Body => body.contains_key(name),
            _ => query.iter().any(|(key, _)| key == name),
        };
        // Without an account there is an API key, and the server takes the account from it.
        if field.required && !given && name != "account_id" {
            missing.push(field);
        }
    }
    if !missing.is_empty() {
        let names: Vec<String> = missing
            .iter()
            .map(|field| match field.name.as_str() {
                name if is_secret(name) => format!("`{name}` (with --data @file or --data -)"),
                KEY_FIELD => "--idempotency-key".to_owned(),
                name => format!("--{}", name.replace('_', "-")),
            })
            .collect();
        return Err(CliError::usage("missing_field", format!("Missing {}", names.join(", "))));
    }

    let mut target = path(operation, input)?;
    let account_in_body_only = operation.field(Place::Query, "account_id").is_none()
        && body.get("account_id").and_then(Value::as_str).is_some_and(is_sandbox_id);
    // The API reads the mode from the path and the query, never from the body.
    if account_in_body_only {
        query.push(("sandbox_mode".to_owned(), "true".to_owned()));
    }
    for (number, (name, value)) in query.iter().enumerate() {
        target.push(if number == 0 { '?' } else { '&' });
        target.push_str(&format!("{}={}", encode(name), encode(value)));
    }

    let method = Method::from_bytes(operation.method.as_bytes())
        .map_err(|_| CliError::failed("internal", "The catalog has an unknown method"))?;
    let in_body = body.get(KEY_FIELD).and_then(Value::as_str).map(str::to_owned);
    let idempotency_key = input.idempotency_key.clone().or(in_body);
    let request = Request {
        method,
        target,
        body: operation.body.then_some(Value::Object(body)),
        idempotency_key,
        action: action(operation, input),
    };
    Ok(Built { request, file })
}

/// `Refund payment (pmt_1)`
fn action(operation: &Operation, input: &Input) -> String {
    let account = operation.account_path_param();
    let ids: Vec<String> = operation
        .path_params()
        .filter(|name| Some(*name) != account)
        .filter_map(|name| input.path.get(name).map(|value| sanitize::line(value)))
        .collect();
    if ids.is_empty() { operation.summary.clone() } else { format!("{} ({})", operation.summary, ids.join(", ")) }
}

fn path(operation: &Operation, input: &Input) -> Result<String, CliError> {
    let mut path = String::new();
    for segment in operation.path.split('/').skip(1) {
        path.push('/');
        let Some(name) = segment.strip_prefix('{').and_then(|s| s.strip_suffix('}')) else {
            path.push_str(segment);
            continue;
        };
        let given = input.path.get(name).cloned();
        let value = if Some(name) == operation.account_path_param() {
            given.or_else(|| input.account.clone()).ok_or_else(|| {
                let message = "With an API key give the account id as the last argument";
                CliError::usage("account_required", message)
            })?
        } else {
            given.ok_or_else(|| CliError::usage("missing_field", format!("Missing <{name}>")))?
        };
        path.push_str(&path_segment(name, &value)?);
    }
    Ok(path)
}

/// One path segment. `.` and `..` would lead to another route once a URL parser reads them.
fn path_segment(name: &str, value: &str) -> Result<String, CliError> {
    if value.trim().is_empty() || value == "." || value == ".." {
        return Err(CliError::usage("invalid_argument", format!("`{name}` is not valid")));
    }
    Ok(encode(value))
}

/// A query value: a single one, or a list joined with commas.
fn single(name: &str, value: &Value) -> Result<String, CliError> {
    let refuse = || CliError::usage("invalid_argument", format!("`{name}` must be a single value"));
    match value {
        Value::String(text) => Ok(text.clone()),
        Value::Number(number) => Ok(number.to_string()),
        Value::Bool(flag) => Ok(flag.to_string()),
        Value::Array(items) => {
            let items: Result<Vec<_>, _> = items.iter().map(|item| single(name, item)).collect();
            Ok(items?.join(","))
        }
        _ => Err(refuse()),
    }
}

/// Everything but RFC 3986 unreserved characters.
pub fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests;
