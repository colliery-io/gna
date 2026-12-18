//! The types module of the SDK: `types.ts`.

use crate::model::{Field, Model, TypeBody, TypeDef, TypeRef};
use crate::templates::{Lang, TemplateError, Templates};
use serde::Serialize;

use super::names::*;

/// The `types.ts` module of the TypeScript SDK.
pub fn types(model: &Model, title: &str, version: &str) -> String {
    types_with(model, title, version, &Templates::builtin(Lang::TypeScript))
        .expect("the built-in template renders")
}

/// [`types`] with a template set that may hold overrides.
pub fn types_with(
    model: &Model,
    title: &str,
    version: &str,
    templates: &Templates,
) -> Result<String, TemplateError> {
    // The names of this language (GNA-T-0059).
    let renamed = model.for_lang(Lang::TypeScript).0;
    let model = &renamed;
    let items: Vec<Item> = model.types.iter().map(|def| item(def, model)).collect();
    let base64 = model.types.iter().any(|d| match &d.body {
        TypeBody::Struct { fields, extra } => {
            fields.iter().any(|f| has_base64(&f.ty)) || extra.as_ref().is_some_and(has_base64)
        }
        TypeBody::Alias { target } => has_base64(target),
        _ => false,
    });
    templates.render(
        "types.ts.j2",
        minijinja::context! {
            title => line(title),
            version => line(version),
            items,
            base64,
        },
    )
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Item {
    Interface {
        name: String,
        doc: Vec<String>,
        fields: Vec<TsField>,
        /// An index signature for other properties.
        index: bool,
    },
    Alias {
        name: String,
        doc: Vec<String>,
        ty: String,
    },
    /// An integer enum whose values have names: a `const` object of the
    /// names, and a type of its values.
    IntEnum {
        name: String,
        doc: Vec<String>,
        /// The key and its value.
        entries: Vec<(String, i64)>,
    },
    Tagged {
        name: String,
        doc: Vec<String>,
        /// The tag property as a TS property key, or `None` for one member.
        tag_key: Option<String>,
        /// The tag property as a TS string literal.
        tag_lit: Option<String>,
        members: Vec<Member>,
        unknown: String,
    },
}

#[derive(Serialize)]
pub(super) struct TsField {
    key: String,
    optional: bool,
    ty: String,
    doc: Vec<String>,
}

#[derive(Serialize)]
pub(super) struct Member {
    ty: String,
    /// The tag value as a TS literal.
    tag: Option<String>,
    /// A member that is itself a tagged union: its name. Its decoder runs,
    /// and the outer tag is set on what it gives, its unknown included
    /// (GNA-T-0055).
    nested: Option<String>,
}

/// The name of `t` when it names a tagged union with a tag.
pub(super) fn nested_union(t: &TypeRef, model: &Model) -> Option<String> {
    let TypeRef::Named(name) = t else {
        return None;
    };
    model
        .types
        .iter()
        .find(|d| &d.name == name)
        .filter(|d| matches!(&d.body, TypeBody::Tagged { tag: Some(_), .. }))
        .map(|d| d.name.clone())
}

/// An integer enum: a `const` object when the values have names, else a
/// union of the values.
fn integer_enum(name: String, doc: Vec<String>, values: &[i64], names: &[String]) -> Item {
    if names.is_empty() {
        return Item::Alias {
            name,
            doc,
            ty: values
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(" | "),
        };
    }
    let mut used = std::collections::HashSet::new();
    Item::IntEnum {
        name,
        doc,
        entries: names
            .iter()
            .zip(values)
            .map(|(n, v)| (enum_key(n, &mut used), *v))
            .collect(),
    }
}

pub(super) fn item(def: &TypeDef, model: &Model) -> Item {
    let name = def.name.clone();
    let doc = doc_lines(def.doc.as_deref());
    match &def.body {
        TypeBody::Struct { fields, extra } => Item::Interface {
            name,
            doc,
            // The tag is not a field of the message: the union adds it, as in
            // Rust and Python (GNA-T-0056).
            fields: fields.iter().filter(|f| !f.is_tag).map(field).collect(),
            index: extra.is_some(),
        },
        TypeBody::StringEnum { values } => Item::Alias {
            name,
            doc,
            ty: values
                .iter()
                .map(|v| ts_str(v))
                .collect::<Vec<_>>()
                .join(" | "),
        },
        TypeBody::IntegerEnum { values, names } => integer_enum(name, doc, values, names),
        TypeBody::Alias { target } => Item::Alias {
            name,
            doc,
            ty: ty(target),
        },
        TypeBody::Untagged { variants } => Item::Alias {
            name,
            doc,
            ty: variants
                .iter()
                .map(|v| v.ty.as_ref().map(ty).unwrap_or_else(|| "null".into()))
                .collect::<Vec<_>>()
                .join(" | "),
        },
        TypeBody::Tagged {
            tag,
            variants,
            unknown,
            content,
        } => Item::Tagged {
            unknown: format!("{name}{unknown}"),
            name,
            doc,
            tag_key: tag.as_deref().map(key),
            tag_lit: tag.as_deref().map(ts_str),
            members: variants
                .iter()
                .map(|v| {
                    let nested = match (&v.ty, tag, &v.tag_value) {
                        (Some(t), Some(_), Some(_)) if content.is_none() => nested_union(t, model),
                        _ => None,
                    };
                    Member {
                        ty: match (&v.ty, tag, &v.tag_value) {
                            // A nested union: each of its members, its unknown
                            // included, has the outer tag too, so a switch on
                            // the outer tag narrows (GNA-T-0055).
                            (Some(t), Some(tag), Some(value)) if nested.is_some() => {
                                format!("({}) & {{ {}: {} }}", ty(t), key(tag), ts_value(value))
                            }
                            // Adjacent tagging: the envelope with the body.
                            (Some(t), Some(tag), Some(value)) if content.is_some() => format!(
                                "{{ {}: {}; {}: {} }}",
                                key(tag),
                                ts_value(value),
                                key(content.as_deref().unwrap_or_default()),
                                ty(t)
                            ),
                            // A member: the message with its tag (GNA-T-0056).
                            (Some(t), Some(tag), Some(value)) => {
                                format!("{} & {{ {}: {} }}", ty(t), key(tag), ts_value(value))
                            }
                            (Some(t), _, _) => ty(t),
                            // A message with no payload: an object with the tag.
                            (None, Some(tag), Some(value)) => {
                                format!("{{ {}: {} }}", key(tag), ts_value(value))
                            }
                            (None, _, _) => "null".into(),
                        },
                        tag: v.tag_value.as_ref().map(ts_value),
                        nested,
                    }
                })
                .collect(),
        },
    }
}

pub(super) fn field(f: &Field) -> TsField {
    let mut doc = doc_lines(f.doc.as_deref());
    let ty = match &f.const_value {
        Some(value) if f.required => ts_value(value),
        Some(value) => {
            doc.push(format!("Always `{value}`."));
            ty(&f.ty)
        }
        None => ty(&f.ty),
    };
    if has_base64(&f.ty) {
        doc.push("Base64 text: `decodeBase64` gives the bytes, `encodeBase64` makes it.".into());
    }
    TsField {
        key: key(&f.name),
        optional: !f.required,
        ty,
        doc,
    }
}

pub(super) fn ty(t: &TypeRef) -> String {
    match t {
        TypeRef::String => "string".into(),
        TypeRef::Integer { .. } | TypeRef::Number => "number".into(),
        // Plain types: the JSON form, with no conversion.
        TypeRef::Bytes { base64: false } => "Array<number>".into(),
        TypeRef::Bytes { base64: true } | TypeRef::Uuid | TypeRef::DateTime => "string".into(),
        TypeRef::Boolean => "boolean".into(),
        TypeRef::Any => "unknown".into(),
        TypeRef::Null => "null".into(),
        TypeRef::Named(n) => n.clone(),
        TypeRef::List(inner) => format!("Array<{}>", ty(inner)),
        TypeRef::Map(inner) => format!("Record<string, {}>", ty(inner)),
        TypeRef::Nullable(inner) => format!("{} | null", ty(inner)),
    }
}

/// The type holds a `contentEncoding: base64` string.
pub(super) fn has_base64(t: &TypeRef) -> bool {
    match t {
        TypeRef::Bytes { base64 } => *base64,
        TypeRef::List(inner) | TypeRef::Map(inner) | TypeRef::Nullable(inner) => has_base64(inner),
        _ => false,
    }
}
