//! The interface of the runtime files (GNA-T-0064): docs/templates.md lists
//! what a replacement must give, and these tests check the list.

mod common;

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use gna_codegen::package::{File, PackageOptions};

fn doc() -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/templates.md"))
        .unwrap()
}

/// The text between `<!-- {name}:begin -->` and `<!-- {name}:end -->`.
fn section(doc: &str, name: &str) -> String {
    let begin = format!("<!-- {name}:begin -->\n");
    let end = format!("<!-- {name}:end -->");
    let start = doc.find(&begin).unwrap_or_else(|| panic!("no {begin}")) + begin.len();
    let stop = doc.find(&end).unwrap_or_else(|| panic!("no {end}"));
    doc[start..stop].to_owned()
}

/// The names of a list section: one `- \`name\`` per line.
fn names(doc: &str, name: &str) -> BTreeSet<String> {
    section(doc, name)
        .lines()
        .filter_map(|l| l.trim().strip_prefix("- `"))
        .map(|l| l.trim_end_matches('`').to_owned())
        .collect()
}

fn package(lang: &str, path: &Path) -> Vec<File> {
    let ir = common::ir(path);
    let model = common::model(&ir);
    let options = PackageOptions::default();
    match lang {
        "rust" => gna_codegen::rust::package(&ir, &model, &options),
        "python" => gna_codegen::python::package(&ir, &model, &options),
        _ => gna_codegen::typescript::package(&ir, &model, &options),
    }
}

/// The documented Rust transport, in place of `runtime/native.rs`, builds
/// with the rest of a generated crate.
#[test]
fn the_rust_transport_contract_compiles() {
    let doc = doc();
    let stub = section(&doc, "runtime-rust");
    let stub = stub
        .trim()
        .strip_prefix("```rust\n")
        .and_then(|s| s.strip_suffix("```"))
        .expect("a rust code block");
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("rust-transport-contract");
    let _ = std::fs::remove_dir_all(root.join("src"));
    let cloacina =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/colliery/cloacina.yaml");
    for file in package("rust", &cloacina) {
        let target = root.join(&file.path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        let mut contents = file.contents;
        if file.path == "Cargo.toml" {
            contents.push_str("\n[workspace]\n");
        }
        std::fs::write(target, contents).unwrap();
    }
    std::fs::write(root.join("src/runtime/native.rs"), stub).unwrap();
    let out = Command::new(env!("CARGO"))
        .args(["check", "--quiet"])
        .current_dir(&root)
        .env("CARGO_TARGET_DIR", root.join("target"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "The transport in docs/templates.md does not build with the runtime. \
         If the interface changed, update the doc and bump gna_ir::IR_VERSION.\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Each name that a generated module imports from the runtime is in the
/// documented list of its language.
#[test]
fn the_runtime_imports_are_documented() {
    let doc = doc();
    let python_doc = names(&doc, "runtime-python");
    let ts_doc = names(&doc, "runtime-typescript");
    let mut python = BTreeSet::new();
    let mut ts = BTreeSet::new();
    for path in common::documents() {
        for file in package("python", &path) {
            if !file.path.ends_with(".py") || file.path.contains("/_runtime/") {
                continue;
            }
            for block in file.contents.split("from ._runtime import ").skip(1) {
                let list = match block.strip_prefix('(') {
                    Some(rest) => rest.split(')').next().unwrap(),
                    None => block.lines().next().unwrap(),
                };
                python.extend(
                    list.split(',')
                        .map(|n| n.trim().to_owned())
                        .filter(|n| !n.is_empty()),
                );
            }
        }
        for file in package("typescript", &path) {
            if !file.path.ends_with(".ts") || file.path.ends_with("runtime.ts") {
                continue;
            }
            for statement in file.contents.split(';') {
                if !statement.contains("from \"./runtime.js\"") {
                    continue;
                }
                let Some(open) = statement.find('{') else {
                    continue;
                };
                let close = statement.find('}').unwrap();
                ts.extend(
                    statement[open + 1..close]
                        .split(',')
                        .map(|n| n.trim().trim_start_matches("type ").trim().to_owned())
                        .filter(|n| !n.is_empty()),
                );
            }
        }
    }
    let missing: Vec<_> = python.difference(&python_doc).collect();
    assert!(
        missing.is_empty(),
        "Python names not in docs/templates.md: {missing:?}"
    );
    let missing: Vec<_> = ts.difference(&ts_doc).collect();
    assert!(
        missing.is_empty(),
        "TypeScript names not in docs/templates.md: {missing:?}"
    );
    // The lists are not stale either.
    let extra: Vec<_> = python_doc.difference(&python).collect();
    assert!(
        extra.is_empty(),
        "Python names in the doc that nothing imports: {extra:?}"
    );
    let extra: Vec<_> = ts_doc.difference(&ts).collect();
    assert!(
        extra.is_empty(),
        "TypeScript names in the doc that nothing imports: {extra:?}"
    );
}
