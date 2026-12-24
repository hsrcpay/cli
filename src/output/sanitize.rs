//! Data from the server must not steer the terminal: control and text direction characters are replaced.

fn hostile(c: char) -> bool {
    let direction =
        matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    // Line and paragraph separators break a line without being controls.
    c.is_control() || direction || matches!(c, '\u{2028}' | '\u{2029}')
}

/// Serialized JSON with DEL, C1, separators and direction characters as `\uXXXX`: serde sends them raw. They can only
/// stand inside strings, so the document means the same. The other controls serde escapes itself.
pub fn json(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c >= '\u{7f}' && hostile(c) {
            out.push_str(&format!("\\u{:04x}", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out
}

/// One line: line breaks and tabs become spaces.
pub fn line(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\n' | '\r' | '\t' => ' ',
            c if hostile(c) => '?',
            c => c,
        })
        .collect()
}

/// Several lines: line breaks stay.
pub fn lines(text: &str) -> String {
    text.split('\n').map(line).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_are_neutralised() {
        assert_eq!(line("a\u{1b}[31mb\u{9b}c\u{202e}d\te\nf"), "a?[31mb?c?d e f");
        assert_eq!(lines("a\nb\u{7}"), "a\nb?");
        assert_eq!(line("a\u{61c}b\u{2028}c\u{2029}d\u{7f}"), "a?b?c?d?");
    }

    #[test]
    fn json_escapes_what_serde_sends_raw() {
        let value = serde_json::Value::from("a\u{7f}\u{9b}\u{202e}\u{2028}\u{61c}é\n");
        let written = json(&value.to_string());
        assert_eq!(written, r#""a\u007f\u009b\u202e\u2028\u061cé\n""#);
        assert_eq!(serde_json::from_str::<serde_json::Value>(&written).ok(), Some(value));
    }
}
