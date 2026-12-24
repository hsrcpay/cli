//! The one time HTTP server on 127.0.0.1 the browser comes back to (RFC 8252).

use std::time::Duration;

use reqwest::Url;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

use crate::error::CliError;
use crate::output::sanitize;

pub const WAIT: Duration = Duration::from_secs(10 * 60);
const REQUEST_LIMIT: usize = 8 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// What the callback must carry.
#[derive(Clone, Debug)]
pub struct Expected {
    pub state: String,
    pub issuer: String,
}

/// What to do with one request.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Not the callback; the wait goes on.
    NotFound,
    /// A callback with a wrong or no state; the wait goes on.
    WrongState,
    Code(String),
    /// Ends the wait without a code.
    Refused {
        code: &'static str,
        message: String,
    },
}

pub fn judge(method: &str, target: &str, expected: &Expected) -> Verdict {
    let url = Url::parse("http://127.0.0.1").and_then(|base| base.join(target));
    let Ok(url) = url else { return Verdict::NotFound };
    if method != "GET" || url.path() != "/callback" {
        return Verdict::NotFound;
    }
    let value = |name: &str| url.query_pairs().find(|(key, _)| key == name).map(|(_, value)| value.into_owned());
    if value("state").as_deref() != Some(&expected.state) {
        return Verdict::WrongState;
    }
    let refused = |code, message: &str| Verdict::Refused { code, message: message.to_owned() };
    if value("iss").as_deref() != Some(&expected.issuer) {
        return refused("sign_in_failed", "The sign-in answer came from another server");
    }
    match (value("error"), value("code")) {
        (Some(error), _) if error == "access_denied" => refused("access_denied", "You refused the request"),
        (Some(error), _) => refused("sign_in_failed", &format!("The sign-in failed: {}", sanitize::line(&error))),
        (None, Some(code)) if !code.is_empty() => Verdict::Code(code),
        _ => refused("sign_in_failed", "The sign-in answer carried no code"),
    }
}

/// A self contained page with fixed text.
fn page(status: &str, text: &str) -> String {
    let body = format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><title>HSRCPay CLI</title>\
         <body style=\"font-family:sans-serif;margin:3em\"><h1>HSRCPay CLI</h1><p>{text}</p></body></html>"
    );
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn answer(verdict: &Verdict) -> String {
    match verdict {
        Verdict::NotFound => page("404 Not Found", "Nothing here."),
        Verdict::WrongState => page("400 Bad Request", "This link does not belong to the running sign-in."),
        Verdict::Code(_) => page("200 OK", "You can close this tab and go back to the terminal."),
        Verdict::Refused { code: "access_denied", .. } => {
            page("200 OK", "You refused the request. You can close this tab.")
        }
        Verdict::Refused { .. } => page("400 Bad Request", "The sign-in failed. See the terminal."),
    }
}

/// Method and target of the request line of one connection.
async fn read_request_line(stream: &mut TcpStream) -> Option<(String, String)> {
    let mut head = Vec::new();
    let mut chunk = [0u8; 1024];
    // The whole head is read, so closing does not reset the connection under the browser.
    while !head.windows(4).any(|w| w == b"\r\n\r\n") && head.len() < REQUEST_LIMIT {
        let read = stream.read(&mut chunk).await.ok()?;
        if read == 0 {
            break;
        }
        head.extend_from_slice(&chunk[..read]);
    }
    let line = head.split(|byte| *byte == b'\r' || *byte == b'\n').next()?;
    let mut parts = std::str::from_utf8(line).ok()?.split(' ');
    Some((parts.next()?.to_owned(), parts.next()?.to_owned()))
}

async fn serve(mut stream: TcpStream, expected: Expected, done: mpsc::Sender<Verdict>) {
    let read = tokio::time::timeout(REQUEST_TIMEOUT, read_request_line(&mut stream)).await;
    let Ok(Some((method, target))) = read else { return };
    let verdict = judge(&method, &target, &expected);
    // The browser gets its page before the wait ends; a browser that left does not matter.
    let _ = stream.write_all(answer(&verdict).as_bytes()).await;
    let _ = stream.shutdown().await;
    if matches!(verdict, Verdict::Code(_) | Verdict::Refused { .. }) {
        // Only the first final answer counts.
        let _ = done.try_send(verdict);
    }
}

pub struct Loopback {
    listener: TcpListener,
    pub redirect_uri: String,
}

impl Loopback {
    pub async fn bind() -> Result<Self, CliError> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let redirect_uri = format!("http://127.0.0.1:{}/callback", listener.local_addr()?.port());
        Ok(Self { listener, redirect_uri })
    }

    /// The authorization code. Connections are served side by side: browsers open idle ones.
    pub async fn wait(self, expected: Expected, limit: Duration) -> Result<String, CliError> {
        let (done, mut verdicts) = mpsc::channel(1);
        let accept = async {
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    accepted = self.listener.accept() => {
                        let (stream, _) = accepted?;
                        connections.spawn(serve(stream, expected.clone(), done.clone()));
                    }
                    Some(verdict) = verdicts.recv() => return Ok::<_, CliError>(verdict),
                }
            }
        };
        let verdict = tokio::time::timeout(limit, accept)
            .await
            .map_err(|_| CliError::failed("sign_in_timeout", "Nobody signed in within 10 minutes"))??;
        match verdict {
            Verdict::Code(code) => Ok(code),
            Verdict::Refused { code, message } => Err(CliError::failed(code, message)),
            Verdict::NotFound | Verdict::WrongState => Err(CliError::failed("internal", "No verdict")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ISS: &str = "iss=https%3A%2F%2Fapi.example";

    fn expected() -> Expected {
        Expected { state: "s1".into(), issuer: "https://api.example".into() }
    }

    fn judged(target: &str) -> Verdict {
        judge("GET", target, &expected())
    }

    #[test]
    fn only_the_right_callback_ends_the_wait() {
        assert_eq!(judged("/favicon.ico"), Verdict::NotFound);
        assert_eq!(judge("POST", "/callback?state=s1", &expected()), Verdict::NotFound);
        assert_eq!(judged(&format!("/callback?code=c&{ISS}")), Verdict::WrongState);
        assert_eq!(judged(&format!("/callback?code=c&state=s2&{ISS}")), Verdict::WrongState);
        assert_eq!(judged(&format!("/callback?code=c&state=s1&{ISS}")), Verdict::Code("c".into()));
    }

    #[test]
    fn denial_and_a_wrong_issuer_end_it_without_a_code() {
        let code = |target: String| match judged(&target) {
            Verdict::Refused { code, .. } => code,
            other => panic!("{other:?}"),
        };
        assert_eq!(code(format!("/callback?error=access_denied&state=s1&{ISS}")), "access_denied");
        assert_eq!(code("/callback?code=c&state=s1".into()), "sign_in_failed");
        assert_eq!(code("/callback?code=c&state=s1&iss=https%3A%2F%2Fother.example".into()), "sign_in_failed");
        assert_eq!(code(format!("/callback?state=s1&{ISS}")), "sign_in_failed");
    }
}
