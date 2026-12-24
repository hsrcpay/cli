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
    let get = |path: &[(&str, &str)], account| request("getAccountRequirement", &input(path, json!({}), account));
    let requirement = ("requirement_id", "req_1");
    assert_eq!(get(&[requirement], Some("ac_1")).unwrap().target, "/v1/accounts/ac_1/requirements/req_1");
    assert_eq!(
        get(&[requirement, ("id", "ac_2")], Some("ac_1")).unwrap().target,
        "/v1/accounts/ac_2/requirements/req_1"
    );
    assert_eq!(get(&[requirement], None).unwrap_err().code, "account_required");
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
