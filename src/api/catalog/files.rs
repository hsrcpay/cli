//! Operations that take or give a file.

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, IsTerminal, Read, Write};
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

/// The server takes no larger file.
const MAX_UPLOAD: u64 = 20 * 1024 * 1024;

/// The bytes of a regular file of at most [`MAX_UPLOAD`].
fn read_upload(path: &Path) -> Result<Vec<u8>, CliError> {
    let refuse = |why: String| CliError::usage("invalid_file", format!("Cannot upload {}: {why}", path.display()));
    let too_large = |size: u64| refuse(format!("it has {size} bytes; the limit is 20 MiB"));
    // Asked before opening: a pipe or a device would block or never end.
    let metadata = std::fs::metadata(path).map_err(|error| refuse(error.to_string()))?;
    if !metadata.is_file() {
        return Err(refuse("it is not a regular file".into()));
    }
    if metadata.len() > MAX_UPLOAD {
        return Err(too_large(metadata.len()));
    }
    let mut bytes = Vec::new();
    let file = File::open(path).map_err(|error| refuse(error.to_string()))?;
    file.take(MAX_UPLOAD + 1).read_to_end(&mut bytes).map_err(|error| refuse(error.to_string()))?;
    match bytes.len() as u64 {
        size if size > MAX_UPLOAD => Err(too_large(size)),
        _ => Ok(bytes),
    }
}

/// The multipart body of an upload: the other body fields as text, then the file.
pub fn form(field: &str, path: &Path, body: Option<&Value>) -> Result<Form, CliError> {
    let bytes = read_upload(path)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let fields = body.and_then(Value::as_object).into_iter().flatten();
    let fields = fields.map(|(name, value)| {
        let text = value.as_str().map_or_else(|| value.to_string(), str::to_owned);
        (name.clone(), text)
    });
    let file = FilePart { field: field.to_owned(), name, content_type: content_type(path), bytes };
    Ok(Form { fields: fields.collect(), file })
}

/// A file is never replaced, and that the target can be written is checked before anything is sent.
pub fn check_target(target: &str) -> Result<(), CliError> {
    let refuse = |code: &str, message: String| Err(CliError::usage(code, message));
    if target == "-" {
        return Ok(());
    }
    if target.is_empty() {
        return refuse("invalid_output_file", "Give a path to --output-file".into());
    }
    // A link counts as taken, also one that leads nowhere.
    if Path::new(target).symlink_metadata().is_ok() {
        return refuse("file_exists", format!("{target} exists already; choose another --output-file"));
    }
    let folder = Path::new(target).parent().filter(|folder| !folder.as_os_str().is_empty());
    if folder.is_some_and(|folder| !folder.is_dir()) {
        return refuse("invalid_output_file", format!("The folder of {target} does not exist"));
    }
    Ok(())
}

fn save(target: &str, bytes: &[u8]) -> Result<(), CliError> {
    let failed = |error: std::io::Error| CliError::failed("io_error", format!("Cannot write {target}: {error}"));
    let mut file = OpenOptions::new().write(true).create_new(true).open(target).map_err(failed)?;
    file.write_all(bytes).map_err(|error| {
        drop(file);
        // Half a file would pass for the whole one; the write error is what matters.
        let _ = std::fs::remove_file(target);
        failed(error)
    })
}

/// A closed pipe (`| head`) is not an error.
fn to_stdout(bytes: &[u8]) -> Result<(), CliError> {
    let mut stdout = std::io::stdout().lock();
    match stdout.write_all(bytes).and_then(|()| stdout.flush()) {
        Err(error) if error.kind() != ErrorKind::BrokenPipe => Err(error.into()),
        _ => Ok(()),
    }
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
    if target == "-" && std::io::stdout().is_terminal() {
        return Err(CliError::usage("binary_to_terminal", "The file is not text; give a path or pipe stdout"));
    }
    let bytes = client.download(request).await?;
    if target == "-" {
        return to_stdout(&bytes);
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
            // Cells are data of others; a terminal must not obey them.
            let terminal = std::io::stdout().is_terminal();
            let text = if terminal { sanitize::lines(content) } else { content.to_owned() };
            to_stdout(text.as_bytes())
        }
    }
}
