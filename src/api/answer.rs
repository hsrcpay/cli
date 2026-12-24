//! The API envelope: `{success, message, data, ...}` and `{success: false, message, error: {...}}`. Pure.

use serde_json::{Map, Value};

#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    /// The whole body; a string when it is not JSON.
    pub body: Value,
}

impl Answer {
    fn envelope(&self) -> Option<&Map<String, Value>> {
        self.body.as_object().filter(|fields| fields.contains_key("success"))
    }

    /// A list with paging fields next to `data`.
    pub fn is_paginated(&self) -> bool {
        self.envelope().is_some_and(|fields| {
            fields.get("data").is_some_and(Value::is_array)
                && fields.keys().any(|key| !["success", "message", "data"].contains(&key.as_str()))
        })
    }

    /// What `--output json` prints: `data`, or for a paginated list `data` with the paging fields.
    pub fn result(&self) -> Value {
        let Some(fields) = self.envelope() else { return self.body.clone() };
        if !self.is_paginated() {
            return fields.get("data").cloned().unwrap_or(Value::Null);
        }
        let mut fields = fields.clone();
        // `retain` keeps the order of the server; `remove` would swap.
        fields.retain(|key, _| key != "success" && key != "message");
        Value::Object(fields)
    }

    /// `data` of the envelope, or the body without one.
    pub fn data(&self) -> &Value {
        self.envelope().map_or(&self.body, |fields| fields.get("data").unwrap_or(&Value::Null))
    }
}

/// A refusal of the API.
#[derive(Clone, Debug, PartialEq)]
pub struct ApiError {
    pub status: u16,
    /// `details.code` when there is one, else `code`.
    pub code: String,
    pub message: String,
    pub param: Option<String>,
    pub request_id: Option<String>,
    pub details: Value,
    /// Seconds of the `Retry-After` header.
    pub retry_after: Option<u64>,
}

impl ApiError {
    pub fn parse(status: u16, body: &Value) -> Self {
        let error = &body["error"];
        let text = |value: &Value| value.as_str().map(str::to_owned);
        // The token endpoint uses `{"error": "code"}`; a proxy may send no envelope at all.
        let code = text(&error["details"]["code"]).or_else(|| text(&error["code"])).or_else(|| text(error));
        let message = text(&error["message"]).or_else(|| text(&body["message"]));
        Self {
            status,
            code: code.unwrap_or_else(|| format!("http_{status}")),
            message: message.unwrap_or_else(|| format!("The API answered HTTP {status}")),
            param: text(&error["param"]),
            request_id: text(&error["request_id"]),
            details: error["details"].clone(),
            retry_after: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_code_may_sit_in_details() {
        let body = json!({ "success": false, "message": "m", "error": {
            "type": "t", "code": "forbidden", "message": "Why", "param": "p", "request_id": "req_1",
            "details": { "code": "approval_required", "approval_id": "cap_1" } } });
        let error = ApiError::parse(403, &body);
        assert_eq!((error.code.as_str(), error.message.as_str()), ("approval_required", "Why"));
        assert_eq!((error.param.as_deref(), error.request_id.as_deref()), (Some("p"), Some("req_1")));
    }

    #[test]
    fn bodies_without_an_envelope() {
        assert_eq!(ApiError::parse(400, &json!({ "error": "invalid_grant" })).code, "invalid_grant");
        assert_eq!(ApiError::parse(502, &Value::String("<html>".into())).code, "http_502");
    }
}
