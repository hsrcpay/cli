//! Sign in and out with the real binary, a scripted browser and the fake API.
#![allow(clippy::unwrap_used)]

mod support;

use serde_json::{Value, json};
use support::api::{FakeApi, Identity, Reply, access, live, refresh, sandbox};
use support::binary::{Login, Machine};

/// The browser comes back with a code.
fn approve(login: &Login, origin: &str) -> String {
    login.callback("/callback", &[("code", "code_example"), ("state", &login.param("state")), ("iss", origin)])
}

#[test]
fn a_whole_login() {
    let identity = Identity::with_accounts(vec![live("ac_1", "Shop"), sandbox("ac_test_1", "ac_1", "2026-01-02")]);
    let api = identity.serve();
    let machine = Machine::new(&api.url);

    let login = machine.start_login();
    assert_eq!(login.link.path(), "/oauth/authorize");
    assert_eq!(login.param("client_id"), "hsrcpay_cli");
    assert_eq!(login.param("response_type"), "code");
    assert_eq!(login.param("code_challenge_method"), "S256");
    assert!(!login.link.query_pairs().any(|(key, _)| key == "resource"));
    let challenge = login.param("code_challenge");
    assert!(login.param("redirect_uri").starts_with("http://127.0.0.1:"));
    assert!(login.callback("/favicon.ico", &[]).starts_with("HTTP/1.1 404"));
    let page = approve(&login, &api.url);
    assert!(page.starts_with("HTTP/1.1 200") && page.contains("close this tab"), "{page}");

    let out = login.finish();
    assert_eq!(out.code, 0, "{out:?}");
    assert!(out.stderr.contains("Signed in. Account: Shop (ac_1)"), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");

    let exchange = &api.requests_to("/v1/oauth/token")[0];
    let form = exchange.form();
    assert_eq!(form["grant_type"], "authorization_code");
    assert_eq!(form["code"], "code_example");
    assert_eq!(hsrcpay_cli::auth::pkce::challenge(&form["code_verifier"]), challenge);
    assert!(exchange.headers["user-agent"].starts_with("hsrcpay-cli/"));
    assert_eq!(exchange.headers["hsrcpay-version"], "2026-12-19");

    assert_eq!(machine.saved_login()["refresh_token"], refresh(1));
    let config = machine.origin_config();
    assert_eq!((config["store"].as_str(), config["account"].as_str()), (Some("file"), Some("ac_1")));
    assert_eq!(config["dashboard"], api.url);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file = machine.dir.path().join("credentials.json");
        assert_eq!(std::fs::metadata(file).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

#[test]
fn a_wrong_state_does_not_end_the_wait() {
    let identity = Identity::with_accounts(vec![live("ac_1", "Shop"), live("ac_2", "Other")]);
    let api = identity.serve();
    let machine = Machine::new(&api.url);

    let login = machine.start_login();
    let wrong = login.callback("/callback", &[("code", "stolen"), ("state", "wrong"), ("iss", &api.url)]);
    assert!(wrong.starts_with("HTTP/1.1 400"), "{wrong}");
    assert!(api.requests_to("/v1/oauth/token").is_empty());
    approve(&login, &api.url);

    let out = login.finish();
    assert_eq!(out.code, 0, "{out:?}");
    // Two live accounts: the person chooses.
    assert!(out.stderr.contains("hsrcpay accounts use"), "{out:?}");
    assert_eq!(machine.origin_config()["account"], Value::Null);
}

#[test]
fn a_refused_request() {
    let identity = Identity::with_accounts(vec![]);
    let api = identity.serve();
    let machine = Machine::new(&api.url);

    let login = machine.start_login();
    let state = login.param("state");
    login.callback("/callback", &[("error", "access_denied"), ("state", &state), ("iss", &api.url)]);
    let out = login.finish();
    assert_eq!(out.code, 1, "{out:?}");
    assert!(out.stderr.contains("You refused the request"), "{out:?}");
    assert!(api.requests_to("/v1/oauth/token").is_empty());
    assert_eq!(machine.saved_login(), Value::Null);
}

#[test]
fn a_server_without_browser_sign_in() {
    let api = FakeApi::start(|_, _| Reply::error(404, "not_found", json!(null)));
    let out = Machine::new(&api.url).run(&["login", "--insecure-storage", "-o", "json"]);
    assert_eq!(out.code, 1);
    assert_eq!(out.error()["code"], "sign_in_unavailable");
    assert!(out.error()["message"].as_str().unwrap().contains("HSRCPAY_API_KEY"));
}

#[cfg(target_os = "linux")]
#[test]
fn without_a_keychain_login_explains_and_stops() {
    let identity = Identity::with_accounts(vec![]);
    let api = identity.serve();
    // An address nothing listens on, so no real keychain is reached.
    let bus = [("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent/bus")];
    let out = Machine::new(&api.url).run_with(&["login", "--no-browser"], &bus);
    assert_eq!(out.code, 1, "{out:?}");
    assert!(out.stderr.contains("--insecure-storage"), "{out:?}");
    // The reason the store could not be set up, not only that there is none.
    assert!(!out.stderr.to_lowercase().contains("no default store"), "{out:?}");
    assert!(api.requests().is_empty());
}

#[test]
fn a_second_login_replaces_the_first_and_revokes_it() {
    let identity = Identity::with_accounts(vec![live("ac_1", "Shop")]);
    let api = identity.serve();
    let machine = Machine::new(&api.url);
    machine.signed_in(&identity, 600, Some("ac_1"));

    let login = machine.start_login();
    approve(&login, &api.url);
    let out = login.finish();
    assert_eq!(out.code, 0, "{out:?}");
    assert_eq!(machine.saved_login()["access_token"], access(2));
    assert_eq!(identity.state.lock().unwrap().revoked, [refresh(1)]);
}

#[test]
fn the_old_login_is_revoked_when_the_accounts_cannot_be_read() {
    let identity = Identity::with_accounts(vec![]);
    let served = identity.clone();
    let api = FakeApi::start(move |got, origin| match got.path() {
        "/v1/accounts" => Reply::error(500, "internal", Value::Null),
        _ => served.handle(got, origin),
    });
    let machine = Machine::new(&api.url);
    machine.signed_in(&identity, 600, Some("ac_1"));

    let login = machine.start_login();
    approve(&login, &api.url);
    let out = login.finish();
    assert_eq!(out.code, 1, "{out:?}");
    assert!(out.stderr.contains("Signed in, but the accounts could not be read:"), "{out:?}");
    assert!(out.stderr.contains("Run `hsrcpay accounts use`."), "{out:?}");
    assert_eq!(identity.state.lock().unwrap().revoked, [refresh(1)]);
    assert_eq!(machine.saved_login()["refresh_token"], refresh(2));
}

#[test]
fn a_damaged_config_stops_login_before_the_browser() {
    let api = Identity::with_accounts(vec![]).serve();
    let machine = Machine::new(&api.url);
    std::fs::write(machine.dir.path().join("config.json"), "{").unwrap();
    let out = machine.run(&["login", "--no-browser", "--insecure-storage", "-o", "json"]);
    assert_eq!(out.code, 1, "{out:?}");
    assert_eq!(out.error()["code"], "config_damaged");
    assert!(api.requests().is_empty());
}

#[test]
fn logout_revokes_and_forgets() {
    let identity = Identity::with_accounts(vec![]);
    let api = identity.serve();
    let machine = Machine::new(&api.url);
    machine.signed_in(&identity, 600, Some("ac_1"));
    let secrets = machine.dir.path().join("webhook-secrets.json");
    let saved = json!({ api.url.as_str(): "whsec_example", "https://a.example": "whsec_other_example" });
    std::fs::write(&secrets, saved.to_string()).unwrap();

    let out = machine.run(&["logout"]);
    assert_eq!(out.code, 0, "{out:?}");
    let kept: Value = serde_json::from_slice(&std::fs::read(&secrets).unwrap()).unwrap();
    assert_eq!(kept, json!({ "https://a.example": "whsec_other_example" }));
    let form = api.requests_to("/v1/oauth/revoke")[0].form();
    assert_eq!((form["token"].clone(), form["client_id"].as_str()), (refresh(1), "hsrcpay_cli"));
    assert_eq!(machine.saved_login(), Value::Null);
    assert_eq!(machine.origin_config(), Value::Null);

    assert!(machine.run(&["logout"]).stderr.contains("Not signed in"));
    let out = machine.run(&["accounts", "list"]);
    assert_eq!(out.code, 1);
    assert!(out.stderr.contains("Not signed in. Run `hsrcpay login`, or set HSRCPAY_API_KEY."), "{out:?}");
}

#[test]
fn logout_without_the_server_still_forgets_and_says_so() {
    // A port nothing listens on.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let identity = Identity::with_accounts(vec![]);
    let machine = Machine::new(&format!("http://127.0.0.1:{port}"));
    machine.signed_in(&identity, 600, None);

    let out = machine.run(&["logout"]);
    assert_eq!(out.code, 1);
    assert!(out.stderr.contains("Connected apps"), "{out:?}");
    assert_eq!(machine.saved_login(), Value::Null);
}
