//! A request that waits for a person: `approval_required` and `permission_required`.

use std::time::{Duration, SystemTime};

use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::answer::ApiError;
use crate::error::CliError;
use crate::output::sanitize;

/// Pause between two sends while waiting.
pub const POLL: Duration = Duration::from_secs(3);
/// Waiting limit of a permission, and of an approval without a readable expiry.
pub const LIMIT: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pending {
    Approval { url: String, id: Option<String>, expires_at: Option<String> },
    Permission { url: String, missing: Vec<String> },
}

impl Pending {
    pub fn of(error: &ApiError) -> Option<Self> {
        if error.status != 403 {
            return None;
        }
        let text = |key: &str| error.details[key].as_str().map(str::to_owned);
        match error.code.as_str() {
            "approval_required" => Some(Self::Approval {
                url: text("approval_url")?,
                id: text("approval_id"),
                expires_at: text("expires_at"),
            }),
            "permission_required" => {
                let missing = error.details["missing"].as_array().into_iter().flatten();
                Some(Self::Permission {
                    url: text("upgrade_url")?,
                    missing: missing.filter_map(Value::as_str).map(str::to_owned).collect(),
                })
            }
            _ => None,
        }
    }

    pub fn url(&self) -> &str {
        match self {
            Self::Approval { url, .. } | Self::Permission { url, .. } => url,
        }
    }

    /// Until when to wait: the expiry of an approval, when that is ahead of this clock by at most [`LIMIT`].
    pub fn deadline(&self, now: SystemTime) -> SystemTime {
        let left = match self {
            Self::Approval { expires_at: Some(at), .. } => OffsetDateTime::parse(at, &Rfc3339)
                .ok()
                .and_then(|at| Duration::try_from(at - OffsetDateTime::from(now)).ok()),
            _ => None,
        };
        // A wrong local clock or a strange date must neither end the wait at once nor overflow.
        now + left.filter(|left| !left.is_zero() && *left <= LIMIT).unwrap_or(LIMIT)
    }

    /// Whether `next` waits for the same thing; a new approval id means the old one is over.
    pub fn same_as(&self, next: &Self) -> bool {
        match (self, next) {
            (Self::Approval { id: a, .. }, Self::Approval { id: b, .. }) => a == b,
            (Self::Permission { missing: a, .. }, Self::Permission { missing: b, .. }) => a == b,
            _ => false,
        }
    }

    pub fn what(&self) -> String {
        match self {
            Self::Approval { .. } => "This request needs your approval.".to_owned(),
            Self::Permission { missing, .. } => {
                let missing = sanitize::line(&missing.join(", "));
                format!("This sign-in does not have the permission for this ({missing}).")
            }
        }
    }

    /// The exit 3 error: nothing was done and a person has to act.
    pub fn refusal(&self, ending: &str) -> CliError {
        let message = format!("{} Open {} {ending}", self.what(), sanitize::line(self.url()));
        match self {
            Self::Approval { url, id, expires_at } => CliError::needs_person("approval_required", message)
                .with("approval_url", url.clone())
                .with("approval_id", id.clone())
                .with("expires_at", expires_at.clone()),
            Self::Permission { url, missing } => CliError::needs_person("permission_required", message)
                .with("upgrade_url", url.clone())
                .with("missing", missing.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::UNIX_EPOCH;

    use serde_json::json;

    use super::*;

    fn error(code: &str, details: Value) -> ApiError {
        ApiError::parse(403, &json!({ "error": { "code": code, "message": "m", "details": details } }))
    }

    #[test]
    fn reads_both_kinds() {
        let details = json!({ "approval_url": "u", "approval_id": "cap_1", "expires_at": "1970-01-01T00:01:00Z" });
        let approval = Pending::of(&error("approval_required", details)).unwrap();
        assert_eq!(approval.deadline(UNIX_EPOCH), UNIX_EPOCH + Duration::from_secs(60));
        let details = json!({ "upgrade_url": "u", "missing": ["payment.refund"] });
        let permission = Pending::of(&error("permission_required", details)).unwrap();
        assert_eq!(permission.deadline(UNIX_EPOCH), UNIX_EPOCH + LIMIT);
        assert!(!approval.same_as(&permission));
        assert_eq!(permission.refusal("x").details["missing"], json!(["payment.refund"]));
    }

    #[test]
    fn a_strange_expiry_waits_the_usual_time() {
        let now = UNIX_EPOCH + Duration::from_secs(1_767_225_600);
        let expiring = |at: &str| {
            let approval = Pending::Approval { url: "u".into(), id: None, expires_at: Some(at.into()) };
            approval.deadline(now).duration_since(now).unwrap()
        };
        assert_eq!(expiring("2026-01-01T00:02:00Z"), Duration::from_secs(120));
        for at in ["2026-01-01T00:00:00Z", "2025-01-01T00:00:00Z", "2030-01-01T00:00:00Z", "1000-01-01T00:00:00Z", "x"]
        {
            assert_eq!(expiring(at), LIMIT, "{at}");
        }
    }

    #[test]
    fn a_partly_granted_permission_is_a_new_wait() {
        let permission = |missing: &[&str]| Pending::Permission {
            url: "u".into(),
            missing: missing.iter().map(|m| (*m).to_owned()).collect(),
        };
        assert!(permission(&["a", "b"]).same_as(&permission(&["a", "b"])));
        assert!(!permission(&["a", "b"]).same_as(&permission(&["b"])));
    }

    #[test]
    fn without_a_link_it_is_a_plain_refusal() {
        assert_eq!(Pending::of(&error("permission_required", json!({}))), None);
        assert_eq!(Pending::of(&error("approval_denied", json!({ "approval_url": "u" }))), None);
    }
}
