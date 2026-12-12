//! A sample JSON value for a schema: what the mock sends as a message.
//!
//! A sample has every property down to a depth limit, then the required ones
//! only. It takes `const`, then the first `enum` value, then a plain value of
//! the type. A union takes its first member, with its tag.

use gna_ir::{AdditionalProperties, Ir, Schema, SchemaKind};
use serde_json::{Map, Value, json};

/// Below this depth, only required properties are filled.
const FULL_DEPTH: usize = 4;
/// Below this depth, a value is `null`, to stop a recursive schema.
const MAX_DEPTH: usize = 12;

pub fn sample(schema: &Schema, ir: &Ir) -> Value {
    value(schema, ir, 0)
}

fn value(schema: &Schema, ir: &Ir, depth: usize) -> Value {
    if depth > MAX_DEPTH {
        return Value::Null;
    }
    if let Some(v) = &schema.const_value {
        return v.clone();
    }
    if let Some(v) = schema.enum_values.first()
        && fits(&schema.kind, v)
    {
        return v.clone();
    }
    // A document can give a default of the wrong type (`default: 'false'`
    // on a boolean): use it only when it fits.
    if let Some(v) = &schema.default
        && !v.is_null()
        && fits(&schema.kind, v)
    {
        return v.clone();
    }
    match &schema.kind {
        SchemaKind::Ref { name } => ir
            .schemas
            .iter()
            .find(|s| &s.name == name)
            .map(|s| value(&s.schema, ir, depth + 1))
            .unwrap_or(Value::Null),
        SchemaKind::Object {
            properties,
            additional_properties,
        } => {
            let mut map = Map::new();
            for p in properties {
                if p.required || depth < FULL_DEPTH {
                    map.insert(p.name.clone(), value(&p.schema, ir, depth + 1));
                }
            }
            if properties.is_empty()
                && let AdditionalProperties::Schema(s) = additional_properties
            {
                map.insert("key".into(), value(s, ir, depth + 1));
            }
            Value::Object(map)
        }
        SchemaKind::Array { items } => match items {
            Some(items) => json!([value(items, ir, depth + 1)]),
            None => json!([]),
        },
        SchemaKind::String if schema.content_encoding.as_deref() == Some("base64") => {
            Value::String("dGV4dA==".into())
        }
        SchemaKind::String => Value::String(match schema.format.as_deref() {
            Some("date-time") => "2026-01-01T00:00:00Z".into(),
            Some("date") => "2026-01-01".into(),
            Some("time") => "00:00:00Z".into(),
            Some("email") => "robin@example.com".into(),
            Some("uri") => "https://example.com/".into(),
            Some("uuid") => "00000000-0000-4000-8000-000000000000".into(),
            Some("ipv4") => "192.0.2.1".into(),
            _ => "text".into(),
        }),
        SchemaKind::Integer => json!(1),
        SchemaKind::Number => json!(1.5),
        SchemaKind::Boolean => json!(true),
        SchemaKind::Null => Value::Null,
        SchemaKind::Any => json!({}),
        SchemaKind::OneOf { variants } | SchemaKind::AnyOf { variants } => variants
            .first()
            .map(|v| value(v, ir, depth + 1))
            .unwrap_or(Value::Null),
        SchemaKind::TaggedUnion { tag, variants, .. } => match variants.first() {
            Some(v) => {
                let mut out = value(&v.schema, ir, depth + 1);
                if let Some(map) = out.as_object_mut() {
                    map.insert(tag.clone(), v.tag_value.clone());
                }
                out
            }
            None => Value::Null,
        },
        SchemaKind::AllOf { parts } => {
            let mut map = Map::new();
            let mut other = None;
            for part in parts {
                match value(part, ir, depth + 1) {
                    Value::Object(m) => map.extend(m),
                    v => other = Some(v),
                }
            }
            if map.is_empty() {
                other.unwrap_or(Value::Object(map))
            } else {
                Value::Object(map)
            }
        }
    }
}

/// True when `value` is of the type of `kind`. Kinds with no simple type
/// take any value.
fn fits(kind: &SchemaKind, value: &Value) -> bool {
    match kind {
        SchemaKind::String => value.is_string(),
        SchemaKind::Integer => value.is_i64() || value.is_u64(),
        SchemaKind::Number => value.is_number(),
        SchemaKind::Boolean => value.is_boolean(),
        SchemaKind::Null => value.is_null(),
        SchemaKind::Array { .. } => value.is_array(),
        SchemaKind::Object { .. } => value.is_object(),
        _ => true,
    }
}
