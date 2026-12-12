//! `--types-only` (GNA-T-0028): the types with no client and no runtime, for
//! a program that brings its own transport.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use gna_codegen::package::{File, PackageOptions};

fn options() -> PackageOptions {
    PackageOptions {
        types_only: true,
        ..Default::default()
    }
}

fn cloacina() -> (gna_ir::Ir, gna_codegen::model::Model) {
    let ir = common::ir(&common::corpus().join("colliery/cloacina.yaml"));
    let model = common::model(&ir);
    (ir, model)
}

fn write(root: &Path, files: &[File]) {
    let _ = std::fs::remove_dir_all(root);
    for f in files {
        let path = root.join(&f.path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, &f.contents).unwrap();
    }
}

fn run(cmd: &mut Command) -> String {
    let out = cmd.output().unwrap_or_else(|e| panic!("{cmd:?}: {e}"));
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{cmd:?} failed:\n{text}");
    text
}

#[test]
fn a_rust_types_only_crate_has_no_runtime_and_builds_for_wasm() {
    let (ir, model) = cloacina();
    let files = gna_codegen::rust::package(&ir, &model, &options());
    assert!(!files.iter().any(|f| f.path == "src/client.rs"));
    let cargo = &files
        .iter()
        .find(|f| f.path == "Cargo.toml")
        .unwrap()
        .contents;
    assert!(!cargo.contains("gna-runtime"), "{cargo}");
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("types-only-rust");
    write(&root, &files);
    std::fs::write(root.join("Cargo.toml"), format!("{cargo}\n[workspace]\n")).unwrap();
    run(Command::new(env!("CARGO"))
        .args(["check", "--quiet", "--target", "wasm32-unknown-unknown"])
        .current_dir(&root)
        .env("CARGO_TARGET_DIR", root.join("target")));
}

#[test]
fn python_and_typescript_types_only_packages_have_no_runtime() {
    let (ir, model) = cloacina();
    let py = gna_codegen::python::package(&ir, &model, &options());
    assert!(!py.iter().any(|f| f.path.ends_with("client.py")));
    let pyproject = &py
        .iter()
        .find(|f| f.path == "pyproject.toml")
        .unwrap()
        .contents;
    assert!(!pyproject.contains("gna-runtime"), "{pyproject}");
    assert!(py.iter().all(|f| !f.contents.contains("gna_runtime")));

    let ts = gna_codegen::typescript::package(&ir, &model, &options());
    assert!(!ts.iter().any(|f| f.path.ends_with("client.ts")));
    assert!(ts.iter().all(|f| !f.contents.contains("gna-runtime")));
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("types-only-ts");
    write(&root, &ts);
    let npx: PathBuf = {
        let local = Path::new(&std::env::var("HOME").unwrap()).join(".local/node/bin/npx");
        if local.exists() { local } else { "npx".into() }
    };
    run(Command::new(npx)
        .args(["--yes", "-p", "typescript@5", "tsc", "-p", ".", "--noEmit"])
        .current_dir(&root));
}

#[test]
fn x_rust_type_makes_an_alias_in_rust_only() {
    let ir = common::ir(&common::corpus().join("gna/rust-types.yaml"));
    let model = common::model(&ir);
    let rust = gna_codegen::rust::types(&model, "T", "1");
    assert!(
        rust.contains("pub type Bag = serde_json::Map<String, serde_json::Value>;"),
        "{rust}"
    );
    let python = gna_codegen::python::types(&model, "T", "1");
    assert!(python.contains("class Bag(BaseModel)"), "{python}");
}

#[test]
fn rust_dependencies_go_in_cargo_toml() {
    let (ir, model) = cloacina();
    let options = PackageOptions {
        rust_dependencies: vec!["brokkr-wire = \"0.12\"".into()],
        ..Default::default()
    };
    let files = gna_codegen::rust::package(&ir, &model, &options);
    let cargo = &files
        .iter()
        .find(|f| f.path == "Cargo.toml")
        .unwrap()
        .contents;
    assert!(cargo.contains("brokkr-wire = \"0.12\""), "{cargo}");
}
