//! The builder of the type model: schemas to named types.

use gna_ir::{AdditionalProperties, Ir, Schema, SchemaKind};
use heck::ToUpperCamelCase;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

use super::*;

pub(super) struct Builder<'a> {
    pub(super) ir: &'a Ir,
    pub(super) options: ModelOptions,
    pub(super) types: Vec<TypeDef>,
    /// Folded names in use.
    pub(super) used: HashSet<String>,
    /// Component schema name → type name.
    pub(super) components: BTreeMap<String, String>,
    /// What the model left out, such as enum names that do not fit.
    pub(super) warnings: Vec<String>,
}

impl Builder<'_> {
    /// A new unique type name from a hint.
    pub(super) fn unique(&mut self, hint: &str) -> String {
        let mut base = hint.to_upper_camel_case();
        if base.is_empty() || !base.starts_with(|c: char| c.is_ascii_alphabetic()) {
            base = format!("Type{base}");
        }
        let mut name = base.clone();
        let mut n = 2;
        while !self.used.insert(fold(&name)) {
            name = format!("{base}{n}");
            n += 1;
        }
        name
    }

    pub(super) fn define(&mut self, name: String, schema: &Schema) -> Result<(), Error> {
        // Keep the place, so the order of the types follows the document.
        let index = self.types.len();
        self.types.push(TypeDef {
            name: name.clone(),
            doc: schema.description.clone(),
            body: TypeBody::Alias {
                target: TypeRef::Any,
            },
            rust_type: schema.rust_type.clone(),
        });
        let body = self.body(&name, schema)?;
        self.types[index].body = body;
        Ok(())
    }

    pub(super) fn body(&mut self, name: &str, schema: &Schema) -> Result<TypeBody, Error> {
        if let Some(body) = self.enum_body(name, schema)? {
            return Ok(body);
        }
        Ok(match &schema.kind {
            SchemaKind::Object { .. } | SchemaKind::AllOf { .. } if !is_map(schema) => {
                self.struct_or_union(name, schema)?
            }
            SchemaKind::TaggedUnion {
                tag,
                variants,
                unknown_name,
            } if !schema.nullable => TypeBody::Tagged {
                tag: Some(tag.clone()),
                variants: self.tagged_variants(name, variants)?,
                unknown: unknown_name.clone(),
                content: None,
            },
            SchemaKind::OneOf { variants } | SchemaKind::AnyOf { variants } if !schema.nullable => {
                TypeBody::Untagged {
                    variants: self.untagged_variants(name, variants)?,
                }
            }
            _ => TypeBody::Alias {
                target: self.inline_ref(schema, name)?,
            },
        })
    }

    /// The body of a string enum or an integer enum, or `None` when the
    /// schema is neither.
    fn enum_body(&mut self, name: &str, schema: &Schema) -> Result<Option<TypeBody>, Error> {
        Ok(match &schema.kind {
            _ if schema.nullable => None,
            SchemaKind::String if schema.enum_values.len() > 1 => Some(TypeBody::StringEnum {
                values: string_values(&schema.enum_values, name)?,
            }),
            SchemaKind::Integer if integer_enum(schema).is_some() => {
                Some(self.integer_enum(name, schema))
            }
            _ => None,
        })
    }

    /// An integer enum, with the names of its values when they fit: one
    /// name for each value. Names that do not fit give a warning.
    fn integer_enum(&mut self, name: &str, schema: &Schema) -> TypeBody {
        let values = integer_enum(schema).unwrap_or_default();
        let mut names = schema.enum_names.clone();
        if !names.is_empty() && names.len() != values.len() {
            self.warnings.push(format!(
                "type `{name}`: {} enum names for {} values; the names are not used",
                names.len(),
                values.len()
            ));
            names.clear();
        }
        TypeBody::IntegerEnum { values, names }
    }

    /// The variants of a tagged union schema (a `discriminator`).
    fn tagged_variants(
        &mut self,
        name: &str,
        variants: &[gna_ir::TaggedVariant],
    ) -> Result<Vec<Variant>, Error> {
        let mut out = Vec::new();
        let mut names = HashSet::new();
        for (i, v) in variants.iter().enumerate() {
            // The struct of a variant takes its title, else its tag
            // value: `ControlWelcome`, not `ControlVariant1` (GNA-T-0058).
            let hint = match (&v.schema.title, &v.tag_value) {
                (None, Value::String(s)) if !s.is_empty() => s.to_upper_camel_case(),
                _ => variant_hint(&v.schema, i),
            };
            let ty = self.type_ref(&v.schema, &format!("{name}{hint}"))?;
            out.push(Variant {
                name: variant_name(&ty, &v.tag_value, i, &mut names),
                tag_value: Some(v.tag_value.clone()),
                ty: Some(ty),
                binary: false,
            });
        }
        Ok(out)
    }

    /// The variants of a `oneOf` or `anyOf` with no tag.
    fn untagged_variants(
        &mut self,
        name: &str,
        variants: &[Schema],
    ) -> Result<Vec<Variant>, Error> {
        let mut out = Vec::new();
        let mut names = HashSet::new();
        for (i, v) in variants.iter().enumerate() {
            let ty = match &v.const_value {
                // A const member is a one-value enum, so that an
                // untagged decode tells `"now"` from `"stored"`
                // (GNA-T-0058). As a plain string, the first member
                // took any string.
                Some(Value::String(value)) => {
                    let enum_name = self.unique(&format!("{name}{}", variant_hint(v, i)));
                    self.types.push(TypeDef {
                        name: enum_name.clone(),
                        doc: v.description.clone(),
                        body: TypeBody::StringEnum {
                            values: vec![value.clone()],
                        },
                        rust_type: None,
                    });
                    TypeRef::Named(enum_name)
                }
                _ => self.type_ref(v, &format!("{name}{}", variant_hint(v, i)))?,
            };
            // A member with a title is named from it (GNA-T-0058).
            let variant = match v.title.as_deref() {
                Some(title) => {
                    let named = title.to_upper_camel_case();
                    if !names.insert(fold(&named)) {
                        return Err(Error(format!(
                            "type `{name}`: two members have the title `{title}`; give each member its own title"
                        )));
                    }
                    named
                }
                None => variant_name(&ty, &Value::Null, i, &mut names),
            };
            out.push(Variant {
                name: variant,
                tag_value: None,
                ty: Some(ty),
                binary: false,
            });
        }
        Ok(out)
    }

    /// An object, or an `allOf` of objects, is a struct. An `allOf` with a
    /// tagged union part is that union.
    pub(super) fn struct_or_union(
        &mut self,
        name: &str,
        schema: &Schema,
    ) -> Result<TypeBody, Error> {
        // An `allOf` with one union part is that union when the other parts
        // add no properties: `type: object` beside `oneOf`, or the base of a
        // `discriminator`.
        if let SchemaKind::AllOf { parts } = &schema.kind {
            let is_union = |p: &Schema| {
                matches!(
                    p.kind,
                    SchemaKind::TaggedUnion { .. }
                        | SchemaKind::OneOf { .. }
                        | SchemaKind::AnyOf { .. }
                )
            };
            let unions: Vec<&Schema> = parts.iter().filter(|p| is_union(p)).collect();
            if let [union] = unions.as_slice() {
                let tagged = matches!(union.kind, SchemaKind::TaggedUnion { .. });
                let mut props = Vec::new();
                let mut extra = AdditionalProperties::Any;
                for part in parts.iter().filter(|p| !is_union(p)) {
                    self.collect_properties(part, &mut props, &mut extra, 0)?;
                }
                if tagged || props.is_empty() {
                    let mut union = (*union).clone();
                    union.description = union.description.or(schema.description.clone());
                    return self.body(name, &union);
                }
                return Err(Error(format!(
                    "type `{name}`: an object with properties and a `oneOf` or `anyOf` with no discriminator is not supported"
                )));
            }
        }
        let mut props = Vec::new();
        let mut extra = AdditionalProperties::Any;
        self.collect_properties(schema, &mut props, &mut extra, 0)?;
        let mut fields = Vec::new();
        for (pname, required, pschema) in props {
            let ty = self.type_ref(&pschema, &format!("{name}{}", pname.to_upper_camel_case()))?;
            fields.push(Field {
                name: pname,
                ty,
                required,
                doc: pschema.description.clone(),
                const_value: const_of(&pschema),
                is_tag: false,
            });
        }
        let extra = match extra {
            AdditionalProperties::Schema(s) => Some(self.type_ref(&s, &format!("{name}Value"))?),
            _ => None,
        };
        Ok(TypeBody::Struct { fields, extra })
    }

    /// The properties of an object or an `allOf` of objects, in order. A
    /// property named twice keeps its first place and its last schema.
    pub(super) fn collect_properties(
        &mut self,
        schema: &Schema,
        props: &mut Vec<(String, bool, Schema)>,
        extra: &mut AdditionalProperties,
        depth: usize,
    ) -> Result<(), Error> {
        if depth > 32 {
            return Err(Error("an `allOf` refers to itself".into()));
        }
        match &schema.kind {
            SchemaKind::Object {
                properties,
                additional_properties,
            } => {
                for p in properties {
                    match props.iter_mut().find(|(n, _, _)| *n == p.name) {
                        Some(existing) => {
                            existing.1 |= p.required;
                            existing.2 = p.schema.clone();
                        }
                        None => props.push((p.name.clone(), p.required, p.schema.clone())),
                    }
                }
                if !matches!(additional_properties, AdditionalProperties::Any) {
                    *extra = additional_properties.clone();
                }
            }
            SchemaKind::AllOf { parts } => {
                for part in parts {
                    self.collect_properties(part, props, extra, depth + 1)?;
                }
            }
            SchemaKind::Ref { name } => {
                let target = self.component(name)?.clone();
                self.collect_properties(&target, props, extra, depth + 1)?;
            }
            SchemaKind::Any => {}
            other => {
                return Err(Error(format!(
                    "an `allOf` part of kind `{}` cannot be merged into an object",
                    kind_name(other)
                )));
            }
        }
        Ok(())
    }

    /// The schema of a property of an object, through a component ref.
    pub(super) fn property(&self, schema: &Schema, name: &str) -> Option<Schema> {
        match &schema.kind {
            SchemaKind::Ref { name: r } => {
                let target = self.component(r).ok()?.clone();
                self.property(&target, name)
            }
            SchemaKind::Object { properties, .. } => properties
                .iter()
                .find(|p| p.name == name)
                .map(|p| p.schema.clone()),
            _ => None,
        }
    }

    pub(super) fn component(&self, name: &str) -> Result<&Schema, Error> {
        self.ir
            .schemas
            .iter()
            .find(|s| s.name == name)
            .map(|s| &s.schema)
            .ok_or_else(|| Error(format!("no schema `{name}`")))
    }

    /// The type of a schema in a field, an item or a variant. An object, a
    /// string enum or a union is hoisted to a named type.
    pub(super) fn type_ref(&mut self, schema: &Schema, hint: &str) -> Result<TypeRef, Error> {
        let base = match &schema.kind {
            SchemaKind::Ref { name } => TypeRef::Named(
                self.components
                    .get(name)
                    .cloned()
                    .ok_or_else(|| Error(format!("no schema `{name}`")))?,
            ),
            SchemaKind::Object { .. } | SchemaKind::AllOf { .. } if !is_map(schema) => {
                self.hoist(schema, hint)?
            }
            SchemaKind::String if schema.enum_values.len() > 1 => self.hoist(schema, hint)?,
            SchemaKind::Integer if integer_enum(schema).is_some() => self.hoist(schema, hint)?,
            SchemaKind::OneOf { .. }
            | SchemaKind::AnyOf { .. }
            | SchemaKind::TaggedUnion { .. } => self.hoist(schema, hint)?,
            _ => return self.inline_ref(schema, hint),
        };
        Ok(if schema.nullable {
            TypeRef::Nullable(Box::new(base))
        } else {
            base
        })
    }

    pub(super) fn hoist(&mut self, schema: &Schema, hint: &str) -> Result<TypeRef, Error> {
        let name = self.unique(schema.title.as_deref().unwrap_or(hint));
        let mut inner = schema.clone();
        inner.nullable = false;
        self.define(name.clone(), &inner)?;
        Ok(TypeRef::Named(name))
    }

    /// A type that needs no name of its own.
    pub(super) fn inline_ref(&mut self, schema: &Schema, hint: &str) -> Result<TypeRef, Error> {
        let base = match &schema.kind {
            SchemaKind::String => {
                match (schema.content_encoding.as_deref(), schema.format.as_deref()) {
                    (Some("base64"), _) => TypeRef::Bytes { base64: true },
                    (_, Some("uuid")) if self.options.typed_formats => TypeRef::Uuid,
                    (_, Some("date-time")) if self.options.typed_formats => TypeRef::DateTime,
                    _ => TypeRef::String,
                }
            }
            SchemaKind::Integer => TypeRef::Integer {
                bits32: matches!(schema.format.as_deref(), Some("int32" | "uint32")),
                unsigned: schema.minimum.is_some_and(|m| m >= 0.0)
                    || schema
                        .format
                        .as_deref()
                        .is_some_and(|f| f.starts_with("uint")),
            },
            SchemaKind::Array { items: Some(items) } if is_byte(items) => {
                TypeRef::Bytes { base64: false }
            }
            SchemaKind::Number => TypeRef::Number,
            SchemaKind::Boolean => TypeRef::Boolean,
            SchemaKind::Null => TypeRef::Null,
            SchemaKind::Any => TypeRef::Any,
            SchemaKind::Array { items } => TypeRef::List(Box::new(match items {
                Some(items) => self.type_ref(items, &format!("{hint}Item"))?,
                None => TypeRef::Any,
            })),
            SchemaKind::Object {
                additional_properties,
                ..
            } => TypeRef::Map(Box::new(match additional_properties {
                AdditionalProperties::Schema(s) => self.type_ref(s, &format!("{hint}Value"))?,
                _ => TypeRef::Any,
            })),
            _ => return self.type_ref(schema, hint),
        };
        Ok(if schema.nullable && base != TypeRef::Null {
            TypeRef::Nullable(Box::new(base))
        } else {
            base
        })
    }

    /// Mark each struct field that is the tag of a union the struct is in.
    pub(super) fn mark_tags(&mut self) {
        let mut marks = Vec::new();
        for def in &self.types {
            if let TypeBody::Tagged {
                tag: Some(tag),
                variants,
                ..
            } = &def.body
            {
                for v in variants {
                    if let Some(TypeRef::Named(n)) = &v.ty {
                        marks.push((n.clone(), tag.clone()));
                    }
                }
            }
        }
        for (struct_name, tag) in marks {
            if let Some(def) = self.types.iter_mut().find(|d| d.name == struct_name)
                && let TypeBody::Struct { fields, .. } = &mut def.body
            {
                for f in fields.iter_mut().filter(|f| f.name == tag) {
                    f.is_tag = true;
                }
            }
        }
    }
}

/// An integer from 0 to 255: a byte.
pub(super) fn is_byte(schema: &Schema) -> bool {
    matches!(schema.kind, SchemaKind::Integer)
        && schema.minimum.is_some_and(|m| m >= 0.0)
        && schema.maximum.is_some_and(|m| m <= 255.0)
        && !schema.nullable
}

pub(super) fn is_map(schema: &Schema) -> bool {
    matches!(&schema.kind, SchemaKind::Object { properties, .. } if properties.is_empty())
}

pub(super) fn const_of(schema: &Schema) -> Option<Value> {
    schema
        .const_value
        .clone()
        .or_else(|| match schema.enum_values.as_slice() {
            [one] => Some(one.clone()),
            _ => None,
        })
}

/// The values of an integer enum: the values of `enum` that are not `null`,
/// when there are two or more and each is an integer that fits an `i64`.
/// One value is a `const`, not an enum.
pub(super) fn integer_enum(schema: &Schema) -> Option<Vec<i64>> {
    let values = schema
        .enum_values
        .iter()
        .filter(|v| !v.is_null())
        .map(Value::as_i64)
        .collect::<Option<Vec<i64>>>()?;
    (values.len() > 1).then_some(values)
}

pub(super) fn string_values(values: &[Value], name: &str) -> Result<Vec<String>, Error> {
    values
        .iter()
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| Error(format!("type `{name}`: enum value {v} is not a string")))
        })
        .collect()
}

pub(super) fn variant_hint(schema: &Schema, index: usize) -> String {
    schema
        .title
        .as_deref()
        .map(|t| t.to_upper_camel_case())
        .unwrap_or_else(|| format!("Variant{}", index + 1))
}

/// A variant name: the named type, the tag value, or the primitive.
pub(super) fn variant_name(
    ty: &TypeRef,
    tag: &Value,
    index: usize,
    used: &mut HashSet<String>,
) -> String {
    let base = match (tag, ty) {
        (Value::String(s), _) if !s.is_empty() => s.to_upper_camel_case(),
        (_, TypeRef::Named(n)) => n.clone(),
        (_, TypeRef::String) => "String".into(),
        (_, TypeRef::Integer { .. }) => "Integer".into(),
        (_, TypeRef::Number) => "Number".into(),
        (_, TypeRef::Boolean) => "Boolean".into(),
        (_, TypeRef::List(_)) => "List".into(),
        (_, TypeRef::Map(_)) => "Map".into(),
        _ => format!("Variant{}", index + 1),
    };
    let base = if base.starts_with(|c: char| c.is_ascii_alphabetic()) {
        base
    } else {
        format!("Variant{base}")
    };
    let mut name = base.clone();
    let mut n = 2;
    while !used.insert(fold(&name)) {
        name = format!("{base}{n}");
        n += 1;
    }
    name
}

pub(super) fn kind_name(kind: &SchemaKind) -> &'static str {
    match kind {
        SchemaKind::Ref { .. } => "ref",
        SchemaKind::Object { .. } => "object",
        SchemaKind::Array { .. } => "array",
        SchemaKind::String => "string",
        SchemaKind::Integer => "integer",
        SchemaKind::Number => "number",
        SchemaKind::Boolean => "boolean",
        SchemaKind::Null => "null",
        SchemaKind::OneOf { .. } => "oneOf",
        SchemaKind::AnyOf { .. } => "anyOf",
        SchemaKind::TaggedUnion { .. } => "tagged union",
        SchemaKind::AllOf { .. } => "allOf",
        SchemaKind::Any => "any",
    }
}
