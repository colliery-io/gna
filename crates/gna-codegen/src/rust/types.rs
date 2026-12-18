//! The types module of the SDK: `types.rs`.

use crate::model::{Field, Model, TypeBody, TypeDef, TypeRef};
use crate::templates::{Lang, TemplateError, Templates};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashSet};

use super::names::*;

/// The `types.rs` module of the Rust SDK.
pub fn types(model: &Model, title: &str, version: &str) -> String {
    types_with(model, title, version, &Templates::builtin(Lang::Rust))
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
    let renamed = model.for_lang(Lang::Rust).0;
    let model = &renamed;
    let boxed = boxed_fields(model);
    let items: Vec<Item> = model.types.iter().map(|def| item(def, &boxed)).collect();
    templates.render(
        "types.rs.j2",
        minijinja::context! {
            title,
            version,
            items,
            base64 => model.uses(|t| matches!(t, TypeRef::Bytes { base64: true })),
        },
    )
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Item {
    Struct {
        name: String,
        doc: Vec<String>,
        fields: Vec<RField>,
    },
    StringEnum {
        name: String,
        doc: Vec<String>,
        /// The variant name and its value as a Rust string literal.
        variants: Vec<(String, String)>,
    },
    /// An integer enum: a `#[repr(i64)]` enum when `variants` has the
    /// names, else a struct that holds one of `values`.
    IntegerEnum {
        name: String,
        doc: Vec<String>,
        /// The variant name and its value, when the values have names.
        named: Vec<(String, i64)>,
        values: Vec<i64>,
        /// What a decode error expects, as a Rust string literal.
        expected: String,
    },
    Tagged {
        name: String,
        doc: Vec<String>,
        /// The tag property as a Rust string literal.
        tag: Option<String>,
        /// Adjacent tagging: the content property as a Rust string literal.
        content: Option<String>,
        variants: Vec<RVariant>,
        unknown: String,
    },
    Untagged {
        name: String,
        doc: Vec<String>,
        variants: Vec<RVariant>,
    },
    Alias {
        name: String,
        doc: Vec<String>,
        ty: String,
    },
}

#[derive(Serialize)]
pub(super) struct RField {
    name: String,
    ty: String,
    attrs: Vec<String>,
    doc: Vec<String>,
}

#[derive(Serialize)]
pub(super) struct RVariant {
    name: String,
    ty: Option<String>,
    /// A Rust expression of the tag value, a `serde_json::Value`.
    tag: Option<String>,
}

pub(super) fn item(def: &TypeDef, boxed: &BTreeSet<(String, String)>) -> Item {
    let name = def.name.clone();
    let doc = doc_lines(def.doc.as_deref());
    // An existing Rust type (`x-rust-type`): an alias, no definition.
    if let Some(rust_type) = &def.rust_type {
        return Item::Alias {
            name,
            doc,
            ty: rust_type.clone(),
        };
    }
    match &def.body {
        TypeBody::Struct { fields, extra } => {
            let mut used = HashSet::new();
            let mut out: Vec<RField> = fields
                .iter()
                .filter(|f| !f.is_tag)
                .map(|f| field(f, &name, boxed, &mut used))
                .collect();
            if let Some(extra) = extra {
                out.push(RField {
                    name: unique_field("additional_properties", &mut used),
                    ty: format!("indexmap::IndexMap<String, {}>", ty(extra)),
                    attrs: vec!["#[serde(flatten)]".into()],
                    doc: vec!["Other properties.".into()],
                });
            }
            Item::Struct {
                name,
                doc,
                fields: out,
            }
        }
        TypeBody::StringEnum { values } => {
            let mut used = HashSet::new();
            let variants = values
                .iter()
                .map(|v| (unique_variant(v, &mut used), format!("{v:?}")))
                .collect();
            Item::StringEnum {
                name,
                doc,
                variants,
            }
        }
        TypeBody::IntegerEnum { values, names } => {
            let mut used = HashSet::new();
            let named = names
                .iter()
                .zip(values)
                .map(|(n, v)| (unique_variant(n, &mut used), *v))
                .collect();
            let listed: Vec<String> = values.iter().map(i64::to_string).collect();
            Item::IntegerEnum {
                name,
                doc,
                named,
                values: values.clone(),
                expected: format!("{:?}", format!("one of {}", listed.join(", "))),
            }
        }
        TypeBody::Tagged {
            tag,
            variants,
            unknown,
            content,
        } => Item::Tagged {
            name,
            doc,
            tag: tag.as_ref().map(|t| format!("{t:?}")),
            content: content.as_ref().map(|c| format!("{c:?}")),
            variants: variants
                .iter()
                .map(|v| RVariant {
                    name: v.name.clone(),
                    ty: v.ty.as_ref().map(ty),
                    tag: v.tag_value.as_ref().map(value_expr),
                })
                .collect(),
            unknown: unknown.clone(),
        },
        TypeBody::Untagged { variants } => Item::Untagged {
            name,
            doc,
            variants: variants
                .iter()
                .map(|v| RVariant {
                    name: v.name.clone(),
                    ty: v.ty.as_ref().filter(|t| **t != TypeRef::Null).map(ty),
                    tag: None,
                })
                .collect(),
        },
        TypeBody::Alias { target } => Item::Alias {
            name,
            doc,
            ty: ty(target),
        },
    }
}

pub(super) fn field(
    f: &Field,
    owner: &str,
    boxed: &BTreeSet<(String, String)>,
    used: &mut HashSet<String>,
) -> RField {
    let rust_name = unique_field(&f.name, used);
    let (inner, optional) = match &f.ty {
        TypeRef::Nullable(inner) => (inner.as_ref(), true),
        other => (other, !f.required),
    };
    let mut inner_ty = ty(inner);
    if boxed.contains(&(owner.to_owned(), f.name.clone())) {
        inner_ty = format!("Box<{inner_ty}>");
    }
    let mut attrs = Vec::new();
    let bare = rust_name.trim_start_matches("r#");
    if bare != f.name {
        attrs.push(format!("#[serde(rename = {:?})]", f.name));
    }
    if !f.required {
        attrs.push("#[serde(default, skip_serializing_if = \"Option::is_none\")]".into());
    }
    let mut doc = doc_lines(f.doc.as_deref());
    if let Some(value) = &f.const_value {
        doc.push(format!("Always `{value}`."));
    }
    RField {
        name: rust_name,
        ty: if optional {
            format!("Option<{inner_ty}>")
        } else {
            inner_ty
        },
        attrs,
        doc,
    }
}

/// The Rust type of a type reference.
pub(super) fn ty(t: &TypeRef) -> String {
    match t {
        TypeRef::String => "String".into(),
        TypeRef::Integer {
            bits32: true,
            unsigned: false,
        } => "i32".into(),
        TypeRef::Integer {
            bits32: false,
            unsigned: false,
        } => "i64".into(),
        TypeRef::Integer {
            bits32: true,
            unsigned: true,
        } => "u32".into(),
        TypeRef::Integer {
            bits32: false,
            unsigned: true,
        } => "u64".into(),
        TypeRef::Bytes { base64: false } => "Vec<u8>".into(),
        TypeRef::Bytes { base64: true } => "Base64Bytes".into(),
        TypeRef::Uuid => "uuid::Uuid".into(),
        TypeRef::DateTime => "chrono::DateTime<chrono::Utc>".into(),
        TypeRef::Number => "f64".into(),
        TypeRef::Boolean => "bool".into(),
        TypeRef::Any => "serde_json::Value".into(),
        TypeRef::Null => "()".into(),
        TypeRef::Named(n) => n.clone(),
        TypeRef::List(inner) => format!("Vec<{}>", ty(inner)),
        // IndexMap keeps the key order of the received object (GNA-T-0060).
        TypeRef::Map(inner) => format!("indexmap::IndexMap<String, {}>", ty(inner)),
        TypeRef::Nullable(inner) => format!("Option<{}>", ty(inner)),
    }
}

/// A Rust expression that makes `value` as a `serde_json::Value`.
pub(super) fn value_expr(value: &Value) -> String {
    match value {
        Value::String(s) => format!("serde_json::Value::from({s:?})"),
        other => format!("serde_json::json!({other})"),
    }
}

pub(super) fn doc_lines(doc: Option<&str>) -> Vec<String> {
    doc.map(|d| d.trim().lines().map(|l| l.trim_end().to_owned()).collect())
        .unwrap_or_default()
}

/// The struct fields `(struct, field)` that need a `Box`: the field's type
/// leads back to the struct with no `Vec` or map between.
pub(super) fn boxed_fields(model: &Model) -> BTreeSet<(String, String)> {
    let mut direct: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for def in &model.types {
        let mut deps = Vec::new();
        match &def.body {
            TypeBody::Struct { fields, .. } => {
                for f in fields.iter().filter(|f| !f.is_tag) {
                    direct_names(&f.ty, &mut deps);
                }
            }
            TypeBody::Tagged { variants, .. } | TypeBody::Untagged { variants } => {
                for v in variants {
                    if let Some(t) = &v.ty {
                        direct_names(t, &mut deps);
                    }
                }
            }
            TypeBody::Alias { target } => direct_names(target, &mut deps),
            TypeBody::StringEnum { .. } | TypeBody::IntegerEnum { .. } => {}
        }
        direct.insert(&def.name, deps);
    }
    let reaches = |from: &str, to: &str| {
        let mut seen = HashSet::new();
        let mut stack = vec![from];
        while let Some(n) = stack.pop() {
            if n == to {
                return true;
            }
            if seen.insert(n) {
                stack.extend(direct.get(n).into_iter().flatten().copied());
            }
        }
        false
    };
    let mut out = BTreeSet::new();
    for def in &model.types {
        if let TypeBody::Struct { fields, .. } = &def.body {
            for f in fields.iter().filter(|f| !f.is_tag) {
                let mut deps = Vec::new();
                direct_names(&f.ty, &mut deps);
                if deps.iter().any(|d| reaches(d, &def.name)) {
                    out.insert((def.name.clone(), f.name.clone()));
                }
            }
        }
    }
    out
}

/// The named types that `t` holds directly: not in a list or a map.
pub(super) fn direct_names<'a>(t: &'a TypeRef, out: &mut Vec<&'a str>) {
    match t {
        TypeRef::Named(n) => out.push(n),
        TypeRef::Nullable(inner) => direct_names(inner, out),
        _ => {}
    }
}
