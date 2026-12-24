//! Text tables for people. Pure.

use serde_json::{Map, Value};

use super::sanitize;

/// Columns of a list whose command names none.
const DEFAULT_COLUMNS: [&str; 6] = ["id", "name", "status", "amount", "currency", "created_at"];

/// One value as one line. Nested values are compact JSON.
pub fn cell(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => sanitize::line(text),
        other => sanitize::line(&other.to_string()),
    }
}

/// The wanted columns that some row has; else the default ones; else the fields of the first row.
fn columns(rows: &[&Map<String, Value>], wanted: &[&str]) -> Vec<String> {
    let present = |names: &[&str]| -> Vec<String> {
        names.iter().filter(|name| rows.iter().any(|row| row.contains_key(**name))).map(|name| (*name).into()).collect()
    };
    for names in [wanted, &DEFAULT_COLUMNS] {
        let found = present(names);
        if !found.is_empty() {
            return found;
        }
    }
    rows.first().map(|row| row.keys().cloned().collect()).unwrap_or_default()
}

pub fn list(rows: &[Value], wanted: &[&str]) -> String {
    let objects: Vec<&Map<String, Value>> = rows.iter().filter_map(Value::as_object).collect();
    if objects.len() != rows.len() {
        return rows.iter().map(cell).collect::<Vec<_>>().join("\n");
    }
    let columns = columns(&objects, wanted);
    let mut table = vec![columns.iter().map(|name| sanitize::line(name).to_uppercase()).collect::<Vec<_>>()];
    table.extend(objects.iter().map(|row| columns.iter().map(|c| row.get(c).map(cell).unwrap_or_default()).collect()));
    align(&table)
}

/// `key  value` lines of one object.
pub fn object(fields: &Map<String, Value>) -> String {
    let rows: Vec<Vec<String>> = fields.iter().map(|(k, v)| vec![sanitize::line(k), cell(v)]).collect();
    align(&rows)
}

fn align(rows: &[Vec<String>]) -> String {
    let count = rows.iter().map(Vec::len).max().unwrap_or(0);
    let width = |i: usize| rows.iter().filter_map(|row| row.get(i)).map(|c| c.chars().count()).max().unwrap_or(0);
    let widths: Vec<usize> = (0..count).map(width).collect();
    let line = |row: &Vec<String>| {
        let padded: Vec<String> = row.iter().zip(&widths).map(|(cell, width)| format!("{cell:<width$}")).collect();
        padded.join("  ").trim_end().to_owned()
    };
    rows.iter().map(line).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn wanted_columns_in_order_and_aligned() {
        let rows = [json!({ "id": "pmt_1", "amount": 5, "x": 1 }), json!({ "id": "pmt_22", "amount": null })];
        assert_eq!(list(&rows, &["amount", "id", "none"]), "AMOUNT  ID\n5       pmt_1\n        pmt_22");
    }

    #[test]
    fn default_columns_then_every_field() {
        assert_eq!(list(&[json!({ "status": "ok", "id": "1", "z": 0 })], &[]), "ID  STATUS\n1   ok");
        assert_eq!(list(&[json!({ "z": { "a": 1 } })], &["id"]), "Z\n{\"a\":1}");
        assert_eq!(list(&[json!("a"), json!(2)], &[]), "a\n2");
    }

    #[test]
    fn object_lines() {
        let value = json!({ "id": "1", "meta": [1, 2], "name": "a\u{1b}b" });
        assert_eq!(object(value.as_object().unwrap()), "id    1\nmeta  [1,2]\nname  a?b");
    }
}
