//! The marked block in a shell profile. Works on bytes: everything outside the block stays as it was.

pub const BEGIN: &str = "# >>> hsrcpay completion >>>";
pub const END: &str = "# <<< hsrcpay completion <<<";

#[derive(Debug, PartialEq, Eq)]
pub enum BlockError {
    /// A begin marker without its end.
    Unfinished,
    /// UTF-16, which appended bytes would damage.
    Utf16,
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    haystack.get(from..)?.windows(needle.len()).position(|window| window == needle).map(|at| at + from)
}

/// `marker` as a whole line: at the start of the file or after a line break (a UTF-8 BOM may come first).
fn find_line(content: &[u8], marker: &str, mut from: usize) -> Option<usize> {
    loop {
        let at = find(content, marker.as_bytes(), from)?;
        let starts = at == 0 || content[at - 1] == b'\n' || content[..at] == *b"\xef\xbb\xbf";
        let ends = matches!(content.get(at + marker.len()), None | Some(b'\n' | b'\r'));
        if starts && ends {
            return Some(at);
        }
        from = at + 1;
    }
}

/// Where the block is: from its first byte to after the line break of the end marker.
fn span(content: &[u8]) -> Result<Option<(usize, usize)>, BlockError> {
    if content.starts_with(&[0xff, 0xfe]) || content.starts_with(&[0xfe, 0xff]) {
        return Err(BlockError::Utf16);
    }
    let Some(start) = find_line(content, BEGIN, 0) else { return Ok(None) };
    let end = find_line(content, END, start + BEGIN.len()).ok_or(BlockError::Unfinished)? + END.len();
    let rest = &content[end..];
    let newline = if rest.starts_with(b"\r\n") { 2 } else { usize::from(rest.starts_with(b"\n")) };
    Ok(Some((start, end + newline)))
}

/// `content` with the block holding `lines`: replaced where it is, else appended.
pub fn install(content: &[u8], lines: &[&str]) -> Result<Vec<u8>, BlockError> {
    // A file with mixed line breaks is taken as LF, which every shell reads.
    let mut breaks = content.iter().enumerate().filter(|(_, byte)| **byte == b'\n').peekable();
    let crlf = breaks.peek().is_some() && breaks.all(|(at, _)| content[..at].ends_with(b"\r"));
    let eol = if crlf { "\r\n" } else { "\n" };
    let block = [&[BEGIN], lines, &[END]].concat().join(eol);
    let mut out = Vec::with_capacity(content.len() + block.len() + 4);
    match span(content)? {
        Some((start, end)) => {
            out.extend_from_slice(&content[..start]);
            out.extend_from_slice(block.as_bytes());
            if content[..end].ends_with(b"\n") {
                out.extend_from_slice(eol.as_bytes());
            }
            out.extend_from_slice(&content[end..]);
        }
        None => {
            out.extend_from_slice(content);
            // A file without a final line break gets the block without one, so removal restores it exactly.
            let open = !content.is_empty() && !content.ends_with(b"\n");
            if open {
                out.extend_from_slice(eol.as_bytes());
            }
            out.extend_from_slice(block.as_bytes());
            if !open {
                out.extend_from_slice(eol.as_bytes());
            }
        }
    }
    Ok(out)
}

/// `content` without the block; `None` when there is none.
pub fn uninstall(content: &[u8]) -> Result<Option<Vec<u8>>, BlockError> {
    let Some((mut start, end)) = span(content)? else { return Ok(None) };
    // A block without a final line break was appended after one that was added for it.
    if end == content.len() && !content.ends_with(b"\n") && content[..start].ends_with(b"\n") {
        start -= 1;
        if content[..start].ends_with(b"\r") {
            start -= 1;
        }
    }
    Ok(Some([&content[..start], &content[end..]].concat()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGINALS: [&[u8]; 9] = [
        b"",
        b"alias a=b\n",
        b"alias a=b",
        b"a\r\nb\r\n",
        b"a\r\nb",
        b"a\r\nb\nc",
        b"a\nb\r\n",
        b"\xef\xbb\xbfx\n\n\n",
        b"caf\xe9 \x00 not utf8\n",
    ];

    #[test]
    fn install_then_uninstall_restores_every_byte() {
        for original in ORIGINALS {
            let installed = install(original, &["one", "two"]).unwrap();
            assert!(installed.starts_with(original));
            assert_eq!(uninstall(&installed).unwrap().unwrap(), original, "{original:?}");
        }
    }

    #[test]
    fn a_second_install_replaces_in_place() {
        for original in ORIGINALS {
            let first = install(original, &["old"]).unwrap();
            assert_eq!(install(&first, &["old"]).unwrap(), first);
            let mut later = first.clone();
            if later.ends_with(b"\n") {
                later.extend_from_slice(b"after\n");
            }
            let second = install(&later, &["new"]).unwrap();
            assert_eq!(second.windows(BEGIN.len()).filter(|w| *w == BEGIN.as_bytes()).count(), 1);
            assert!(find(&second, b"old", 0).is_none() && find(&second, b"new", 0).is_some());
            assert_eq!(second.ends_with(b"after\n"), first.ends_with(b"\n"));
        }
    }

    #[test]
    fn follows_the_line_endings_of_the_file() {
        let installed = install(b"a\r\n", &["x"]).unwrap();
        assert_eq!(installed, format!("a\r\n{BEGIN}\r\nx\r\n{END}\r\n").into_bytes());
        let mixed = install(b"a\r\nb\n", &["x"]).unwrap();
        assert_eq!(mixed, format!("a\r\nb\n{BEGIN}\nx\n{END}\n").into_bytes());
    }

    #[test]
    fn leaves_what_it_does_not_understand() {
        assert_eq!(install(format!("{BEGIN}\nx\n").as_bytes(), &["y"]), Err(BlockError::Unfinished));
        assert_eq!(install(&[0xff, 0xfe, 0x61, 0x00], &["y"]), Err(BlockError::Utf16));
        // A marker inside a line is not a block.
        assert_eq!(uninstall(format!("echo '{BEGIN}'\n").as_bytes()), Ok(None));
    }
}
