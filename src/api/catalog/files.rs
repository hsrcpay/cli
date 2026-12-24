//! Operations that take or give a file.

use std::fs::OpenOptions;
use std::io::{IsTerminal, Write};
use std::path::Path;

use serde_json::{Value, json};

use crate::api::form::{FilePart, Form};
use crate::api::{Answer, ApiClient, Request};
use crate::context::Context;
use crate::error::CliError;
use crate::output::{Format, sanitize};

/// By the extension; the server checks the content against it.
fn content_type(path: &Path) -> &'static str {
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
    match extension.to_ascii_lowercase().as_str() {
        "pdf" => "application/pdf",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        _ => "application/octet-stream",
    }
}

/// The multipart body of an upload: the other body fields as text, then the file.
pub fn form(field: &str, path: &Path, body: Option<&Value>) -> Result<Form, CliError> {
    let refuse = |why: String| CliError::usage("invalid_file", format!("Cannot read {}: {why}", path.display()));
    let bytes = std::fs::read(path).map_err(|error| refuse(error.to_string()))?;
    let name = path.file_name().ok_or_else(|| refuse("it has no file name".into()))?.to_string_lossy().into_owned();
    let fields = body.and_then(Value::as_object).into_iter().flatten();
    let fields = fields.map(|(name, value)| {
        let text = value.as_str().map_or_else(|| value.to_string(), str::to_owned);
        (name.clone(), text)
    });
    let file = FilePart { field: field.to_owned(), name, content_type: content_type(path), bytes };
    Ok(Form { fields: fields.collect(), file })
}

/// A file is never replaced, and that is checked before anything is sent.
pub fn check_target(target: &str) -> Result<(), CliError> {
    if target != "-" && Path::new(target).exists() {
        let message = format!("{target} exists already; choose another --output-file");
        return Err(CliError::usage("file_exists", message));
    }
    Ok(())
}

fn save(target: &str, bytes: &[u8]) -> Result<(), CliError> {
    let failed = |error: std::io::Error| CliError::failed("io_error", format!("Cannot write {target}: {error}"));
    let mut file = OpenOptions::new().write(true).create_new(true).open(target).map_err(failed)?;
    file.write_all(bytes).map_err(failed)
}

fn saved(ctx: &Context, target: &str, bytes: usize) -> Result<(), CliError> {
    if ctx.global.output == Format::Json {
        return ctx.output().print(&json!({ "saved": target, "bytes": bytes }), &[]);
    }
    ctx.terminal.note(&format!("Saved {bytes} bytes to {}", sanitize::line(target)));
    Ok(())
}

pub async fn download(ctx: &Context, client: &ApiClient, request: Request, target: &str) -> Result<(), CliError> {
    check_target(target)?;
    let stdout = std::io::stdout();
    if target == "-" && stdout.is_terminal() {
        return Err(CliError::usage("binary_to_terminal", "The file is not text; give a path or pipe stdout"));
    }
    let bytes = client.download(request).await?;
    if target == "-" {
        let mut stdout = stdout.lock();
        return Ok(stdout.write_all(&bytes).and_then(|()| stdout.flush())?);
    }
    save(target, &bytes)?;
    saved(ctx, target, bytes.len())
}

/// A report comes as CSV text inside the answer.
pub fn export(ctx: &Context, answer: &Answer, output_file: Option<&str>) -> Result<(), CliError> {
    let content = answer.data()["content"].as_str();
    let (Some(content), true) = (content, output_file.is_some() || ctx.global.output == Format::Table) else {
        return ctx.output().print_answer(answer, &[]);
    };
    match output_file {
        Some(target) if target != "-" => {
            save(target, content.as_bytes())?;
            saved(ctx, target, content.len())
        }
        _ => {
            let mut stdout = std::io::stdout().lock();
            // Cells are data of others; a terminal must not obey them.
            let text = if stdout.is_terminal() { sanitize::lines(content) } else { content.to_owned() };
            Ok(stdout.write_all(text.as_bytes()).and_then(|()| stdout.flush())?)
        }
    }
}
