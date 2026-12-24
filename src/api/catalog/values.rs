//! Reading what a person typed: flag values and `--data`.

use std::io::Read;

use serde_json::{Map, Value};

use super::Kind;
use crate::error::CliError;

/// Names of fields whose value must never be typed on a command line, where the shell history keeps it. Compared
/// without case, `_` and `-`.
const SECRET_NAMES: [&str; 13] = [
    "secret",
    "credentials",
    "card",
    "cvc",
    "cvv",
    "cardnumber",
    "pan",
    "cardcvv",
    "cardcvc",
    "securitycode",
    "password",
    "apikey",
    "clientsecret",
];

const SECRET_MESSAGE: &str = "Secrets and card data would stay in the shell history; pass them with --data @file or \
     --data -. It is in your shell history now; replace it if it was real.";

fn plain(name: &str) -> String {
    name.chars().filter(|c| !matches!(c, '_' | '-')).map(|c| c.to_ascii_lowercase()).collect()
}

pub fn is_secret(name: &str) -> bool {
    SECRET_NAMES.contains(&plain(name).as_str())
}

/// Whether the value holds a secret anywhere. `card` alone is also a setting; card data has a number or a code.
/// `metadata` is the merchant's own, so a key of it may be called `secret` or `credentials`.
fn holds_secret(value: &Value, metadata: bool) -> bool {
    match value {
        Value::Object(fields) => fields.iter().any(|(name, value)| {
            let secret = match plain(name).as_str() {
                "card" => value
                    .as_object()
                    .is_some_and(|card| card.keys().any(|key| ["number", "cvc", "cvv"].contains(&plain(key).as_str()))),
                "secret" | "credentials" => !metadata,
                _ => is_secret(name),
            };
            secret || holds_secret(value, metadata || name == "metadata")
        }),
        Value::Array(items) => items.iter().any(|item| holds_secret(item, metadata)),
        _ => false,
    }
}

/// Refuses a value typed for the field `name` that holds a secret. Not a part of parsing: clap would print the value.
pub fn refuse_secrets(name: &str, value: &Value) -> Result<(), CliError> {
    let field = Value::Object(Map::from_iter([(name.to_owned(), value.clone())]));
    if holds_secret(&field, false) {
        return Err(CliError::usage("secret_on_command_line", SECRET_MESSAGE));
    }
    Ok(())
}

/// A flag value as JSON; `null` clears a field that can be cleared.
pub fn parse_field(kind: Kind, nullable: bool, text: &str) -> Result<Value, String> {
    if nullable && text == "null" {
        return Ok(Value::Null);
    }
    parse_value(kind, text)
}

/// A flag value as JSON. Numbers keep the digits that were typed.
pub fn parse_value(kind: Kind, text: &str) -> Result<Value, String> {
    let json = || serde_json::from_str::<Value>(text).ok();
    match kind {
        Kind::String | Kind::List | Kind::File => Ok(Value::String(text.to_owned())),
        Kind::Integer => {
            let whole =
                |value: &Value| value.as_number().is_some_and(|number| !number.to_string().contains(['.', 'e', 'E']));
            json().filter(whole).ok_or_else(|| "expected a whole number".to_owned())
        }
        Kind::Number => json().filter(Value::is_number).ok_or_else(|| "expected a number".to_owned()),
        Kind::Boolean => {
            let flag = text.to_ascii_lowercase().parse::<bool>();
            flag.map(Value::Bool).map_err(|_| "expected true or false".to_owned())
        }
        Kind::Object => json().filter(Value::is_object).ok_or_else(|| "expected a JSON object".to_owned()),
        Kind::Array => json().filter(Value::is_array).ok_or_else(|| "expected a JSON array".to_owned()),
        Kind::Any => Ok(json().unwrap_or_else(|| Value::String(text.to_owned()))),
    }
}

/// `--data`: a JSON object given as text, `@file` or `-` for stdin.
pub fn read_data(given: &str) -> Result<Map<String, Value>, CliError> {
    let refuse = |message: String| CliError::usage("invalid_data", message);
    let inline = given != "-" && !given.starts_with('@');
    let bytes = if given == "-" {
        let mut bytes = Vec::new();
        std::io::stdin().read_to_end(&mut bytes)?;
        bytes
    } else if let Some(path) = given.strip_prefix('@') {
        if path.is_empty() {
            return Err(refuse("Give a file name after @".to_owned()));
        }
        std::fs::read(path).map_err(|error| refuse(format!("Cannot read {path}: {error}")))?
    } else {
        given.as_bytes().to_vec()
    };
    let text = String::from_utf8(bytes).map_err(|_| refuse("--data is not UTF-8".to_owned()))?;
    // Windows editors and shells like to start a file with a byte order mark.
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    // The parse error names a position, never the content.
    let value: Value = serde_json::from_str(text).map_err(|error| refuse(format!("--data is not JSON: {error}")))?;
    if inline && holds_secret(&value, false) {
        return Err(CliError::usage("secret_on_command_line", SECRET_MESSAGE));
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
    fn numbers_keep_their_digits() {
        for (kind, text) in [(Kind::Number, "1.10"), (Kind::Integer, "123456789012345678901234567890")] {
            assert_eq!(parse_value(kind, text).unwrap().to_string(), text);
        }
        assert_eq!(parse_value(Kind::Any, "1.10").unwrap().to_string(), "1.10");
        assert!(parse_value(Kind::Integer, "1e5").is_err());
        assert_eq!(parse_value(Kind::Boolean, "TRUE"), Ok(json!(true)));
        assert_eq!(parse_field(Kind::Integer, true, "null"), Ok(Value::Null));
        assert!(parse_field(Kind::Integer, false, "null").is_err());
    }

    #[test]
    fn metadata_may_use_the_words_secret_and_credentials() {
        assert!(read_data(r#"{"metadata":{"secret":"a","nested":{"credentials":1}}}"#).is_ok());
        let value = json!({ "a": { "secret": 1 } });
        assert!(refuse_secrets("metadata", &value).is_ok());
        let error = refuse_secrets("grant", &value).unwrap_err();
        assert!(error.message.ends_with("replace it if it was real."), "{}", error.message);
    }

    #[test]
    fn data_from_a_file_may_start_with_a_mark_and_must_be_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("body.json");
        let given = format!("@{}", path.display());
        std::fs::write(&path, "\u{feff}{\"a\":1}").unwrap();
        assert_eq!(read_data(&given).unwrap()["a"], 1);
        std::fs::write(&path, [0xff, 0xfe, 0x7b]).unwrap();
        let error = read_data(&given).unwrap_err();
        assert_eq!((error.code.as_str(), error.message.as_str()), ("invalid_data", "--data is not UTF-8"));
        assert_eq!(read_data("@").unwrap_err().message, "Give a file name after @");
    }

    #[test]
    fn secrets_only_from_a_file_or_stdin() {
        for inline in [
            r#"{"credentials":{"a":"b"}}"#,
            r#"{"secret":"x"}"#,
            r#"{"payment_method":{"card":{"number":"1"}}}"#,
            r#"{"x":[{"cvc":"1"}]}"#,
            r#"{"Card_Number":"1"}"#,
            r#"{"a":{"client-secret":"x"}}"#,
            r#"{"a":{"apiKey":"x"}}"#,
            r#"{"a":{"credentials":{}}}"#,
            r#"{"metadata":{"password":"x"}}"#,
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
