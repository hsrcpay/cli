//! What a write is about to touch, and the question before live money moves. Pure.

use reqwest::Url;
use serde_json::Value;

use crate::accounts::is_sandbox_id;

/// The accounts the request itself names: query or body `account_id`, or `/v1/accounts/{id}`.
pub fn named_accounts(url: &Url, body: Option<&Value>) -> Vec<String> {
    let mut named: Vec<String> =
        url.query_pairs().filter(|(key, _)| key == "account_id").map(|(_, value)| value.into_owned()).collect();
    named.extend(body.and_then(|body| body["account_id"].as_str()).map(str::to_owned));
    let mut segments = url.path_segments().into_iter().flatten();
    if segments.next() == Some("v1") && segments.next() == Some("accounts") {
        named.extend(segments.next().filter(|id| !id.is_empty()).map(str::to_owned));
    }
    named
}

/// The id a route names: the first segment after `v1` with a `_`. `card_lookup` is a route, not an id.
pub fn path_id(url: &Url) -> Option<&str> {
    let mut segments = url.path_segments()?;
    if segments.next() != Some("v1") {
        return None;
    }
    segments.find(|segment| segment.contains('_') && *segment != "card_lookup")
}

/// The value the server reads: of a repeated key, the last one.
fn query(url: &Url, name: &str) -> Option<String> {
    url.query_pairs().filter(|(key, _)| key == name).last().map(|(_, value)| value.into_owned())
}

/// Whether the server runs this in the sandbox: it reads `test_` in the id of the path or in the query, never the
/// body. Later ids of a path are not read.
pub fn is_sandbox_target(url: &Url) -> bool {
    path_id(url).is_some_and(is_sandbox_id)
        || ["account_id", "accountId", "token"].iter().any(|key| query(url, key).is_some_and(|v| is_sandbox_id(&v)))
        || ["sandbox_mode", "sandboxMode"]
            .iter()
            .any(|key| query(url, key).is_some_and(|v| v.eq_ignore_ascii_case("true")))
}

/// `amount currency` of the body, as sent.
pub fn amount(body: Option<&Value>) -> Option<String> {
    let body = body?;
    let amount = match &body["amount"] {
        Value::Number(number) => number.to_string(),
        Value::String(text) => text.clone(),
        _ => return None,
    };
    Some(match body["currency"].as_str() {
        Some(currency) => format!("{amount} {currency}"),
        None => amount,
    })
}

pub fn question(action: &str, account: &str, amount: Option<&str>) -> String {
    let amount = amount.map(|a| format!("\n  Amount:  {a}")).unwrap_or_default();
    format!("This changes LIVE data.\n  Action:  {action}\n  Account: {account}{amount}\nGo on? [y/N] ")
}

pub fn is_yes(answer: &str) -> bool {
    ["y", "yes"].contains(&answer.trim().to_ascii_lowercase().as_str())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(&format!("https://api.example{text}")).unwrap()
    }

    #[test]
    fn finds_every_named_account() {
        assert_eq!(named_accounts(&url("/v1/payments?limit=1&account_id=ac_1"), None), ["ac_1"]);
        let body = json!({ "account_id": "ac_3" });
        assert_eq!(named_accounts(&url("/v1/accounts/ac_2/settings"), Some(&body)), ["ac_3", "ac_2"]);
        assert!(named_accounts(&url("/v1/payments/pmt_1"), None).is_empty());
        assert!(named_accounts(&url("/v1/accounts/"), None).is_empty());
    }

    #[test]
    fn the_sandbox_is_named_by_path_or_query() {
        for yes in [
            "/v1/payments/pay_test_1/refund",
            "/v1/x?account_id=ac_test_1",
            "/v1/x?accountId=ac_test_1",
            "/v1/x?token=cs_test_1",
            "/v1/x?sandbox_mode=TRUE",
            "/v1/x?sandboxMode=true",
            "/v1/x?sandbox_mode=false&sandbox_mode=true",
        ] {
            assert!(is_sandbox_target(&url(yes)), "{yes}");
        }
        for no in [
            "/v1/invoices/inv_1/lines/li_test_1",
            "/v1/payments/card_lookup",
            "/v1/payments/pay_1/refund",
            "/v1/x?q=test_",
            "/v1/x?sandbox_mode=1",
            "/v1/x?sandbox_mode=false",
            "/v1/payments/pay_1/refund?sandbox_mode=true&sandbox_mode=false",
            "/v1/x?token=a_test_1&token=b",
        ] {
            assert!(!is_sandbox_target(&url(no)), "{no}");
        }
    }

    #[test]
    fn says_what_and_how_much() {
        assert_eq!(amount(Some(&json!({ "amount": 500, "currency": "USD" }))).as_deref(), Some("500 USD"));
        assert_eq!(amount(Some(&json!({ "amount": "7" }))).as_deref(), Some("7"));
        assert_eq!(amount(Some(&json!({}))), None);
        let text = question("Refund", "ac_1", Some("500 USD (in minor units, such as cents)"));
        assert!(text.contains("LIVE") && text.contains("Refund") && text.contains("ac_1"));
        assert!(text.contains("Amount:  500 USD (in minor units, such as cents)"), "{text}");
    }

    #[test]
    fn only_yes_is_yes() {
        assert!(is_yes("y") && is_yes(" YES "));
        assert!(!is_yes("") && !is_yes("n") && !is_yes("yess"));
    }
}
