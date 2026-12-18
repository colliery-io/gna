//! Build an IR [`Schema`] from a JSON Schema value.
//!
//! The IR keeps what decides the shape of a type. Keywords that only limit
//! values (`minLength`, `pattern`, `minimum`, `not` and the like) are not in
//! the IR: a client type does not check them. `not` alone gives `any`.

use serde_json::{Map, Value};

use crate::normalize::{Doc, Error, child, local_pointer, unescape};
use crate::{AdditionalProperties, Property, Schema, SchemaKind};

const COMPONENT_SCHEMAS: &str = "/components/schemas/";

pub(crate) struct SchemaBuilder<'d, 'a> {
    doc: &'d Doc<'a>,
    /// The pointers of the refs being inlined, to find a loop.
    inlining: Vec<String>,
}

impl<'d, 'a> SchemaBuilder<'d, 'a> {
    pub(crate) fn new(doc: &'d Doc<'a>) -> Self {
        Self {
            doc,
            inlining: Vec::new(),
        }
    }

    pub(crate) fn build(&mut self, value: &Value, pointer: &str) -> Result<Schema, Error> {
        match value {
            Value::Bool(true) => return Ok(Schema::new(SchemaKind::Any)),
            Value::Bool(false) => {
                return Err(Error::new(pointer, "the schema `false` is not supported"));
            }
            Value::Object(_) => {}
            _ => {
                return Err(Error::new(
                    pointer,
                    "a schema must be an object or a boolean",
                ));
            }
        }
        let object = value.as_object().expect("checked above");

        if let Some(target) = object.get("$ref").and_then(Value::as_str) {
            return self.reference(target, pointer);
        }

        let mut schema = Schema::new(self.kind(object, pointer)?);
        schema.title = string(object, "title");
        schema.description = string(object, "description");
        schema.format = string(object, "format");
        schema.const_value = object.get("const").cloned();
        schema.enum_values = object
            .get("enum")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        schema.enum_names = enum_names(object, pointer)?;
        schema.default = object.get("default").cloned();
        schema.discriminator = match object.get("discriminator") {
            Some(Value::String(name)) => Some(name.clone()),
            // The OpenAPI form, `{ propertyName: ... }`.
            Some(Value::Object(d)) => string(d, "propertyName"),
            _ => None,
        };
        schema.deprecated = object
            .get("deprecated")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        schema.minimum = object.get("minimum").and_then(Value::as_f64);
        schema.maximum = object.get("maximum").and_then(Value::as_f64);
        schema.content_encoding = string(object, "contentEncoding");
        schema.rust_type = string(object, "x-rust-type");
        schema.nullable = matches!(object.get("type"), Some(Value::Array(types)) if types.iter().any(|t| t == "null"))
            || object
                .get("nullable")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        // A schema that is only `type: null` is the null type, not nullable.
        if matches!(schema.kind, SchemaKind::Null) {
            schema.nullable = false;
        }
        Ok(schema)
    }

    fn reference(&mut self, target: &str, pointer: &str) -> Result<Schema, Error> {
        let to = local_pointer(target, pointer)?;
        if let Some(name) = to.strip_prefix(COMPONENT_SCHEMAS)
            && !name.contains('/')
        {
            if self.doc.root.pointer(&to).is_none() {
                return Err(Error::new(
                    pointer,
                    format!("`$ref` `{target}` leads nowhere"),
                ));
            }
            return Ok(Schema::new(SchemaKind::Ref {
                name: unescape(name),
            }));
        }
        // Any other ref is inlined.
        if self.inlining.contains(&to) {
            return Err(Error::new(
                pointer,
                format!(
                    "`{target}` refers to itself; a recursive schema must be in `#/components/schemas`"
                ),
            ));
        }
        let value = self
            .doc
            .root
            .pointer(&to)
            .ok_or_else(|| Error::new(pointer, format!("`$ref` `{target}` leads nowhere")))?;
        self.inlining.push(to.clone());
        let result = self.build(value, &to);
        self.inlining.pop();
        result
    }

    fn kind(&mut self, object: &Map<String, Value>, pointer: &str) -> Result<SchemaKind, Error> {
        let combinator = self.combinator(object, pointer)?;
        let has_shape = object.contains_key("properties") || object.contains_key("type");

        let base = match object.get("type") {
            Some(Value::String(t)) => Some(self.typed(t, object, pointer)?),
            Some(Value::Array(types)) => {
                let named: Vec<&str> = types
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|t| *t != "null")
                    .collect();
                match named.as_slice() {
                    [] => Some(SchemaKind::Null),
                    [one] => Some(self.typed(one, object, pointer)?),
                    many => Some(SchemaKind::AnyOf {
                        variants: many
                            .iter()
                            .map(|t| Ok(Schema::new(self.typed(t, object, pointer)?)))
                            .collect::<Result<_, Error>>()?,
                    }),
                }
            }
            Some(_) => return Err(Error::new(pointer, "`type` must be a string or a list")),
            None if object.contains_key("properties") => {
                Some(self.typed("object", object, pointer)?)
            }
            None if object.contains_key("items") => Some(self.typed("array", object, pointer)?),
            None => None,
        };

        Ok(match (base, combinator) {
            (Some(base), Some(combinator)) if has_shape => SchemaKind::AllOf {
                parts: vec![Schema::new(base), Schema::new(combinator)],
            },
            (Some(base), _) => base,
            (None, Some(combinator)) => combinator,
            (None, None) => infer_from_values(object),
        })
    }

    fn combinator(
        &mut self,
        object: &Map<String, Value>,
        pointer: &str,
    ) -> Result<Option<SchemaKind>, Error> {
        let mut found = Vec::new();
        for key in ["oneOf", "anyOf", "allOf"] {
            if let Some(list) = object.get(key) {
                let list = list
                    .as_array()
                    .ok_or_else(|| Error::new(pointer, format!("`{key}` must be a list")))?;
                let members = list
                    .iter()
                    .enumerate()
                    .map(|(i, v)| self.build(v, &format!("{pointer}/{key}/{i}")))
                    .collect::<Result<Vec<_>, _>>()?;
                found.push(match key {
                    "oneOf" => SchemaKind::OneOf { variants: members },
                    "anyOf" => SchemaKind::AnyOf { variants: members },
                    _ => SchemaKind::AllOf { parts: members },
                });
            }
        }
        Ok(match found.len() {
            0 => None,
            1 => found.pop(),
            _ => Some(SchemaKind::AllOf {
                parts: found.into_iter().map(Schema::new).collect(),
            }),
        })
    }

    fn typed(
        &mut self,
        name: &str,
        object: &Map<String, Value>,
        pointer: &str,
    ) -> Result<SchemaKind, Error> {
        Ok(match name {
            "string" => SchemaKind::String,
            "integer" => SchemaKind::Integer,
            "number" => SchemaKind::Number,
            "boolean" => SchemaKind::Boolean,
            "null" => SchemaKind::Null,
            "array" => SchemaKind::Array {
                items: match object.get("items") {
                    None => None,
                    Some(Value::Array(_)) => {
                        return Err(Error::new(pointer, "a tuple `items` list is not supported"));
                    }
                    Some(items) => Some(Box::new(self.build(items, &format!("{pointer}/items"))?)),
                },
            },
            "object" => self.object(object, pointer)?,
            other => {
                return Err(Error::new(
                    pointer,
                    format!("type `{other}` is not a JSON Schema type"),
                ));
            }
        })
    }

    /// An object schema: its properties and what else it allows.
    fn object(&mut self, object: &Map<String, Value>, pointer: &str) -> Result<SchemaKind, Error> {
        let required: Vec<&str> = object
            .get("required")
            .and_then(Value::as_array)
            .map(|r| r.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let mut properties = Vec::new();
        if let Some(props) = object.get("properties").and_then(Value::as_object) {
            for (pname, pvalue) in props {
                properties.push(Property {
                    name: pname.clone(),
                    required: required.contains(&pname.as_str()),
                    schema: self.build(pvalue, &child(&format!("{pointer}/properties"), pname))?,
                });
            }
        }
        let additional_properties = match object.get("additionalProperties") {
            None | Some(Value::Bool(true)) => AdditionalProperties::Any,
            Some(Value::Bool(false)) => AdditionalProperties::None,
            Some(schema) => AdditionalProperties::Schema(Box::new(
                self.build(schema, &format!("{pointer}/additionalProperties"))?,
            )),
        };
        Ok(SchemaKind::Object {
            properties,
            additional_properties,
        })
    }
}

/// A schema with no `type`: take the type from `const` or `enum`, else any.
fn infer_from_values(object: &Map<String, Value>) -> SchemaKind {
    let values: Vec<&Value> = object
        .get("const")
        .into_iter()
        .chain(
            object
                .get("enum")
                .and_then(Value::as_array)
                .into_iter()
                .flatten(),
        )
        .collect();
    if !values.is_empty() && values.iter().all(|v| v.is_string()) {
        SchemaKind::String
    } else if !values.is_empty() && values.iter().all(|v| v.is_i64() || v.is_u64()) {
        SchemaKind::Integer
    } else if !values.is_empty() && values.iter().all(|v| v.is_boolean()) {
        SchemaKind::Boolean
    } else {
        SchemaKind::Any
    }
}

/// The names of the values of an `enum`: `x-enum-varnames`, else
/// `x-enumNames` (NSwag). A list of strings, or nothing.
fn enum_names(object: &Map<String, Value>, pointer: &str) -> Result<Vec<String>, Error> {
    let Some((key, list)) = ["x-enum-varnames", "x-enumNames"]
        .into_iter()
        .find_map(|key| object.get(key).map(|list| (key, list)))
    else {
        return Ok(Vec::new());
    };
    list.as_array()
        .and_then(|list| {
            list.iter()
                .map(|name| name.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()
        })
        .ok_or_else(|| Error::new(pointer, format!("`{key}` must be a list of strings")))
}

fn string(object: &Map<String, Value>, key: &str) -> Option<String> {
    object.get(key).and_then(Value::as_str).map(str::to_owned)
}
