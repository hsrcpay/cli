//! The command line of an operation: path parameters are positional, query and body fields are flags.

use clap::builder::{PossibleValuesParser, TypedValueParser};
use clap::{Arg, ArgAction, Command};
use serde_json::Value;

use super::values::{is_secret, parse_field};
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

/// Fields without a flag, which `--data` or `api` still send: one only shapes the answer for the dashboard, and `data`
/// of a customer takes nothing but an empty object.
const HIDDEN: [&str; 2] = ["data", "include_payment_provider_details"];

/// Path segments whose `{id}` is the id of something else.
const ID_OF: [(&str, &str); 1] = [("transactions", "payment")];

/// Clap ids of the arguments made from the catalog, kept apart from the global ones.
pub(super) fn path_id(name: &str) -> String {
    format!("path.{name}")
}

pub(super) fn field_id(name: &str) -> String {
    format!("field.{name}")
}

pub(super) fn flag(field: &Field) -> String {
    let name = field.name.replace('_', "-").to_ascii_lowercase();
    // The file of an upload is what `--file` is reserved for.
    if field.kind != Kind::File && RESERVED.contains(&name.as_str()) { format!("field-{name}") } else { name }
}

/// Whether a field gets a flag of its own. The account is resolved (`sandbox_mode` asks for the same thing), and
/// secrets stay out of the shell history.
pub(super) fn has_flag(field: &Field) -> bool {
    field.place != Place::Path
        && !["account_id", "idempotency_key", "sandbox_mode"].contains(&field.name.as_str())
        && !HIDDEN.contains(&field.name.as_str())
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

/// `customer_id` as `Customer id`.
fn words(name: &str) -> String {
    let text = name.replace('_', " ");
    let mut letters = text.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// The thing a path segment lists: `payment-links` holds a `payment link`.
fn singular(segment: &str) -> String {
    if let Some((_, noun)) = ID_OF.iter().find(|(listed, _)| *listed == segment) {
        return (*noun).to_owned();
    }
    let text = segment.replace('-', " ");
    if let Some(stem) = text.strip_suffix("ies") {
        format!("{stem}y")
    } else if let Some(stem) = text.strip_suffix("sses") {
        format!("{stem}ss")
    } else {
        text.strip_suffix('s').map(str::to_owned).unwrap_or(text)
    }
}

fn field_arg(field: &Field) -> Arg {
    let mut help = field.help.clone().unwrap_or_else(|| words(&field.name));
    if field.kind == Kind::List && !field.values.is_empty() {
        help.push_str(&format!(" [possible values: {}]", field.values.join(", ")));
    }
    let arg = Arg::new(field_id(&field.name))
        .long(flag(field))
        .value_name(value_name(field.kind))
        .help(help)
        .action(ArgAction::Set)
        .allow_negative_numbers(true);
    let (kind, nullable) = (field.kind, field.nullable);
    if kind == Kind::String && !field.values.is_empty() {
        let mut values = field.values.clone();
        if nullable {
            values.push("null".to_owned());
        }
        let parser = PossibleValuesParser::new(values);
        arg.value_parser(parser.map(move |text| if nullable && text == "null" { Value::Null } else { text.into() }))
    } else if matches!(kind, Kind::Object | Kind::Array) {
        // Read after clap, whose "invalid value" error repeats what was typed.
        arg
    } else {
        arg.value_parser(move |text: &str| parse_field(kind, nullable, text))
    }
}

/// Path parameters in path order, the account last and optional.
fn positionals(operation: &Operation) -> Vec<Arg> {
    let account = operation.account_path_param();
    let segments: Vec<&str> = operation.path.split('/').collect();
    let mut args: Vec<Arg> = segments
        .windows(2)
        .filter_map(|pair| Some((pair[0], pair[1].strip_prefix('{')?.strip_suffix('}')?)))
        .filter(|(_, name)| Some(*name) != account)
        .map(|(before, name)| {
            let documented = operation.field(Place::Path, name).and_then(|field| field.help.clone());
            let (value_name, help) = if name == "id" {
                let noun = singular(before);
                (format!("{}_ID", noun.replace(' ', "_").to_ascii_uppercase()), format!("Id of the {noun}"))
            } else {
                (name.to_ascii_uppercase(), documented.unwrap_or_else(|| words(name)))
            };
            Arg::new(path_id(name)).value_name(value_name).required(true).help(help)
        })
        .collect();
    if let Some(name) = account {
        let help = "Account id; default: the account in use";
        args.push(Arg::new(path_id(name)).value_name("ACCOUNT_ID").help(help));
    }
    args
}

/// The flags of an operation. Required ones come first.
fn flags(operation: &Operation) -> Vec<Arg> {
    let mut fields: Vec<&Field> = operation.fields.iter().filter(|field| has_flag(field)).collect();
    fields.sort_by_key(|field| !field.required);
    let mut args: Vec<Arg> =
        fields.iter().map(|field| field_arg(field).help_heading(field.required.then_some("Required"))).collect();
    if operation.body {
        let help = "The whole body as JSON, @file or - for stdin; single flags win over it";
        args.push(Arg::new("data").long("data").value_name("JSON").help(help));
    }
    if operation.method == "POST" {
        let help = "Repeat a request safely: the same key never runs it twice";
        let key = Arg::new("idempotency-key").long("idempotency-key").value_name("KEY").help(help);
        // A generated key may start with `-`.
        args.push(key.allow_hyphen_values(true));
    }
    if operation.paging.is_some() {
        let help = "Read every page and print one list";
        args.push(Arg::new("all").long("all").action(ArgAction::SetTrue).help(help));
    }
    if operation.download || operation.export {
        let help = if operation.download { "Where to save the file; - for stdout" } else { "Save the CSV here" };
        let arg = Arg::new("output-file").long("output-file").value_name("PATH").help(help);
        let heading = operation.download.then_some("Required");
        args.push(arg.required(operation.download).help_heading(heading));
    }
    args
}

/// The command of the operation `id`; the router sets its name.
pub fn command(id: &str) -> Command {
    let Some(operation) = find(id) else {
        // The coverage test names it.
        return Command::new("command").about("Unknown operation").hide(true);
    };
    let mut command = Command::new("command")
        .about(operation.summary.clone())
        .after_help(format!("API operation: {id} ({} {})", operation.method, operation.path));
    if let Some(description) = &operation.description {
        command = command.long_about(format!("{}\n\n{description}", operation.summary));
    }
    command = command.args(positionals(&operation));
    let mut args = flags(&operation);
    // clap lists flags without a heading first, so beside required ones every other flag needs a heading too.
    if args.iter().any(|arg| arg.get_help_heading().is_some()) {
        args.sort_by_key(|arg| arg.get_help_heading().is_none());
        args = args
            .into_iter()
            .map(|arg| if arg.get_help_heading().is_none() { arg.help_heading("Optional") } else { arg })
            .collect();
        let help = Arg::new("help").short('h').long("help").action(ArgAction::Help).help("Print help");
        args.push(help.help_heading("Optional"));
        command = command.disable_help_flag(true);
    }
    command.args(args)
}
