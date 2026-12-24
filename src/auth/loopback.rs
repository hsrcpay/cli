//! The one time HTTP server on 127.0.0.1 the browser comes back to (RFC 8252).

use std::time::Duration;

use reqwest::Url;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

use crate::error::CliError;
use crate::output::sanitize;
use crate::secret::Secret;

pub const WAIT: Duration = Duration::from_secs(10 * 60);
const REQUEST_LIMIT: usize = 8 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Connections served at once; more wait in the backlog of the system.
const MAX_CONNECTIONS: usize = 32;
/// Pause after a connection could not be accepted, so that a lasting cause does not spin.
const ACCEPT_PAUSE: Duration = Duration::from_millis(100);

/// What the callback must carry.
#[derive(Clone)]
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
    /// The callback of this sign-in: ends the wait.
    Done(Outcome),
}

/// How the sign-in ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Code(Secret),
    Refused { code: &'static str, message: String },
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
    let refused = |code, message: &str| Verdict::Done(Outcome::Refused { code, message: message.to_owned() });
    if value("iss").as_deref() != Some(&expected.issuer) {
        return refused("sign_in_failed", "The sign-in answer came from another server");
    }
    match (value("error"), value("code")) {
        (Some(error), _) if error == "access_denied" => refused("access_denied", "You refused the request"),
        (Some(error), _) => refused("sign_in_failed", &format!("The sign-in failed: {}", sanitize::line(&error))),
        (None, Some(code)) if !code.is_empty() => Verdict::Done(Outcome::Code(Secret::new(code))),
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
        Verdict::Done(Outcome::Code(_)) => page("200 OK", "You can close this tab and go back to the terminal."),
        Verdict::Done(Outcome::Refused { code: "access_denied", .. }) => {
            page("200 OK", "You refused the request. You can close this tab.")
        }
        Verdict::Done(Outcome::Refused { .. }) => page("400 Bad Request", "The sign-in failed. See the terminal."),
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

async fn serve(mut stream: TcpStream, expected: Expected, done: mpsc::Sender<Outcome>) {
    let Some((method, target)) = read_request_line(&mut stream).await else { return };
    let verdict = judge(&method, &target, &expected);
    // The browser gets its page before the wait ends; a browser that left does not matter.
    let _ = stream.write_all(answer(&verdict).as_bytes()).await;
    let _ = stream.shutdown().await;
    if let Verdict::Done(outcome) = verdict {
        // Only the first final answer counts.
        let _ = done.try_send(outcome);
    }
}

pub struct Loopback {
    listener: TcpListener,
    pub redirect_uri: String,
    /// How long one connection gets, reading and writing.
    request_timeout: Duration,
}

impl Loopback {
    pub async fn bind() -> Result<Self, CliError> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let redirect_uri = format!("http://127.0.0.1:{}/callback", listener.local_addr()?.port());
        Ok(Self { listener, redirect_uri, request_timeout: REQUEST_TIMEOUT })
    }

    /// The authorization code. Connections are served side by side: browsers open idle ones.
    pub async fn wait(self, expected: Expected) -> Result<Secret, CliError> {
        let (done, mut outcomes) = mpsc::channel(1);
        let accept = async {
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    accepted = self.listener.accept(), if connections.len() < MAX_CONNECTIONS => match accepted {
                        Ok((stream, _)) => {
                            let served = serve(stream, expected.clone(), done.clone());
                            connections.spawn(tokio::time::timeout(self.request_timeout, served));
                        }
                        // A client that left, or no free descriptor, does not end the sign-in.
                        Err(_) => tokio::time::sleep(ACCEPT_PAUSE).await,
                    },
                    Some(_) = connections.join_next() => {}
                    Some(outcome) = outcomes.recv() => return outcome,
                }
            }
        };
        let outcome = tokio::time::timeout(WAIT, accept)
            .await
            .map_err(|_| CliError::failed("sign_in_timeout", "Nobody signed in within 10 minutes"))?;
        match outcome {
            Outcome::Code(code) => Ok(code),
            Outcome::Refused { code, message } => Err(CliError::failed(code, message)),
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
        let done = Verdict::Done(Outcome::Code(Secret::new("code_example")));
        let judged_right = judged(&format!("/callback?code=code_example&state=s1&{ISS}"));
        assert_eq!(judged_right, done);
        assert!(!format!("{judged_right:?}").contains("code_example"));
    }

    #[test]
    fn denial_and_a_wrong_issuer_end_it_without_a_code() {
        let code = |target: String| match judged(&target) {
            Verdict::Done(Outcome::Refused { code, .. }) => code,
            other => panic!("{other:?}"),
        };
        assert_eq!(code(format!("/callback?error=access_denied&state=s1&{ISS}")), "access_denied");
        assert_eq!(code("/callback?code=c&state=s1".into()), "sign_in_failed");
        assert_eq!(code("/callback?code=c&state=s1&iss=https%3A%2F%2Fother.example".into()), "sign_in_failed");
        assert_eq!(code(format!("/callback?state=s1&{ISS}")), "sign_in_failed");
    }

    /// Sends `bytes` and returns what comes back; a server that closes early is fine.
    async fn send(address: std::net::SocketAddr, bytes: &[u8]) -> String {
        let mut stream = TcpStream::connect(address).await.unwrap();
        let _ = stream.write_all(bytes).await;
        let mut answer = Vec::new();
        let _ = stream.read_to_end(&mut answer).await;
        String::from_utf8_lossy(&answer).into_owned()
    }

    #[tokio::test]
    async fn junk_and_idle_connections_do_not_end_or_block_the_wait() {
        let mut loopback = Loopback::bind().await.unwrap();
        loopback.request_timeout = Duration::from_millis(200);
        let address = loopback.listener.local_addr().unwrap();
        let client = async {
            let mut idle = Vec::new();
            for _ in 0..40 {
                idle.push(TcpStream::connect(address).await.unwrap());
            }
            send(address, b"\xff\xfe\x00 /\x80\r\n\r\n").await;
            let large = format!("GET /x HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(20 * 1024));
            send(address, large.as_bytes()).await;
            let callback = format!("GET /callback?code=code_example&state=s1&{ISS} HTTP/1.1\r\n\r\n");
            let page = send(address, callback.as_bytes()).await;
            (idle, page)
        };
        let both = async { tokio::join!(loopback.wait(expected()), client) };
        let (code, (_idle, page)) = tokio::time::timeout(Duration::from_secs(8), both).await.unwrap();
        assert_eq!(code.unwrap(), Secret::new("code_example"));
        assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    }
}
