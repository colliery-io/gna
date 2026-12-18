//! Names and literals of the language.

use crate::model::TypeRef;
use serde_json::Value;

/// A property key: the name when it is an identifier, else a string literal.
pub(super) fn key(name: &str) -> String {
    let ident = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_' || c == '$')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
    if ident { name.to_owned() } else { ts_str(name) }
}

pub(super) fn ts_str(s: &str) -> String {
    serde_json::to_string(s).expect("a string serializes")
}

/// A TS literal type of a JSON value.
pub(super) fn ts_value(v: &Value) -> String {
    v.to_string()
}

pub(super) fn doc_lines(doc: Option<&str>) -> Vec<String> {
    doc.map(|d| {
        d.trim()
            .lines()
            .map(|l| l.trim_end().replace("*/", "*\\/"))
            .collect()
    })
    .unwrap_or_default()
}

pub(super) fn line(s: &str) -> String {
    s.lines().next().unwrap_or_default().to_owned()
}

pub(super) const TS_RESERVED: &[&str] = &[
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "import",
    "in",
    "instanceof",
    "new",
    "null",
    "return",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
    "let",
    "static",
    "implements",
    "interface",
    "package",
    "private",
    "protected",
    "public",
    "await",
    "server",
    "options",
];

/// The key of a value of an integer enum: `UpperCamelCase`, unique.
pub(super) fn enum_key(name: &str, used: &mut std::collections::HashSet<String>) -> String {
    use heck::ToUpperCamelCase;
    let mut base = name.to_upper_camel_case();
    if base.is_empty() || !base.starts_with(|c: char| c.is_ascii_alphabetic()) {
        base = format!("V{base}");
    }
    let mut out = base.clone();
    let mut n = 2;
    while !used.insert(out.clone()) {
        out = format!("{base}{n}");
        n += 1;
    }
    out
}

pub(super) fn camel(name: &str, used: &mut std::collections::HashSet<String>) -> String {
    use heck::ToLowerCamelCase;
    let mut base = name.to_lower_camel_case();
    if base.is_empty() || !base.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        base = format!(
            "p{}",
            heck::ToUpperCamelCase::to_upper_camel_case(base.as_str())
        );
    }
    if TS_RESERVED.contains(&base.as_str()) {
        base.push('_');
    }
    let mut out = base.clone();
    let mut n = 2;
    while !used.insert(out.clone()) {
        out = format!("{base}{n}");
        n += 1;
    }
    out
}

pub(super) fn names_in(t: &TypeRef, out: &mut Vec<String>) {
    match t {
        TypeRef::Named(n) => out.push(n.clone()),
        TypeRef::List(i) | TypeRef::Map(i) | TypeRef::Nullable(i) => names_in(i, out),
        _ => {}
    }
}
