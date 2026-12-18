//! The types module of the SDK: `types.py`.

use crate::model::{Field, Model, TypeBody, TypeDef, TypeRef, Variant};
use crate::templates::{Lang, TemplateError, Templates};
use heck::ToSnakeCase;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

use super::names::*;

/// The tag that selects the unknown model.
pub(super) const UNKNOWN_TAG: &str = "__unknown__";

/// The `types.py` module of the Python SDK.
pub fn types(model: &Model, title: &str, version: &str) -> String {
    types_with(model, title, version, &Templates::builtin(Lang::Python))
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
    let renamed = model.for_lang(Lang::Python).0;
    let model = &renamed;
    let mut classes = Vec::new();
    let mut aliases = Vec::new();
    let mut int_enums = Vec::new();
    let field_names = python_field_names(model);
    for def in &model.types {
        if let Some(int_enum) = int_enum(def) {
            int_enums.push(int_enum);
            continue;
        }
        emit(def, &field_names, &mut classes, &mut aliases);
    }
    let aliases = order_aliases(aliases);
    let class_names: Vec<&str> = classes.iter().map(|c: &Class| c.name.as_str()).collect();
    templates.render(
        "types.py.j2",
        minijinja::context! {
            title => py_doc(title),
            version => py_doc(version),
            int_enums,
            classes,
            aliases,
            class_names,
            unknown_tag => py_str(UNKNOWN_TAG),
            byte_list => model.uses(|t| matches!(t, TypeRef::Bytes { base64: false })),
            base64 => model.uses(|t| matches!(t, TypeRef::Bytes { base64: true })),
        },
    )
}

#[derive(Serialize)]
pub(super) struct Class {
    name: String,
    doc: Option<String>,
    /// `extra="allow"`: keep the fields that the model does not name.
    extra_allow: bool,
    fields: Vec<PyField>,
}

/// An integer enum whose values have names: an `IntEnum` class.
#[derive(Serialize)]
pub(super) struct IntEnum {
    name: String,
    doc: Option<String>,
    /// The member name and its value.
    members: Vec<(String, i64)>,
}

/// The `IntEnum` of a type, when it is an integer enum with names.
fn int_enum(def: &TypeDef) -> Option<IntEnum> {
    let TypeBody::IntegerEnum { values, names } = &def.body else {
        return None;
    };
    if names.is_empty() {
        return None;
    }
    let mut used = HashSet::new();
    Some(IntEnum {
        name: def.name.clone(),
        doc: def.doc.as_deref().map(py_doc),
        members: names
            .iter()
            .zip(values)
            .map(|(n, v)| (unique_member(n, &mut used), *v))
            .collect(),
    })
}

#[derive(Serialize)]
pub(super) struct PyField {
    name: String,
    annotation: String,
    /// The text after `=`, if any.
    default: Option<String>,
    doc: Option<String>,
}

#[derive(Serialize, Clone)]
pub(super) struct Alias {
    name: String,
    doc: Option<String>,
    /// The text after `=`.
    value: String,
    /// For a tagged union: the discriminator function.
    discriminator: Option<DiscriminatorFn>,
    /// The type names that `value` uses, to order the aliases.
    #[serde(skip)]
    uses: Vec<String>,
}

#[derive(Serialize, Clone)]
pub(super) struct DiscriminatorFn {
    name: String,
    /// The tag property in JSON, as a Python string literal.
    json_tag: String,
    /// The tag attribute of a model, as a Python string literal.
    attr_tag: String,
    /// The known tag values, as Python literals.
    known: Vec<String>,
}

/// struct name → JSON field name → Python field name.
pub(super) type FieldNames = BTreeMap<String, BTreeMap<String, String>>;

pub(super) fn python_field_names(model: &Model) -> FieldNames {
    let mut out = FieldNames::new();
    for def in &model.types {
        if let TypeBody::Struct { fields, .. } = &def.body {
            let mut used = HashSet::new();
            let names = fields
                .iter()
                .map(|f| (f.name.clone(), unique_field(&f.name, &mut used)))
                .collect();
            out.insert(def.name.clone(), names);
        }
    }
    out
}

pub(super) fn emit(
    def: &TypeDef,
    field_names: &FieldNames,
    classes: &mut Vec<Class>,
    aliases: &mut Vec<Alias>,
) {
    let doc = def.doc.as_deref().map(py_doc);
    let (value, discriminator, uses) = match &def.body {
        TypeBody::Struct { fields, extra } => {
            let names = &field_names[&def.name];
            classes.push(Class {
                name: def.name.clone(),
                doc,
                extra_allow: extra.is_some(),
                fields: fields.iter().map(|f| field(f, &names[&f.name])).collect(),
            });
            return;
        }
        TypeBody::StringEnum { values } => (
            format!(
                "Literal[{}]",
                values
                    .iter()
                    .map(|v| py_str(v))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            None,
            Vec::new(),
        ),
        // An integer enum with names is an `IntEnum` (see `int_enum`).
        TypeBody::IntegerEnum { values, .. } => (
            format!(
                "Literal[{}]",
                values
                    .iter()
                    .map(i64::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            None,
            Vec::new(),
        ),
        TypeBody::Alias { target } => {
            let mut uses = Vec::new();
            names_in(target, &mut uses);
            (annotation(target), None, uses)
        }
        TypeBody::Untagged { variants } => {
            let mut uses = Vec::new();
            let members: Vec<String> = variants
                .iter()
                .map(|v| match &v.ty {
                    Some(t) => {
                        names_in(t, &mut uses);
                        annotation(t)
                    }
                    None => "None".into(),
                })
                .collect();
            (members.join(" | "), None, uses)
        }
        TypeBody::Tagged {
            tag,
            variants,
            unknown,
            content,
        } => {
            let union = Tagged {
                name: &def.name,
                tag: tag.as_deref(),
                variants,
                content: content.as_deref(),
                unknown_class: format!("{}{unknown}", def.name),
            };
            tagged(&union, field_names, classes)
        }
    };
    aliases.push(Alias {
        name: def.name.clone(),
        doc,
        value,
        discriminator,
        uses,
    });
}

/// A tagged union of the model, for its emit functions.
struct Tagged<'a> {
    name: &'a str,
    tag: Option<&'a str>,
    variants: &'a [Variant],
    /// Adjacent tagging: the property that holds the body.
    content: Option<&'a str>,
    /// The name of the model for a tag that the union does not name.
    unknown_class: String,
}

/// A tagged union: its unknown model and its member models go to `classes`;
/// the result is the alias value, its discriminator function, and the names
/// that the value uses.
fn tagged(
    union: &Tagged<'_>,
    field_names: &FieldNames,
    classes: &mut Vec<Class>,
) -> (String, Option<DiscriminatorFn>, Vec<String>) {
    classes.push(Class {
        name: union.unknown_class.clone(),
        doc: Some(py_doc(&format!(
            "A message of `{}` that this SDK does not know. Its fields are kept as they came.",
            union.name
        ))),
        extra_allow: true,
        fields: Vec::new(),
    });
    let mut uses = vec![union.unknown_class.clone()];
    let members: Vec<(String, Option<Value>)> = union
        .variants
        .iter()
        .map(|v| (member(union, v, classes, &mut uses), v.tag_value.clone()))
        .collect();
    let (value, discriminator) = match union.tag {
        Some(tag) => {
            let (value, function) = discriminated(union, tag, &members, field_names);
            (value, Some(function))
        }
        None => {
            let mut parts: Vec<String> = members.into_iter().map(|(m, _)| m).collect();
            parts.push(union.unknown_class.clone());
            (
                format!(
                    "Annotated[{}, Field(union_mode=\"left_to_right\")]",
                    parts.join(" | ")
                ),
                None,
            )
        }
    };
    (value, discriminator, uses)
}

/// The annotation of one member of a tagged union. A member with no model
/// of its own gets one in `classes`.
fn member(
    union: &Tagged<'_>,
    v: &Variant,
    classes: &mut Vec<Class>,
    uses: &mut Vec<String>,
) -> String {
    let class = format!("{}{}", union.name, v.name);
    let fields = match (&v.ty, union.content) {
        // Adjacent tagging: an envelope model with the tag and the content.
        (Some(t), Some(content)) => {
            names_in(t, uses);
            envelope_fields(union, v, t, content)
        }
        (Some(t), None) => {
            names_in(t, uses);
            return annotation(t);
        }
        // A message with no payload: a model with the tag only.
        (None, _) => match (union.tag, &v.tag_value) {
            (Some(tag), Some(value)) => vec![PyField {
                name: unique_field(tag, &mut HashSet::new()),
                annotation: format!("Literal[{}]", py_value(value)),
                default: Some(with_alias(
                    &py_value(value),
                    tag,
                    &unique_field(tag, &mut HashSet::new()),
                )),
                doc: None,
            }],
            _ => Vec::new(),
        },
    };
    classes.push(Class {
        name: class.clone(),
        doc: None,
        extra_allow: false,
        fields,
    });
    uses.push(class.clone());
    class
}

/// The fields of an envelope model: the tag and the content.
fn envelope_fields(union: &Tagged<'_>, v: &Variant, t: &TypeRef, content: &str) -> Vec<PyField> {
    let tag = union.tag.unwrap_or_default();
    let value = v.tag_value.clone().unwrap_or_default();
    let mut used = HashSet::new();
    let tag_field = unique_field(tag, &mut used);
    let content_field = unique_field(content, &mut used);
    vec![
        PyField {
            default: Some(with_alias(&py_value(&value), tag, &tag_field)),
            name: tag_field,
            annotation: format!("Literal[{}]", py_value(&value)),
            doc: None,
        },
        PyField {
            default: (content_field != content)
                .then(|| format!("Field(alias={})", py_str(content))),
            name: content_field,
            annotation: annotation(t),
            doc: None,
        },
    ]
}

/// The alias value of a union with a tag, and its discriminator function.
fn discriminated(
    union: &Tagged<'_>,
    tag: &str,
    members: &[(String, Option<Value>)],
    field_names: &FieldNames,
) -> (String, DiscriminatorFn) {
    let attr = union
        .variants
        .iter()
        .find_map(|v| match &v.ty {
            Some(TypeRef::Named(n)) => field_names.get(n).and_then(|m| m.get(tag)),
            _ => None,
        })
        .cloned()
        .unwrap_or_else(|| unique_field(tag, &mut HashSet::new()));
    let function = format!("_{}_tag", union.name.to_snake_case());
    let mut parts: Vec<String> = members
        .iter()
        .map(|(m, value)| {
            format!(
                "Annotated[{m}, Tag({})]",
                py_str(&tag_key(
                    value.as_ref().expect("a tagged member has a value")
                ))
            )
        })
        .collect();
    parts.push(format!(
        "Annotated[{}, Tag({})]",
        union.unknown_class,
        py_str(UNKNOWN_TAG)
    ));
    let known = members
        .iter()
        .map(|(_, v)| py_str(&tag_key(v.as_ref().expect("a value"))))
        .collect();
    (
        format!(
            "Annotated[\n    {},\n    Discriminator({function}),\n]",
            parts.join("\n    | ")
        ),
        DiscriminatorFn {
            name: function,
            json_tag: py_str(tag),
            attr_tag: py_str(&attr),
            known,
        },
    )
}

/// The key of a tag value in the discriminator: the value as JSON text, so
/// that `"1"` and `1` differ.
pub(super) fn tag_key(value: &Value) -> String {
    value.to_string()
}

pub(super) fn field(f: &Field, py_name: &str) -> PyField {
    let doc = f.doc.as_deref().map(py_doc);
    if let Some(value) = &f.const_value
        && f.required
    {
        let literal = py_value(value);
        return PyField {
            name: py_name.to_owned(),
            annotation: format!("Literal[{literal}]"),
            default: Some(with_alias(&literal, &f.name, py_name)),
            doc,
        };
    }
    let (ann, default) = match (&f.ty, f.required) {
        (TypeRef::Nullable(_), true) => (annotation(&f.ty), None),
        (TypeRef::Nullable(_), false) => (annotation(&f.ty), Some("None".to_owned())),
        (t, true) => (annotation(t), None),
        (TypeRef::Null, false) => ("None".to_owned(), Some("None".to_owned())),
        // Optional and not nullable: None means "absent", so the field is
        // left out of the JSON, not sent as null (GNA-T-0030).
        (t, false) => {
            let alias = if py_name != f.name {
                format!(", alias={}", py_str(&f.name))
            } else {
                String::new()
            };
            return PyField {
                name: py_name.to_owned(),
                annotation: format!("{} | None", annotation(t)),
                default: Some(format!("Field(None{alias}, exclude_if=_is_none)")),
                doc,
            };
        }
    };
    let default = match default {
        Some(d) => Some(with_alias(&d, &f.name, py_name)),
        None if py_name != f.name => Some(format!("Field(alias={})", py_str(&f.name))),
        None => None,
    };
    PyField {
        name: py_name.to_owned(),
        annotation: ann,
        default,
        doc,
    }
}

/// A default, with `Field(alias=...)` when the Python name differs.
pub(super) fn with_alias(default: &str, json_name: &str, py_name: &str) -> String {
    if json_name == py_name {
        default.to_owned()
    } else {
        format!("Field({default}, alias={})", py_str(json_name))
    }
}

pub(super) fn annotation(t: &TypeRef) -> String {
    match t {
        TypeRef::String => "str".into(),
        TypeRef::Integer { .. } => "int".into(),
        TypeRef::Bytes { base64: false } => "ByteList".into(),
        TypeRef::Bytes { base64: true } => "Base64Bytes".into(),
        TypeRef::Uuid => "_uuid.UUID".into(),
        TypeRef::DateTime => "_dt.datetime".into(),
        TypeRef::Number => "float".into(),
        TypeRef::Boolean => "bool".into(),
        TypeRef::Any => "Any".into(),
        TypeRef::Null => "None".into(),
        TypeRef::Named(n) => n.clone(),
        TypeRef::List(inner) => format!("list[{}]", annotation(inner)),
        TypeRef::Map(inner) => format!("dict[str, {}]", annotation(inner)),
        TypeRef::Nullable(inner) => format!("{} | None", annotation(inner)),
    }
}

pub(super) fn names_in(t: &TypeRef, out: &mut Vec<String>) {
    match t {
        TypeRef::Named(n) => out.push(n.clone()),
        TypeRef::List(inner) | TypeRef::Map(inner) | TypeRef::Nullable(inner) => {
            names_in(inner, out)
        }
        _ => {}
    }
}

/// Aliases in an order where each one comes after the aliases it uses.
/// Classes need no order: their annotations are strings.
pub(super) fn order_aliases(aliases: Vec<Alias>) -> Vec<Alias> {
    let names: HashSet<String> = aliases.iter().map(|a| a.name.clone()).collect();
    let mut done: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    let mut pending = aliases;
    while !pending.is_empty() {
        let before = pending.len();
        let mut rest = Vec::new();
        for alias in pending {
            if alias
                .uses
                .iter()
                .all(|u| !names.contains(u) || done.contains(u) || *u == alias.name)
            {
                done.insert(alias.name.clone());
                out.push(alias);
            } else {
                rest.push(alias);
            }
        }
        if rest.len() == before {
            // A loop of aliases: keep the document order for the rest.
            out.extend(rest);
            break;
        }
        pending = rest;
    }
    out
}
