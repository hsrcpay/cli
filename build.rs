//! Generates the command routes from `src/commands` (see `build_support/routes.rs`).

#[path = "build_support/routes.rs"]
mod routes;

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    println!("cargo:rerun-if-changed=src/commands");
    println!("cargo:rerun-if-changed=build_support");
    match generate() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn generate() -> Result<(), String> {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from).ok_or(format!("{name} is not set"));
    let commands = var("CARGO_MANIFEST_DIR")?.join("src").join("commands");
    let code = routes::render(&routes::scan(&commands)?);
    let out = var("OUT_DIR")?.join("routes.rs");
    std::fs::write(&out, code).map_err(|error| format!("cannot write {}: {error}", out.display()))
}
