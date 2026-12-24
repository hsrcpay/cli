//! One error type: an exit code, a machine readable code, a message and extra fields.

use std::fmt;
use std::process::ExitCode;

use serde_json::{Map, Value, json};

use crate::output::{Format, sanitize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    Failed = 1,
    /// Wrong usage (clap uses the same code).
    Usage = 2,
    /// A person must approve or allow it first.
    NeedsPerson = 3,
}

#[derive(Debug)]
pub struct CliError {
    pub exit: Exit,
    pub code: String,
    pub message: String,
    /// Shown as further fields of the JSON error. Boxed to keep every `Result` small.
    pub details: Box<Map<String, Value>>,
}

impl CliError {
    fn with_exit(exit: Exit, code: impl Into<String>, message: impl Into<String>) -> Self {
        Self { exit, code: code.into(), message: message.into(), details: Box::default() }
    }

    pub fn failed(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::with_exit(Exit::Failed, code, message)
    }

    pub fn usage(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::with_exit(Exit::Usage, code, message)
    }

    pub fn needs_person(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::with_exit(Exit::NeedsPerson, code, message)
    }

    /// Adds a field; a null is left out.
    #[must_use]
    pub fn with(mut self, key: &str, value: impl Into<Value>) -> Self {
        let value = value.into();
        if !value.is_null() {
            self.details.insert(key.to_owned(), value);
        }
        self
    }

    pub fn exit_code(&self) -> ExitCode {
        ExitCode::from(self.exit as u8)
    }

    /// What goes to stderr.
    pub fn render(&self, format: Format) -> String {
        match format {
            Format::Json => {
                let mut error = Map::new();
                error.insert("code".into(), self.code.clone().into());
                error.insert("message".into(), self.message.clone().into());
                error.extend(*self.details.clone());
                sanitize::json(&json!({ "error": error }).to_string())
            }
            Format::Table => {
                // Messages can carry text of the server.
                let mut text = format!("error: {}", sanitize::lines(&self.message));
                for (key, label) in [("param", "Field"), ("request_id", "Request id")] {
                    if let Some(value) = self.details.get(key).and_then(Value::as_str) {
                        text.push_str(&format!("\n{label}: {}", sanitize::line(value)));
                    }
                }
                text
            }
        }
    }
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CliError {}

impl From<std::io::Error> for CliError {
    fn from(error: std::io::Error) -> Self {
        Self::failed("io_error", error.to_string())
    }
}

/// Keeps what clap says is wrong on one line, without its usage and help hints.
impl From<clap::Error> for CliError {
    fn from(error: clap::Error) -> Self {
        let text = error.to_string();
        let said = text.split("\n\nUsage:").next().unwrap_or_default();
        let said = said.split("\n\nFor more information").next().unwrap_or_default();
        let message = said
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
            .replace(" tip: ", "; tip: ");
        Self::usage("usage", message.trim_start_matches("error: "))
    }
}

/// Why a request got no answer: the root cause, which reqwest hides behind its own message. Never the URL.
pub fn cause(error: reqwest::Error) -> String {
    let error = error.without_url();
    let mut root: &dyn std::error::Error = &error;
    while let Some(next) = root.source() {
        root = next;
    }
    root.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_carries_the_extra_fields() {
        let error = CliError::needs_person("approval_required", "Approve it")
            .with("approval_id", "cap_1")
            .with("expires_at", Value::Null);
        assert_eq!(error.exit, Exit::NeedsPerson);
        let shown: Value = serde_json::from_str(&error.render(Format::Json)).unwrap();
        let expected = json!({ "code": "approval_required", "message": "Approve it", "approval_id": "cap_1" });
        assert_eq!(shown, json!({ "error": expected }));
    }

    #[test]
    fn clap_errors_are_one_line() {
        let command = clap::Command::new("x").arg(clap::Arg::new("id").required(true));
        let missing = CliError::from(command.try_get_matches_from(["x"]).unwrap_err());
        assert_eq!(missing.message, "the following required arguments were not provided: <id>");
        assert_eq!(missing.exit, Exit::Usage);

        let command = clap::Command::new("x").arg(clap::Arg::new("id"));
        let unknown = CliError::from(command.try_get_matches_from(["x", "--nope"]).unwrap_err());
        let said = "unexpected argument '--nope' found; tip: to pass '--nope' as a value, use '-- --nope'";
        assert_eq!(unknown.message, said);
    }

    #[test]
    fn server_text_cannot_drive_the_terminal() {
        let error = CliError::failed("x", "bad\u{1b}[2J").with("param", "a\u{7}");
        let text = error.render(Format::Table);
        assert!(!text.contains('\u{1b}') && !text.contains('\u{7}'));
    }
}
