//! Writes `src/api/catalog/operations.json` from the public OpenAPI document:
//! `cargo run --example update-catalog -- <path to v1.json>`. The same document gives the same file.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;

use serde_json::{Map, Value, json};

const METHODS: [&str; 5] = ["get", "post", "put", "patch", "delete"];
/// The document does not say that these answer with a file.
const DOWNLOADS: [&str; 1] = ["downloadDisputeEvidenceFile"];

fn main() -> ExitCode {
    match update() {
        Ok(count) => {
            eprintln!("Wrote {count} operations.");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn update() -> Result<usize, String> {
    let source = std::env::args_os().nth(1).ok_or("give the path of the OpenAPI document")?;
    let text = std::fs::read_to_string(source).map_err(|error| format!("cannot read the document: {error}"))?;
    let document: Value = serde_json::from_str(&text).map_err(|error| format!("not JSON: {error}"))?;
    let operations = Document(&document).operations()?;

    // One operation on a line, so that one can be read without the others.
    let lines: Vec<String> = operations.iter().map(|(id, op)| format!("{}:{op}", json!(id))).collect();
    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/api/catalog/operations.json");
    std::fs::write(&out, format!("{{\n{}\n}}\n", lines.join(",\n"))).map_err(|error| error.to_string())?;
    Ok(operations.len())
}

struct Document<'a>(&'a Value);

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
            fields.push(self.field(name, place, &parameter["schema"], &parameter["description"], required));
        }

        let content = &operation["requestBody"]["content"];
        let json_body = &content["application/json"]["schema"];
        let body = if json_body.is_null() { &content["multipart/form-data"]["schema"] } else { json_body };
        if !body.is_null() {
            for (name, (schema, required)) in self.properties(body) {
                fields.push(self.field(&name, "body", schema, &Value::Null, required));
            }
        }

        let mut out = Map::new();
        out.insert("method".into(), method.to_uppercase().into());
        let trimmed = path.trim_end_matches('/');
        out.insert("path".into(), trimmed.into());
        out.insert("summary".into(), clean(operation["summary"].as_str().unwrap_or(id)).into());
        if let Some(description) = operation["description"].as_str() {
            out.insert("description".into(), clean(description).into());
        }
        if !body.is_null() {
            out.insert("body".into(), true.into());
        }
        if let Some(paging) = self.paging(operation, &fields) {
            out.insert("paging".into(), paging.into());
        }
        if DOWNLOADS.contains(&id) {
            out.insert("download".into(), true.into());
        }
        if !fields.is_empty() {
            out.insert("fields".into(), fields.into());
        }
        Value::Object(out)
    }

    /// Body fields with whether they are required. Of alternative shapes all fields are taken, and required is what
    /// every shape requires.
    fn properties(&self, schema: &'a Value) -> BTreeMap<String, (&'a Value, bool)> {
        let schema = self.resolve(schema);
        let mut out = BTreeMap::new();
        if let Some(shapes) = schema["oneOf"].as_array().or_else(|| schema["anyOf"].as_array()) {
            let shapes: Vec<_> = shapes.iter().map(|shape| self.properties(shape)).collect();
            for shape in &shapes {
                for (name, (field, _)) in shape {
                    let required = shapes.iter().all(|other| other.get(name).is_some_and(|(_, required)| *required));
                    out.entry(name.clone()).or_insert((*field, required));
                }
            }
            return out;
        }
        for (name, field) in schema["properties"].as_object().into_iter().flatten() {
            let listed = schema["required"].as_array().is_some_and(|names| names.iter().any(|n| n == name));
            out.insert(name.clone(), (field, listed && !self.has_default(field)));
        }
        out
    }

    /// The document calls a field with a default required, but the API takes a request without it.
    fn has_default(&self, schema: &'a Value) -> bool {
        schema.get("default").is_some() || self.resolve(schema).get("default").is_some()
    }

    fn field(&self, name: &str, place: &str, schema: &'a Value, description: &Value, required: bool) -> Value {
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
        let help = [description, &schema["description"], &resolved["description"], &resolved["title"]];
        if let Some(help) = help.into_iter().find_map(Value::as_str) {
            out.insert("help".into(), clean(help).into());
        }
        Value::Object(out)
    }

    /// The type a command line value is read as, and the values it may take.
    fn kind(&self, schema: &'a Value, place: &str) -> (&'static str, Vec<String>) {
        let strings = |schema: &Value| -> Vec<String> {
            let values = schema["enum"].as_array().into_iter().flatten();
            values.filter_map(Value::as_str).map(str::to_owned).collect()
        };
        if let Some(shapes) = schema["anyOf"].as_array().or_else(|| schema["oneOf"].as_array()) {
            let shapes: Vec<_> = shapes.iter().map(|shape| self.resolve(shape)).collect();
            if place == "query" {
                let items = shapes.iter().find_map(|shape| shape.get("items"));
                return ("list", items.map(|items| strings(self.resolve(items))).unwrap_or_default());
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
            _ => ("any", Vec::new()),
        }
    }

    /// `page`: numbered pages with a page count. `cursor`: `entries` followed with `starting_after`.
    fn paging(&self, operation: &'a Value, fields: &[Value]) -> Option<&'static str> {
        let takes = |name: &str| fields.iter().any(|field| field["name"] == name && field["in"] == "query");
        let answer = self.resolve(&operation["responses"]["200"]["content"]["application/json"]["schema"]);
        let properties = &answer["properties"];
        if takes("page") && !properties["pages"].is_null() {
            return Some("page");
        }
        let data = self.resolve(&properties["data"]);
        let follows = ["next_cursor", "has_more"].iter().any(|name| !data["properties"][*name].is_null());
        (takes("starting_after") && follows).then_some("cursor")
    }
}

/// ASCII dashes only, and no address or setting of a developer machine.
fn clean(text: &str) -> String {
    let mut text = text.replace(['\u{2013}', '\u{2014}'], "-");
    if let Some(start) = text.find(" (e.g. http://localhost:")
        && let Some(end) = text[start..].find(')')
    {
        text.replace_range(start..=start + end, "");
    }
    if let Some(start) = text.find(" Optional when backend ") {
        text.truncate(start);
    }
    text.trim().to_owned()
}
