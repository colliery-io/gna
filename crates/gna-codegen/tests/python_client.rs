//! The Python client and package emitter (GNA-T-0015): a golden file per
//! corpus document, and ty and import of every generated package.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use gna_codegen::package::{File, PackageOptions};

fn package(path: &Path, options: &PackageOptions) -> Vec<File> {
    let ir = common::ir(path);
    let model = common::model(&ir);
    gna_codegen::python::package(&ir, &model, options)
}

#[test]
fn python_client_of_each_corpus_document() {
    insta::glob!("../../../corpus", "**/*.{yml,yaml,json}", |path| {
        if common::skipped(path) {
            return;
        }
        let files = package(path, &PackageOptions::default());
        let shown: String = files
            .iter()
            .filter(|f| f.path == "pyproject.toml" || f.path.ends_with("/client.py"))
            .map(|f| format!("==> {} <==\n{}\n", f.path, f.contents))
            .collect();
        insta::assert_snapshot!(shown);
    });
}

fn uv() -> PathBuf {
    let on_path = Command::new("uv").arg("--version").output();
    if on_path.is_ok_and(|o| o.status.success()) {
        return "uv".into();
    }
    Path::new(&std::env::var("HOME").unwrap()).join(".local/bin/uv")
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

/// Every generated package passes ty and imports, with the runtime of this
/// repository and pydantic.
#[test]
fn python_packages_pass_ty_and_import() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("python-packages-check");
    let pkgs = root.join("pkgs");
    let _ = std::fs::remove_dir_all(&pkgs);
    std::fs::create_dir_all(&pkgs).unwrap();
    let runtime = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../runtimes/python")
        .canonicalize()
        .unwrap();
    let mut modules = Vec::new();
    for path in common::documents() {
        let module = common::module_name(&path);
        let options = PackageOptions {
            name: Some(module.clone()),
            version: None,
            runtime_path: Some(runtime.clone()),
        };
        for file in package(&path, &options) {
            // Keep only the package source: pkgs/<module>/...
            let Some(rel) = file.path.strip_prefix("src/") else {
                continue;
            };
            let target = pkgs.join(rel);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(target, file.contents).unwrap();
        }
        modules.push(module);
    }
    let uv = uv();
    let venv = root.join(".venv");
    if !venv.join("bin/python").exists() {
        run(Command::new(&uv).args(["venv", "--quiet"]).arg(&venv));
    }
    run(Command::new(&uv)
        .args(["pip", "install", "--quiet", "--python"])
        .arg(venv.join("bin/python"))
        .arg("pydantic>=2.11")
        .arg("-e")
        .arg(&runtime));
    run(Command::new(&uv)
        .args([
            "tool",
            "run",
            "--from",
            "ty==1.4.0",
            "ty",
            "check",
            "--python",
        ])
        .arg(&venv)
        .arg(".")
        .current_dir(&pkgs));
    let imports: String = modules
        .iter()
        .map(|m| format!("import {m}.client\n"))
        .collect();
    run(Command::new(venv.join("bin/python"))
        .args(["-W", "error", "-c", &imports])
        .current_dir(&pkgs));
}
