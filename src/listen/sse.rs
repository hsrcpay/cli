//! A parser of `text/event-stream`. Pure: fed with chunks that may be split anywhere.

use std::time::Duration;

/// Largest frame taken.
pub const MAX_FRAME: usize = 8 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum Item {
    Event { name: String, data: String },
    Retry(Duration),
}

#[derive(Debug, PartialEq, Eq)]
pub struct TooLarge;

#[derive(Default)]
pub struct Parser {
    line: Vec<u8>,
    name: String,
    /// Every data line with a line feed behind it.
    data: String,
    /// The last byte ended a line as `\r`, so a `\n` right after it belongs to it.
    after_return: bool,
    past_first_line: bool,
}

impl Parser {
    /// Adds to `items` what `bytes` completed; also what came before a frame that is too large.
    pub fn push(&mut self, bytes: &[u8], items: &mut Vec<Item>) -> Result<(), TooLarge> {
        for &byte in bytes {
            let after_return = std::mem::replace(&mut self.after_return, byte == b'\r');
            match byte {
                b'\n' if after_return => {}
                b'\r' | b'\n' => items.extend(self.end_line()),
                _ => {
                    self.line.push(byte);
                    if self.line.len() + self.data.len() > MAX_FRAME {
                        return Err(TooLarge);
                    }
                }
            }
        }
        Ok(())
    }

    fn end_line(&mut self) -> Option<Item> {
        let bytes = std::mem::take(&mut self.line);
        let text = String::from_utf8_lossy(&bytes);
        let mut line: &str = &text;
        if !std::mem::replace(&mut self.past_first_line, true) {
            line = line.strip_prefix('\u{feff}').unwrap_or(line);
        }
        if line.is_empty() {
            return self.dispatch();
        }
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" => value.clone_into(&mut self.name),
            "data" => {
                self.data.push_str(value);
                self.data.push('\n');
            }
            "retry" if value.bytes().all(|b| b.is_ascii_digit()) => {
                return value.parse().ok().map(|ms| Item::Retry(Duration::from_millis(ms)));
            }
            // A comment has an empty field name.
            _ => {}
        }
        None
    }

    fn dispatch(&mut self) -> Option<Item> {
        let name = std::mem::take(&mut self.name);
        let mut data = std::mem::take(&mut self.data);
        data.pop()?;
        let name = if name.is_empty() { "message".to_owned() } else { name };
        Some(Item::Event { name, data })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(name: &str, data: &str) -> Item {
        Item::Event { name: name.into(), data: data.into() }
    }

    const STREAM: &str = "\u{feff}retry: 3000\r\nevent: ready\r\ndata: {}\r\n\r\n: a comment\n\
                          event: webhook\ndata: one\ndata:two\ndata:  é\nid: 7\n\nevent: empty\n\ndata: x\r\r";

    fn expected() -> Vec<Item> {
        let retry = Item::Retry(Duration::from_secs(3));
        vec![retry, event("ready", "{}"), event("webhook", "one\ntwo\n é"), event("message", "x")]
    }

    fn push(parser: &mut Parser, bytes: &[u8]) -> Result<Vec<Item>, TooLarge> {
        let mut items = Vec::new();
        parser.push(bytes, &mut items).map(|()| items)
    }

    #[test]
    fn reads_fields_line_ends_and_comments() {
        assert_eq!(push(&mut Parser::default(), STREAM.as_bytes()).unwrap(), expected());
    }

    #[test]
    fn chunks_may_be_split_anywhere() {
        let bytes = STREAM.as_bytes();
        for at in 0..=bytes.len() {
            let mut parser = Parser::default();
            let mut items = push(&mut parser, &bytes[..at]).unwrap();
            items.extend(push(&mut parser, &bytes[at..]).unwrap());
            assert_eq!(items, expected(), "split at {at}");
        }
        let mut parser = Parser::default();
        let items: Vec<Item> = bytes.iter().flat_map(|byte| push(&mut parser, &[*byte]).unwrap()).collect();
        assert_eq!(items, expected());
    }

    #[test]
    fn an_unfinished_frame_gives_nothing() {
        assert_eq!(push(&mut Parser::default(), b"event: webhook\ndata: x\n").unwrap(), []);
    }

    #[test]
    fn a_frame_has_a_size_limit() {
        let mut parser = Parser::default();
        assert_eq!(push(&mut parser, &vec![b'a'; MAX_FRAME]), Ok(vec![]));
        assert_eq!(push(&mut parser, b"a"), Err(TooLarge));

        let mut parser = Parser::default();
        let line = [b"data: ".as_slice(), &vec![b'a'; MAX_FRAME / 4], b"\n"].concat();
        let pushed: Result<Vec<_>, _> = (0..4).map(|_| push(&mut parser, &line)).collect();
        assert_eq!(pushed, Err(TooLarge));
    }

    #[test]
    fn events_before_a_frame_that_is_too_large_are_kept() {
        let chunk = [b"data: x\n\n".as_slice(), &vec![b'a'; MAX_FRAME + 1]].concat();
        let mut items = Vec::new();
        assert_eq!(Parser::default().push(&chunk, &mut items), Err(TooLarge));
        assert_eq!(items, [event("message", "x")]);
    }
}
