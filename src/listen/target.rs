//! `--forward-to`: a URL, `host:port/path`, or a port of this machine. Pure.

use reqwest::Url;

use crate::error::CliError;

pub fn parse(text: &str) -> Result<Url, CliError> {
    let refuse = || {
        let message = "--forward-to takes an http or https URL, host:port/path, or a port of this computer";
        CliError::usage("invalid_forward_to", message)
    };
    let text = text.trim();
    let full = if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) {
        let port: u16 = text.parse().ok().filter(|port| *port != 0).ok_or_else(refuse)?;
        format!("http://localhost:{port}")
    } else if text.contains("://") {
        text.to_owned()
    } else {
        // `Url` would take `/path` for a host and `http:x` for a path.
        let lower = text.to_ascii_lowercase();
        if text.starts_with(['/', ':', '\\']) || lower.starts_with("http:") || lower.starts_with("https:") {
            return Err(refuse());
        }
        format!("http://{text}")
    };
    let url = Url::parse(&full).map_err(|_| refuse())?;
    let web = ["http", "https"].contains(&url.scheme()) && url.host_str().is_some_and(|host| !host.is_empty());
    // Credentials would be shown again and stay in the shell history.
    let plain = url.username().is_empty() && url.password().is_none();
    (web && plain).then_some(url).ok_or_else(refuse)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_hosts_and_ports() {
        for (text, url) in [
            ("3000", "http://localhost:3000/"),
            ("localhost:3000/hooks", "http://localhost:3000/hooks"),
            ("127.0.0.1:8/a?b=1", "http://127.0.0.1:8/a?b=1"),
            ("[::1]:9/x", "http://[::1]:9/x"),
            ("app.example/hooks", "http://app.example/hooks"),
            ("https://app.example/hooks", "https://app.example/hooks"),
            (" HTTP://Localhost:1 ", "http://localhost:1/"),
        ] {
            assert_eq!(parse(text).unwrap().as_str(), url, "{text}");
        }
    }

    #[test]
    fn everything_else_is_refused() {
        for bad in
            ["", "0", "70000", "/hooks", ":3000", "http:/x", "ftp://x", "file:///x", "a b", "u:p@host/x", "http://"]
        {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
