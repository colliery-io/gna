//! The corpus documents that have an IR, and their type models.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

use gna_codegen::model::{self, Model};
use gna_ir::Ir;

pub fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus")
}

fn listed(file: &str) -> Vec<String> {
    std::fs::read_to_string(corpus().join(file))
        .unwrap()
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| l.split(" | ").next().unwrap().trim().to_owned())
        .collect()
}

/// The path from `corpus/` of a corpus file.
pub fn relative(path: &Path) -> String {
    path.to_str()
        .unwrap()
        .split("/corpus/")
        .nth(1)
        .unwrap()
        .to_owned()
}

/// True when the document has no IR (listed as invalid or unsupported).
pub fn skipped(path: &Path) -> bool {
    let rel = relative(path);
    listed("expected-invalid.txt")
        .into_iter()
        .chain(listed("expected-unsupported.txt"))
        .any(|p| p == rel)
}

pub fn ir(path: &Path) -> Ir {
    let rel = relative(path);
    let loaded = gna_asyncapi::load::load_path(path).unwrap_or_else(|e| panic!("{rel}: {e}"));
    gna_ir::normalize(&loaded, Default::default()).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

pub fn model(ir: &Ir) -> Model {
    model::build(ir).unwrap_or_else(|e| panic!("{}: {e}", ir.info.title))
}

/// Each corpus document that has an IR, sorted.
pub fn documents() -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, out);
            } else if matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("yml" | "yaml" | "json")
            ) {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(&corpus(), &mut out);
    out.retain(|p| !skipped(p));
    out.sort();
    out
}

/// A module name for a corpus document.
pub fn module_name(path: &Path) -> String {
    let rel = relative(path);
    let mut name: String = rel
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    name.insert_str(0, "d_");
    name
}
