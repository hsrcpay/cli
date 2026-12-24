//! Resource commands and `api` with the real binary against the fake API.
#![allow(clippy::unwrap_used)]

mod support;

use std::sync::Arc;

use serde_json::{Value, json};
use support::api::{FakeApi, Got, Identity, Reply, live, sandbox};
use support::binary::Machine;

const KEY: [(&str, &str); 1] = [("HSRCPAY_API_KEY", "sk_test_example")];
const LIVE_KEY: [(&str, &str); 1] = [("HSRCPAY_API_KEY", "sk_live_example")];

fn page(rows: Value, number: u64, pages: u64) -> Reply {
    let body = json!({ "success": true, "message": "success", "data": rows,
                       "total": pages, "page": number, "limit": 1, "pages": pages });
    Reply::json(200, body)
}

fn api(handler: impl Fn(&Got) -> Reply + Send + Sync + 'static) -> (FakeApi, Machine) {
    let api = FakeApi::start(move |got, _| handler(got));
    let machine = Machine::new(&api.url);
    (api, machine)
}

/// Accounts and tokens as usual, anything else is answered with `{}`.
fn signed_in(account: &str) -> (FakeApi, Machine) {
    let identity: Arc<Identity> =
        Identity::with_accounts(vec![live("ac_1", "Shop"), sandbox("ac_test_1", "ac_1", "2026-01-01")]);
    let served = identity.clone();
    let api = FakeApi::start(move |got, origin| match got.path() {
        path if path == "/v1/accounts" || path.starts_with("/v1/oauth") => served.handle(got, origin),
        _ => Reply::ok(json!({})),
    });
    let machine = Machine::new(&api.url);
    machine.signed_in(&identity, 600, Some(account));
    (api, machine)
}

#[test]
fn a_list_is_a_table_with_its_columns() {
    let row = json!({ "id": "pmt_1", "status": "SUCCEEDED", "amount": 500, "currency": "USD", "extra": 1 });
    let (api, machine) = api(move |_| page(json!([row]), 1, 1));
    let out = machine.run_with(&["payments", "list", "--status", "SUCCEEDED,REFUNDED", "--limit", "1"], &KEY);
    assert_eq!(out.code, 0, "{out:?}");
    assert_eq!(out.stdout, "ID     STATUS     AMOUNT  CURRENCY\npmt_1  SUCCEEDED  500     USD\n");
    assert!(out.stderr.contains("pages: 1"), "{out:?}");
    assert_eq!(api.requests()[0].target, "/v1/payments?limit=1&status=SUCCEEDED%2CREFUNDED");
}

#[test]
fn a_get_encodes_its_id_and_prints_data() {
    let (api, machine) = api(|_| Reply::ok(json!({ "id": "cus_1" })));
    let out = machine.run_with(&["customers", "get", "a/b", "-o", "json"], &KEY);
    assert_eq!((out.code, out.json()), (0, json!({ "id": "cus_1" })), "{out:?}");
    assert_eq!(api.requests()[0].target, "/v1/customers/a%2Fb");

    let out = machine.run_with(&["customers", "get", ".."], &KEY);
    assert_eq!(out.code, 2, "{out:?}");
    assert_eq!(api.requests().len(), 1);
}

#[test]
fn a_create_sends_the_body_and_the_idempotency_key() {
    let (api, machine) = api(|_| Reply::ok(json!({ "id": "pmt_1" })));
    let args = ["payments", "create", "--amount", "500", "--currency", "USD", "--idempotency-key", "order-1"];
    assert_eq!(machine.run_with(&args, &KEY).code, 0);
    let got = &api.requests()[0];
    assert_eq!((got.method.as_str(), got.target.as_str()), ("POST", "/v1/payments"));
    assert_eq!(serde_json::from_str::<Value>(&got.body).unwrap(), json!({ "amount": 500, "currency": "USD" }));
    assert_eq!(got.headers["idempotency-key"], "order-1");

    let out = machine.run_with(&["payments", "create", "--amount", "5.5"], &KEY);
    assert_eq!(out.code, 2, "{out:?}");
}

#[test]
fn a_refund_on_live_needs_yes_without_a_terminal() {
    let (api, machine) = api(|_| Reply::ok(json!({ "id": "re_1" })));
    let args = ["payments", "refund", "pmt_1", "--amount", "100", "--live"];
    let out = machine.run_with(&args, &LIVE_KEY);
    assert_eq!(out.code, 2, "{out:?}");
    assert!(api.requests().is_empty());

    let out = machine.run_with(&[&args[..], &["--yes"]].concat(), &LIVE_KEY);
    assert_eq!(out.code, 0, "{out:?}");
    let got = &api.requests()[0];
    assert_eq!(got.target, "/v1/payments/pmt_1/refund");
    assert!(got.headers.contains_key("idempotency-key"));
}

#[test]
fn all_walks_every_page_into_one_list() {
    let (api, machine) = api(|got| {
        let number = if got.target.contains("page=2") { 2 } else { 1 };
        page(json!([{ "id": format!("re_{number}") }]), number, 2)
    });
    let out = machine.run_with(&["refunds", "list", "--all", "-o", "json"], &KEY);
    assert_eq!((out.code, out.json()), (0, json!([{ "id": "re_1" }, { "id": "re_2" }])), "{out:?}");
    let targets: Vec<_> = api.requests().into_iter().map(|got| got.target).collect();
    assert_eq!(targets, ["/v1/refunds?page=1&limit=100", "/v1/refunds?page=2&limit=100"]);
}

#[test]
fn all_follows_a_cursor() {
    let (_, machine) = api(|got| {
        let first = !got.target.contains("starting_after");
        let id = if first { "a" } else { "b" };
        // The timeline says `has_more`, the activity feeds name the next cursor.
        let next = if first { json!("a") } else { Value::Null };
        Reply::ok(json!({ "entries": [{ "id": id }], "next_cursor": next, "has_more": first }))
    });
    let all = json!([{ "id": "a" }, { "id": "b" }]);
    for args in [vec!["payments", "timeline", "pmt_1"], vec!["api-keys", "activity", "key", "key_1"]] {
        let out = machine.run_with(&[&args[..], &["--all", "-o", "json"]].concat(), &KEY);
        assert_eq!((out.code, out.json()), (0, all.clone()), "{out:?}");
    }
}

#[test]
fn the_sandbox_of_the_chosen_account_is_used() {
    let (api, machine) = signed_in("ac_1");
    let out = machine.run(&["products", "create", "--name", "Tea"]);
    assert_eq!(out.code, 0, "{out:?}");
    let got = &api.requests_to("/v1/products")[0];
    assert_eq!(got.target, "/v1/products?sandbox_mode=true");
    assert_eq!(serde_json::from_str::<Value>(&got.body).unwrap()["account_id"], "ac_test_1");

    assert_eq!(machine.run(&["accounts", "settings", "get"]).code, 0);
    assert_eq!(api.requests_to("/v1/accounts/ac_test_1/settings").len(), 1);
    assert_eq!(machine.run(&["customers", "list", "--live"]).code, 0);
    assert_eq!(api.requests_to("/v1/customers")[0].target, "/v1/customers?account_id=ac_1");
}

#[test]
fn api_sends_any_route_and_adds_the_account() {
    let (api, machine) = signed_in("ac_1");
    let out = machine.run(&["api", "get", "/v1/payments", "--query", "limit=2"]);
    assert_eq!((out.code, out.stdout.trim()), (0, "{}"), "{out:?}");
    assert_eq!(api.requests_to("/v1/payments")[0].target, "/v1/payments?limit=2&account_id=ac_test_1");

    assert_eq!(machine.run(&["api", "POST", "/v1/products", "--data", r#"{"name":"Tea"}"#]).code, 0);
    assert_eq!(api.requests_to("/v1/products")[0].target, "/v1/products?sandbox_mode=true");

    // A route the catalog does not know gets nothing added.
    assert_eq!(machine.run(&["api", "DELETE", "/v1/unknown/1"]).code, 0);
    assert_eq!(api.requests_to("/v1/unknown/1")[0].target, "/v1/unknown/1");

    let sent = api.requests().len();
    for args in [["api", "GET", "/v1/payments/%2e%2e"], ["api", "GET", "//example.com/x"]] {
        assert_eq!(machine.run(&args).code, 2, "{args:?}");
    }
    assert_eq!(api.requests().len(), sent);
}

#[test]
fn credentials_are_not_taken_from_the_command_line() {
    let (api, machine) = api(|_| Reply::ok(json!({ "id": "ppc_1" })));
    let inline = r#"{"provider_identifier":"x","credentials":{"a":"b"},"allowed_capabilities":[]}"#;
    for args in [
        vec!["provider-configs", "create", "--data", inline],
        vec!["api", "POST", "/v1/payment-provider-configs", "--data", inline],
    ] {
        let out = machine.run_with(&args, &KEY);
        assert_eq!(out.code, 2, "{out:?}");
    }
    assert!(api.requests().is_empty());

    let file = machine.dir.path().join("body.json");
    std::fs::write(&file, inline).unwrap();
    let data = format!("@{}", file.display());
    let out = machine.run_with(&["provider-configs", "create", "--data", &data], &KEY);
    assert_eq!(out.code, 0, "{out:?}");
    assert!(api.requests()[0].body.contains("credentials"));
}

#[test]
fn a_file_is_uploaded_and_downloaded() {
    let (api, machine) = api(|got| match got.method.as_str() {
        "POST" => Reply::ok(json!({ "id": "file_1" })),
        _ => Reply { status: 200, headers: Vec::new(), body: "%PDF-content".into() },
    });
    let evidence = machine.dir.path().join("receipt.pdf");
    std::fs::write(&evidence, "%PDF-example").unwrap();
    let path = evidence.to_str().unwrap();
    let args = ["disputes", "evidence", "upload", "dp_1", "--purpose", "receipt", "--file", path];
    let out = machine.run_with(&args, &KEY);
    assert_eq!(out.code, 0, "{out:?}");
    let got = &api.requests()[0];
    assert!(got.headers["content-type"].starts_with("multipart/form-data; boundary="));
    assert!(got.body.contains("name=\"purpose\"\r\n\r\nreceipt\r\n"), "{}", got.body);
    assert!(got.body.contains("filename=\"receipt.pdf\"\r\nContent-Type: application/pdf\r\n\r\n%PDF-example\r\n"));

    let target = machine.dir.path().join("out.pdf");
    let args = ["disputes", "evidence", "download", "dp_1", "file_1", "--output-file", target.to_str().unwrap()];
    let out = machine.run_with(&args, &KEY);
    assert_eq!(out.code, 0, "{out:?}");
    assert_eq!(std::fs::read(&target).unwrap(), b"%PDF-content");
    // It is never replaced, and nothing is asked of the server for it.
    let sent = api.requests().len();
    assert_eq!(machine.run_with(&args, &KEY).code, 2);
    assert_eq!(api.requests().len(), sent);
}

#[test]
fn a_report_is_the_csv_itself() {
    let (_, machine) = api(|_| {
        Reply::ok(json!({ "type": "payments", "filename": "p.csv", "content_type": "text/csv",
                          "content": "id,amount\npmt_1,5\n", "row_count": 1 }))
    });
    let out = machine.run_with(&["reports", "export", "--type", "payments"], &KEY);
    assert_eq!((out.code, out.stdout.as_str()), (0, "id,amount\npmt_1,5\n"), "{out:?}");

    let target = machine.dir.path().join("p.csv");
    let args = ["reports", "export", "--type", "payments", "--output-file", target.to_str().unwrap()];
    assert_eq!(machine.run_with(&args, &KEY).code, 0);
    assert_eq!(std::fs::read_to_string(target).unwrap(), "id,amount\npmt_1,5\n");
}
