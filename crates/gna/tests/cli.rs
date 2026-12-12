use std::process::Command;

fn gna(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_gna"))
        .args(args)
        .output()
        .expect("run gna")
}

#[test]
fn help_lists_the_commands() {
    let out = gna(&["--help"]);
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("generate"), "{stdout}");
    assert!(stdout.contains("ir"), "{stdout}");
}

#[test]
fn generate_writes_a_rust_crate() {
    let out = std::env::temp_dir().join(format!("gna-cli-generate-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let result = gna(&[
        "generate",
        &corpus("asyncapi-rust/chat_api.json"),
        "--lang",
        "rust",
        "--out",
        out.to_str().unwrap(),
        "--name",
        "chat-sdk",
    ]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    for file in ["Cargo.toml", "src/lib.rs", "src/types.rs", "src/client.rs"] {
        assert!(out.join(file).is_file(), "{file}");
    }
    let cargo = std::fs::read_to_string(out.join("Cargo.toml")).unwrap();
    assert!(cargo.contains("name = \"chat-sdk\""), "{cargo}");
    let _ = std::fs::remove_dir_all(&out);
}

fn corpus(path: &str) -> String {
    format!("{}/../../corpus/{path}", env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn ir_prints_the_ir_as_json() {
    let out = gna(&[
        "ir",
        &corpus("asyncapi-spec/3.1/streetlights-mqtt-asyncapi.yml"),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let ir: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(ir["ir_version"], gna_ir::IR_VERSION);
    assert_eq!(ir["document_describes"], "server");
    assert_eq!(ir["source_version"], "3.1.0");
}

#[test]
fn ir_prints_warnings_to_stderr() {
    let out = gna(&["ir", &corpus("asyncapi-rust/chat_api.json")]);
    assert!(out.status.success());
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.contains("warning: channel `chat`"), "{stderr}");
}

#[test]
fn ir_fails_on_an_invalid_document() {
    let out = gna(&[
        "ir",
        &corpus("asyncapi-spec/3.0/adeo-kafka-request-reply-asyncapi.yml"),
    ]);
    assert!(!out.status.success());
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.contains("reply.address"), "{stderr}");
}

#[test]
fn ir_takes_the_document_side() {
    let out = gna(&[
        "ir",
        &corpus("asyncapi-spec/3.1/streetlights-mqtt-asyncapi.yml"),
        "--document-describes",
        "client",
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let ir: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(ir["document_describes"], "client");
}

#[test]
fn generate_writes_a_python_package() {
    let out = std::env::temp_dir().join(format!("gna-cli-generate-py-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let result = gna(&[
        "generate",
        &corpus("asyncapi-rust/chat_api.json"),
        "--lang",
        "python",
        "--out",
        out.to_str().unwrap(),
        "--name",
        "chat-sdk",
    ]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    for file in [
        "pyproject.toml",
        "src/chat_sdk/__init__.py",
        "src/chat_sdk/py.typed",
        "src/chat_sdk/types.py",
        "src/chat_sdk/client.py",
    ] {
        assert!(out.join(file).is_file(), "{file}");
    }
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn generate_writes_a_typescript_package() {
    let out = std::env::temp_dir().join(format!("gna-cli-generate-ts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let result = gna(&[
        "generate",
        &corpus("asyncapi-rust/chat_api.json"),
        "--lang",
        "typescript",
        "--out",
        out.to_str().unwrap(),
    ]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    for file in [
        "package.json",
        "tsconfig.json",
        "src/index.ts",
        "src/types.ts",
        "src/client.ts",
    ] {
        assert!(out.join(file).is_file(), "{file}");
    }
    let _ = std::fs::remove_dir_all(&out);
}

/// GNA-T-0041: a relative `--runtime-path` is written as an absolute path,
/// so the package installs from anywhere.
#[test]
fn a_relative_runtime_path_becomes_absolute() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    for (lang, runtime, manifest) in [
        ("python", "runtimes/python", "pyproject.toml"),
        ("rust", "crates/gna-runtime", "Cargo.toml"),
        ("typescript", "runtimes/typescript", "package.json"),
    ] {
        let out = std::env::temp_dir().join(format!(
            "gna-cli-runtime-path-{lang}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&out);
        let result = Command::new(env!("CARGO_BIN_EXE_gna"))
            .current_dir(&root)
            .args([
                "generate",
                "corpus/asyncapi-rust/chat_api.json",
                "--lang",
                lang,
                "--out",
                out.to_str().unwrap(),
                "--runtime-path",
                runtime,
            ])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let text = std::fs::read_to_string(out.join(manifest)).unwrap();
        let absolute = root.join(runtime);
        assert!(text.contains(absolute.to_str().unwrap()), "{lang}: {text}");
        let _ = std::fs::remove_dir_all(&out);
    }
}

#[test]
fn a_runtime_path_that_does_not_exist_fails() {
    let out = std::env::temp_dir().join(format!("gna-cli-runtime-missing-{}", std::process::id()));
    let result = gna(&[
        "generate",
        &corpus("asyncapi-rust/chat_api.json"),
        "--lang",
        "python",
        "--out",
        out.to_str().unwrap(),
        "--runtime-path",
        "no/such/runtime",
    ]);
    assert!(!result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains("no/such/runtime"), "{stderr}");
    assert!(!out.exists());
}
