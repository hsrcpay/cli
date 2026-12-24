//! `webhooks listen` with the real binary: a fake event stream in, a fake app out.
#![allow(clippy::unwrap_used)]

mod support;

use std::io::{BufRead, BufReader};
use std::process::Child;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aws_lc_rs::hmac::{HMAC_SHA256, Key, sign};
use serde_json::{Value, json};
use support::api::{FakeApi, Got, Identity, Reply, access, live, sandbox};
use support::binary::{Machine, Out};

const KEY: (&str, &str) = ("HSRCPAY_API_KEY", "sk_test_example");
const PATH: &str = "/v1/webhooks/events";
/// Long enough for a loaded machine.
const PATIENCE: Duration = Duration::from_secs(20);

fn frame(name: &str, data: &Value) -> String {
    format!("event: {name}\ndata: {data}\n\n")
}

fn body(id: &str) -> String {
    format!(r#"{{"id":"{id}", "amount": 500,"name":"é"}}"#)
}

fn webhook(id: &str) -> String {
    frame("webhook", &json!({ "id": id, "type": "payment.succeeded", "body": body(id) }))
}

/// One connection: ready, the frames, then the server closes. `retry` is the pause it asks for.
fn stream(retry: u32, frames: &str) -> Reply {
    let body = format!("retry: {retry}\n{}{frames}", frame("ready", &json!({})));
    let headers = vec![("Content-Type".to_owned(), "text/event-stream".to_owned())];
    Reply { status: 200, headers, body }
}

/// Nothing more, and no reconnect during the test.
fn quiet() -> Reply {
    stream(30_000, "")
}

/// A stream that gives `script[n]` to its n-th connection, then stays quiet.
fn events(script: Vec<String>) -> FakeApi {
    let connections = AtomicUsize::new(0);
    FakeApi::start(move |_, _| {
        let n = connections.fetch_add(1, Ordering::SeqCst);
        script.get(n).map_or_else(quiet, |frames| stream(100, frames))
    })
}

fn app(handler: impl Fn(&Got) -> u16 + Send + Sync + 'static) -> FakeApi {
    FakeApi::start(move |got, _| Reply::json(handler(got), json!({})))
}

struct Listener {
    child: Child,
    lines: Receiver<String>,
    notes: Arc<Mutex<String>>,
    readers: Vec<std::thread::JoinHandle<()>>,
}

impl Listener {
    fn start(machine: &Machine, args: &[&str], env: &[(&str, &str)]) -> Self {
        let mut command = machine.command(&[&["webhooks", "listen"], args].concat());
        let mut child = command.envs(env.iter().copied()).spawn().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let mut stderr = BufReader::new(child.stderr.take().unwrap());
        let (send, lines) = channel();
        let notes = Arc::new(Mutex::new(String::new()));
        let written = notes.clone();
        let readers = vec![
            std::thread::spawn(move || stdout.lines().map_while(Result::ok).for_each(|l| drop(send.send(l)))),
            std::thread::spawn(move || {
                let mut line = String::new();
                while stderr.read_line(&mut line).unwrap_or(0) > 0 {
                    written.lock().unwrap().push_str(&line);
                    line.clear();
                }
            }),
        ];
        Self { child, lines, notes, readers }
    }

    fn line(&self) -> String {
        self.lines.recv_timeout(PATIENCE).unwrap_or_else(|_| panic!("no line; stderr: {}", self.notes()))
    }

    fn notes(&self) -> String {
        self.notes.lock().unwrap().clone()
    }

    fn wait_for_note(&self, part: &str) {
        for _ in 0..2000 {
            if self.notes().contains(part) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("`{part}` was not said: {}", self.notes());
    }

    /// Ctrl-C.
    #[cfg(unix)]
    fn interrupt(&self) {
        let kill = std::process::Command::new("kill").args(["-INT", &self.child.id().to_string()]).status();
        assert!(kill.unwrap().success());
    }

    /// The signing secret said at start.
    fn secret(&self) -> String {
        self.wait_for_note("Webhook signing secret: ");
        self.wait_for_note("in your app");
        let notes = self.notes();
        let after = notes.split_once("Webhook signing secret: ").unwrap().1;
        after.lines().next().unwrap().to_owned()
    }

    fn stop(mut self) -> String {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        self.readers.drain(..).for_each(|reader| reader.join().unwrap());
        self.notes()
    }

    /// For a command that ends by itself.
    fn ended(mut self) -> Out {
        let code = self.child.wait().unwrap().code().unwrap();
        self.readers.drain(..).for_each(|reader| reader.join().unwrap());
        let stdout = self.lines.try_iter().collect::<Vec<_>>().join("\n");
        Out { code, stdout, stderr: self.notes() }
    }
}

fn hex_hmac(secret: &str, text: &str) -> String {
    let key = Key::new(HMAC_SHA256, secret.as_bytes());
    sign(&key, text.as_bytes()).as_ref().iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Checks a delivery the way a receiver does.
fn verify(got: &Got, secret: &str) {
    assert_eq!(got.method, "POST");
    assert_eq!(got.headers["content-type"], "application/json");
    let (time, v1) = got.headers["hsrcpay-signature"].split_once(",v1=").unwrap();
    let time = time.strip_prefix("t=").unwrap();
    assert!(time.parse::<u64>().unwrap() > 1_700_000_000);
    assert_eq!(v1, hex_hmac(secret, &format!("{time}.{}", got.body)));
    assert_eq!(got.headers["x-hsrcpay-signature"], format!("sha256={}", hex_hmac(secret, &got.body)));
}

#[test]
fn events_arrive_signed_and_in_order_across_reconnects() {
    let identity = Identity::with_accounts(vec![live("ac_1", "Shop"), sandbox("ac_test_1", "ac_1", "2026-01-01")]);
    let served = identity.clone();
    let connections = AtomicUsize::new(0);
    let api = FakeApi::start(move |got, origin| {
        if got.path() != PATH {
            return served.handle(got, origin);
        }
        match connections.fetch_add(1, Ordering::SeqCst) {
            0 => {
                let noise = [frame("heartbeat", &json!({})), frame("news", &json!("?")), ": hi\n\n".to_owned()];
                stream(100, &format!("{}{}{}", noise.concat(), webhook("evt_1"), webhook("evt_2")))
            }
            1 => stream(100, &webhook("evt_3")),
            _ => quiet(),
        }
    });
    let receiver = app(|_| 200);
    let machine = Machine::new(&api.url);
    machine.signed_in(&identity, 600, Some("ac_1"));

    let target = format!("{}/hooks", receiver.url.strip_prefix("http://").unwrap());
    let args = ["--forward-to", &target, "--events", "payment.succeeded,refund.created"];
    let listener = Listener::start(&machine, &args, &[]);
    for id in ["evt_1", "evt_2", "evt_3"] {
        let line = listener.line();
        assert!(line.contains(&format!("payment.succeeded  {id}  -> 200 (")), "{line}");
    }
    let secret = listener.secret();
    assert!(secret.starts_with("whsec_") && secret.len() > 40, "{secret}");
    let notes = listener.stop();
    assert_eq!(notes.matches(&secret).count(), 1, "{notes}");
    assert_eq!(notes.matches("Ready. Forwarding sandbox events of account ac_test_1 to ").count(), 1, "{notes}");
    assert!(!notes.contains("No event stream") && !notes.contains("not this computer"), "{notes}");

    let got = receiver.requests();
    assert_eq!(got.iter().map(|g| g.body.clone()).collect::<Vec<_>>(), [body("evt_1"), body("evt_2"), body("evt_3")]);
    for delivery in &got {
        assert_eq!(delivery.target, "/hooks");
        verify(delivery, &secret);
    }
    let asked = api.requests_to(PATH);
    assert!(asked.len() >= 2);
    assert_eq!(asked[0].target, format!("{PATH}?account_id=ac_test_1&events=payment.succeeded%2Crefund.created"));

    // The next run signs with the same secret.
    let again = Listener::start(&machine, &["--forward-to", &target], &[]);
    assert_eq!(again.secret(), secret);
    again.stop();
}

#[test]
fn a_401_is_answered_by_a_refresh() {
    let identity = Identity::with_accounts(vec![live("ac_1", "Shop")]);
    let served = identity.clone();
    let api = FakeApi::start(move |got, origin| {
        if got.path() != PATH {
            return served.handle(got, origin);
        }
        if got.bearer() != served.state.lock().unwrap().valid_access.as_deref() {
            return Reply::error(401, "unauthorized", Value::Null);
        }
        quiet()
    });
    let machine = Machine::new(&api.url);
    machine.signed_in(&identity, 600, Some("ac_1"));
    identity.state.lock().unwrap().valid_access = None;

    let listener = Listener::start(&machine, &["--live", "--forward-to", "1"], &[]);
    listener.wait_for_note("Ready. Forwarding live events of account ac_1 to http://localhost:1/");
    listener.stop();
    assert_eq!(identity.state.lock().unwrap().refreshes, 1);
    assert_eq!(api.requests_to(PATH).last().unwrap().bearer(), Some(access(2).as_str()));
}

#[test]
fn a_missing_permission_ends_with_exit_3() {
    let api = FakeApi::start(|_, origin| {
        let details = json!({ "upgrade_url": format!("{origin}/upgrade"), "missing": ["webhook.read"] });
        Reply::error(403, "permission_required", details)
    });
    let machine = Machine::new(&api.url);
    let out = Listener::start(&machine, &["--forward-to", "1", "-o", "json"], &[KEY]).ended();
    assert_eq!(out.code, 3, "{out:?}");
    let error = out.error();
    assert_eq!((&error["code"], &error["missing"]), (&json!("permission_required"), &json!(["webhook.read"])));
    assert_eq!(api.requests().len(), 1);
    assert!(!out.stderr.contains("whsec_"), "the secret is not said before the stream opened: {out:?}");
}

#[test]
fn a_refusal_ends_the_command_and_bad_arguments_send_nothing() {
    let api = FakeApi::start(|_, _| Reply::error(400, "invalid_event", Value::Null));
    let machine = Machine::new(&api.url);
    let out = Listener::start(&machine, &["--forward-to", "1", "--events", "nope"], &[KEY]).ended();
    assert_eq!(out.code, 1, "{out:?}");
    assert!(out.stderr.contains("Refused by the fake (HTTP 400, invalid_event)"), "{out:?}");
    assert_eq!(api.requests()[0].target, format!("{PATH}?events=nope"));

    for args in [vec!["--forward-to", "ftp://x"], vec![], vec!["--forward-to", "1", "--events", ""]] {
        assert_eq!(Listener::start(&machine, &args, &[KEY]).ended().code, 2, "{args:?}");
    }
    assert_eq!(api.requests().len(), 1);
}

#[test]
fn an_api_without_the_stream_says_so() {
    let api = FakeApi::start(|_, _| Reply::error(404, "not_found", Value::Null));
    let machine = Machine::new(&api.url);
    let out = Listener::start(&machine, &["--forward-to", "1"], &[KEY]).ended();
    assert_eq!(out.code, 1, "{out:?}");
    assert!(out.stderr.contains("This API does not offer the webhook event stream yet."), "{out:?}");
    assert_eq!(api.requests().len(), 1);
}

#[test]
fn an_answer_of_another_type_is_no_stream() {
    let connections = AtomicUsize::new(0);
    let api = FakeApi::start(move |_, _| match connections.fetch_add(1, Ordering::SeqCst) {
        0 => Reply::ok(json!({})),
        1 => stream(100, &webhook("evt_1")),
        _ => quiet(),
    });
    let receiver = app(|_| 200);
    let machine = Machine::new(&api.url);
    let listener = Listener::start(&machine, &["--forward-to", &receiver.url], &[KEY]);
    assert!(listener.line().contains("evt_1  -> 200"));
    let notes = listener.stop();
    assert!(notes.contains("No event stream: the answer is not an event stream. Trying again in"), "{notes}");
    // Lost before it was ever ready is not a reconnection.
    assert!(!notes.contains("Connected again"), "{notes}");
    assert!(notes.contains("events of the account of your API key to "), "{notes}");
    assert_eq!(api.requests()[0].headers["accept"], "text/event-stream");
}

#[test]
fn a_target_that_is_down_refuses_or_redirects_is_only_reported() {
    // Nothing listens there, and no test can take it.
    let port = "1";
    let api = events(vec![webhook("evt_1")]);
    let machine = Machine::new(&api.url);
    let env = [KEY, ("HSRCPAY_WEBHOOK_SECRET", "whsec_example")];
    let listener = Listener::start(&machine, &["--forward-to", port, "-o", "json"], &env);
    let line: Value = serde_json::from_str(&listener.line()).unwrap();
    assert_eq!((&line["event_id"], &line["type"]), (&json!("evt_1"), &json!("payment.succeeded")));
    assert_eq!(line["status"], Value::Null);
    assert!(line["error"].is_string() && line["duration_ms"].is_u64(), "{line}");
    let notes = listener.stop();
    assert!(notes.contains("Events are signed with HSRCPAY_WEBHOOK_SECRET."), "{notes}");
    assert!(!notes.contains("whsec_example"), "{notes}");

    let api = events(vec![format!("{}{}", webhook("evt_1"), webhook("evt_2"))]);
    let elsewhere = app(|_| 200);
    let location = elsewhere.url.clone();
    let receiver = FakeApi::start(move |got, _| {
        let mut reply = Reply::json(if got.body.contains("evt_1") { 307 } else { 500 }, json!({}));
        reply.headers.push(("Location".into(), location.clone()));
        reply
    });
    let machine = Machine::new(&api.url);
    let listener = Listener::start(&machine, &["--forward-to", &receiver.url], &env);
    assert!(listener.line().contains("evt_1  -> 307 ("));
    assert!(listener.line().contains("evt_2  -> 500 ("));
    listener.stop();
    // Each event was sent once: no retry, and the redirect was not followed.
    assert_eq!(receiver.requests().len(), 2);
    assert!(elsewhere.requests().is_empty());
    verify(&receiver.requests()[0], "whsec_example");
}

#[test]
fn a_slow_target_does_not_stop_the_reading() {
    let api = Arc::new(events(vec![format!("{}{}", webhook("evt_1"), webhook("evt_2")), webhook("evt_3")]));
    let watched = api.clone();
    let receiver = app(move |got| {
        if got.body.contains("evt_1") {
            // Answers only once the stream was opened again, which needs the first connection read to its end.
            for _ in 0..1000 {
                if watched.requests().len() >= 3 {
                    return 200;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            return 503;
        }
        200
    });
    let machine = Machine::new(&api.url);
    let listener = Listener::start(&machine, &["--forward-to", &receiver.url], &[KEY]);
    for id in ["evt_1", "evt_2", "evt_3"] {
        let line = listener.line();
        assert!(line.contains(&format!("{id}  -> 200 (")), "{line}");
    }
    listener.stop();
}

#[test]
fn a_server_error_is_tried_again_after_a_pause() {
    let connections = AtomicUsize::new(0);
    let api = FakeApi::start(move |_, _| match connections.fetch_add(1, Ordering::SeqCst) {
        0 => Reply::error(500, "internal_error", Value::Null),
        1 => Reply { body: String::new(), ..stream(100, "") },
        2 => stream(100, &webhook("evt_1")),
        _ => quiet(),
    });
    let receiver = app(|_| 200);
    let machine = Machine::new(&api.url);
    let listener = Listener::start(&machine, &["--forward-to", &receiver.url], &[KEY]);
    assert!(listener.line().contains("evt_1  -> 200"));
    let notes = listener.stop();
    assert!(notes.contains("No event stream: Refused by the fake (HTTP 500, internal_error). Trying"), "{notes}");
    assert!(notes.contains("No event stream: the stream ended before it was ready. Trying again in"), "{notes}");
    assert!(notes.contains("It is new on every run"), "{notes}");
}

#[cfg(unix)]
#[test]
fn ctrl_c_finishes_the_running_forward_and_exits_0() {
    let api = events(vec![format!("{}{}", webhook("evt_1"), webhook("evt_2"))]);
    let receiver = app(|_| {
        std::thread::sleep(Duration::from_secs(2));
        200
    });
    let machine = Machine::new(&api.url);
    let listener = Listener::start(&machine, &["--forward-to", &receiver.url], &[KEY]);
    for _ in 0..2000 {
        if !receiver.requests().is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    listener.interrupt();
    let out = listener.ended();
    assert_eq!(out.code, 0, "{out:?}");
    assert!(out.stdout.contains("evt_1  -> 200 (") && !out.stdout.contains("evt_2"), "{out:?}");
    assert!(out.stderr.contains("1 waiting event was not forwarded."), "{out:?}");
    assert_eq!(receiver.requests().len(), 1);
}

#[cfg(unix)]
#[test]
fn a_second_ctrl_c_stops_at_once() {
    let api = events(vec![format!("{}{}", webhook("evt_1"), webhook("evt_2"))]);
    let receiver = app(|_| {
        std::thread::sleep(PATIENCE * 3);
        200
    });
    let machine = Machine::new(&api.url);
    let listener = Listener::start(&machine, &["--forward-to", &receiver.url], &[KEY]);
    for _ in 0..2000 {
        if !receiver.requests().is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    listener.interrupt();
    listener.wait_for_note("Stopping after the running forward; press Ctrl-C again to stop now.");
    listener.interrupt();
    let out = listener.ended();
    assert_eq!(out.code, 0, "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert!(out.stderr.contains("1 waiting event was not forwarded."), "{out:?}");
}
