//! The Rust emitter.
//!
//! The emitter turns the type model into a view of ready-made strings, and a
//! MiniJinja template lays them out. The output uses serde and serde_json
//! only, and need not be rustfmt-clean (COLLIERY-I-0709).
//!
//! A channel union is an enum with an unknown variant and hand-written
//! `Serialize` and `Deserialize`: serde's internal tagging has no fallback
//! case. The tag is not a field of a member struct; the union writes it on
//! serialize and reads it on deserialize.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use heck::{ToSnakeCase, ToUpperCamelCase};
use serde::Serialize;
use serde_json::Value;

use crate::model::{Field, Model, TypeBody, TypeDef, TypeRef, fold};

const TYPES_TEMPLATE: &str = include_str!("../../templates/rust/types.rs.j2");

/// The `types.rs` module of the Rust SDK.
pub fn types(model: &Model, title: &str, version: &str) -> String {
    let boxed = boxed_fields(model);
    let items: Vec<Item> = model.types.iter().map(|def| item(def, &boxed)).collect();
    let mut env = minijinja::Environment::new();
    env.set_trim_blocks(true);
    env.set_lstrip_blocks(true);
    env.add_template("types", TYPES_TEMPLATE)
        .expect("the template parses");
    env.get_template("types")
        .expect("the template is there")
        .render(minijinja::context! { title, version, items })
        .expect("the template renders")
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Item {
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
    Tagged {
        name: String,
        doc: Vec<String>,
        /// The tag property as a Rust string literal.
        tag: Option<String>,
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
struct RField {
    name: String,
    ty: String,
    attrs: Vec<String>,
    doc: Vec<String>,
}

#[derive(Serialize)]
struct RVariant {
    name: String,
    ty: Option<String>,
    /// A Rust expression of the tag value, a `serde_json::Value`.
    tag: Option<String>,
}

fn item(def: &TypeDef, boxed: &BTreeSet<(String, String)>) -> Item {
    let name = def.name.clone();
    let doc = doc_lines(def.doc.as_deref());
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
                    ty: format!("std::collections::BTreeMap<String, {}>", ty(extra)),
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
        TypeBody::Tagged {
            tag,
            variants,
            unknown,
        } => Item::Tagged {
            name,
            doc,
            tag: tag.as_ref().map(|t| format!("{t:?}")),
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

fn field(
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
fn ty(t: &TypeRef) -> String {
    match t {
        TypeRef::String => "String".into(),
        TypeRef::Integer { bits32: true } => "i32".into(),
        TypeRef::Integer { bits32: false } => "i64".into(),
        TypeRef::Number => "f64".into(),
        TypeRef::Boolean => "bool".into(),
        TypeRef::Any => "serde_json::Value".into(),
        TypeRef::Null => "()".into(),
        TypeRef::Named(n) => n.clone(),
        TypeRef::List(inner) => format!("Vec<{}>", ty(inner)),
        TypeRef::Map(inner) => format!("std::collections::BTreeMap<String, {}>", ty(inner)),
        TypeRef::Nullable(inner) => format!("Option<{}>", ty(inner)),
    }
}

/// A Rust expression that makes `value` as a `serde_json::Value`.
fn value_expr(value: &Value) -> String {
    match value {
        Value::String(s) => format!("serde_json::Value::from({s:?})"),
        other => format!("serde_json::json!({other})"),
    }
}

fn doc_lines(doc: Option<&str>) -> Vec<String> {
    doc.map(|d| d.trim().lines().map(|l| l.trim_end().to_owned()).collect())
        .unwrap_or_default()
}

const KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "dyn", "else", "enum", "false", "fn",
    "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref",
    "return", "static", "struct", "trait", "true", "type", "unsafe", "use", "where", "while",
    "abstract", "become", "box", "do", "final", "gen", "macro", "override", "priv", "try",
    "typeof", "unsized", "virtual", "yield",
];
/// Keywords that cannot be raw identifiers.
const NOT_RAW: &[&str] = &["self", "Self", "super", "crate", "extern", "_"];

fn unique_field(json_name: &str, used: &mut HashSet<String>) -> String {
    let mut base = json_name.to_snake_case();
    if base.is_empty() || base.starts_with(|c: char| c.is_ascii_digit()) {
        base = format!("field_{base}");
    }
    if NOT_RAW.contains(&base.as_str()) {
        base.push('_');
    }
    let mut name = base.clone();
    let mut n = 2;
    while !used.insert(name.clone()) {
        name = format!("{base}_{n}");
        n += 1;
    }
    if KEYWORDS.contains(&name.as_str()) {
        format!("r#{name}")
    } else {
        name
    }
}

fn unique_variant(value: &str, used: &mut HashSet<String>) -> String {
    let mut base = value.to_upper_camel_case();
    if base.is_empty() {
        base = "Empty".into();
    } else if !base.starts_with(|c: char| c.is_ascii_alphabetic()) {
        base = format!("V{base}");
    }
    if base == "Self" {
        base = "SelfValue".into();
    }
    let mut name = base.clone();
    let mut n = 2;
    while !used.insert(fold(&name)) {
        name = format!("{base}{n}");
        n += 1;
    }
    name
}

/// The struct fields `(struct, field)` that need a `Box`: the field's type
/// leads back to the struct with no `Vec` or map between.
fn boxed_fields(model: &Model) -> BTreeSet<(String, String)> {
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
            TypeBody::StringEnum { .. } => {}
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
fn direct_names<'a>(t: &'a TypeRef, out: &mut Vec<&'a str>) {
    match t {
        TypeRef::Named(n) => out.push(n),
        TypeRef::Nullable(inner) => direct_names(inner, out),
        _ => {}
    }
}
