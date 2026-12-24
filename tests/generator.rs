//! The catalog generator on a small document.
#![allow(clippy::unwrap_used)]

#[path = "../build_support/catalog.rs"]
mod catalog;

use serde_json::{Value, json};

fn document() -> Value {
    let body = json!({ "type": "object", "required": ["limit", "name", "kind"], "properties": {
        "name": { "type": "string" },
        "limit": { "type": "integer", "default": 10 },
        "kind": { "anyOf": [{ "type": "string" }, { "nullable": true }] },
        "note": { "type": "string", "nullable": true },
        "amount": { "oneOf": [{ "type": "integer" }, { "type": "string" }] } } });
    let shapes = json!({ "oneOf": [
        { "type": "object", "required": ["a", "b"], "properties": { "a": { "type": "string" }, "b": {} } },
        { "type": "object", "required": ["a"], "properties": { "a": { "type": "string" } } } ] });
    let open = json!({ "anyOf": [
        { "type": "object", "properties": {}, "additionalProperties": false },
        { "type": "object", "additionalProperties": {} } ] });
    let kind = |value: &str, help: &str| {
        json!({ "type": "object", "properties": {
            "kind": { "type": "string", "enum": [value], "description": help },
            "same": { "type": "string", "enum": ["x", value], "description": "In every shape" },
            "text": { "type": "string", "enum": [value] } } })
    };
    let mut any = kind("c", "C");
    any["properties"] = json!({ "text": { "type": "string" } });
    let kinds = json!({ "oneOf": [kind("a", "A"), kind("b", "B"), any] });
    let request = |schema: &Value| json!({ "content": { "application/json": { "schema": schema } } });
    let answer = json!({ "202": { "content": { "application/json": { "schema": { "properties": { "data": {
        "type": "array", "items": { "properties": {
            "id": {}, "plan": { "type": "object", "properties": { "name": {} } } } } } } } } } } });
    json!({ "paths": {
        "/v1/things/": {
            "get": { "operationId": "listThings", "summary": "List things", "parameters": [
                { "name": "status", "in": "query", "schema": { "anyOf": [
                    { "type": "string" }, { "type": "array", "items": { "enum": ["on", "off"] } } ] } },
                { "name": "since", "in": "query", "schema": {} } ] },
            "post": { "operationId": "createThing", "summary": "Create a thing",
                "description": "Makes one (core shape) for you (or the actor\u{2019}s default). The **200** envelope is \
                    a DTO. Reserved. System actor only here. It\u{2019}s kept.",
                "requestBody": request(&body), "responses": answer } },
        "/v1/shapes": { "post": { "operationId": "shape", "requestBody": request(&shapes) } },
        "/v1/open": { "post": { "operationId": "open", "requestBody": request(&open) } },
        "/v1/kinds": { "post": { "operationId": "kinds", "requestBody": request(&kinds) } },
        "/v1/feed": { "get": { "operationId": "feed", "responses": { "200": { "content": {
            "text/event-stream": { "schema": {} } } } } } },
        "/v1/payments/{id}/events": { "get": { "operationId": "streamPaymentEvents" } },
        "/v1/later": { "get": { "operationId": "later", "description": "Not available yet. Soon." } } } })
}

#[test]
fn a_small_document() {
    let text = catalog::generate(&document()).unwrap();
    assert_eq!(text, catalog::generate(&document()).unwrap());
    let catalog: Value = serde_json::from_str(&text).unwrap();
    let field = |id: &str, name: &str| {
        let fields = catalog[id]["fields"].as_array().unwrap();
        fields.iter().find(|field| field["name"] == name).unwrap().clone()
    };
    assert!(catalog.get("later").is_none());
    assert_eq!(catalog["listThings"]["path"], "/v1/things");
    assert_eq!(
        field("listThings", "status"),
        json!({ "name": "status", "in": "query", "type": "list",
        "enum": ["on", "off"] })
    );
    assert_eq!(field("listThings", "since")["type"], "string");

    let create = &catalog["createThing"];
    assert_eq!(create["description"], "Makes one for you. It's kept.");
    assert_eq!(create["returns"], json!({ "": ["id", "plan", "plan.name"] }));
    assert!(create.get("open").is_none());
    assert_eq!(field("createThing", "name")["required"], true);
    // A default makes a field optional.
    assert!(field("createThing", "limit").get("required").is_none());
    assert_eq!(
        (&field("createThing", "kind")["type"], &field("createThing", "kind")["nullable"]),
        (&json!("string"), &json!(true))
    );
    assert_eq!(field("createThing", "note")["nullable"], true);
    assert_eq!(field("createThing", "amount")["type"], "any");

    assert_eq!(field("shape", "a")["required"], true);
    assert!(field("shape", "b").get("required").is_none());
    assert_eq!(catalog["open"]["open"], true);

    // Every shape's values, in document order; help that fits only one shape is dropped.
    assert_eq!(field("kinds", "kind"), json!({ "name": "kind", "in": "body", "type": "string", "enum": ["a", "b"] }));
    assert_eq!(field("kinds", "same")["enum"], json!(["x", "a", "b"]));
    assert_eq!(field("kinds", "same")["help"], "In every shape");
    // One shape takes any text.
    assert!(field("kinds", "text").get("enum").is_none());

    assert_eq!(catalog["feed"]["stream"], true);
    assert_eq!(catalog["streamPaymentEvents"]["stream"], true);
    assert!(catalog["listThings"].get("stream").is_none());
}
