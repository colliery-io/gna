//! Names and literals of the language.

use heck::{ToShoutySnakeCase, ToSnakeCase};
use serde_json::Value;
use std::collections::HashSet;

pub(super) const KEYWORDS: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue",
    "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import",
    "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while",
    "with", "yield",
];

/// Attributes of `BaseModel` that a field must not shadow.
pub(super) const MODEL_ATTRS: &[&str] = &[
    "construct",
    "copy",
    "dict",
    "from_orm",
    "json",
    "model_config",
    "parse_file",
    "parse_obj",
    "parse_raw",
    "schema",
    "schema_json",
    "update_forward_refs",
    "validate",
];

pub(super) fn unique_field(json_name: &str, used: &mut HashSet<String>) -> String {
    let mut base = json_name.to_snake_case();
    if base.is_empty() || base.starts_with(|c: char| c.is_ascii_digit()) {
        base = format!("field_{base}");
    }
    if KEYWORDS.contains(&base.as_str())
        || MODEL_ATTRS.contains(&base.as_str())
        || base.starts_with("model_")
        || base.starts_with('_')
    {
        base = format!("{}_", base.trim_start_matches('_'));
        if base == "_" {
            base = "field_".into();
        }
    }
    let mut name = base.clone();
    let mut n = 2;
    while !used.insert(name.clone()) {
        name = format!("{base}_{n}");
        n += 1;
    }
    name
}

/// The name of a member of an `IntEnum`: `SHOUTY_SNAKE`, unique. A name
/// with a leading `_` is special to `Enum`, so it is not one.
pub(super) fn unique_member(name: &str, used: &mut HashSet<String>) -> String {
    let mut base = name
        .to_shouty_snake_case()
        .trim_start_matches('_')
        .to_owned();
    if base.is_empty() {
        base = "VALUE".into();
    } else if base.starts_with(|c: char| c.is_ascii_digit()) {
        base = format!("V_{base}");
    }
    let mut member = base.clone();
    let mut n = 2;
    while !used.insert(member.clone()) {
        member = format!("{base}_{n}");
        n += 1;
    }
    member
}

/// A Python string literal. JSON string syntax is valid Python.
pub(super) fn py_str(s: &str) -> String {
    serde_json::to_string(s).expect("a string serializes")
}

/// A Python literal of a JSON value.
pub(super) fn py_value(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::String(s) => py_str(s),
        other => other.to_string(),
    }
}

/// Text that is safe inside a `"""` docstring.
pub(super) fn py_doc(s: &str) -> String {
    s.trim()
        .replace('\\', "\\\\")
        .replace("\"\"\"", "\\\"\\\"\\\"")
}

pub(super) fn line(s: &str) -> &str {
    s.lines().next().unwrap_or_default()
}
