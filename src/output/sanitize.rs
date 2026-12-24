//! Data from the server must not steer the terminal: control and text direction characters are replaced.

fn hostile(c: char) -> bool {
    c.is_control() || matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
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
    }
}
