//! The template contract (GNA-T-0048): docs/templates.md lists every
//! variable that each rendered template gets. Run with
//! `GNA_UPDATE_CONTRACT=1` to write the list again.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use gna_codegen::package::PackageOptions;
use gna_codegen::templates::{Kind, Lang, Templates, builtin};

const BEGIN: &str = "<!-- contract:begin -->\n";
const END: &str = "<!-- contract:end -->";

fn lang_name(lang: Lang) -> &'static str {
    match lang {
        Lang::Rust => "Rust",
        Lang::Python => "Python",
        Lang::TypeScript => "TypeScript",
    }
}

/// What every rendered entry of each language gets, over the whole corpus:
/// plain and typed formats, client and types-only packages.
fn contract() -> String {
    let mut seen: BTreeMap<&'static str, BTreeMap<String, BTreeMap<String, BTreeSet<String>>>> =
        BTreeMap::new();
    for path in common::documents() {
        let ir = common::ir(&path);
        for typed_formats in [false, true] {
            let model = gna_codegen::model::build_with(
                &ir,
                gna_codegen::model::ModelOptions { typed_formats },
            )
            .unwrap();
            for types_only in [false, true] {
                let options = PackageOptions {
                    types_only,
                    ..Default::default()
                };
                for lang in [Lang::Rust, Lang::Python, Lang::TypeScript] {
                    let templates = Templates::builtin(lang).recording();
                    match lang {
                        Lang::Rust => {
                            gna_codegen::rust::package_with(&ir, &model, &options, &templates)
                        }
                        Lang::Python => {
                            gna_codegen::python::package_with(&ir, &model, &options, &templates)
                        }
                        Lang::TypeScript => {
                            gna_codegen::typescript::package_with(&ir, &model, &options, &templates)
                        }
                    }
                    .unwrap();
                    let entries = seen.entry(lang_name(lang)).or_default();
                    for (name, paths) in templates.recorded() {
                        let entry = entries.entry(name).or_default();
                        for (path, kinds) in paths {
                            entry.entry(path).or_default().extend(kinds);
                        }
                    }
                }
            }
        }
    }
    let mut out = String::new();
    for lang in [Lang::Rust, Lang::Python, Lang::TypeScript] {
        let name = lang_name(lang);
        let _ = writeln!(out, "### {name}\n");
        let copied: Vec<String> = builtin(lang)
            .iter()
            .filter(|b| b.kind == Kind::Copied)
            .map(|b| format!("`{}`", b.name))
            .collect();
        let _ = writeln!(out, "Copied as they are: {}.\n", copied.join(", "));
        for entry in builtin(lang).iter().filter(|b| b.kind == Kind::Rendered) {
            let _ = writeln!(out, "#### `{}`\n", entry.name);
            let _ = writeln!(out, "| Variable | Kind |\n|---|---|");
            for (path, kinds) in &seen[name][entry.name] {
                let kinds: Vec<&str> = kinds.iter().map(String::as_str).collect();
                let _ = writeln!(out, "| `{path}` | {} |", kinds.join(", "));
            }
            out.push('\n');
        }
    }
    out
}

#[test]
fn the_template_contract_is_documented() {
    let doc_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/templates.md");
    let doc = std::fs::read_to_string(&doc_path).unwrap();
    let version = format!("Contract version: {}\n", gna_ir::IR_VERSION);
    assert!(
        doc.contains(&version),
        "docs/templates.md must say `{}` (gna_ir::IR_VERSION)",
        version.trim()
    );
    let start = doc.find(BEGIN).expect("the begin marker") + BEGIN.len();
    let end = doc.find(END).expect("the end marker");
    let listed = &doc[start..end];
    let actual = contract();
    if std::env::var_os("GNA_UPDATE_CONTRACT").is_some() {
        let updated = format!("{}{actual}{}", &doc[..start], &doc[end..]);
        std::fs::write(&doc_path, updated).unwrap();
        return;
    }
    assert!(
        listed == actual,
        "The variables of the templates changed. If a variable was removed or \
         renamed, or its kind changed, bump gna_ir::IR_VERSION. Then run this \
         test with GNA_UPDATE_CONTRACT=1 to write docs/templates.md again.\n\n\
         Expected:\n{actual}"
    );
}
