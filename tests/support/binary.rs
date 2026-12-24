//! Runs the real `hsrcpay` (or `hpy`) with its own config folder and checks that no output carries a secret.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tempfile::TempDir;

use super::api::{Identity, access, refresh};

/// Parts of every secret the fakes use.
const SECRETS: [&str; 4] = ["hsat_", "hsrt_", "sk_test_", "sk_example"];

pub struct Machine {
    pub dir: TempDir,
    pub api: String,
}

#[derive(Debug)]
pub struct Out {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Out {
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.stdout).unwrap_or_else(|_| panic!("no JSON on stdout: {self:?}"))
    }

    pub fn error(&self) -> Value {
        let line = self.stderr.lines().last().unwrap_or_default();
        serde_json::from_str::<Value>(line).unwrap_or_else(|_| panic!("no JSON error: {self:?}"))["error"].clone()
    }
}

/// An access or refresh token may only be named by its kind (`sk_test_...`), never whole.
pub fn assert_no_secret(text: &str) {
    for secret in SECRETS {
        let leaked = text.match_indices(secret).any(|(at, _)| !text[at + secret.len()..].starts_with("..."));
        assert!(!leaked, "a secret in the output: {text}");
    }
}

impl Machine {
    pub fn new(api: &str) -> Self {
        Self { dir: tempfile::tempdir().unwrap(), api: api.to_owned() }
    }

    pub fn command(&self, args: &[&str]) -> Command {
        self.command_of(env!("CARGO_BIN_EXE_hsrcpay"), args)
    }

    pub fn command_of(&self, program: &str, args: &[&str]) -> Command {
        let mut command = Command::new(program);
        command.args(args);
        for name in ["HSRCPAY_API_KEY", "HSRCPAY_ACCOUNT", "HSRCPAY_WEBHOOK_SECRET", "COMPLETE"] {
            command.env_remove(name);
        }
        for name in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"] {
            command.env_remove(name);
        }
        command.env("HSRCPAY_API_URL", &self.api).env("HSRCPAY_CONFIG_DIR", self.dir.path());
        command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        command
    }

    pub fn finish(child: Child) -> Out {
        let output = child.wait_with_output().unwrap();
        let out = Out {
            code: output.status.code().unwrap(),
            stdout: String::from_utf8(output.stdout).unwrap(),
            stderr: String::from_utf8(output.stderr).unwrap(),
        };
        assert_no_secret(&out.stdout);
        assert_no_secret(&out.stderr);
        out
    }

    pub fn run(&self, args: &[&str]) -> Out {
        Self::finish(self.command(args).spawn().unwrap())
    }

    pub fn run_with(&self, args: &[&str], env: &[(&str, &str)]) -> Out {
        let mut command = self.command(args);
        command.envs(env.iter().copied());
        Self::finish(command.spawn().unwrap())
    }

    pub fn config(&self) -> Value {
        let text = std::fs::read_to_string(self.dir.path().join("config.json")).unwrap_or_else(|_| "{}".into());
        assert_no_secret(&text);
        serde_json::from_str(&text).unwrap()
    }

    pub fn origin_config(&self) -> Value {
        self.config()["origins"][&self.api].clone()
    }

    pub fn saved_login(&self) -> Value {
        let text = std::fs::read_to_string(self.dir.path().join("credentials.json")).unwrap_or_else(|_| "{}".into());
        serde_json::from_str::<Value>(&text).unwrap()[&self.api].clone()
    }

    /// The files a sign-in with `--insecure-storage` leaves behind, with pair 1 of `identity`.
    pub fn signed_in(&self, identity: &Identity, lives_for: i64, account: Option<&str>) {
        identity.issue();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
        let expires_at = now.saturating_add_signed(lives_for);
        let login = json!({ "access_token": access(1), "refresh_token": refresh(1),
                            "expires_at": expires_at, "connection_id": "con_1" });
        let config = json!({ "origins": { &self.api: { "store": "file", "account": account } } });
        let write = |name: &str, value: Value| std::fs::write(self.dir.path().join(name), value.to_string()).unwrap();
        write("credentials.json", json!({ &self.api: login }));
        write("config.json", config);
    }

    /// Starts `login` and returns it with the link it printed.
    pub fn start_login(&self) -> Login {
        let mut child = self.command(&["login", "--no-browser", "--insecure-storage"]).spawn().unwrap();
        let mut stderr = BufReader::new(child.stderr.take().unwrap());
        let mut read = String::new();
        let link = loop {
            let mut line = String::new();
            assert_ne!(stderr.read_line(&mut line).unwrap(), 0, "login ended without a link: {read}");
            read.push_str(&line);
            if line.starts_with("http") {
                break reqwest::Url::parse(line.trim()).unwrap();
            }
        };
        Login { child, stderr, read, link }
    }
}

pub struct Login {
    child: Child,
    stderr: BufReader<std::process::ChildStderr>,
    read: String,
    pub link: reqwest::Url,
}

impl Login {
    pub fn param(&self, name: &str) -> String {
        self.link.query_pairs().find(|(key, _)| key == name).unwrap().1.into_owned()
    }

    /// What the browser does when the dashboard sends it back. Returns status line and page.
    pub fn callback(&self, path: &str, query: &[(&str, &str)]) -> String {
        let redirect = reqwest::Url::parse(&self.param("redirect_uri")).unwrap();
        let mut url = redirect.join(path).unwrap();
        url.query_pairs_mut().extend_pairs(query);
        let mut stream = TcpStream::connect(("127.0.0.1", redirect.port().unwrap())).unwrap();
        let target = format!("{}?{}", url.path(), url.query().unwrap_or_default());
        write!(stream, "GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    }

    pub fn finish(mut self) -> Out {
        self.stderr.read_to_string(&mut self.read).unwrap();
        let mut out = Machine::finish(self.child);
        assert_no_secret(&self.read);
        out.stderr = self.read;
        out
    }
}
