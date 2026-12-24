//! The person in front of the machine: notes, questions, the browser. A trait so that tests can play it.

use std::io::{BufRead, IsTerminal, Write};

/// A line on stderr. A closed stderr leaves nobody to tell, so it is not an error (`eprintln!` would panic).
pub fn stderr_line(line: &str) {
    let _ = writeln!(std::io::stderr(), "{line}");
}

pub trait Terminal: Send + Sync {
    /// Someone can read and answer: stdin and stderr are a terminal.
    fn interactive(&self) -> bool;
    /// A line for the person, on stderr.
    fn note(&self, line: &str);
    /// A question on stderr, the answer from stdin without the line break.
    fn ask(&self, question: &str) -> std::io::Result<String>;
    /// Opens a web page. Failing is fine: the link was printed.
    fn open(&self, url: &str);
}

pub struct SystemTerminal;

impl Terminal for SystemTerminal {
    fn interactive(&self) -> bool {
        std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
    }

    fn note(&self, line: &str) {
        stderr_line(line);
    }

    fn ask(&self, question: &str) -> std::io::Result<String> {
        let mut stderr = std::io::stderr();
        write!(stderr, "{question}")?;
        stderr.flush()?;
        let mut answer = String::new();
        std::io::stdin().lock().read_line(&mut answer)?;
        Ok(answer.trim().to_owned())
    }

    fn open(&self, url: &str) {
        if open::that_detached(url).is_err() {
            self.note("The browser did not open; use the link above.");
        }
    }
}
