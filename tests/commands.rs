//! Resource commands and `api` with the real binary against the fake API.
#![allow(clippy::unwrap_used)]

mod support;

use std::sync::Arc;

use serde_json::{Value, json};
use support::api::{FakeApi, Got, Identity, Reply, live, sandbox};
use support::binary::Machine;

const KEY: [(&str, &str); 1] = [("HSRCPAY_API_KEY", "sk_test_example")];
const LIVE_KEY: [(&str, &str); 1] = [("HSRCPAY_API_KEY", "sk_example")];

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
    for args in [vec!["payments", "timeline", "pmt_1"], vec!["api-keys", "activity", "list-key", "key_1"]] {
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
    assert_eq!(machine.run(&["api", "DELETE", "/v1/unknown/test_1"]).code, 0);
    assert_eq!(api.requests_to("/v1/unknown/test_1")[0].target, "/v1/unknown/test_1");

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

#[test]
fn a_typo_in_data_sends_nothing() {
    let (api, machine) = api(|_| Reply::ok(json!({ "id": "re_1" })));
    let out = machine.run_with(&["payments", "refund", "pmt_1", "--data", r#"{"amuont":100}"#, "-o", "json"], &KEY);
    assert_eq!((out.code, out.error()["code"].as_str()), (2, Some("unknown_field")), "{out:?}");
    assert!(api.requests().is_empty());

    let out = machine.run_with(&["meters", "events", "send", "--data", r#"{"event_name":"x"}"#], &KEY);
    assert_eq!(out.code, 0, "{out:?}");
    assert_eq!(api.requests()[0].body, r#"{"event_name":"x"}"#);
}

#[test]
fn an_approval_is_used_by_repeating_with_the_key() {
    let (api, machine) = {
        let asked = std::sync::atomic::AtomicBool::new(false);
        api(move |_| {
            if asked.swap(true, std::sync::atomic::Ordering::SeqCst) {
                return Reply::ok(json!({ "id": "wtx_1" }));
            }
            let details = json!({ "code": "approval_required", "approval_id": "cap_1",
                                  "approval_url": "https://example.com/verify/cap_1" });
            Reply::error(403, "forbidden", details)
        })
    };
    let args = ["wallets", "credit", "wal_1", "--amount", "5", "-o", "json"];
    let out = machine.run_with(&args, &KEY);
    assert_eq!(out.code, 3, "{out:?}");
    let key = out.error()["idempotency_key"].as_str().unwrap().to_owned();
    let message = out.error()["message"].as_str().unwrap().to_owned();
    assert!(message.ends_with(&format!("with --idempotency-key {key}")), "{message}");

    let out = machine.run_with(&[&args[..], &["--idempotency-key", &key]].concat(), &KEY);
    assert_eq!(out.code, 0, "{out:?}");
    let requests = api.requests();
    assert_eq!(requests[0].body, requests[1].body);
    assert_eq!(requests[1].headers["idempotency-key"], key);
}

#[test]
fn all_stops_at_a_repeated_cursor() {
    // `a` again and again, and `a`, `b`, `a`.
    for cursors in [["a", "a", "a"], ["a", "b", "a"]] {
        let served = std::sync::atomic::AtomicUsize::new(0);
        let (api, machine) = api(move |_| {
            let next = cursors[served.fetch_add(1, std::sync::atomic::Ordering::SeqCst) % 3];
            Reply::ok(json!({ "entries": [{ "id": next }], "next_cursor": next }))
        });
        let out = machine.run_with(&["api-keys", "activity", "list", "--all", "-o", "json"], &KEY);
        assert_eq!((out.code, out.error()["code"].as_str()), (1, Some("unexpected_answer")), "{out:?}");
        assert!(api.requests().len() <= 3);
    }
}

#[test]
fn all_starts_at_a_cursor_and_lists_a_row_once() {
    let (api, machine) = api(|got| {
        let first = got.target.contains("starting_after=s");
        let next = if first { json!("n") } else { Value::Null };
        let rows = if first { json!([{ "id": "1" }, { "id": "2" }]) } else { json!([{ "id": "2" }, { "id": "3" }]) };
        Reply::ok(json!({ "entries": rows, "next_cursor": next }))
    });
    let args = ["api-keys", "activity", "list", "--all", "--starting-after", "s", "-o", "json"];
    let out = machine.run_with(&args, &KEY);
    assert_eq!((out.code, out.json()), (0, json!([{ "id": "1" }, { "id": "2" }, { "id": "3" }])), "{out:?}");
    assert_eq!(api.requests().len(), 2);
}

#[test]
fn all_ends_when_the_list_grows() {
    let served = std::sync::atomic::AtomicU64::new(0);
    let (api, machine) = api(move |_| {
        let number = 1 + served.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        page(json!([{ "id": format!("re_{number}") }]), number, number + 1)
    });
    let out = machine.run_with(&["refunds", "list", "--all", "-o", "json"], &KEY);
    assert_eq!(out.code, 0, "{out:?}");
    assert_eq!(api.requests().len(), 2);
}

#[test]
fn numbers_are_sent_and_printed_as_written() {
    let huge = "123456789012345678901234567890";
    let (api, machine) = api(move |_| {
        let body = format!(r#"{{"success":true,"message":"success","data":{{"amount":{huge},"rate":1.10}}}}"#);
        Reply { status: 200, headers: Vec::new(), body }
    });
    let data = format!(r#"{{"amount":{huge},"metadata":{{"rate":1.10}}}}"#);
    let out = machine.run_with(&["payments", "create", "--data", &data, "-o", "json"], &KEY);
    assert_eq!(out.stdout.trim(), format!(r#"{{"amount":{huge},"rate":1.10}}"#), "{out:?}");
    assert_eq!(api.requests()[0].body, data);

    let args = ["payments", "list", "--limit", "1e5", "--created-from", "1e5", "--amount-gt", huge];
    let out = machine.run_with(&args, &KEY);
    assert_eq!(out.code, 0, "{out:?}");
    let target = &api.requests()[1].target;
    assert!(target.contains("created_from=1e5") && target.contains(&format!("amount_gt={huge}")), "{target}");
    assert!(target.contains("limit=1e5") || target.contains("limit=1e%2B5"), "{target}");
}

#[test]
fn a_flag_clears_a_field_with_null() {
    let (api, machine) = api(|_| Reply::ok(json!({})));
    let out = machine.run_with(&["products", "update", "prod_1", "--description", "null"], &KEY);
    assert_eq!(out.code, 0, "{out:?}");
    assert_eq!(api.requests()[0].body, r#"{"description":null}"#);
}

#[test]
fn a_secret_in_a_flag_is_refused_and_not_repeated() {
    let (api, machine) = api(|_| Reply::ok(json!({})));
    let out = machine.run_with(&["payments", "create", "--metadata", r#"{"Pass_Word":"hunter2"}"#], &KEY);
    assert_eq!(out.code, 2, "{out:?}");
    assert!(out.stderr.contains("replace it if it was real") && !out.stderr.contains("hunter2"), "{out:?}");
    assert!(api.requests().is_empty());
}

#[test]
fn api_refuses_what_would_change_the_route_or_needs_its_command() {
    let (api, machine) = signed_in("ac_1");
    for args in [
        vec!["api", "GET", "/v1/.\t./x"],
        vec!["api", "GET", "/v1/.\r./x"],
        vec!["api", "GET", "/v1/.\n./x"],
        vec!["api", "POST", "/v1/disputes/dp_test_1/evidence-files"],
        vec!["api", "GET", "/v1/payments", "--query", "=v"],
        vec!["api", "DELETE", "/v1/invoices/inv_1/lines/li_test_1"],
        vec!["api", "GET", "/v1/unknown/obj_1"],
    ] {
        assert_eq!(machine.run(&args).code, 2, "{args:?}");
    }
    assert!(api.requests().iter().all(|got| got.path() == "/v1/accounts"), "{:?}", api.requests());
    let out = machine.run(&["api", "POST", "/v1/disputes/dp_test_1/evidence-files", "-o", "json"]);
    assert_eq!(out.error()["code"], "file_upload", "{out:?}");
}

#[test]
fn api_prints_a_table_when_asked() {
    let (_, machine) = api(|_| Reply::ok(json!([{ "id": "pmt_1" }])));
    let out = machine.run_with(&["api", "GET", "/v1/payments", "-o", "table"], &KEY);
    assert_eq!((out.code, out.stdout.as_str()), (0, "ID\npmt_1\n"), "{out:?}");
}

#[test]
fn an_upload_takes_only_a_small_regular_file() {
    let (api, machine) = api(|_| Reply::ok(json!({})));
    let large = machine.dir.path().join("large.pdf");
    std::fs::File::create(&large).unwrap().set_len(20 * 1024 * 1024 + 1).unwrap();
    for (path, said) in [(large.as_path(), "20971521 bytes"), (machine.dir.path(), "not a regular file")] {
        let path = path.to_str().unwrap();
        let args = ["disputes", "evidence", "upload", "dp_1", "--purpose", "receipt", "--file", path];
        let out = machine.run_with(&args, &KEY);
        assert!(out.code == 2 && out.stderr.contains(said), "{out:?}");
    }
    assert!(api.requests().is_empty());
}

#[test]
fn a_download_checks_its_target_first() {
    let (api, machine) = api(|_| Reply::ok(json!({})));
    let missing = machine.dir.path().join("none").join("out.pdf");
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut targets = vec![missing.to_str().unwrap().to_owned(), String::new()];
    #[cfg(unix)]
    {
        let link = machine.dir.path().join("link.pdf");
        std::os::unix::fs::symlink(machine.dir.path().join("nowhere"), &link).unwrap();
        targets.push(link.to_str().unwrap().to_owned());
    }
    for target in targets {
        let args = ["disputes", "evidence", "download", "dp_1", "file_1", "--output-file", &target];
        assert_eq!(machine.run_with(&args, &KEY).code, 2, "{target}");
    }
    assert!(api.requests().is_empty());
}

#[test]
fn a_closed_pipe_ends_a_download_quietly() {
    let (_, machine) = api(|_| {
        // Time for the test to close the pipe.
        std::thread::sleep(std::time::Duration::from_millis(500));
        Reply { status: 200, headers: Vec::new(), body: "x".repeat(1 << 20) }
    });
    let args = ["disputes", "evidence", "download", "dp_1", "file_1", "--output-file", "-"];
    let mut command = machine.command(&args);
    command.envs(KEY);
    let mut child = command.spawn().unwrap();
    drop(child.stdout.take());
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn required_flags_come_first() {
    let (_, machine) = api(|_| Reply::ok(json!({})));
    let help = machine.run(&["wallets", "credit", "--help"]).stdout;
    let at = |text: &str| help.find(text).unwrap_or_else(|| panic!("no {text}: {help}"));
    assert!(at("<WALLET_ID>") < at("Required:") && at("Required:") < at("--amount"), "{help}");
    assert!(at("--amount") < at("Optional:") && at("Optional:") < at("--description"), "{help}");
}

#[test]
fn malformed_json_of_a_flag_is_not_repeated() {
    let (api, machine) = api(|_| Reply::ok(json!({})));
    for (args, expected) in [
        (["payments", "create", "--metadata", r#"{"note":"typed_example""#], "--metadata expects a JSON object"),
        (["webhooks", "create", "--enabled-events", "typed_example"], "--enabled-events expects a JSON array"),
    ] {
        let out = machine.run_with(&[&args[..], &["-o", "json"]].concat(), &KEY);
        assert_eq!(out.code, 2, "{out:?}");
        assert!(out.error()["message"].as_str().unwrap().starts_with(expected), "{out:?}");
        assert!(!out.stderr.contains("typed_example"), "{out:?}");
    }
    assert!(api.requests().is_empty());
}

#[test]
fn a_field_of_several_shapes_takes_the_values_of_all() {
    let (api, machine) = api(|_| Reply::ok(json!({})));
    let args = ["payment-methods", "create", "--kind", "crypto", "--asset", "usdc", "--network", "solana"];
    let out = machine.run_with(&args, &KEY);
    assert_eq!(out.code, 0, "{out:?}");
    let body: Value = serde_json::from_str(&api.requests()[0].body).unwrap();
    assert_eq!(body, json!({ "kind": "crypto", "asset": "usdc", "network": "solana" }));
}

#[test]
fn a_fixed_amount_is_sent_as_a_string() {
    let (api, machine) = api(|_| Reply::ok(json!({})));
    let args = ["payment-links", "create", "--name", "Tip", "--currency", "USD", "--amount-mode", "FIXED"];
    let out = machine.run_with(&[&args[..], &["--fixed-amount", "1000"]].concat(), &KEY);
    assert_eq!(out.code, 0, "{out:?}");
    let body: Value = serde_json::from_str(&api.requests()[0].body).unwrap();
    assert_eq!(body["fixed_amount"], json!("1000"));
}

#[test]
fn a_field_that_takes_nothing_has_no_flag() {
    let (api, machine) = api(|_| Reply::ok(json!({})));
    assert_eq!(machine.run_with(&["customers", "create", "--name", "A", "--field-data", "{}"], &KEY).code, 2);
    assert!(api.requests().is_empty());
    let out = machine.run_with(&["customers", "create", "--data", r#"{"name":"A","data":{}}"#], &KEY);
    assert_eq!(out.code, 0, "{out:?}");
    let body: Value = serde_json::from_str(&api.requests()[0].body).unwrap();
    assert_eq!(body, json!({ "name": "A", "data": {} }));
}

#[test]
fn api_refuses_event_streams() {
    let (api, machine) = api(|_| Reply::ok(json!({})));
    for (path, instead) in [("/v1/webhooks/events", "use `hsrcpay webhooks listen`"), ("/v1/payments/pmt_1/events", "")]
    {
        let out = machine.run_with(&["api", "GET", path, "-o", "json"], &KEY);
        assert_eq!(out.code, 2, "{out:?}");
        let error = out.error();
        assert_eq!(error["code"], "event_stream", "{out:?}");
        let message = error["message"].as_str().unwrap();
        assert!(message.starts_with("This route is an event stream, which `api` cannot show"), "{message}");
        assert!(message.ends_with(instead), "{message}");
    }
    assert!(api.requests().is_empty());
}
