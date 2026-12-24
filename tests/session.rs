//! Refresh, accounts, keys and origins with the real binary.
#![allow(clippy::unwrap_used)]

mod support;

use std::time::Duration;

use serde_json::{Value, json};
use support::api::{FakeApi, Identity, Reply, access, live, refresh, sandbox};
use support::binary::Machine;

fn shop() -> std::sync::Arc<Identity> {
    Identity::with_accounts(vec![
        live("ac_1", "Shop"),
        live("ac_2", "Books"),
        sandbox("ac_test_b", "ac_1", "2026-03-01"),
        sandbox("ac_test_a", "ac_1", "2026-02-01"),
    ])
}

#[test]
fn a_token_about_to_end_is_renewed_first() {
    let identity = shop();
    let api = identity.serve();
    let machine = Machine::new(&api.url);
    machine.signed_in(&identity, 30, None);

    let out = machine.run(&["accounts", "list", "-o", "json"]);
    assert_eq!(out.code, 0, "{out:?}");
    assert_eq!(out.json().as_array().unwrap().len(), 4);
    assert_eq!(identity.state.lock().unwrap().refreshes, 1);
    assert_eq!(api.requests_to("/v1/accounts")[0].bearer(), Some(access(2).as_str()));
    assert_eq!(machine.saved_login()["refresh_token"], refresh(2));
    let form = api.requests_to("/v1/oauth/token")[0].form();
    assert_eq!((form["client_id"].as_str(), form["refresh_token"].clone()), ("hsrcpay_cli", refresh(1)));
}

#[test]
fn two_processes_at_once_refresh_exactly_once() {
    let identity = shop();
    let api = identity.serve();
    let machine = Machine::new(&api.url);
    machine.signed_in(&identity, -10, None);
    identity.state.lock().unwrap().refresh_delay = Duration::from_millis(500);

    let spawn = || machine.command(&["accounts", "list"]).spawn().unwrap();
    let children = [spawn(), spawn(), spawn()];
    for child in children {
        let out = Machine::finish(child);
        assert_eq!(out.code, 0, "{out:?}");
    }
    assert_eq!(identity.state.lock().unwrap().refreshes, 1);
}

#[test]
fn a_401_is_answered_by_one_refresh() {
    let identity = shop();
    let api = identity.serve();
    let machine = Machine::new(&api.url);
    machine.signed_in(&identity, 600, None);
    // The server no longer takes the saved access token.
    identity.state.lock().unwrap().valid_access = None;

    let out = machine.run(&["accounts", "list"]);
    assert_eq!(out.code, 0, "{out:?}");
    assert!(out.stdout.starts_with("ID"), "{out:?}");
    let tokens: Vec<_> = api.requests_to("/v1/accounts").iter().map(|r| r.bearer().unwrap().to_owned()).collect();
    assert_eq!(tokens, [access(1), access(2)]);
}

#[test]
fn invalid_grant_ends_the_session() {
    let identity = shop();
    let api = identity.serve();
    let machine = Machine::new(&api.url);
    machine.signed_in(&identity, -10, Some("ac_1"));
    identity.state.lock().unwrap().valid_refresh = None;

    let out = machine.run(&["accounts", "list"]);
    assert_eq!(out.code, 1);
    assert!(out.stderr.contains("Your sign-in ended. Run `hsrcpay login` again."), "{out:?}");
    assert_eq!(machine.saved_login(), Value::Null);
    assert_eq!(machine.origin_config()["account"], "ac_1");
    assert!(machine.run(&["accounts", "list"]).stderr.contains("Not signed in"));
}

#[test]
fn choosing_an_account_and_finding_its_sandbox() {
    let identity = shop();
    let api = identity.serve();
    let machine = Machine::new(&api.url);
    machine.signed_in(&identity, 600, None);

    let out = machine.run(&["accounts", "get"]);
    assert_eq!(out.code, 1);
    assert!(out.stderr.contains("hsrcpay accounts use"), "{out:?}");
    assert_eq!(machine.run(&["accounts", "use"]).code, 2);
    assert_eq!(machine.run(&["accounts", "use", "nobody"]).code, 2);
    assert_eq!(machine.run(&["accounts", "use", "Shop"]).code, 0);
    assert_eq!(machine.origin_config()["account"], "ac_1");

    // Sandbox is the default: the oldest sandbox of the chosen account.
    let out = machine.run(&["accounts", "get", "-o", "json"]);
    assert_eq!(out.json()["id"], "ac_test_a", "{out:?}");
    assert_eq!(machine.origin_config()["sandboxes"]["ac_1"], "ac_test_a");
    let lists = api.requests_to("/v1/accounts").len();
    machine.run(&["accounts", "get"]);
    assert_eq!(api.requests_to("/v1/accounts").len(), lists, "the sandbox is cached");

    assert_eq!(machine.run(&["accounts", "get", "--live", "-o", "json"]).json()["id"], "ac_1");
    let out = machine.run_with(&["accounts", "get", "-o", "json"], &[("HSRCPAY_ACCOUNT", "ac_2")]);
    assert_eq!(out.code, 1);
    assert_eq!(out.error()["code"], "no_sandbox");
    let out = machine.run(&["accounts", "get", "--account", "ac_test_b", "-o", "json"]);
    assert_eq!(out.json()["id"], "ac_test_b");
    assert_eq!(machine.run(&["accounts", "get", "--account", "ac_test_b", "--live"]).code, 2);
    assert_eq!(machine.run(&["accounts", "get", "--account", "a/../b"]).code, 2);

    let status = machine.run(&["status", "-o", "json"]).json();
    assert_eq!(status["signed_in_with"], "login");
    assert_eq!((status["mode"].as_str(), status["account_id"].as_str()), (Some("sandbox"), Some("ac_test_a")));
    assert_eq!(status["api_url"], api.url);
}

#[test]
fn a_key_that_does_not_fit_the_mode_sends_nothing() {
    let api = FakeApi::start(|_, _| Reply::ok(json!([])));
    let machine = Machine::new(&api.url);
    let cases: [(&str, &[&str]); 5] = [
        ("sk_live_example", &["status"]),
        ("sk_test_example", &["status", "--live"]),
        ("pk_test_example", &["status"]),
        ("sk_test_example", &["status", "--account", "ac_1"]),
        ("sk_test_example", &["accounts", "use", "ac_1"]),
    ];
    for (key, args) in cases {
        let out = machine.run_with(args, &[("HSRCPAY_API_KEY", key)]);
        assert_eq!(out.code, 2, "{key} {args:?} {out:?}");
        assert!(!out.stderr.contains("example"), "{out:?}");
    }
    assert!(api.requests().is_empty());
}

#[test]
fn status_checks_an_api_key_with_one_call() {
    let api = FakeApi::start(|got, _| match got.bearer() {
        Some("sk_test_example") => Reply::error(403, "forbidden", Value::Null),
        _ => Reply::error(401, "unauthorized", Value::Null),
    });
    let machine = Machine::new(&api.url);
    let out = machine.run_with(&["status"], &[("HSRCPAY_API_KEY", "sk_test_example")]);
    assert_eq!(out.code, 0, "{out:?}");
    assert!(out.stdout.contains("api_key") && out.stdout.contains("sandbox"), "{out:?}");
    assert_eq!(api.requests().len(), 1);

    // The key names the account, so there is no id a script could take for one.
    let out = machine.run_with(&["status", "-o", "json"], &[("HSRCPAY_API_KEY", "sk_test_example")]);
    assert!(out.json().get("account_id").is_none(), "{out:?}");
    assert!(out.stderr.contains("the API key names"), "{out:?}");

    let out = machine.run_with(&["status", "--live"], &[("HSRCPAY_API_KEY", "sk_live_example")]);
    assert_eq!(out.code, 1);
    assert!(out.stderr.contains("The API key was refused"), "{out:?}");
}

#[test]
fn a_login_stays_with_its_own_api() {
    let identity = shop();
    let api = identity.serve();
    let other = FakeApi::start(|_, _| Reply::ok(json!([])));
    let mut machine = Machine::new(&api.url);
    machine.signed_in(&identity, 600, None);

    machine.api = other.url.clone();
    let out = machine.run(&["accounts", "list"]);
    assert_eq!(out.code, 1, "{out:?}");
    assert!(out.stderr.contains("Not signed in"), "{out:?}");
    assert!(other.requests().is_empty());
}

#[test]
fn a_redirect_is_not_followed() {
    let other = FakeApi::start(|_, _| Reply::ok(json!([])));
    let elsewhere = format!("{}/v1/accounts", other.url);
    let api = FakeApi::start(move |_, _| Reply {
        status: 307,
        headers: vec![("Location".into(), elsewhere.clone())],
        body: String::new(),
    });
    let out = Machine::new(&api.url).run_with(&["accounts", "list"], &[("HSRCPAY_API_KEY", "sk_test_example")]);
    assert_eq!(out.code, 1, "{out:?}");
    assert!(other.requests().is_empty());
}

#[test]
fn plain_http_to_another_machine_is_refused() {
    let out = Machine::new("http://api.example").run(&["status", "-o", "json"]);
    assert_eq!(out.code, 2);
    assert_eq!(out.error()["code"], "invalid_api_url");
}

#[test]
fn waiting_for_a_person_without_a_terminal_exits_3() {
    let api = FakeApi::start(|_, origin| {
        let details = json!({ "code": "approval_required", "approval_id": "cap_1",
            "approval_url": format!("{origin}/verify/cap_1"), "expires_at": "2026-01-01T00:10:00Z" });
        Reply::error(403, "forbidden", details)
    });
    let machine = Machine::new(&api.url);
    let key = [("HSRCPAY_API_KEY", "sk_test_example")];
    let out = machine.run_with(&["accounts", "get", "ac_1", "-o", "json"], &key);
    assert_eq!(out.code, 3, "{out:?}");
    let error = out.error();
    assert_eq!(error["code"], "approval_required");
    assert_eq!(error["approval_url"], format!("{}/verify/cap_1", api.url));
    assert_eq!(error["approval_id"], "cap_1");
    assert_eq!(error["expires_at"], "2026-01-01T00:10:00Z");
    assert_eq!(api.requests().len(), 1);

    let out = machine.run_with(&["accounts", "get", "ac_1"], &key);
    assert_eq!(out.code, 3);
    assert!(out.stderr.contains("/verify/cap_1"), "{out:?}");
}

/// The exit code of a run whose stderr has no reader.
fn code_without_stderr(machine: &Machine, args: &[&str], key: Option<&str>) -> Option<i32> {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let mut command = machine.command(args);
    command.envs(key.map(|key| ("HSRCPAY_API_KEY", key)));
    command.stderr(writer).status().unwrap().code()
}

#[test]
fn a_closed_stderr_keeps_the_exit_code() {
    let api = FakeApi::start(|_, _| Reply::ok(json!([])));
    let machine = Machine::new(&api.url);
    // An error, a note of a command, and a note of the output.
    assert_eq!(code_without_stderr(&machine, &["status"], None), Some(1));
    assert_eq!(code_without_stderr(&machine, &["status", "-o", "json"], None), Some(1));
    assert_eq!(code_without_stderr(&machine, &["logout"], None), Some(0));
    assert_eq!(code_without_stderr(&machine, &["accounts", "list"], Some("sk_test_example")), Some(0));
}

#[test]
fn a_renewed_login_that_cannot_be_saved_is_ended() {
    let identity = shop();
    let api = identity.serve();
    let machine = Machine::new(&api.url);
    machine.signed_in(&identity, -10, None);
    // The file store cannot take its lock, so it can be read and not written.
    std::fs::create_dir(machine.dir.path().join("credentials.lock")).unwrap();

    let out = machine.run(&["accounts", "list"]);
    assert_eq!(out.code, 1, "{out:?}");
    assert!(out.stderr.contains("The renewed sign-in could not be saved:"), "{out:?}");
    assert!(out.stderr.contains("Run `hsrcpay login` again."), "{out:?}");
    assert_eq!(identity.state.lock().unwrap().revoked, [refresh(2)]);
    assert!(api.requests_to("/v1/accounts").is_empty());
}

#[cfg(unix)]
#[test]
fn a_variable_that_is_not_utf8_is_refused_and_not_ignored() {
    use std::os::unix::ffi::OsStrExt;
    let identity = shop();
    let api = identity.serve();
    let machine = Machine::new(&api.url);
    machine.signed_in(&identity, 600, Some("ac_1"));
    let broken = std::ffi::OsStr::from_bytes(b"x\xff");
    for (name, code) in [("HSRCPAY_API_KEY", "invalid_api_key"), ("HSRCPAY_ACCOUNT", "invalid_account")] {
        let mut command = machine.command(&["accounts", "get", "-o", "json"]);
        let out = Machine::finish(command.env(name, broken).spawn().unwrap());
        assert_eq!((out.code, out.error()["code"].as_str()), (2, Some(code)), "{out:?}");
    }
    assert!(api.requests().is_empty());
}

#[test]
fn json_usage_errors_say_the_whole_problem() {
    let machine = Machine::new("http://127.0.0.1:1");
    let out = machine.run(&["completions", "install", "--shell", "tcsh", "-o", "json"]);
    assert_eq!(out.code, 2, "{out:?}");
    let message = out.error()["message"].as_str().unwrap().to_owned();
    assert!(message.starts_with("invalid value 'tcsh'") && message.contains("possible values"), "{message}");
}

#[test]
fn wrong_usage_is_json_too() {
    let machine = Machine::new("http://127.0.0.1:1");
    let out = machine.run(&["nonsense", "--output", "json"]);
    assert_eq!(out.code, 2);
    assert_eq!(out.error()["code"], "usage");
    let help = machine.run(&["--help"]);
    assert_eq!(help.code, 0);
    assert!(help.stdout.contains("accounts") && help.stdout.contains("completions"), "{help:?}");
}
