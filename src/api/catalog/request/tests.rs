use serde_json::json;

use super::*;
use crate::api::catalog::find;

fn input(path: &[(&str, &str)], fields: Value, account: Option<&str>) -> Input {
    Input {
        path: path.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect(),
        fields: fields.as_object().unwrap().clone().into_iter().collect(),
        account: account.map(str::to_owned),
        ..Input::default()
    }
}

fn request(id: &str, input: &Input) -> Result<Request, CliError> {
    Ok(build(&find(id).unwrap(), input)?.request)
}

#[test]
fn path_values_are_encoded_and_dot_segments_refused() {
    let get = |id: &str| request("getPayment", &input(&[("id", id)], json!({}), None));
    assert_eq!(get("a/b?c#d e%").unwrap().target, "/v1/payments/a%2Fb%3Fc%23d%20e%25");
    for bad in [".", "..", "", " "] {
        assert_eq!(get(bad).unwrap_err().code, "invalid_argument", "{bad:?}");
    }
    assert_eq!(get("...").unwrap().target, "/v1/payments/...");
}

#[test]
fn query_values_lists_and_booleans() {
    let fields = json!({ "status": "SUCCEEDED,REFUNDED", "limit": 5, "include_charges": false, "search": "a&b=c" });
    let list = request("listPayments", &input(&[], fields, Some("ac_1"))).unwrap();
    let target =
        "/v1/payments?account_id=ac_1&limit=5&status=SUCCEEDED%2CREFUNDED&search=a%26b%3Dc&include_charges=false";
    assert_eq!(list.target, target);
    assert_eq!((list.method, list.body), (Method::GET, None));
    let key = request("listPayments", &input(&[], json!({}), None)).unwrap();
    assert_eq!(key.target, "/v1/payments");
}

#[test]
fn flags_win_over_data() {
    let mut given = input(&[], json!({ "amount": 700 }), Some("ac_1"));
    given.data = json!({ "amount": 1, "currency": "USD", "metadata": { "a": "b" } }).as_object().cloned();
    let create = request("createPayment", &given).unwrap();
    assert_eq!(create.target, "/v1/payments?account_id=ac_1");
    assert_eq!(create.body.unwrap(), json!({ "amount": 700, "currency": "USD", "metadata": { "a": "b" } }));
    assert_eq!(create.action, "Create payment");
}

#[test]
fn missing_fields_are_named_and_data_counts() {
    let error = request("createWebhook", &input(&[], json!({}), Some("ac_1"))).unwrap_err();
    assert_eq!(error.code, "missing_field");
    assert!(error.message.contains("--endpoint") && error.message.contains("--enabled-events"), "{}", error.message);

    let mut given = input(&[], json!({}), None);
    given.data = json!({ "endpoint": "https://example.com", "enabled_events": ["x"] }).as_object().cloned();
    assert!(request("createWebhook", &given).is_ok());

    let error = request("createPaymentProviderConfig", &input(&[], json!({}), Some("ac_1"))).unwrap_err();
    assert!(error.message.contains("`credentials` (with --data @file or --data -)"), "{}", error.message);
}

#[test]
fn a_sandbox_account_in_the_body_alone_is_marked_in_the_query() {
    let create = |account| request("createProduct", &input(&[], json!({ "name": "Tea" }), account)).unwrap();
    let sandbox = create(Some("ac_test_1"));
    assert_eq!(sandbox.target, "/v1/products?sandbox_mode=true");
    assert_eq!(sandbox.body.unwrap(), json!({ "account_id": "ac_test_1", "name": "Tea" }));
    assert_eq!(create(Some("ac_1")).target, "/v1/products");
    assert_eq!(create(None).body.unwrap(), json!({ "name": "Tea" }));
}

#[test]
fn the_account_fills_its_path_parameter() {
    let get = |path: &[(&str, &str)], account| request("getAccountActivityEvent", &input(path, json!({}), account));
    let event = ("event_id", "evt_1");
    assert_eq!(get(&[event], Some("ac_1")).unwrap().target, "/v1/accounts/ac_1/activity/evt_1");
    assert_eq!(get(&[event, ("id", "ac_2")], Some("ac_1")).unwrap().target, "/v1/accounts/ac_2/activity/evt_1");
    assert_eq!(get(&[event], None).unwrap_err().code, "account_required");
}

#[test]
fn the_idempotency_key_goes_to_the_header_and_the_body() {
    let mut given = input(&[("id", "wal_1")], json!({ "amount": 5 }), None);
    given.idempotency_key = Some("top-up-1".into());
    let credit = request("creditWallet", &given).unwrap();
    assert_eq!(credit.idempotency_key.as_deref(), Some("top-up-1"));
    assert_eq!(credit.body.unwrap(), json!({ "amount": 5, "idempotency_key": "top-up-1" }));
    assert_eq!(credit.action, format!("{} (wal_1)", find("creditWallet").unwrap().summary));
}

#[test]
fn an_upload_keeps_its_file_apart() {
    let given = input(&[("id", "dp_1")], json!({ "file": "a.pdf", "purpose": "receipt" }), Some("ac_1"));
    let built = build(&find("uploadDisputeEvidenceFile").unwrap(), &given).unwrap();
    assert_eq!(built.file, Some(("file".to_owned(), PathBuf::from("a.pdf"))));
    assert_eq!(built.request.body.unwrap(), json!({ "purpose": "receipt" }));
}

/// With a sign-in the sandbox is the default, so every operation must show the server that it means the sandbox, or
/// name an id that the guard can judge.
#[test]
fn every_operation_shows_the_sandbox_or_names_an_id() {
    for id in crate::api::catalog::ids() {
        let operation = find(id).unwrap();
        let account = operation.account_path_param();
        let mut given = Input { account: Some("ac_test_1".into()), ..Input::default() };
        for name in operation.path_params().filter(|name| Some(*name) != account) {
            given.path.insert(name.to_owned(), "obj_1".into());
        }
        for field in operation.fields.iter().filter(|field| field.required || field.kind == Kind::File) {
            if field.place != Place::Path && field.name != "account_id" {
                given.fields.insert(field.name.clone(), "x".into());
            }
        }
        let target = build(&operation, &given).unwrap().request.target;
        let url = Url::parse(&format!("https://api.example{target}")).unwrap();
        let named_id = guard::path_id(&url).is_some_and(|id| id != "ac_test_1");
        assert!(guard::is_sandbox_target(&url) || named_id, "{id}: {target}");
    }
}

#[test]
fn unknown_fields_of_data_are_refused_unless_the_body_is_open() {
    let mut given = input(&[("id", "pmt_1")], json!({}), None);
    given.data = json!({ "amuont": 100 }).as_object().cloned();
    let error = request("refundPayment", &given).unwrap_err();
    assert_eq!(error.code, "unknown_field");
    assert!(error.message.contains("`amuont`") && error.message.contains("hsrcpay api"), "{}", error.message);

    let mut given = input(&[], json!({}), None);
    given.data = json!({ "event_name": "x", "value": 1 }).as_object().cloned();
    assert!(request("ingestMeterEvents", &given).is_ok());
}

#[test]
fn a_null_counts_only_where_the_field_can_be_cleared() {
    let mut given = input(&[], json!({}), None);
    given.data = json!({ "name": null }).as_object().cloned();
    assert_eq!(request("createCustomer", &given).unwrap_err().code, "missing_field");
    let given = input(&[], json!({ "name": "a", "email": null }), None);
    assert_eq!(request("createCustomer", &given).unwrap().body.unwrap(), json!({ "name": "a", "email": null }));
}

#[test]
fn a_file_is_a_flag_and_a_key_in_data_is_a_string() {
    let mut given = input(&[("id", "dp_1")], json!({ "file": "a.pdf", "purpose": "receipt" }), None);
    given.data = json!({ "file": "b.pdf" }).as_object().cloned();
    assert_eq!(request("uploadDisputeEvidenceFile", &given).unwrap_err().code, "invalid_data");
    let given = input(&[("id", "dp_1")], json!({ "purpose": "receipt" }), None);
    let error = request("uploadDisputeEvidenceFile", &given).unwrap_err();
    assert!(error.message.contains("--file"), "{}", error.message);

    let mut given = input(&[("id", "wal_1")], json!({ "amount": 5 }), None);
    given.data = json!({ "idempotency_key": 7 }).as_object().cloned();
    assert_eq!(request("creditWallet", &given).unwrap_err().code, "invalid_argument");
}

#[test]
fn the_sandbox_is_marked_once_and_never_beside_a_live_id() {
    let marked = |target: &str, account| {
        let mut target = target.to_owned();
        mark_sandbox(&mut target, account);
        target
    };
    let sandbox = Some("ac_test_1");
    assert_eq!(marked("/v1/x", sandbox), "/v1/x?sandbox_mode=true");
    assert_eq!(marked("/v1/x?a=1", sandbox), "/v1/x?a=1&sandbox_mode=true");
    for same in ["/v1/x/pmt_1", "/v1/x/pmt_test_1", "/v1/x?sandbox_mode=false", "/v1/x?account_id=ac_test_1"] {
        assert_eq!(marked(same, sandbox), same);
    }
    assert_eq!(marked("/v1/x", Some("ac_1")), "/v1/x");
}
