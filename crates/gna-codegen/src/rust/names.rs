//! Names and literals of the language.

use crate::model::fold;
use heck::{ToSnakeCase, ToUpperCamelCase};
use std::collections::HashSet;

pub(super) const KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "dyn", "else", "enum", "false", "fn",
    "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref",
    "return", "static", "struct", "trait", "true", "type", "unsafe", "use", "where", "while",
    "abstract", "become", "box", "do", "final", "gen", "macro", "override", "priv", "try",
    "typeof", "unsized", "virtual", "yield",
];
/// Keywords that cannot be raw identifiers.
pub(super) const NOT_RAW: &[&str] = &["self", "Self", "super", "crate", "extern", "_"];

pub(super) fn unique_field(json_name: &str, used: &mut HashSet<String>) -> String {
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

pub(super) fn unique_variant(value: &str, used: &mut HashSet<String>) -> String {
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
