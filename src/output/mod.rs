//! Results go to stdout, everything else to stderr.

pub mod sanitize;
pub mod table;

use std::io::Write;

use serde_json::Value;

use crate::api::Answer;
use crate::error::CliError;
use crate::terminal::stderr_line;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum Format {
    /// For people
    #[default]
    Table,
    /// For scripts
    Json,
}

#[derive(Clone, Copy, Debug)]
pub struct Output {
    pub format: Format,
    /// JSON is pretty on a terminal and compact in a pipe.
    pub stdout_terminal: bool,
}

/// What to write where.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Rendered {
    pub stdout: Option<String>,
    pub stderr: Vec<String>,
}

impl Output {
    /// An API answer. `columns` choose the table columns of a list.
    pub fn render_answer(&self, answer: &Answer, columns: &[&str]) -> Rendered {
        let result = answer.result();
        if self.format == Format::Json || !answer.is_paginated() {
            return self.render(&result, columns);
        }
        let mut rendered = self.render(&result["data"], columns);
        let page: Vec<String> = result
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(key, _)| *key != "data")
            .map(|(key, value)| format!("{}: {}", sanitize::line(key), table::cell(value)))
            .collect();
        rendered.stderr.push(page.join(", "));
        rendered
    }

    /// Any value: a list becomes a table, an object `key  value` lines.
    pub fn render(&self, value: &Value, columns: &[&str]) -> Rendered {
        let out = |text: String| Rendered { stdout: Some(text), stderr: Vec::new() };
        let note = |text: &str| Rendered { stdout: None, stderr: vec![text.to_owned()] };
        match (self.format, value) {
            (Format::Json, _) if self.stdout_terminal => out(sanitize::json(&format!("{value:#}"))),
            (Format::Json, _) => out(sanitize::json(&value.to_string())),
            (Format::Table, Value::Array(rows)) if rows.is_empty() => note("Nothing found."),
            (Format::Table, Value::Array(rows)) => out(table::list(rows, columns)),
            (Format::Table, Value::Object(fields)) => out(table::object(fields)),
            (Format::Table, Value::Null) => note("Done."),
            (Format::Table, other) => out(table::cell(other)),
        }
    }

    pub fn print_answer(&self, answer: &Answer, columns: &[&str]) -> Result<(), CliError> {
        write(self.render_answer(answer, columns))
    }

    pub fn print(&self, value: &Value, columns: &[&str]) -> Result<(), CliError> {
        write(self.render(value, columns))
    }
}

/// A closed pipe (`| head`) is not an error.
fn write(rendered: Rendered) -> Result<(), CliError> {
    if let Some(text) = rendered.stdout {
        let mut stdout = std::io::stdout().lock();
        match writeln!(stdout, "{text}").and_then(|()| stdout.flush()) {
            Err(error) if error.kind() != std::io::ErrorKind::BrokenPipe => return Err(error.into()),
            _ => {}
        }
    }
    for line in rendered.stderr {
        stderr_line(&line);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const TABLE: Output = Output { format: Format::Table, stdout_terminal: true };
    const JSON: Output = Output { format: Format::Json, stdout_terminal: false };

    fn answer(body: Value) -> Answer {
        Answer { body }
    }

    #[test]
    fn json_prints_data_alone() {
        let answer = answer(json!({ "success": true, "message": "success", "data": { "id": "1" } }));
        assert_eq!(JSON.render_answer(&answer, &[]).stdout.unwrap(), r#"{"id":"1"}"#);
    }

    #[test]
    fn a_paginated_list_keeps_its_paging_fields() {
        let answer = answer(json!({ "success": true, "message": "m", "data": [{ "id": "1" }], "page": 1, "total": 3 }));
        let json = JSON.render_answer(&answer, &[]).stdout.unwrap();
        assert_eq!(json, r#"{"data":[{"id":"1"}],"page":1,"total":3}"#);
        let table = TABLE.render_answer(&answer, &[]);
        assert_eq!(table.stdout.unwrap(), "ID\n1");
        assert_eq!(table.stderr, ["page: 1, total: 3"]);
    }

    #[test]
    fn empty_and_void_go_to_stderr() {
        assert_eq!(TABLE.render(&json!([]), &[]).stdout, None);
        let void = answer(json!({ "success": true, "message": "success" }));
        assert_eq!(TABLE.render_answer(&void, &[]).stderr, ["Done."]);
    }

    #[test]
    fn json_is_pretty_on_a_terminal() {
        let output = Output { format: Format::Json, stdout_terminal: true };
        assert_eq!(output.render(&json!({ "a": 1 }), &[]).stdout.unwrap(), "{\n  \"a\": 1\n}");
    }
}
