//! The operations of the public API and the generic command built from each.
//!
//! `operations.json` is written by `cargo run --example update-catalog`. It holds one operation on a line, so a command
//! reads only its own.

mod args;
mod files;
pub mod left_out;
pub mod request;
mod run;
pub mod values;

use serde::Deserialize;

pub use args::command;
pub use run::{Display, run};

const OPERATIONS: &str = include_str!("operations.json");

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    Path,
    Query,
    Body,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    String,
    Integer,
    Number,
    Boolean,
    Object,
    Array,
    /// JSON when it parses, else a string.
    Any,
    /// A query value of several, comma separated.
    List,
    /// The path of a file to upload.
    File,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Paging {
    Page,
    Cursor,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Field {
    pub name: String,
    #[serde(rename = "in")]
    pub place: Place,
    #[serde(rename = "type")]
    pub kind: Kind,
    #[serde(rename = "enum", default)]
    pub values: Vec<String>,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub help: Option<String>,
    /// The flag value `null` clears it.
    #[serde(default)]
    pub nullable: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Operation {
    #[serde(skip)]
    pub id: String,
    pub method: String,
    /// Without a final `/`; parameters in braces.
    pub path: String,
    pub summary: String,
    #[serde(default)]
    pub description: Option<String>,
    /// Takes a request body.
    #[serde(default)]
    pub body: bool,
    /// The body takes fields beyond the listed ones.
    #[serde(default)]
    pub open: bool,
    #[serde(default)]
    pub paging: Option<Paging>,
    /// Answers with a file.
    #[serde(default)]
    pub download: bool,
    /// Answers with server-sent events.
    #[serde(default)]
    pub stream: bool,
    /// Answers with a file as text inside the data.
    #[serde(default)]
    pub export: bool,
    #[serde(default)]
    pub fields: Vec<Field>,
}

impl Operation {
    pub fn field(&self, place: Place, name: &str) -> Option<&Field> {
        self.fields.iter().find(|field| field.place == place && field.name == name)
    }

    /// The path parameter that is the account: `{id}` of `/v1/accounts/{id}...`.
    pub fn account_path_param(&self) -> Option<&'static str> {
        let account = ["/v1/accounts/{id}", "/v1/dashboard/{id}"].iter().any(|start| self.path.starts_with(start));
        account.then_some("id")
    }

    /// Whether the request sends a file.
    pub fn uploads(&self) -> bool {
        self.fields.iter().any(|field| field.kind == Kind::File)
    }

    /// Names of the path parameters, in path order.
    pub fn path_params(&self) -> impl Iterator<Item = &str> {
        self.path.split('/').filter_map(|segment| segment.strip_prefix('{')?.strip_suffix('}'))
    }

    /// Whether `path` (without query) is one of this route.
    pub fn matches(&self, path: &str) -> bool {
        let mut segments = path.trim_end_matches('/').split('/');
        let mut template = self.path.split('/');
        loop {
            match (template.next(), segments.next()) {
                (None, None) => return true,
                (Some(wanted), Some(given)) if wanted == given || wanted.starts_with('{') && !given.is_empty() => {}
                _ => return false,
            }
        }
    }
}

/// The ids of every operation, sorted.
pub fn ids() -> impl Iterator<Item = &'static str> {
    OPERATIONS.lines().filter_map(|line| line.strip_prefix('"')?.split_once('"').map(|(id, _)| id))
}

fn parse(id: &str, line: &str) -> Option<Operation> {
    let json = line.strip_prefix('"')?.strip_prefix(id)?.strip_prefix("\":")?;
    let mut operation: Operation = serde_json::from_str(json.trim_end_matches(',')).ok()?;
    operation.id = id.to_owned();
    Some(operation)
}

pub fn find(id: &str) -> Option<Operation> {
    OPERATIONS.lines().find_map(|line| parse(id, line))
}

/// The operation of a method and a path, for `hsrcpay api`. A literal segment wins over a parameter.
pub fn route(method: &str, path: &str) -> Option<Operation> {
    ids()
        .filter_map(find)
        .filter(|operation| operation.method == method && operation.matches(path))
        .min_by_key(|operation| operation.path.matches('{').count())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_parses() {
        let ids: Vec<_> = ids().collect();
        assert!(ids.len() > 200, "{}", ids.len());
        assert!(ids.is_sorted());
        for id in ids {
            assert!(find(id).is_some_and(|operation| !operation.summary.is_empty()), "{id}");
        }
        let whole: serde_json::Value = serde_json::from_str(OPERATIONS).unwrap();
        assert_eq!(whole.as_object().unwrap().len(), self::ids().count());
    }

    #[test]
    fn routes_are_found_by_method_and_path() {
        let id = |method, path| route(method, path).map(|operation| operation.id);
        assert_eq!(id("GET", "/v1/payments/pmt_1").as_deref(), Some("getPayment"));
        assert_eq!(id("GET", "/v1/payments/").as_deref(), Some("listPayments"));
        assert_eq!(id("GET", "/v1/invoices/summary").as_deref(), Some("getInvoiceSummary"));
        assert_eq!(id("GET", "/v1/nothing"), None);
        assert_eq!(id("PATCH", "/v1/payments"), None);
    }
}
