//! Reading what a person typed: flag values and `--data`.

use std::io::Read;

use serde_json::{Map, Value};

use super::Kind;
use crate::error::CliError;

/// Fields that must never be typed on a command line, where the shell history keeps them.
pub fn is_secret(name: &str) -> bool {
    ["secret", "credentials", "card", "cvc", "cvv", "card_number", "pan"].contains(&name)
}

/// Whether the value holds a secret anywhere. `card` alone is also a setting; card data has a number or a code.
fn holds_secret(value: &Value, top: bool) -> bool {
    match value {
        Value::Object(fields) => fields.iter().any(|(name, value)| {
            let secret = match name.as_str() {
                "card" => ["number", "cvc", "cvv"].iter().any(|key| value.get(key).is_some()),
                "secret" | "credentials" => top,
                name => is_secret(name),
            };
            secret || holds_secret(value, false)
        }),
        Value::Array(items) => items.iter().any(|item| holds_secret(item, false)),
        _ => false,
    }
}

/// A flag value as JSON.
pub fn parse_value(kind: Kind, text: &str) -> Result<Value, String> {
    let json = || serde_json::from_str::<Value>(text).ok();
    match kind {
        Kind::String | Kind::List | Kind::File => Ok(Value::String(text.to_owned())),
        Kind::Integer => {
            let number = json().filter(|value| value.is_i64() || value.is_u64());
            number.ok_or_else(|| "expected a whole number".to_owned())
        }
        Kind::Number => json().filter(Value::is_number).ok_or_else(|| "expected a number".to_owned()),
        Kind::Boolean => json().filter(Value::is_boolean).ok_or_else(|| "expected true or false".to_owned()),
        Kind::Object => json().filter(Value::is_object).ok_or_else(|| "expected a JSON object".to_owned()),
        Kind::Array => json().filter(Value::is_array).ok_or_else(|| "expected a JSON array".to_owned()),
        Kind::Any => Ok(json().unwrap_or_else(|| Value::String(text.to_owned()))),
    }
}

/// `--data`: a JSON object given as text, `@file` or `-` for stdin.
pub fn read_data(given: &str) -> Result<Map<String, Value>, CliError> {
    let refuse = |message: String| CliError::usage("invalid_data", message);
    let inline = given != "-" && !given.starts_with('@');
    let text = if given == "-" {
        let mut text = String::new();
        std::io::stdin().read_to_string(&mut text)?;
        text
    } else if let Some(path) = given.strip_prefix('@') {
        std::fs::read_to_string(path).map_err(|error| refuse(format!("Cannot read {path}: {error}")))?
    } else {
        given.to_owned()
    };
    // The parse error names a position, never the content.
    let value: Value = serde_json::from_str(&text).map_err(|error| refuse(format!("--data is not JSON: {error}")))?;
    if inline && holds_secret(&value, true) {
        let message = "Secrets and card data would stay in the shell history; pass them with --data @file or --data -";
        return Err(CliError::usage("secret_on_command_line", message));
    }
    match value {
        Value::Object(fields) => Ok(fields),
        _ => Err(refuse("--data must be a JSON object".to_owned())),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn flags_are_read_by_their_type() {
        assert_eq!(parse_value(Kind::Integer, "-5"), Ok(json!(-5)));
        assert!(parse_value(Kind::Integer, "1.5").is_err() && parse_value(Kind::Integer, "ten").is_err());
        assert_eq!(parse_value(Kind::Number, "1.5"), Ok(json!(1.5)));
        assert_eq!(parse_value(Kind::Boolean, "false"), Ok(json!(false)));
        assert!(parse_value(Kind::Boolean, "yes").is_err());
        assert!(parse_value(Kind::Object, "[1]").is_err() && parse_value(Kind::Array, "{}").is_err());
        assert_eq!(parse_value(Kind::Any, "500"), Ok(json!(500)));
        assert_eq!(parse_value(Kind::Any, "2026-01-01"), Ok(json!("2026-01-01")));
        assert_eq!(parse_value(Kind::String, "500"), Ok(json!("500")));
    }

    #[test]
    fn secrets_only_from_a_file_or_stdin() {
        for inline in [
            r#"{"credentials":{"a":"b"}}"#,
            r#"{"secret":"x"}"#,
            r#"{"payment_method":{"card":{"number":"1"}}}"#,
            r#"{"x":[{"cvc":"1"}]}"#,
        ] {
            assert_eq!(read_data(inline).unwrap_err().code, "secret_on_command_line", "{inline}");
        }
        // A setting of a payment, not card data.
        assert!(read_data(r#"{"preferences":{"card":{"authentication":"off"}}}"#).is_ok());
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("body.json");
        std::fs::write(&file, r#"{"credentials":{}}"#).unwrap();
        assert!(read_data(&format!("@{}", file.display())).unwrap().contains_key("credentials"));
        assert_eq!(read_data("[1]").unwrap_err().code, "invalid_data");
    }
}
