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

/// Every file under `dir`, by its path relative to `dir`.
fn tree(dir: &std::path::Path) -> std::collections::BTreeMap<String, String> {
    let mut files = std::collections::BTreeMap::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(folder) = pending.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let name = path.strip_prefix(dir).unwrap().display().to_string();
                files.insert(name, std::fs::read_to_string(&path).unwrap());
            }
        }
    }
    files
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("gna-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// GNA-T-0047: a file of `--templates` replaces the built-in entry of the
/// same name, rendered or copied; the others stay built in.
#[test]
fn an_override_template_replaces_the_built_in_file() {
    let templates = scratch("override-templates");
    std::fs::create_dir_all(templates.join("_runtime")).unwrap();
    std::fs::write(
        templates.join("__init__.py.j2"),
        "# custom init for {{ title }}\n\n",
    )
    .unwrap();
    std::fs::write(templates.join("_runtime/_client.py"), "# custom runtime\n").unwrap();
    std::fs::write(templates.join(".DS_Store"), "skipped").unwrap();
    let out = scratch("override-out");
    let result = gna(&[
        "generate",
        &corpus("asyncapi-rust/chat_api.json"),
        "--lang",
        "python",
        "--out",
        out.to_str().unwrap(),
        "--name",
        "chat-sdk",
        "--templates",
        templates.to_str().unwrap(),
    ]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let files = tree(&out);
    assert!(
        files["src/chat_sdk/__init__.py"].starts_with("# custom init for "),
        "{}",
        files["src/chat_sdk/__init__.py"]
    );
    assert_eq!(
        files["src/chat_sdk/_runtime/_client.py"],
        "# custom runtime\n"
    );
    assert!(files["src/chat_sdk/client.py"].contains("class "));
    assert!(files["src/chat_sdk/_runtime/__init__.py"].contains("from ._client import"));
    let _ = std::fs::remove_dir_all(&templates);
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn an_unknown_template_name_fails_with_the_names() {
    let templates = scratch("unknown-templates");
    std::fs::create_dir_all(&templates).unwrap();
    std::fs::write(templates.join("nope.j2"), "x").unwrap();
    let out = scratch("unknown-out");
    let result = gna(&[
        "generate",
        &corpus("asyncapi-rust/chat_api.json"),
        "--lang",
        "python",
        "--out",
        out.to_str().unwrap(),
        "--templates",
        templates.to_str().unwrap(),
    ]);
    assert!(!result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains("`nope.j2`"), "{stderr}");
    assert!(stderr.contains("client.py.j2"), "{stderr}");
    assert!(!out.exists());
    let _ = std::fs::remove_dir_all(&templates);
}

#[test]
fn a_template_that_does_not_parse_fails_with_its_name() {
    let templates = scratch("bad-templates");
    std::fs::create_dir_all(&templates).unwrap();
    std::fs::write(templates.join("client.py.j2"), "{% if %}").unwrap();
    let out = scratch("bad-out");
    let result = gna(&[
        "generate",
        &corpus("asyncapi-rust/chat_api.json"),
        "--lang",
        "python",
        "--out",
        out.to_str().unwrap(),
        "--templates",
        templates.to_str().unwrap(),
    ]);
    assert!(!result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains("template `client.py.j2`"), "{stderr}");
    let _ = std::fs::remove_dir_all(&templates);
}

/// The set that `gna templates` writes, given back with `--templates`,
/// gives the same package as the built-in set.
#[test]
fn the_written_templates_give_the_built_in_output() {
    for lang in ["rust", "python", "typescript"] {
        let templates = scratch(&format!("written-{lang}"));
        let result = gna(&[
            "templates",
            "--lang",
            lang,
            "--out",
            templates.to_str().unwrap(),
        ]);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let mut outputs = Vec::new();
        for with_templates in [false, true] {
            let out = scratch(&format!("written-{lang}-{with_templates}"));
            let mut args = vec![
                "generate".to_owned(),
                corpus("colliery/cloacina.yaml"),
                "--lang".into(),
                lang.into(),
                "--out".into(),
                out.to_str().unwrap().into(),
            ];
            if with_templates {
                args.push("--templates".into());
                args.push(templates.to_str().unwrap().into());
            }
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let result = gna(&args);
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            outputs.push(tree(&out));
            let _ = std::fs::remove_dir_all(&out);
        }
        assert_eq!(outputs[0], outputs[1], "{lang}");
        let _ = std::fs::remove_dir_all(&templates);
    }
}
