//! The command tree against the API catalog.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;

use clap::Command;
use hsrcpay_cli::api::catalog::{self, left_out};
use hsrcpay_cli::router::root_command;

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
            assert!(!GLOBAL_FLAGS.contains(&long), "{path}: --{long} takes a global flag");
            let short = arg.get_short();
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
    for (path, command) in commands {
        for arg in command.get_arguments() {
            let long = arg.get_long().unwrap_or_default();
            assert!(!["secret", "credentials", "card", "cvc"].contains(&long), "{path}: --{long}");
        }
    }
}

#[test]
fn the_catalog_has_no_dashes_or_keys() {
    let text = include_str!("../src/api/catalog/operations.json");
    assert!(!text.contains(['\u{2013}', '\u{2014}']));
    for prefix in ["sk_live_", "sk_test_", "pk_live_", "pk_test_", "whsec_"] {
        let found = text
            .match_indices(prefix)
            .any(|(at, _)| text[at + prefix.len()..].chars().next().is_some_and(|c| c.is_ascii_alphanumeric()));
        assert!(!found, "{prefix}");
    }
}
