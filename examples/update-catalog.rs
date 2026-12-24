//! Writes `src/api/catalog/operations.json` from the public OpenAPI document:
//! `cargo run --example update-catalog -- <path to v1.json>`. The same document gives the same file.

#[path = "../build_support/catalog.rs"]
mod catalog;

use std::path::PathBuf;
use std::process::ExitCode;

use serde_json::Value;

fn main() -> ExitCode {
    match update() {
        Ok(count) => {
            eprintln!("Wrote {count} operations.");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn update() -> Result<usize, String> {
    let source = std::env::args_os().nth(1).ok_or("give the path of the OpenAPI document")?;
    let text = std::fs::read_to_string(source).map_err(|error| format!("cannot read the document: {error}"))?;
    let document: Value = serde_json::from_str(&text).map_err(|error| format!("not JSON: {error}"))?;
    let catalog = catalog::generate(&document)?;
    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/api/catalog/operations.json");
    std::fs::write(&out, &catalog).map_err(|error| error.to_string())?;
    // One line per operation between the braces.
    Ok(catalog.lines().count().saturating_sub(2))
}
