//! The command tree against the API catalog.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::Path;

use clap::{ArgAction, Command};
use hsrcpay_cli::api::catalog::values::is_secret;
use hsrcpay_cli::api::catalog::{self, left_out};
use hsrcpay_cli::router::root_command;
use serde_json::Value;

const GLOBAL_FLAGS: [&str; 7] = ["live", "account", "output", "yes", "no-browser", "help", "version"];

/// Every command and group below `command`, with its path.
fn walk<'a>(command: &'a Command, path: &str, out: &mut Vec<(String, &'a Command)>) {
    for child in command.get_subcommands() {
        let path = format!("{path} {}", child.get_name()).trim_start().to_owned();
        out.push((path.clone(), child));
        walk(child, &path, out);
    }
}

fn operation_of(command: &Command) -> Option<String> {
    let text = command.get_after_help()?.to_string();
    Some(text.strip_prefix("API operation: ")?.split_once(' ')?.0.to_owned())
}

#[test]
fn every_command_is_valid_has_help_and_keeps_the_global_flags() {
    let mut root = root_command();
    let mut commands = Vec::new();
    walk(&root, "", &mut commands);
    assert!(commands.len() > 250, "{}", commands.len());
    for (path, command) in &commands {
        assert!(command.get_about().is_some_and(|about| !about.to_string().is_empty()), "{path} has no help");
        for arg in command.get_arguments() {
            let long = arg.get_long().unwrap_or_default();
            // A command with required flags has its own `--help`, to list it below them.
            let own_help = matches!(arg.get_action(), ArgAction::Help);
            assert!(own_help || !GLOBAL_FLAGS.contains(&long), "{path}: --{long} takes a global flag");
            let short = arg.get_short().filter(|_| !own_help);
            assert!(!matches!(short, Some('o' | 'y' | 'h' | 'V')), "{path}: -{short:?} takes a global flag");
        }
    }
    // Checks duplicates and positional order in every command.
    root.build();
    root_command().debug_assert();
}

#[test]
fn every_operation_is_a_command_or_left_out_on_purpose() {
    let root = root_command();
    let mut commands = Vec::new();
    walk(&root, "", &mut commands);
    let mut used: BTreeMap<String, String> = BTreeMap::new();
    for (path, command) in commands {
        assert!(command.get_about().is_none_or(|about| about.to_string() != "Unknown operation"), "{path}");
        let Some(id) = operation_of(command) else { continue };
        assert!(catalog::find(&id).is_some(), "{path} names the unknown operation {id}");
        if let Some(other) = used.insert(id.clone(), path.clone()) {
            panic!("{id} is both `{other}` and `{path}`");
        }
    }
    for (id, path) in left_out::HAND_WRITTEN {
        assert!(used.insert((*id).to_owned(), (*path).to_owned()).is_none(), "{id}");
    }
    for (id, why) in left_out::LEFT_OUT {
        assert!(catalog::find(id).is_some(), "{id} is left out but unknown");
        assert!(!why.is_empty());
        assert!(
            used.insert((*id).to_owned(), format!("left out: {why}")).is_none(),
            "{id} has a command and is left out"
        );
    }
    let forgotten: Vec<_> = catalog::ids().filter(|id| !used.contains_key(*id)).collect();
    assert!(forgotten.is_empty(), "no command and not left out: {forgotten:?}");
}

#[test]
fn secrets_are_never_flags() {
    let root = root_command();
    let mut commands = Vec::new();
    walk(&root, "", &mut commands);
    let mut secrets = 0;
    for (path, command) in commands {
        let Some(operation) = operation_of(command).and_then(|id| catalog::find(&id)) else { continue };
        for field in operation.fields.iter().filter(|field| is_secret(&field.name)) {
            secrets += 1;
            let flag = field.name.replace('_', "-").to_ascii_lowercase();
            let taken = command.get_arguments().any(|arg| arg.get_long() == Some(&flag));
            assert!(!taken, "{path}: --{flag}");
        }
    }
    assert!(secrets > 0);
}

/// Operations whose answer the document does not describe, so their columns cannot be checked.
const UNDESCRIBED: [&str; 3] = ["listPlatformInvoices", "listPlatformPlanOffers", "listPlatformProducts"];

/// Every `.rs` file below `dir`.
fn sources(dir: &Path, out: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else {
            out.push(std::fs::read_to_string(path).unwrap());
        }
    }
}

/// The quoted strings after `key` up to `end`.
fn quoted<'a>(source: &'a str, key: &str, end: char) -> Vec<&'a str> {
    let Some((_, rest)) = source.split_once(key) else { return Vec::new() };
    rest.split(end).next().unwrap().split('"').skip(1).step_by(2).collect()
}

#[test]
fn columns_exist_in_the_answer() {
    let catalog: Value = serde_json::from_str(include_str!("../src/api/catalog/operations.json")).unwrap();
    let mut files = Vec::new();
    sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/commands"), &mut files);
    let mut checked = 0;
    for source in files {
        let columns = quoted(&source, "columns: [", ']');
        if !source.contains("api_command!") || columns.is_empty() {
            continue;
        }
        let id = quoted(&source, "api_command!(", ',')[0];
        let returns = &catalog[id]["returns"];
        if returns.is_null() {
            assert!(UNDESCRIBED.contains(&id), "{id} has no described answer");
            continue;
        }
        let rows = quoted(&source, "rows: ", ')').first().copied();
        let rows = rows.or_else(|| returns.get("entries").map(|_| "entries")).unwrap_or_default();
        // A list that is the whole `data`.
        let names = returns.get(rows).unwrap_or(&returns[""]).as_array().unwrap();
        for column in columns {
            assert!(names.iter().any(|name| name == column), "{id}: no column {column} in {names:?}");
            checked += 1;
        }
    }
    assert!(checked > 200, "{checked}");
}

#[test]
fn old_names_and_unreleased_commands_are_gone() {
    let root = root_command();
    let mut commands = Vec::new();
    walk(&root, "", &mut commands);
    let paths: Vec<&str> = commands.iter().map(|(path, _)| path.as_str()).collect();
    for gone in [
        "products status",
        "products prices status",
        "notifications read",
        "notifications unread",
        "customers credit-ledger",
        "customers addresses make-primary",
        "payments methods",
        "transactions",
        "disputes create",
        "disputes close",
        "api-keys activity key",
        "invoices lines delete",
        "platform",
        "plan currencies",
        "accounts requirements",
        "branding",
    ] {
        assert!(!paths.contains(&gone), "{gone}");
    }
    for new in ["payments transaction", "plan offers list", "customers feature-credits list", "invoices lines remove"] {
        assert!(paths.contains(&new), "{new}");
    }
}

#[test]
fn the_catalog_has_no_dashes_or_keys() {
    let text = include_str!("../src/api/catalog/operations.json");
    assert!(!text.contains(['\u{2013}', '\u{2014}']));
    // A live key is `sk_` and random text, so a prefix only counts where no word ends before it (`risk_score`).
    for prefix in ["sk_", "pk_", "whsec_"] {
        let found = text.match_indices(prefix).any(|(at, _)| {
            let inside = text[..at].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
            let rest = &text[at + prefix.len()..];
            let rest = rest.strip_prefix("test_").or_else(|| rest.strip_prefix("live_")).unwrap_or(rest);
            !inside && rest.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        });
        assert!(!found, "{prefix}");
    }
}
