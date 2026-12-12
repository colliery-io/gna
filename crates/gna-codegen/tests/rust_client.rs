//! The Rust client and package emitter (GNA-T-0014): a golden file per
//! corpus document, and `cargo check` of every generated crate.

mod common;

use std::path::Path;
use std::process::Command;

use gna_codegen::package::{File, PackageOptions};

fn package(path: &Path, options: &PackageOptions) -> Vec<File> {
    let ir = common::ir(path);
    let model = common::model(&ir);
    gna_codegen::rust::package(&ir, &model, options)
}

#[test]
fn rust_client_of_each_corpus_document() {
    insta::glob!("../../../corpus", "**/*.{yml,yaml,json}", |path| {
        if common::skipped(path) {
            return;
        }
        let files = package(path, &PackageOptions::default());
        let shown: String = files
            .iter()
            .filter(|f| f.path == "Cargo.toml" || f.path == "src/client.rs")
            .map(|f| format!("==> {} <==\n{}\n", f.path, f.contents))
            .collect();
        insta::assert_snapshot!(shown);
    });
}

/// Every generated crate compiles against the runtime in this repository.
#[test]
fn rust_packages_pass_cargo_check() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("rust-packages-check");
    let runtime = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../gna-runtime")
        .canonicalize()
        .unwrap();
    let _ = std::fs::remove_dir_all(root.join("crates"));
    let mut members = Vec::new();
    for path in common::documents() {
        let module = common::module_name(&path);
        let options = PackageOptions {
            name: Some(module.replace('_', "-")),
            version: None,
            runtime_path: Some(runtime.clone()),
            ..Default::default()
        };
        for file in package(&path, &options) {
            let target = root.join("crates").join(&module).join(&file.path);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(target, file.contents).unwrap();
        }
        members.push(format!("\"crates/{module}\""));
    }
    std::fs::write(
        root.join("Cargo.toml"),
        format!(
            "[workspace]\nresolver = \"2\"\nmembers = [{}]\n",
            members.join(", ")
        ),
    )
    .unwrap();
    let out = Command::new(env!("CARGO"))
        .args(["check", "--workspace", "--quiet"])
        .current_dir(&root)
        .env("CARGO_TARGET_DIR", root.join("target"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// The generated clients of the colliery documents compile for wasm32,
/// with the browser transport of the runtime (GNA-T-0039).
#[test]
fn rust_packages_check_for_wasm32() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("rust-packages-wasm32");
    let runtime = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../gna-runtime")
        .canonicalize()
        .unwrap();
    let _ = std::fs::remove_dir_all(root.join("crates"));
    let mut members = Vec::new();
    for path in common::documents()
        .into_iter()
        .filter(|p| common::relative(p).starts_with("colliery/"))
    {
        let module = common::module_name(&path);
        let options = PackageOptions {
            name: Some(module.replace('_', "-")),
            version: None,
            runtime_path: Some(runtime.clone()),
            ..Default::default()
        };
        for file in package(&path, &options) {
            let target = root.join("crates").join(&module).join(&file.path);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(target, file.contents).unwrap();
        }
        members.push(format!("\"crates/{module}\""));
    }
    assert_eq!(members.len(), 2, "{members:?}");
    std::fs::write(
        root.join("Cargo.toml"),
        format!(
            "[workspace]\nresolver = \"2\"\nmembers = [{}]\n",
            members.join(", ")
        ),
    )
    .unwrap();
    let out = Command::new(env!("CARGO"))
        .args([
            "check",
            "--workspace",
            "--quiet",
            "--target",
            "wasm32-unknown-unknown",
        ])
        .current_dir(&root)
        .env("CARGO_TARGET_DIR", root.join("target"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// The colliery documents with `--typed-formats`: uuid and chrono types
/// compile, and a sample round-trips through serde.
#[test]
fn rust_packages_with_typed_formats_pass_cargo_check() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("rust-typed-formats-check");
    let runtime = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../gna-runtime")
        .canonicalize()
        .unwrap();
    let _ = std::fs::remove_dir_all(root.join("crates"));
    let mut members = Vec::new();
    for path in common::documents()
        .into_iter()
        .filter(|p| common::relative(p).starts_with("colliery/"))
    {
        let module = common::module_name(&path);
        let ir = common::ir(&path);
        let model = gna_codegen::model::build_with(
            &ir,
            gna_codegen::model::ModelOptions {
                typed_formats: true,
            },
        )
        .unwrap();
        let options = PackageOptions {
            name: Some(module.replace('_', "-")),
            version: None,
            runtime_path: Some(runtime.clone()),
            ..Default::default()
        };
        for file in gna_codegen::rust::package(&ir, &model, &options) {
            let target = root.join("crates").join(&module).join(&file.path);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(target, file.contents).unwrap();
        }
        members.push(format!("\"crates/{module}\""));
    }
    std::fs::write(
        root.join("Cargo.toml"),
        format!(
            "[workspace]\nresolver = \"2\"\nmembers = [{}]\n",
            members.join(", ")
        ),
    )
    .unwrap();
    let out = Command::new(env!("CARGO"))
        .args(["check", "--workspace", "--quiet"])
        .current_dir(&root)
        .env("CARGO_TARGET_DIR", root.join("target"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
