//! A small HTTP server that answers like the API and records what it got.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

#[derive(Clone, Debug)]
pub struct Got {
    pub method: String,
    /// Path with query.
    pub target: String,
    /// Names in lower case.
    pub headers: HashMap<String, String>,
    pub body: String,
}

impl Got {
    pub fn path(&self) -> &str {
        self.target.split('?').next().unwrap()
    }

    pub fn bearer(&self) -> Option<&str> {
        self.headers.get("authorization")?.strip_prefix("Bearer ")
    }

    pub fn form(&self) -> HashMap<String, String> {
        let url = reqwest::Url::parse(&format!("http://x/?{}", self.body)).unwrap();
        url.query_pairs().into_owned().collect()
    }
}

pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Reply {
    pub fn json(status: u16, body: Value) -> Self {
        Self { status, headers: Vec::new(), body: body.to_string() }
    }

    pub fn ok(data: Value) -> Self {
        Self::json(200, json!({ "success": true, "message": "success", "data": data }))
    }

    pub fn error(status: u16, code: &str, details: Value) -> Self {
        let error = json!({ "type": "api_error", "code": code, "message": "Refused by the fake", "details": details });
        Self::json(status, json!({ "success": false, "message": "Refused by the fake", "error": error }))
    }
}

type Handler = Box<dyn Fn(&Got) -> Reply + Send + Sync>;

pub struct FakeApi {
    pub url: String,
    got: Arc<Mutex<Vec<Got>>>,
}

impl FakeApi {
    /// Serves `handler(request, origin)`, one thread per connection.
    pub fn start(handler: impl Fn(&Got, &str) -> Reply + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let got = Arc::new(Mutex::new(Vec::new()));
        let (log, origin) = (got.clone(), url.clone());
        let handler: Arc<Handler> = Arc::new(Box::new(move |request| handler(request, &origin)));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (log, handler) = (log.clone(), handler.clone());
                std::thread::spawn(move || serve(stream, &log, &handler));
            }
        });
        Self { url, got }
    }

    pub fn requests(&self) -> Vec<Got> {
        self.got.lock().unwrap().clone()
    }

    pub fn requests_to(&self, path: &str) -> Vec<Got> {
        self.requests().into_iter().filter(|r| r.path() == path).collect()
    }
}

fn serve(stream: TcpStream, log: &Mutex<Vec<Got>>, handler: &Handler) {
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let mut parts = line.split(' ');
    let (method, target) = (parts.next().unwrap().to_owned(), parts.next().unwrap().to_owned());
    let mut headers = HashMap::new();
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).unwrap();
        let Some((name, value)) = header.trim_end().split_once(':') else { break };
        headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
    }
    let length: usize = headers.get("content-length").map_or(0, |v| v.parse().unwrap());
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    let got = Got { method, target, headers, body: String::from_utf8(body).unwrap() };
    log.lock().unwrap().push(got.clone());

    let reply = handler(&got);
    let extra: String = reply.headers.iter().map(|(name, value)| format!("{name}: {value}\r\n")).collect();
    let typed = reply.headers.iter().any(|(name, _)| name.eq_ignore_ascii_case("content-type"));
    let kind = if typed { "" } else { "Content-Type: application/json\r\n" };
    let answer = format!(
        "HTTP/1.1 {} X\r\n{kind}Content-Length: {}\r\nConnection: close\r\n{extra}\r\n{}",
        reply.status,
        reply.body.len(),
        reply.body
    );
    // A client that left is not the fake's problem.
    let _ = reader.into_inner().write_all(answer.as_bytes());
}

/// The OAuth server and the accounts of one person. A refresh token works once, like the real one.
#[derive(Default)]
pub struct Identity {
    pub state: Mutex<IdentityState>,
}

#[derive(Default)]
pub struct IdentityState {
    /// Token pairs handed out so far; pair `n` is `access(n)` and `refresh(n)`.
    pub issued: u32,
    /// The access token that is accepted.
    pub valid_access: Option<String>,
    pub valid_refresh: Option<String>,
    pub refreshes: u32,
    pub refresh_delay: Duration,
    pub revoked: Vec<String>,
    pub accounts: Vec<Value>,
}

pub fn access(n: u32) -> String {
    format!("hsat_example_{n}")
}

pub fn refresh(n: u32) -> String {
    format!("hsrt_example_{n}")
}

pub fn live(id: &str, name: &str) -> Value {
    json!({ "id": id, "name": name, "prod_account_id": null, "created_at": "2026-01-01T00:00:00Z" })
}

pub fn sandbox(id: &str, of: &str, created_at: &str) -> Value {
    json!({ "id": id, "name": format!("{of} sandbox"), "prod_account_id": of, "created_at": created_at })
}

impl Identity {
    pub fn with_accounts(accounts: Vec<Value>) -> Arc<Self> {
        let identity = Self::default();
        identity.state.lock().unwrap().accounts = accounts;
        Arc::new(identity)
    }

    /// Makes pair `issued + 1` the valid one and answers it like the token endpoint.
    pub fn issue(&self) -> Reply {
        let mut state = self.state.lock().unwrap();
        state.issued += 1;
        let n = state.issued;
        state.valid_access = Some(access(n));
        state.valid_refresh = Some(refresh(n));
        Reply::json(
            200,
            json!({ "access_token": access(n), "token_type": "Bearer", "expires_in": 900,
                    "refresh_token": refresh(n), "connection_id": format!("con_{n}") }),
        )
    }

    pub fn handle(&self, got: &Got, origin: &str) -> Reply {
        match got.path() {
            "/.well-known/oauth-authorization-server" => Reply::json(
                200,
                json!({ "issuer": origin, "authorization_endpoint": format!("{origin}/oauth/authorize"),
                        "token_endpoint": format!("{origin}/v1/oauth/token"),
                        "code_challenge_methods_supported": ["S256"] }),
            ),
            "/v1/oauth/token" => {
                let form = got.form();
                if form["grant_type"] == "refresh_token" {
                    let delay = self.state.lock().unwrap().refresh_delay;
                    std::thread::sleep(delay);
                    let mut state = self.state.lock().unwrap();
                    state.refreshes += 1;
                    if state.valid_refresh.as_deref() != Some(&form["refresh_token"]) {
                        state.valid_access = None;
                        state.valid_refresh = None;
                        return Reply::json(400, json!({ "error": "invalid_grant" }));
                    }
                }
                self.issue()
            }
            "/v1/oauth/revoke" => {
                self.state.lock().unwrap().revoked.push(got.form()["token"].clone());
                Reply::json(200, json!({}))
            }
            path => {
                let state = self.state.lock().unwrap();
                if got.bearer().is_none() || got.bearer() != state.valid_access.as_deref() {
                    return Reply::error(401, "unauthorized", Value::Null);
                }
                match path.strip_prefix("/v1/accounts") {
                    Some("") => Reply::ok(state.accounts.clone().into()),
                    Some(rest) => {
                        let account = state.accounts.iter().find(|a| a["id"] == rest[1..]);
                        account.map_or(Reply::error(404, "not_found", Value::Null), |a| Reply::ok(a.clone()))
                    }
                    None => Reply::error(404, "not_found", Value::Null),
                }
            }
        }
    }

    pub fn serve(self: &Arc<Self>) -> FakeApi {
        let identity = self.clone();
        FakeApi::start(move |got, origin| identity.handle(got, origin))
    }
}
