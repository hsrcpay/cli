//! The command line of an operation: path parameters are positional, query and body fields are flags.

use clap::builder::{PossibleValuesParser, TypedValueParser};
use clap::{Arg, ArgAction, Command};
use serde_json::Value;

use super::values::{is_secret, parse_value};
use super::{Field, Kind, Operation, Place, find};

/// Flags a field must not take over: the global ones and those of the generic command.
const RESERVED: [&str; 12] = [
    "account",
    "all",
    "data",
    "file",
    "help",
    "idempotency-key",
    "live",
    "no-browser",
    "output",
    "output-file",
    "version",
    "yes",
];

/// Clap ids of the arguments made from the catalog, kept apart from the global ones.
pub(super) fn path_id(name: &str) -> String {
    format!("path.{name}")
}

pub(super) fn field_id(name: &str) -> String {
    format!("field.{name}")
}

fn flag(field: &Field) -> String {
    let name = field.name.replace('_', "-").to_ascii_lowercase();
    // The file of an upload is what `--file` is reserved for.
    if field.kind != Kind::File && RESERVED.contains(&name.as_str()) { format!("field-{name}") } else { name }
}

/// Whether a field gets a flag of its own. The account is resolved, and secrets stay out of the shell history.
pub(super) fn has_flag(field: &Field) -> bool {
    field.place != Place::Path
        && field.name != "account_id"
        && field.name != "idempotency_key"
        && !is_secret(&field.name)
}

fn value_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Integer | Kind::Number => "NUMBER",
        Kind::Boolean => "true|false",
        Kind::Object | Kind::Array => "JSON",
        Kind::List => "A,B",
        Kind::File => "PATH",
        Kind::String | Kind::Any => "VALUE",
    }
}

fn field_arg(field: &Field) -> Arg {
    let mut help = field.help.clone().unwrap_or_else(|| field.name.replace('_', " "));
    if field.kind == Kind::List && !field.values.is_empty() {
        help.push_str(&format!(" [possible values: {}]", field.values.join(", ")));
    }
    if field.required {
        help.push_str(" (required)");
    }
    let arg = Arg::new(field_id(&field.name))
        .long(flag(field))
        .value_name(value_name(field.kind))
        .help(help)
        .action(ArgAction::Set)
        .allow_negative_numbers(true);
    let kind = field.kind;
    if kind == Kind::String && !field.values.is_empty() {
        let values = PossibleValuesParser::new(field.values.clone());
        arg.value_parser(values.map(Value::String))
    } else {
        arg.value_parser(move |text: &str| parse_value(kind, text))
    }
}

/// Path parameters in path order, the account last and optional.
fn positionals(operation: &Operation) -> Vec<Arg> {
    let account = operation.account_path_param();
    let help = |name: &str| operation.field(Place::Path, name).and_then(|field| field.help.clone());
    let mut args: Vec<Arg> = operation
        .path_params()
        .filter(|name| Some(*name) != account)
        .map(|name| {
            Arg::new(path_id(name))
                .value_name(name.to_ascii_uppercase())
                .required(true)
                .help(help(name).unwrap_or_else(|| name.replace('_', " ")))
        })
        .collect();
    if let Some(name) = account {
        let help = "Account id; default: the account in use";
        args.push(Arg::new(path_id(name)).value_name("ACCOUNT_ID").help(help));
    }
    args
}

/// The command of the operation `id`; the router sets its name.
pub fn command(id: &str) -> Command {
    let Some(operation) = find(id) else {
        // The coverage test names it.
        return Command::new("command").after_help(format!("API operation: {id} (unknown)"));
    };
    let mut command = Command::new("command")
        .about(operation.summary.clone())
        .after_help(format!("API operation: {id} ({} {})", operation.method, operation.path));
    if let Some(description) = &operation.description {
        command = command.long_about(format!("{}\n\n{description}", operation.summary));
    }
    command = command.args(positionals(&operation));
    command = command.args(operation.fields.iter().filter(|field| has_flag(field)).map(field_arg));
    if operation.body {
        let help = "The whole body as JSON, @file or - for stdin; single flags win over it";
        command = command.arg(Arg::new("data").long("data").value_name("JSON").help(help));
    }
    if operation.method == "POST" {
        let help = "Repeat a request safely: the same key never runs it twice";
        command = command.arg(Arg::new("idempotency-key").long("idempotency-key").value_name("KEY").help(help));
    }
    if operation.paging.is_some() {
        let help = "Read every page and print one list";
        command = command.arg(Arg::new("all").long("all").action(ArgAction::SetTrue).help(help));
    }
    if operation.download || id == "exportReport" {
        let help = if operation.download { "Where to save the file; - for stdout" } else { "Save the CSV here" };
        let arg = Arg::new("output-file").long("output-file").value_name("PATH").help(help);
        command = command.arg(arg.required(operation.download));
    }
    command
}
