//! Strict-mode JSON Schema for the Review IR (OpenAI structured
//! outputs subset): generated from [`openfox_schema::Review`] with
//! schemars so the schema sent to the endpoint and the committed
//! `schemas/review-ir.schema.json` share one source of truth, then
//! transformed to the subset strict mode accepts (Context7
//! `/websites/developers_openai_api` structured-outputs guide):
//! every object schema carries `additionalProperties: false` and
//! lists every property as required, references use `$defs`, and
//! keywords outside the subset (`$schema`, `format`) are dropped.

use schemars::schema_for;
use serde_json::{Map, Value, json};

/// `json_schema.name` sent for a review request (a-z, A-Z, 0-9, `_`, `-`).
pub const REVIEW_SCHEMA_NAME: &str = "openfox_review";
/// `json_schema.name` sent for a capability probe request.
pub const PROBE_SCHEMA_NAME: &str = "openfox_capability_probe";

/// The Review IR schema in the strict structured-outputs subset.
pub fn review_strict_schema() -> Value {
    let generated = serde_json::to_value(schema_for!(openfox_schema::Review))
        .unwrap_or_else(|_| Value::Object(Map::new()));
    strict_subset(generated)
}

/// Tiny schema used only to probe strict structured-output support.
pub fn probe_strict_schema() -> Value {
    json!({
        "type": "object",
        "properties": { "ok": { "type": "boolean" } },
        "required": ["ok"],
        "additionalProperties": false,
    })
}

/// Transform a schemars-generated schema into the strict subset.
fn strict_subset(schema: Value) -> Value {
    let mut schema = schema;
    if let Value::Object(map) = &mut schema {
        map.remove("$schema");
        if let Some(Value::Object(definitions)) = map.remove("definitions") {
            map.insert("$defs".to_owned(), Value::Object(definitions));
        }
    }
    transform(&mut schema);
    schema
}

fn transform(node: &mut Value) {
    match node {
        Value::Object(map) => {
            if let Some(Value::String(reference)) = map.get_mut("$ref")
                && let Some(rest) = reference.strip_prefix("#/definitions/")
            {
                *reference = format!("#/$defs/{rest}");
            }
            map.remove("format");
            if map.get("type") == Some(&Value::String("object".to_owned())) {
                map.insert("additionalProperties".to_owned(), Value::Bool(false));
                require_all_properties(map);
            }
            for value in map.values_mut() {
                transform(value);
            }
        }
        Value::Array(items) => {
            for item in items {
                transform(item);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

/// Strict mode requires every property of an object schema to be listed
/// in `required` (schemars already does this for the Review IR; the
/// transform guarantees it regardless).
fn require_all_properties(map: &mut Map<String, Value>) {
    let Some(Value::Object(properties)) = map.get("properties") else {
        return;
    };
    let mut required: Vec<Value> = properties
        .keys()
        .map(|key| Value::String(key.clone()))
        .collect();
    required.sort_by_key(|value| value.as_str().unwrap_or_default().to_owned());
    map.insert("required".to_owned(), Value::Array(required));
}
