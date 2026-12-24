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
                "description": "Makes one. The **200** envelope is a DTO. Reserved. It\u{2019}s kept.",
                "requestBody": request(&body), "responses": answer } },
        "/v1/shapes": { "post": { "operationId": "shape", "requestBody": request(&shapes) } },
        "/v1/open": { "post": { "operationId": "open", "requestBody": request(&open) } },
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
    assert_eq!(create["description"], "Makes one. It's kept.");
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
}
