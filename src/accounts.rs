//! Accounts of a sign-in. The chosen account is always a live one; its sandbox is found when needed.

use serde::Deserialize;
use serde_json::Value;

use crate::api::{Answer, ApiClient, Request};
use crate::error::CliError;

/// Sandbox account ids carry this.
const SANDBOX_MARK: &str = "test_";

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Account {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    /// Set on a sandbox account: its live account.
    #[serde(default)]
    pub prod_account_id: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
}

impl Account {
    pub fn is_sandbox(&self) -> bool {
        self.prod_account_id.is_some() || is_sandbox_id(&self.id)
    }

    pub fn name(&self) -> &str {
        self.name.as_deref().unwrap_or_default()
    }
}

pub fn is_sandbox_id(id: &str) -> bool {
    id.contains(SANDBOX_MARK)
}

/// An id goes into paths and queries, so only plain ones are taken.
pub fn check_id(id: &str) -> Result<(), CliError> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
        return Err(CliError::usage("invalid_account", "An account id has letters, digits, `_` and `-` only"));
    }
    Ok(())
}

/// Every account of the sign-in, live and sandbox.
pub async fn fetch(client: &ApiClient) -> Result<(Vec<Account>, Answer), CliError> {
    let answer = client.call(Request::get("/v1/accounts", "List accounts")).await?;
    let accounts = parse_list(answer.data())?;
    Ok((accounts, answer))
}

pub fn parse_list(data: &Value) -> Result<Vec<Account>, CliError> {
    Vec::<Account>::deserialize(data)
        .map_err(|_| CliError::failed("unexpected_answer", "The API sent an unexpected list of accounts"))
}

/// The sandbox of `live`: the oldest by creation time, then by id.
pub fn sandbox_of<'a>(accounts: &'a [Account], live: &str) -> Option<&'a Account> {
    accounts
        .iter()
        .filter(|account| account.prod_account_id.as_deref() == Some(live))
        .min_by_key(|account| (&account.created_at, &account.id))
}

/// The live accounts, by name and id.
pub fn live_accounts(accounts: &[Account]) -> Vec<&Account> {
    let mut live: Vec<&Account> = accounts.iter().filter(|account| !account.is_sandbox()).collect();
    live.sort_by_key(|account| (account.name(), account.id.as_str()));
    live
}

/// A live account by id or exact name.
pub fn find_live<'a>(accounts: &'a [Account], wanted: &str) -> Result<&'a Account, CliError> {
    let live = live_accounts(accounts);
    if let Some(account) = live.iter().find(|account| account.id == wanted) {
        return Ok(account);
    }
    let named: Vec<&Account> = live.into_iter().filter(|account| account.name() == wanted).collect();
    match named.as_slice() {
        [account] => Ok(account),
        [] => {
            let message = "No live account has that id or name. See `hsrcpay accounts list`.";
            Err(CliError::usage("account_not_found", message))
        }
        _ => Err(CliError::usage("account_ambiguous", "Several accounts have that name; use the id")),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn accounts() -> Vec<Account> {
        parse_list(&json!([
            { "id": "ac_b", "name": "Shop", "prod_account_id": null },
            { "id": "ac_a", "name": "Books" },
            { "id": "ac_test_2", "name": "S2", "prod_account_id": "ac_b", "created_at": "2026-02-01" },
            { "id": "ac_test_1", "name": "S1", "prod_account_id": "ac_b", "created_at": "2026-01-01" },
            { "id": "ac_c", "name": "Books" },
        ]))
        .unwrap()
    }

    #[test]
    fn the_oldest_sandbox_of_an_account() {
        assert_eq!(sandbox_of(&accounts(), "ac_b").unwrap().id, "ac_test_1");
        assert!(sandbox_of(&accounts(), "ac_a").is_none());
    }

    #[test]
    fn by_id_or_unambiguous_name() {
        let accounts = accounts();
        assert_eq!(find_live(&accounts, "ac_a").unwrap().id, "ac_a");
        assert_eq!(find_live(&accounts, "Shop").unwrap().id, "ac_b");
        assert_eq!(find_live(&accounts, "Books").unwrap_err().code, "account_ambiguous");
        assert_eq!(find_live(&accounts, "ac_test_1").unwrap_err().code, "account_not_found");
        assert_eq!(find_live(&accounts, "S1").unwrap_err().code, "account_not_found");
    }

    #[test]
    fn live_accounts_by_name() {
        let ids: Vec<_> = live_accounts(&accounts()).iter().map(|a| a.id.clone()).collect();
        assert_eq!(ids, ["ac_a", "ac_c", "ac_b"]);
    }

    #[test]
    fn ids_are_plain() {
        assert!(check_id("ac_test_1-x").is_ok());
        for bad in ["", "a/b", "a?b", "..", "a b"] {
            assert!(check_id(bad).is_err(), "{bad}");
        }
    }
}
