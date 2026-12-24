//! `ApiClient::call` with a played person and clock: confirmation, retries and waiting.
#![allow(clippy::unwrap_used)]

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use hsrcpay_cli::api::Request;
use hsrcpay_cli::context::Context;
use hsrcpay_cli::env::Env;
use hsrcpay_cli::error::{CliError, Exit};
use hsrcpay_cli::global_args::GlobalArgs;
use hsrcpay_cli::secret::Secret;
use reqwest::Method;
use serde_json::{Value, json};
use support::api::{FakeApi, Got, Identity, Reply, live};
use support::binary::Machine;
use support::person::{FastClock, Person};

fn context(api: &FakeApi, live: bool, person: &Arc<Person>, clock: &Arc<FastClock>) -> Context {
    let key = if live { "sk_live_example" } else { "sk_test_example" };
    let env = Env { api_key: Some(Secret::new(key)), api_url: Some(api.url.clone()), ..Env::default() };
    let global = GlobalArgs { live, ..GlobalArgs::default() };
    Context::new(global, env, person.clone(), clock.clone())
}

fn refund(method: Method) -> Request {
    Request {
        method,
        target: "/v1/refunds?account_id=ac_1".into(),
        body: Some(json!({ "amount": 500, "currency": "USD", "payment_id": "pmt_1" })),
        idempotency_key: None,
        action: "Refund payment pmt_1".into(),
        takes_amount: true,
    }
}

async fn call(ctx: &Context, request: Request) -> Result<Value, CliError> {
    Ok(ctx.api().await?.call(request).await?.result())
}

/// Everything that must be equal between a request and its repeat.
fn sent(got: &Got) -> (String, String, String, Option<String>) {
    (got.method.clone(), got.target.clone(), got.body.clone(), got.headers.get("idempotency-key").cloned())
}

/// Answers `refusals` in turn, then success.
fn refusing(refusals: Vec<fn(&str) -> Reply>) -> FakeApi {
    let next = AtomicU32::new(0);
    FakeApi::start(move |_, origin| {
        let n = next.fetch_add(1, Ordering::SeqCst) as usize;
        refusals.get(n).map_or_else(|| Reply::ok(json!({ "id": "re_1" })), |refusal| refusal(origin))
    })
}

fn unavailable(_: &str) -> Reply {
    Reply::error(503, "service_unavailable", Value::Null)
}

fn approval(origin: &str) -> Reply {
    let details = json!({ "code": "approval_required", "approval_id": "cap_1",
        "approval_url": format!("{origin}/verify/cap_1"), "expires_at": "2026-01-01T00:10:00Z" });
    Reply::error(403, "forbidden", details)
}

fn permission(origin: &str) -> Reply {
    let details = json!({ "code": "permission_required", "missing": ["payment.refund"],
        "upgrade_url": format!("{origin}/oauth/upgrade?connection_id=con_1") });
    Reply::error(403, "forbidden", details)
}

#[tokio::test]
async fn a_live_write_without_a_terminal_sends_nothing() {
    let api = refusing(vec![]);
    let ctx = context(&api, true, &Person::away(), &FastClock::new());
    let error = call(&ctx, refund(Method::POST)).await.unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (Exit::Usage, "confirmation_required"));
    assert!(api.requests().is_empty());
}

#[tokio::test]
async fn a_live_write_is_confirmed_by_name() {
    let api = refusing(vec![]);
    let no = Person::answering("n");
    let error = call(&context(&api, true, &no, &FastClock::new()), refund(Method::POST)).await.unwrap_err();
    assert_eq!(error.code, "cancelled");
    assert!(api.requests().is_empty());
    let question = no.heard();
    for part in ["LIVE", "Refund payment pmt_1", "ac_1", "500 USD", "[y/N]"] {
        assert!(question.contains(part), "{question}");
    }

    let yes = Person::answering("y");
    let done = call(&context(&api, true, &yes, &FastClock::new()), refund(Method::POST)).await.unwrap();
    assert_eq!(done["id"], "re_1");
}

#[tokio::test]
async fn reads_and_sandbox_writes_are_not_asked() {
    let api = refusing(vec![]);
    let person = Person::away();
    call(&context(&api, true, &person, &FastClock::new()), Request::get("/v1/payments", "List")).await.unwrap();
    call(&context(&api, false, &person, &FastClock::new()), refund(Method::POST)).await.unwrap();
    assert_eq!(person.heard(), "");
}

#[tokio::test]
async fn a_post_is_repeated_with_the_same_idempotency_key() {
    let api = refusing(vec![unavailable, unavailable]);
    let clock = FastClock::new();
    call(&context(&api, false, &Person::away(), &clock), refund(Method::POST)).await.unwrap();
    let requests = api.requests();
    assert_eq!(requests.len(), 3);
    assert!(requests.iter().all(|r| sent(r) == sent(&requests[0])));
    assert_eq!(requests[0].headers["idempotency-key"].len(), 43);
    assert_eq!(clock.slept(), [Duration::from_millis(500), Duration::from_secs(1)]);
}

#[tokio::test]
async fn after_the_last_try_a_write_may_have_run() {
    let api = refusing(vec![unavailable, unavailable, unavailable]);
    let request = Request { idempotency_key: Some("refund-1".into()), ..refund(Method::POST) };
    let error = call(&context(&api, false, &Person::away(), &FastClock::new()), request).await.unwrap_err();
    assert!(error.message.contains("MAY have run") && error.message.contains("refund-1"), "{}", error.message);
    assert_eq!(error.details["idempotency_key"], "refund-1");
    assert_eq!(api.requests().len(), 3);
}

#[tokio::test]
async fn a_delete_is_sent_once() {
    let api = refusing(vec![unavailable]);
    let request = Request { body: None, ..refund(Method::DELETE) };
    let error = call(&context(&api, false, &Person::away(), &FastClock::new()), request).await.unwrap_err();
    assert!(error.message.contains("MAY have run"), "{}", error.message);
    assert_eq!(api.requests().len(), 1);
    assert!(!api.requests()[0].headers.contains_key("idempotency-key"));
}

#[tokio::test]
async fn approval_without_a_terminal_is_exit_3() {
    let api = refusing(vec![approval]);
    let ctx = context(&api, false, &Person::away(), &FastClock::new());
    let error = call(&ctx, refund(Method::POST)).await.unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (Exit::NeedsPerson, "approval_required"));
    assert_eq!(api.requests().len(), 1);

    let api = refusing(vec![permission]);
    let ctx = context(&api, false, &Person::away(), &FastClock::new());
    let error = call(&ctx, refund(Method::POST)).await.unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (Exit::NeedsPerson, "permission_required"));
    assert_eq!(error.details["missing"], json!(["payment.refund"]));
}

#[tokio::test]
async fn waiting_sends_exactly_the_same_request_until_it_passes() {
    let api = refusing(vec![permission, approval, approval]);
    let (person, clock) = (Person::answering(""), FastClock::new());
    let done = call(&context(&api, false, &person, &clock), refund(Method::PATCH)).await.unwrap();
    assert_eq!(done["id"], "re_1");
    let requests = api.requests();
    assert_eq!(requests.len(), 4);
    assert!(requests.iter().all(|r| sent(r) == sent(&requests[0])));
    assert_eq!(clock.slept(), [Duration::from_secs(3); 3]);
    let heard = person.heard();
    assert!(heard.contains("/oauth/upgrade") && heard.contains("/verify/cap_1") && heard.contains("127.0.0.1"));
    // No dashboard is known for a key, so nothing opens by itself.
    assert!(person.opened.lock().unwrap().is_empty());
}

#[tokio::test]
async fn waiting_ends_when_the_approval_expires_or_is_refused() {
    let api = FakeApi::start(|_, origin| approval(origin));
    let clock = FastClock::new();
    let ctx = context(&api, false, &Person::answering(""), &clock);
    let error = call(&ctx, refund(Method::POST)).await.unwrap_err();
    assert_eq!(error.exit, Exit::NeedsPerson);
    assert_eq!(clock.slept().iter().sum::<Duration>(), Duration::from_secs(600));

    let api = refusing(vec![approval, |_| Reply::error(403, "approval_denied", Value::Null)]);
    let ctx = context(&api, false, &Person::answering(""), &FastClock::new());
    let error = call(&ctx, refund(Method::POST)).await.unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (Exit::Failed, "approval_denied"));
    assert_eq!(error.message, "You refused this request.");
}

#[tokio::test]
async fn a_refusal_after_a_lost_answer_still_says_the_write_may_have_run() {
    let api = refusing(vec![unavailable, |_| Reply::error(403, "approval_denied", Value::Null)]);
    let ctx = context(&api, false, &Person::answering(""), &FastClock::new());
    let error = call(&ctx, refund(Method::POST)).await.unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (Exit::Failed, "approval_denied"));
    assert!(error.message.contains("MAY have run") && !error.message.contains("did not run"), "{}", error.message);
}

/// A sign-in that chose `ac_1`, against `api`.
fn signed_in(api: &FakeApi, live_mode: bool, person: &Arc<Person>) -> (Machine, Context) {
    let machine = Machine::new(&api.url);
    machine.signed_in(&Identity::with_accounts(vec![live("ac_1", "Shop")]), 600, Some("ac_1"));
    let env = Env { api_url: Some(api.url.clone()), config_dir: Some(machine.dir.path().into()), ..Env::default() };
    let global = GlobalArgs { live: live_mode, ..GlobalArgs::default() };
    let ctx = Context::new(global, env, person.clone(), FastClock::new());
    (machine, ctx)
}

fn post(target: &str, body: Value) -> Request {
    Request { target: target.into(), body: Some(body), ..refund(Method::POST) }
}

#[tokio::test]
async fn a_sign_in_writes_live_data_only_with_the_live_flag() {
    let api = refusing(vec![]);
    let (_machine, ctx) = signed_in(&api, false, &Person::away());
    for (target, body) in [
        ("/v1/payments/pay_1/refund", json!({})),
        ("/v1/refunds", json!({ "account_id": "ac_test_1" })),
        ("/v1/payments/pay_test_1/refund", json!({ "account_id": "ac_1" })),
    ] {
        let error = call(&ctx, post(target, body)).await.unwrap_err();
        assert_eq!((error.exit, error.code.as_str()), (Exit::Usage, "live_flag_required"), "{target}");
    }
    assert!(api.requests().is_empty());

    call(&ctx, post("/v1/payments/pay_test_1/refund", json!({}))).await.unwrap();
    call(&ctx, post("/v1/refunds?sandbox_mode=true", json!({ "account_id": "ac_test_1" }))).await.unwrap();
    assert_eq!(api.requests().len(), 2);
}

#[tokio::test]
async fn sandbox_data_is_not_changed_with_the_live_flag() {
    let api = refusing(vec![]);
    let (_machine, ctx) = signed_in(&api, true, &Person::answering("y"));
    let error = call(&ctx, post("/v1/payments/pay_test_1/refund", json!({}))).await.unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (Exit::Usage, "sandbox_target_with_live"));
    assert!(api.requests().is_empty());
}

#[tokio::test]
async fn the_live_question_names_every_account_once() {
    let api = refusing(vec![]);
    let person = Person::answering("n");
    let ctx = context(&api, true, &person, &FastClock::new());
    let body = json!({ "account_id": "ac_2", "amount": 500, "currency": "USD" });
    call(&ctx, post("/v1/accounts/ac_1/x?account_id=ac_2", body)).await.unwrap_err();
    let question = person.heard();
    assert!(question.contains("Account: ac_2, ac_1\n"), "{question}");
    assert!(question.contains("500 USD (in minor units, such as cents)"), "{question}");
}

/// Once an attempt may have run, a later refusal neither hides that nor starts a wait.
#[tokio::test]
async fn a_refusal_after_an_unanswered_write_says_it_may_have_run() {
    fn conflict(_: &str) -> Reply {
        Reply::error(409, "conflict", Value::Null)
    }
    for (then, code) in [(approval as fn(&str) -> Reply, "approval_required"), (conflict, "conflict")] {
        let api = refusing(vec![unavailable, then]);
        let (person, clock) = (Person::answering(""), FastClock::new());
        let request = Request { idempotency_key: Some("refund-1".into()), ..refund(Method::POST) };
        let error = call(&context(&api, false, &person, &clock), request).await.unwrap_err();
        assert_eq!((error.exit, error.code.as_str()), (Exit::Failed, code));
        assert_eq!(error.details["may_have_run"], true);
        assert_eq!(error.details["idempotency_key"], "refund-1");
        assert_eq!(api.requests().len(), 2);
        assert_eq!(clock.slept(), [Duration::from_millis(500)]);
        assert_eq!(person.heard(), "");
    }
}

#[tokio::test]
async fn every_request_pins_the_api_version() {
    let api = refusing(vec![]);
    let ctx = context(&api, false, &Person::away(), &FastClock::new());
    call(&ctx, Request::get("/v1/payments", "List")).await.unwrap();
    assert_eq!(api.requests()[0].headers["hsrcpay-version"], "2026-12-19");
}

/// A sign-in whose dashboard is the fake itself.
#[tokio::test]
async fn a_sign_in_opens_the_dashboard_link_and_guards_live_accounts() {
    let api = refusing(vec![approval]);
    let machine = Machine::new(&api.url);
    machine.signed_in(&Identity::with_accounts(vec![live("ac_1", "Shop")]), 600, Some("ac_1"));
    let mut config = machine.config();
    config["origins"][&api.url]["dashboard"] = json!(api.url);
    std::fs::write(machine.dir.path().join("config.json"), config.to_string()).unwrap();
    let env = Env { api_url: Some(api.url.clone()), config_dir: Some(machine.dir.path().into()), ..Env::default() };
    let person = Person::answering("");
    let ctx = Context::new(GlobalArgs::default(), env, person.clone(), FastClock::new());

    // Without --live a sign-in cannot write to a live account.
    let error = call(&ctx, refund(Method::POST)).await.unwrap_err();
    assert_eq!(error.code, "live_flag_required");
    assert!(api.requests().is_empty());

    let request = Request { target: "/v1/refunds?account_id=ac_test_1".into(), ..refund(Method::POST) };
    call(&ctx, request).await.unwrap();
    assert_eq!(*person.opened.lock().unwrap(), [format!("{}/verify/cap_1", api.url)]);
}

#[tokio::test]
async fn the_live_question_says_when_no_amount_is_given() {
    let api = refusing(vec![]);
    let person = Person::answering("n");
    let ctx = context(&api, true, &person, &FastClock::new());
    call(&ctx, post("/v1/payments/pmt_1/refund", json!({}))).await.unwrap_err();
    assert!(person.heard().contains("Amount:  not given; see --help"), "{}", person.heard());
}

#[tokio::test]
async fn a_sign_in_reads_live_data_only_with_the_live_flag() {
    let api = refusing(vec![]);
    let (_machine, ctx) = signed_in(&api, false, &Person::away());
    for target in ["/v1/payments/pmt_1", "/v1/accounts/ac_1", "/v1/payments?account_id=ac_1"] {
        let error = call(&ctx, Request::get(target, "Read")).await.unwrap_err();
        assert_eq!((error.exit, error.code.as_str()), (Exit::Usage, "live_flag_required"), "{target}");
    }
    assert!(api.requests().is_empty());
    for target in ["/v1/accounts", "/v1/payments/pmt_test_1", "/v1/search/cus_1?account_id=ac_test_1"] {
        call(&ctx, Request::get(target, "Read")).await.unwrap();
    }
    assert_eq!(api.requests().len(), 3);
}

#[tokio::test]
async fn a_repeated_query_key_cannot_pass_live_data_off_as_sandbox() {
    let api = refusing(vec![]);
    let (_machine, ctx) = signed_in(&api, false, &Person::away());
    let target = "/v1/payments/pay_1/refund?sandbox_mode=true&sandbox_mode=false";
    let error = call(&ctx, post(target, json!({}))).await.unwrap_err();
    assert_eq!(error.code, "live_flag_required");
    assert!(api.requests().is_empty());
}
