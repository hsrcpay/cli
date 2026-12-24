//! The public OpenAPI document as the compact catalog. Used by `examples/update-catalog.rs` and by
//! `tests/generator.rs`. Pure: the same document gives the same text.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

const METHODS: [&str; 5] = ["get", "post", "put", "patch", "delete"];
/// The document does not say that these answer with a file.
const DOWNLOADS: [&str; 1] = ["downloadDisputeEvidenceFile"];
/// Event streams, also where the document does not give the content type.
const STREAMS: [&str; 3] = ["streamCheckoutSessionEventsByToken", "streamPaymentEvents", "streamWebhookEvents"];
/// These answer with a file as text inside the data.
const EXPORTS: [&str; 1] = ["exportReport"];
const UNRELEASED: &str = "Not available yet.";
/// Help that says more than the document does: operation, field, help.
const HELP: [(&str, &str, &str); 2] = [
    ("searchAccountResources", "query", "At least 3 characters"),
    (
        "createWebhook",
        "enabled_events",
        r#"Event types to deliver, for example ["payment.succeeded"]; empty means none"#,
    ),
];
/// Sentences about the insides of the server, which mean nothing on a command line.
const INTERNAL: [&str; 5] = ["**200**", "DTO", "envelope", "JSON numbers/strings are coerced", "System actor only"];
/// Remarks of the same kind inside a sentence that is kept.
const REMARKS: [&str; 2] = [" (core shape)", " (or the actor's default)"];

/// The catalog file: one operation on a line, so that one can be read without the others.
pub fn generate(document: &Value) -> Result<String, String> {
    let operations = Document(document).operations()?;
    let lines: Vec<String> = operations.iter().map(|(id, op)| format!("{}:{op}", json!(id))).collect();
    Ok(format!("{{\n{}\n}}\n", lines.join(",\n")))
}

struct Document<'a>(&'a Value);

/// The members of `oneOf` or `anyOf`.
fn alternatives(schema: &Value) -> Option<&Vec<Value>> {
    schema["oneOf"].as_array().or_else(|| schema["anyOf"].as_array())
}

impl<'a> Document<'a> {
    fn resolve(&self, mut schema: &'a Value) -> &'a Value {
        while let Some(reference) = schema["$ref"].as_str() {
            match self.0.pointer(reference.trim_start_matches('#')) {
                Some(target) => schema = target,
                None => break,
            }
        }
        schema
    }

    fn operations(&self) -> Result<BTreeMap<String, Value>, String> {
        let paths = self.0["paths"].as_object().ok_or("the document has no paths")?;
        let mut operations = BTreeMap::new();
        for (path, item) in paths {
            for method in METHODS.iter().filter(|method| item.get(**method).is_some()) {
                let operation = &item[*method];
                if operation["description"].as_str().is_some_and(|text| text.starts_with(UNRELEASED)) {
                    continue;
                }
                let id = operation["operationId"].as_str().ok_or_else(|| format!("{path} has no operationId"))?;
                operations.insert(id.to_owned(), self.operation(id, method, path, item, operation));
            }
        }
        Ok(operations)
    }

    fn operation(&self, id: &str, method: &str, path: &str, item: &'a Value, operation: &'a Value) -> Value {
        let mut fields = Vec::new();
        let parameters =
            [&item["parameters"], &operation["parameters"]].into_iter().filter_map(Value::as_array).flatten();
        for parameter in parameters {
            let parameter = self.resolve(parameter);
            let (Some(name), Some(place @ ("path" | "query"))) = (parameter["name"].as_str(), parameter["in"].as_str())
            else {
                continue;
            };
            let required = parameter["required"] == true && !self.has_default(&parameter["schema"]);
            fields.push(self.field(id, name, place, &parameter["schema"], &parameter["description"], required));
        }

        let content = &operation["requestBody"]["content"];
        let json_body = &content["application/json"]["schema"];
        let body = if json_body.is_null() { &content["multipart/form-data"]["schema"] } else { json_body };
        if !body.is_null() {
            for (name, (schema, required)) in self.properties(body) {
                let mut field = self.field(id, &name, "body", schema, &Value::Null, required);
                self.merge_shapes(&mut field, body, &name);
                fields.push(field);
            }
        }

        let mut out = Map::new();
        out.insert("method".into(), method.to_uppercase().into());
        let trimmed = path.trim_end_matches('/');
        out.insert("path".into(), trimmed.into());
        out.insert("summary".into(), clean(operation["summary"].as_str().unwrap_or(id)).into());
        let description = operation["description"].as_str().map(clean).filter(|text| !text.is_empty());
        if let Some(description) = description {
            out.insert("description".into(), description.into());
        }
        if !body.is_null() {
            out.insert("body".into(), true.into());
        }
        if self.is_open(body) {
            out.insert("open".into(), true.into());
        }
        if let Some(paging) = self.paging(operation, &fields) {
            out.insert("paging".into(), paging.into());
        }
        if DOWNLOADS.contains(&id) {
            out.insert("download".into(), true.into());
        }
        let streams = !operation["responses"]["200"]["content"]["text/event-stream"].is_null();
        if streams || STREAMS.contains(&id) {
            out.insert("stream".into(), true.into());
        }
        if EXPORTS.contains(&id) {
            out.insert("export".into(), true.into());
        }
        if !fields.is_empty() {
            out.insert("fields".into(), fields.into());
        }
        let returns = self.returns(operation);
        if !returns.is_empty() {
            out.insert("returns".into(), json!(returns));
        }
        Value::Object(out)
    }

    /// Body fields with whether they are required. Of alternative shapes all fields are taken, and required is what
    /// every shape requires; combined shapes (`allOf`) require what any part requires.
    fn properties(&self, schema: &'a Value) -> BTreeMap<String, (&'a Value, bool)> {
        let schema = self.resolve(schema);
        let mut out: BTreeMap<String, (&'a Value, bool)> = BTreeMap::new();
        if let Some(shapes) = alternatives(schema) {
            let shapes: Vec<_> = shapes.iter().map(|shape| self.properties(shape)).collect();
            for shape in &shapes {
                for (name, (field, _)) in shape {
                    let required = shapes.iter().all(|other| other.get(name).is_some_and(|(_, required)| *required));
                    out.entry(name.clone()).or_insert((*field, required));
                }
            }
            return out;
        }
        for part in schema["allOf"].as_array().into_iter().flatten() {
            for (name, (field, required)) in self.properties(part) {
                out.entry(name).or_insert((field, false)).1 |= required;
            }
        }
        for (name, field) in schema["properties"].as_object().into_iter().flatten() {
            let listed = schema["required"].as_array().is_some_and(|names| names.iter().any(|n| n == name));
            out.insert(name.clone(), (field, listed && !self.has_default(field)));
        }
        out
    }

    /// The schemas `name` has in the shapes of a body.
    fn variants(&self, schema: &'a Value, name: &str) -> Vec<&'a Value> {
        let schema = self.resolve(schema);
        if let Some(shapes) = alternatives(schema) {
            return shapes.iter().flat_map(|shape| self.variants(shape, name)).collect();
        }
        let parts = schema["allOf"].as_array().into_iter().flatten();
        let inner = parts.flat_map(|part| self.variants(part, name));
        inner.chain(schema["properties"].get(name)).collect()
    }

    /// The values `name` may take in any shape of `body`, in document order; empty when a shape takes any text.
    fn values(&self, body: &'a Value, name: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for schema in self.variants(body, name).into_iter().filter(|schema| !self.is_null(schema)) {
            let (_, values) = self.kind(self.resolve(schema), "body");
            if values.is_empty() {
                return values;
            }
            for value in values {
                if !out.contains(&value) {
                    out.push(value);
                }
            }
        }
        out
    }

    /// A field of several shapes takes the values of all of them, and help that fits only one is left out.
    fn merge_shapes(&self, field: &mut Value, body: &'a Value, name: &str) {
        let variants = self.variants(body, name);
        let Some(field) = field.as_object_mut().filter(|_| variants.len() > 1) else { return };
        let values = self.values(body, name);
        if values.is_empty() {
            field.shift_remove("enum");
        } else {
            field.insert("enum".into(), values.into());
        }
        let text = |schema: &'a Value| {
            let resolved = self.resolve(schema);
            [&schema["description"], &resolved["description"], &resolved["title"]].into_iter().find_map(Value::as_str)
        };
        if variants.iter().any(|schema| text(schema) != text(variants[0])) {
            field.shift_remove("help");
        }
    }

    /// Whether the body takes fields the document does not name.
    fn is_open(&self, schema: &'a Value) -> bool {
        let schema = self.resolve(schema);
        let extra = schema.get("additionalProperties").is_some_and(|extra| extra != &Value::Bool(false));
        let parts = [&schema["oneOf"], &schema["anyOf"], &schema["allOf"]];
        extra || parts.into_iter().filter_map(Value::as_array).flatten().any(|part| self.is_open(part))
    }

    /// The document calls a field with a default required, but the API takes a request without it.
    fn has_default(&self, schema: &'a Value) -> bool {
        schema.get("default").is_some() || self.resolve(schema).get("default").is_some()
    }

    /// A shape that only says `null` is allowed.
    fn is_null(&self, schema: &'a Value) -> bool {
        let schema = self.resolve(schema);
        let shaped = ["properties", "items", "enum", "anyOf", "oneOf", "allOf", "format"];
        schema["type"] == "null"
            || schema["nullable"] == true
                && schema.get("type").is_none()
                && shaped.iter().all(|k| schema.get(k).is_none())
    }

    fn is_nullable(&self, schema: &'a Value) -> bool {
        let resolved = self.resolve(schema);
        schema["nullable"] == true
            || resolved["nullable"] == true
            || alternatives(resolved).into_iter().flatten().any(|shape| self.is_null(shape) || self.is_nullable(shape))
    }

    fn field(
        &self,
        operation: &str,
        name: &str,
        place: &str,
        schema: &'a Value,
        description: &Value,
        required: bool,
    ) -> Value {
        let resolved = self.resolve(schema);
        let (kind, values) = self.kind(resolved, place);
        let mut out = Map::new();
        out.insert("name".into(), name.into());
        out.insert("in".into(), place.into());
        out.insert("type".into(), kind.into());
        if !values.is_empty() {
            out.insert("enum".into(), values.into());
        }
        if required {
            out.insert("required".into(), true.into());
        }
        // Only a body can carry a null.
        if place == "body" && self.is_nullable(schema) {
            out.insert("nullable".into(), true.into());
        }
        let own = HELP.iter().find(|(id, field, _)| *id == operation && *field == name).map(|(.., help)| *help);
        let documented = [description, &schema["description"], &resolved["description"], &resolved["title"]];
        let help = own.map(str::to_owned).or_else(|| documented.into_iter().find_map(Value::as_str).map(clean));
        // Help that only repeats the name is left to the command line, which words it better.
        if let Some(help) = help.filter(|help| !help.is_empty() && squash(help) != squash(name)) {
            out.insert("help".into(), help.into());
        }
        Value::Object(out)
    }

    /// The type a command line value is read as, and the values it may take.
    fn kind(&self, schema: &'a Value, place: &str) -> (&'static str, Vec<String>) {
        let strings = |schema: &Value| -> Vec<String> {
            let values = schema["enum"].as_array().into_iter().flatten();
            values.filter_map(Value::as_str).map(str::to_owned).collect()
        };
        if let Some(shapes) = alternatives(schema) {
            let shapes: Vec<_> =
                shapes.iter().filter(|shape| !self.is_null(shape)).map(|shape| self.resolve(shape)).collect();
            if let [only] = shapes.as_slice() {
                return self.kind(only, place);
            }
            if place == "query" {
                return match shapes.iter().find_map(|shape| shape.get("items")) {
                    Some(items) => ("list", strings(self.resolve(items))),
                    None => ("string", Vec::new()),
                };
            }
            let kinds: Vec<_> = shapes.iter().map(|shape| self.kind(shape, place).0).collect();
            let all_objects = kinds.iter().all(|kind| *kind == "object");
            return (if all_objects { "object" } else { "any" }, Vec::new());
        }
        if schema["format"] == "binary" {
            return ("file", Vec::new());
        }
        match schema["type"].as_str() {
            Some("array") if place == "query" => ("list", strings(self.resolve(&schema["items"]))),
            Some("array") => ("array", Vec::new()),
            Some("object") => ("object", Vec::new()),
            Some("integer") => ("integer", Vec::new()),
            Some("number") => ("number", Vec::new()),
            Some("boolean") => ("boolean", Vec::new()),
            Some("string") => ("string", strings(schema)),
            // A query is text; only a body can tell JSON from a string.
            _ if place == "query" => ("string", Vec::new()),
            _ => ("any", Vec::new()),
        }
    }

    /// `page`: numbered pages with a page count. `cursor`: `entries` followed with `starting_after`.
    fn paging(&self, operation: &'a Value, fields: &[Value]) -> Option<&'static str> {
        let takes = |name: &str| fields.iter().any(|field| field["name"] == name && field["in"] == "query");
        let properties = &self.answer(operation)["properties"];
        if takes("page") && !properties["pages"].is_null() {
            return Some("page");
        }
        let data = self.resolve(&properties["data"]);
        let follows = ["next_cursor", "has_more"].iter().any(|name| !data["properties"][*name].is_null());
        (takes("starting_after") && follows).then_some("cursor")
    }

    fn answer(&self, operation: &'a Value) -> &'a Value {
        let responses = &operation["responses"];
        let success = ["200", "201", "202"].iter().map(|code| &responses[*code]).find(|r| !r.is_null());
        let response = success.unwrap_or(&Value::Null);
        self.resolve(&response["content"]["application/json"]["schema"])
    }

    /// The names a table column may have: of `data` (or of its rows) under "", of each list inside it under the
    /// list's name. Fields of a nested object are `object.field`.
    fn returns(&self, operation: &'a Value) -> BTreeMap<String, BTreeSet<String>> {
        let mut out = BTreeMap::new();
        let Some((data, _)) = self.properties(self.answer(operation)).remove("data") else { return out };
        let data = self.items(data).unwrap_or(data);
        for (name, (field, _)) in self.properties(data) {
            if let Some(items) = self.items(field) {
                out.insert(name.clone(), self.names(items));
            }
        }
        out.insert(String::new(), self.names(data));
        out.retain(|_, names| !names.is_empty());
        out
    }

    /// The schema of the entries when `schema` is a list.
    fn items(&self, schema: &'a Value) -> Option<&'a Value> {
        let schema = self.resolve(schema);
        let nested = alternatives(schema).into_iter().flatten().find_map(|shape| self.items(shape));
        schema.get("items").or(nested)
    }

    fn names(&self, schema: &'a Value) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for (name, (field, _)) in self.properties(schema) {
            out.extend(self.properties(field).keys().map(|inner| format!("{name}.{inner}")));
            out.insert(name);
        }
        out
    }
}

/// Letters and digits in lower case, to tell whether a help text says anything.
fn squash(text: &str) -> String {
    text.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

/// ASCII punctuation, and nothing about the server's insides.
fn clean(text: &str) -> String {
    let text = text.replace(['\u{2013}', '\u{2014}'], "-").replace('\u{2019}', "'");
    let text = REMARKS.iter().fold(text, |text, remark| text.replace(remark, ""));
    let internal = |sentence: &str| {
        sentence.trim().trim_end_matches('.') == "Reserved" || INTERNAL.iter().any(|mark| sentence.contains(mark))
    };
    let lines: Vec<String> = text
        .split('\n')
        .map(|line| line.split_inclusive(". ").filter(|s| !internal(s)).collect::<String>().trim_end().to_owned())
        .collect();
    lines.join("\n").trim().to_owned()
}
