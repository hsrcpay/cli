//! `listen::listen` with a played person and clock: waiting for a person and hours of reconnects.
#![allow(clippy::unwrap_used)]

mod support;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use hsrcpay_cli::clock::Clock;
use hsrcpay_cli::context::Context;
use hsrcpay_cli::env::Env;
use hsrcpay_cli::global_args::GlobalArgs;
use hsrcpay_cli::listen::listen;
use hsrcpay_cli::secret::Secret;
use serde_json::{Value, json};
use support::api::{FakeApi, Got, Identity, Reply, access, live, refresh};
use support::person::{FastClock, Person};
use tempfile::TempDir;

const PATH: &str = "/v1/webhooks/events";

/// One connection: ready, an event when there is one, then the server closes.
fn stream(event: Option<&str>) -> Reply {
    let mut body = "event: ready\ndata: {}\n\n".to_owned();
    if let Some(id) = event {
        let data = json!({ "id": id, "type": "payment.succeeded", "body": id });
        body.push_str(&format!("event: webhook\ndata: {data}\n\n"));
    }
    let headers = vec![("Content-Type".to_owned(), "text/event-stream".to_owned())];
    Reply { status: 200, headers, body }
}

/// Keeps the listener waiting, so that it does not reconnect in a tight loop for the rest of the test.
fn silent() -> Reply {
    std::thread::sleep(Duration::from_secs(60));
    stream(None)
}

/// Answers the n-th opening of the stream with `answer(n)`.
fn scripted(answer: impl Fn(usize, &str) -> Reply + Send + Sync + 'static) -> FakeApi {
    let openings = AtomicUsize::new(0);
    FakeApi::start(move |_, origin| answer(openings.fetch_add(1, Ordering::SeqCst), origin))
}

fn app() -> FakeApi {
    FakeApi::start(|_, _| Reply::json(200, json!({})))
}

fn with_key(api: &FakeApi, dir: &TempDir, person: &Arc<Person>, clock: &Arc<FastClock>) -> Context {
    let env = Env {
        api_key: Some(Secret::new("sk_test_example")),
        api_url: Some(api.url.clone()),
        config_dir: Some(dir.path().to_owned()),
        ..Env::default()
    };
    let global = GlobalArgs { no_browser: true, ..GlobalArgs::default() };
    Context::new(global, env, person.clone(), clock.clone())
}

/// Listens until `receiver` got `events` events, and gives their bodies.
async fn run_until(ctx: &Context, receiver: &FakeApi, events: usize) -> Vec<String> {
    let arrived = async {
        while receiver.requests().len() < events {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::select! {
        ended = listen(ctx, &receiver.url, &[]) => panic!("listening ended: {ended:?}"),
        () = arrived => {}
        () = tokio::time::sleep(Duration::from_secs(30)) => panic!("no event arrived"),
    }
    receiver.requests().into_iter().map(|got: Got| got.body).collect()
}

async fn waits_for_a_person(refusal: fn(&str) -> Reply) {
    let api = scripted(move |n, origin| match n {
        0 => stream(None),
        1 | 2 => refusal(origin),
        3 => stream(Some("evt_1")),
        _ => silent(),
    });
    let (receiver, dir) = (app(), tempfile::tempdir().unwrap());
    let person = Person::answering("");
    let ctx = with_key(&api, &dir, &person, &FastClock::new());
    assert_eq!(run_until(&ctx, &receiver, 1).await, ["evt_1"]);
    let heard = person.heard();
    assert_eq!(heard.matches("Open this link").count(), 1, "{heard}");
    assert_eq!(heard.matches("Ready. ").count(), 1, "{heard}");
}

#[tokio::test]
async fn a_missing_permission_is_waited_for_between_connections() {
    waits_for_a_person(|origin| {
        let details = json!({ "missing": ["webhook.read"], "upgrade_url": format!("{origin}/upgrade") });
        Reply::error(403, "permission_required", details)
    })
    .await;
}

#[tokio::test]
async fn an_approval_is_waited_for_between_connections() {
    waits_for_a_person(|origin| {
        let details = json!({ "approval_id": "cap_1", "approval_url": format!("{origin}/verify/cap_1") });
        Reply::error(403, "approval_required", details)
    })
    .await;
}

#[tokio::test]
async fn hours_of_listening_refresh_once_per_expiry() {
    let identity = Identity::with_accounts(vec![live("ac_1", "Shop")]);
    let clock = FastClock::new();
    // When the valid access token ends, by the played clock; the refused openings.
    let (ends, refused) = (Arc::new(Mutex::new(Duration::ZERO)), Arc::new(AtomicUsize::new(0)));
    let openings = AtomicUsize::new(0);
    let (served, time, valid_until, counted) = (identity.clone(), clock.clone(), ends.clone(), refused.clone());
    let api = FakeApi::start(move |got, origin| {
        let now = time.now().duration_since(UNIX_EPOCH).unwrap();
        if got.path() != PATH {
            if got.path() == "/v1/oauth/token" {
                *valid_until.lock().unwrap() = now + Duration::from_secs(900);
            }
            return served.handle(got, origin);
        }
        let current = served.state.lock().unwrap().valid_access.clone();
        if got.bearer() != current.as_deref() || now >= *valid_until.lock().unwrap() {
            counted.fetch_add(1, Ordering::SeqCst);
            return Reply::error(401, "unauthorized", Value::Null);
        }
        let n = openings.fetch_add(1, Ordering::SeqCst);
        if n >= 4 {
            return silent();
        }
        // The connection stays open for twenty minutes, longer than a token lives.
        if n < 3 {
            *time.now.lock().unwrap() += Duration::from_secs(20 * 60);
        }
        stream(Some(&format!("evt_{n}")))
    });
    let dir = tempfile::tempdir().unwrap();
    identity.issue();
    let now = clock.unix_seconds();
    *ends.lock().unwrap() = Duration::from_secs(now + 900);
    let login = json!({ "access_token": access(1), "refresh_token": refresh(1),
                        "expires_at": now + 900, "connection_id": "con_1" });
    let config = json!({ "origins": { &api.url: { "store": "file", "account": "ac_1" } } });
    let write = |name: &str, value: Value| std::fs::write(dir.path().join(name), value.to_string()).unwrap();
    write("credentials.json", json!({ &api.url: login }));
    write("config.json", config);
    let env = Env { api_url: Some(api.url.clone()), config_dir: Some(dir.path().to_owned()), ..Env::default() };
    let global = GlobalArgs { live: true, ..GlobalArgs::default() };
    let ctx = Context::new(global, env, Person::away(), clock.clone());

    let receiver = app();
    assert_eq!(run_until(&ctx, &receiver, 4).await, ["evt_0", "evt_1", "evt_2", "evt_3"]);
    assert_eq!(identity.state.lock().unwrap().refreshes, 3);
    assert_eq!(refused.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_retry_after_is_waited_for_up_to_five_minutes() {
    for (asked, waited) in [(120, 120), (3600, 300)] {
        let api = scripted(move |n, _| match n {
            0 => {
                let mut reply = Reply::error(429, "rate_limited", Value::Null);
                reply.headers.push(("Retry-After".into(), asked.to_string()));
                reply
            }
            1 => stream(Some("evt_1")),
            _ => silent(),
        });
        let (receiver, dir) = (app(), tempfile::tempdir().unwrap());
        let (person, clock) = (Person::away(), FastClock::new());
        let ctx = with_key(&api, &dir, &person, &clock);
        run_until(&ctx, &receiver, 1).await;
        assert!(clock.slept().contains(&Duration::from_secs(waited)), "{:?}", clock.slept());
    }
}

#[tokio::test]
async fn a_lost_stream_says_so_when_it_is_back() {
    let api = scripted(|n, _| match n {
        0 => stream(None),
        1 => Reply::error(503, "unavailable", Value::Null),
        // More than the client retries by itself.
        2 | 3 => Reply::error(503, "unavailable", Value::Null),
        4 => stream(Some("evt_1")),
        _ => silent(),
    });
    let (receiver, dir) = (app(), tempfile::tempdir().unwrap());
    let person = Person::away();
    let ctx = with_key(&api, &dir, &person, &FastClock::new());
    run_until(&ctx, &receiver, 1).await;
    let heard = person.heard();
    assert!(heard.contains("Connected again. Events from the meantime are not sent again."), "{heard}");
}
