//! The TypeScript emitter: plain types, with no runtime validation library.
//!
//! The emitter turns the type model into a view of ready-made strings, and a
//! MiniJinja template lays them out. The output need not be prettier-clean
//! (COLLIERY-I-0709).
//!
//! A tagged union is a discriminated union plus an unknown member whose tag
//! is the module's `unknownMessage` symbol, so a `switch` on the tag still
//! narrows. `decode<Union>` checks only the tag: it is not full validation.

use serde::Serialize;
use serde_json::Value;

use crate::model::{Field, Model, TypeBody, TypeDef, TypeRef};

const TYPES_TEMPLATE: &str = include_str!("../../templates/typescript/types.ts.j2");

/// The `types.ts` module of the TypeScript SDK.
pub fn types(model: &Model, title: &str, version: &str) -> String {
    let items: Vec<Item> = model.types.iter().map(item).collect();
    let mut env = minijinja::Environment::new();
    env.set_trim_blocks(true);
    env.set_lstrip_blocks(true);
    env.add_template("types", TYPES_TEMPLATE)
        .expect("the template parses");
    env.get_template("types")
        .expect("the template is there")
        .render(minijinja::context! {
            title => line(title),
            version => line(version),
            items,
        })
        .expect("the template renders")
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Item {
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
struct TsField {
    key: String,
    optional: bool,
    ty: String,
    doc: Vec<String>,
}

#[derive(Serialize)]
struct Member {
    ty: String,
    /// The tag value as a TS literal.
    tag: Option<String>,
}

fn item(def: &TypeDef) -> Item {
    let name = def.name.clone();
    let doc = doc_lines(def.doc.as_deref());
    match &def.body {
        TypeBody::Struct { fields, extra } => Item::Interface {
            name,
            doc,
            fields: fields.iter().map(field).collect(),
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
        } => Item::Tagged {
            unknown: format!("{name}{unknown}"),
            name,
            doc,
            tag_key: tag.as_deref().map(key),
            tag_lit: tag.as_deref().map(ts_str),
            members: variants
                .iter()
                .map(|v| Member {
                    ty: match (&v.ty, tag, &v.tag_value) {
                        (Some(t), _, _) => ty(t),
                        // A message with no payload: an object with the tag.
                        (None, Some(tag), Some(value)) => {
                            format!("{{ {}: {} }}", key(tag), ts_value(value))
                        }
                        (None, _, _) => "null".into(),
                    },
                    tag: v.tag_value.as_ref().map(ts_value),
                })
                .collect(),
        },
    }
}

fn field(f: &Field) -> TsField {
    let mut doc = doc_lines(f.doc.as_deref());
    let ty = match &f.const_value {
        Some(value) if f.required => ts_value(value),
        Some(value) => {
            doc.push(format!("Always `{value}`."));
            ty(&f.ty)
        }
        None => ty(&f.ty),
    };
    TsField {
        key: key(&f.name),
        optional: !f.required,
        ty,
        doc,
    }
}

fn ty(t: &TypeRef) -> String {
    match t {
        TypeRef::String => "string".into(),
        TypeRef::Integer { .. } | TypeRef::Number => "number".into(),
        TypeRef::Boolean => "boolean".into(),
        TypeRef::Any => "unknown".into(),
        TypeRef::Null => "null".into(),
        TypeRef::Named(n) => n.clone(),
        TypeRef::List(inner) => format!("Array<{}>", ty(inner)),
        TypeRef::Map(inner) => format!("Record<string, {}>", ty(inner)),
        TypeRef::Nullable(inner) => format!("{} | null", ty(inner)),
    }
}

/// A property key: the name when it is an identifier, else a string literal.
fn key(name: &str) -> String {
    let ident = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_' || c == '$')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
    if ident { name.to_owned() } else { ts_str(name) }
}

/// A TS string literal. JSON string syntax is valid TS.
fn ts_str(s: &str) -> String {
    serde_json::to_string(s).expect("a string serializes")
}

/// A TS literal type of a JSON value.
fn ts_value(v: &Value) -> String {
    v.to_string()
}

fn doc_lines(doc: Option<&str>) -> Vec<String> {
    doc.map(|d| {
        d.trim()
            .lines()
            .map(|l| l.trim_end().replace("*/", "*\\/"))
            .collect()
    })
    .unwrap_or_default()
}

fn line(s: &str) -> String {
    s.lines().next().unwrap_or_default().to_owned()
}
