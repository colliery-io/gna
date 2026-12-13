//! Avro schemas to IR schemas (GNA-T-0093). A record is an object named by
//! its title, an enum a string enum, `["null", T]` a nullable `T`. Avro's
//! number widths and logical types go in `format`: `int32`, `int64`,
//! `float`, `double`, `date`, `time-millis`, `time-micros`,
//! `timestamp-millis`, `timestamp-micros`, `local-timestamp-millis`,
//! `local-timestamp-micros`, `uuid`, `decimal(P,S)`; bytes and fixed are an
//! array of bytes (0 to 255). Not supported yet: unions of more than one
//! type besides null, and recursive records.

use std::collections::HashMap;

use serde_json::Value;

use crate::normalize::Error;
use crate::{AdditionalProperties, Property, Schema, SchemaKind};

/// Is this `schemaFormat` an Avro one?
pub(crate) fn is_avro_format(format: &str) -> bool {
    format.starts_with("application/vnd.apache.avro")
}

/// Convert an Avro schema (JSON) to an IR schema.
pub(crate) fn convert(schema: &Value, pointer: &str) -> Result<Schema, Error> {
    Converter {
        pointer,
        named: HashMap::new(),
        stack: Vec::new(),
    }
    .convert(schema, None)
}

struct Converter<'a> {
    pointer: &'a str,
    /// Named types (records, enums, fixed) by full name, for a later use by
    /// name.
    named: HashMap<String, Schema>,
    /// The records being converted, to find recursion.
    stack: Vec<String>,
}

impl Converter<'_> {
    fn error(&self, message: impl Into<String>) -> Error {
        Error::new(self.pointer, message)
    }

    fn convert(&mut self, value: &Value, namespace: Option<&str>) -> Result<Schema, Error> {
        match value {
            Value::String(name) => self.named_or_primitive(name, namespace),
            Value::Array(branches) => self.union(branches, namespace),
            Value::Object(object) => {
                if let Some(Value::String(reference)) = object.get("$ref") {
                    return Err(self.error(if reference.contains("://") {
                        format!(
                            "the remote reference `{reference}` is not loaded: download the file and refer to it with a relative path"
                        )
                    } else {
                        format!("the reference `{reference}` is not loaded")
                    }));
                }
                let mut schema = match object.get("type") {
                    Some(Value::String(kind)) => self.complex(kind, object, namespace)?,
                    // `{"type": {...}}` or `{"type": [...]}`: the inner type.
                    Some(inner) => self.convert(inner, namespace)?,
                    None => return Err(self.error("an Avro schema object needs `type`")),
                };
                if let Some(Value::String(logical)) = object.get("logicalType") {
                    schema.format = Some(match logical.as_str() {
                        "decimal" => format!(
                            "decimal({},{})",
                            object.get("precision").and_then(Value::as_u64).unwrap_or(0),
                            object.get("scale").and_then(Value::as_u64).unwrap_or(0)
                        ),
                        other => other.to_owned(),
                    });
                }
                Ok(schema)
            }
            other => Err(self.error(format!("`{other}` is not an Avro schema"))),
        }
    }

    fn named_or_primitive(&mut self, name: &str, namespace: Option<&str>) -> Result<Schema, Error> {
        if let Some(schema) = primitive(name) {
            return Ok(schema);
        }
        let full = full_name(name, namespace);
        if self.stack.contains(&full) || self.stack.iter().any(|s| s == name) {
            return Err(self.error(format!(
                "the Avro record `{name}` refers to itself; recursive records are not supported yet"
            )));
        }
        self.named
            .get(&full)
            .or_else(|| self.named.get(name))
            .cloned()
            .ok_or_else(|| {
                self.error(format!(
                    "the Avro type `{name}` is not defined before its use"
                ))
            })
    }

    fn union(&mut self, branches: &[Value], namespace: Option<&str>) -> Result<Schema, Error> {
        let nullable = branches.iter().any(|b| b.as_str() == Some("null"));
        let others: Vec<&Value> = branches
            .iter()
            .filter(|b| b.as_str() != Some("null"))
            .collect();
        match others.as_slice() {
            [] => Ok(Schema::new(SchemaKind::Null)),
            [one] => {
                let mut schema = self.convert(one, namespace)?;
                schema.nullable = nullable;
                Ok(schema)
            }
            _ => {
                Err(self
                    .error("an Avro union of more than one type besides null is not supported yet"))
            }
        }
    }

    fn complex(
        &mut self,
        kind: &str,
        object: &serde_json::Map<String, Value>,
        namespace: Option<&str>,
    ) -> Result<Schema, Error> {
        let text = |key: &str| object.get(key).and_then(Value::as_str);
        let doc = text("doc").map(str::to_owned);
        let mut schema = match kind {
            "record" | "error" => {
                let name = text("name").ok_or_else(|| self.error("an Avro record needs `name`"))?;
                let ns = text("namespace").or(namespace);
                let full = full_name(name, ns);
                self.stack.push(full.clone());
                let mut properties = Vec::new();
                for field in object
                    .get("fields")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    let field_name = field
                        .get("name")
                        .and_then(Value::as_str)
                        .ok_or_else(|| self.error(format!("a field of `{name}` needs `name`")))?;
                    let field_type = field.get("type").ok_or_else(|| {
                        self.error(format!("the field `{name}.{field_name}` needs `type`"))
                    })?;
                    let mut field_schema = self.convert(field_type, ns)?;
                    let default = field.get("default").cloned();
                    field_schema.description = field
                        .get("doc")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .or(field_schema.description);
                    // A field with a default may be left out.
                    let required = default.is_none();
                    field_schema.default = default;
                    properties.push(Property {
                        name: field_name.to_owned(),
                        required,
                        schema: field_schema,
                    });
                }
                self.stack.pop();
                let mut schema = Schema::new(SchemaKind::Object {
                    properties,
                    additional_properties: AdditionalProperties::None,
                });
                schema.title = Some(name.to_owned());
                self.named.insert(full, schema.clone());
                return Ok(Schema {
                    description: doc,
                    ..schema
                });
            }
            "enum" => {
                let name = text("name").ok_or_else(|| self.error("an Avro enum needs `name`"))?;
                let mut schema = Schema::new(SchemaKind::String);
                schema.enum_values = object
                    .get("symbols")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                schema.title = Some(name.to_owned());
                schema.default = object.get("default").cloned();
                self.named.insert(
                    full_name(name, text("namespace").or(namespace)),
                    schema.clone(),
                );
                schema
            }
            "array" => {
                let items = object
                    .get("items")
                    .ok_or_else(|| self.error("an Avro array needs `items`"))?;
                Schema::new(SchemaKind::Array {
                    items: Some(Box::new(self.convert(items, namespace)?)),
                })
            }
            "map" => {
                let values = object
                    .get("values")
                    .ok_or_else(|| self.error("an Avro map needs `values`"))?;
                Schema::new(SchemaKind::Object {
                    properties: Vec::new(),
                    additional_properties: AdditionalProperties::Schema(Box::new(
                        self.convert(values, namespace)?,
                    )),
                })
            }
            "fixed" => {
                let name = text("name").ok_or_else(|| self.error("an Avro fixed needs `name`"))?;
                let mut schema = bytes();
                schema.title = Some(name.to_owned());
                self.named.insert(
                    full_name(name, text("namespace").or(namespace)),
                    schema.clone(),
                );
                schema
            }
            other => match primitive(other) {
                Some(schema) => schema,
                None => self.named_or_primitive(other, namespace)?,
            },
        };
        if doc.is_some() {
            schema.description = doc;
        }
        Ok(schema)
    }
}

/// The IR schema of an Avro primitive type.
fn primitive(name: &str) -> Option<Schema> {
    let with_format = |kind: SchemaKind, format: &str| {
        let mut schema = Schema::new(kind);
        schema.format = Some(format.to_owned());
        schema
    };
    Some(match name {
        "null" => Schema::new(SchemaKind::Null),
        "boolean" => Schema::new(SchemaKind::Boolean),
        "int" => with_format(SchemaKind::Integer, "int32"),
        "long" => with_format(SchemaKind::Integer, "int64"),
        "float" => with_format(SchemaKind::Number, "float"),
        "double" => with_format(SchemaKind::Number, "double"),
        "string" => Schema::new(SchemaKind::String),
        "bytes" => bytes(),
        _ => return None,
    })
}

/// Bytes: an array of integers from 0 to 255, as the type emitters read it.
fn bytes() -> Schema {
    let mut byte = Schema::new(SchemaKind::Integer);
    byte.minimum = Some(0.0);
    byte.maximum = Some(255.0);
    Schema::new(SchemaKind::Array {
        items: Some(Box::new(byte)),
    })
}

fn full_name(name: &str, namespace: Option<&str>) -> String {
    match namespace {
        Some(ns) if !name.contains('.') && !ns.is_empty() => format!("{ns}.{name}"),
        _ => name.to_owned(),
    }
}
