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

/// A small AsyncAPI 3 document with these servers (YAML under `servers:`).
fn document_with_servers(name: &str, servers: &str) -> std::path::PathBuf {
    let dir = scratch(name);
    std::fs::create_dir_all(&dir).unwrap();
    let servers = if servers.is_empty() {
        String::new()
    } else {
        format!("servers:\n{servers}")
    };
    let doc = format!(
        "asyncapi: 3.0.0\ninfo:\n  title: Feed\n  version: 1.0.0\n{servers}\
         channels:\n  feed:\n    address: /feed\n    messages:\n      tick:\n        payload:\n          type: object\n          properties:\n            n: {{ type: integer }}\n\
         operations:\n  sendFeed:\n    action: send\n    channel: {{ $ref: '#/channels/feed' }}\n"
    );
    let path = dir.join("feed.yaml");
    std::fs::write(&path, doc).unwrap();
    path
}

fn generate_rust(doc: &std::path::Path, extra: &[&str]) -> std::process::Output {
    let out = doc.parent().unwrap().join("out");
    let mut args = vec![
        "generate",
        doc.to_str().unwrap(),
        "--lang",
        "rust",
        "--out",
        out.to_str().unwrap(),
    ];
    args.extend(extra);
    gna(&args)
}

/// GNA-T-0078: a document with no ws or wss server stops generation, with
/// the servers in the error; nothing is written.
#[test]
fn a_document_with_no_websocket_server_fails() {
    let out = scratch("kafka-only");
    let output = gna(&[
        "generate",
        &corpus("asyncapi-spec/3.0/streetlights-kafka-asyncapi.yml"),
        "--lang",
        "rust",
        "--out",
        out.to_str().unwrap(),
    ]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(
        stderr.contains("no server of the document has the protocol ws or wss"),
        "{stderr}"
    );
    assert!(
        stderr.contains("`mtls-connections` (kafka-secure)"),
        "{stderr}"
    );
    assert!(stderr.contains("--allow-any-protocol"), "{stderr}");
    assert!(!out.exists());
}

/// GNA-T-0078: --allow-any-protocol and --types-only generate anyway.
#[test]
fn allow_any_protocol_and_types_only_generate_for_kafka() {
    let doc = corpus("asyncapi-spec/3.0/streetlights-kafka-asyncapi.yml");
    for flag in ["--allow-any-protocol", "--types-only"] {
        let out = scratch(&format!("kafka{flag}"));
        let output = gna(&[
            "generate",
            &doc,
            "--lang",
            "rust",
            "--out",
            out.to_str().unwrap(),
            flag,
        ]);
        assert!(output.status.success(), "{flag}: {output:?}");
        assert!(out.join("Cargo.toml").exists(), "{flag}");
    }
}

/// GNA-T-0078: next to a WebSocket server, a server of another protocol
/// gives a warning that names it.
#[test]
fn a_server_of_another_protocol_warns() {
    let doc = document_with_servers(
        "mixed",
        "  live:\n    host: example.com\n    protocol: WSS\n  broker:\n    host: example.com\n    protocol: mqtt\n",
    );
    let output = generate_rust(&doc, &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(
        stderr.contains("warning: server `broker` has the protocol mqtt"),
        "{stderr}"
    );
    assert!(!stderr.contains("`live`"), "{stderr}");
}

/// GNA-T-0078: a document with no servers generates with no warning.
#[test]
fn a_document_with_no_servers_generates() {
    let doc = document_with_servers("no-servers", "");
    let output = generate_rust(&doc, &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(!stderr.contains("protocol"), "{stderr}");
}

fn generate_module(lang: &str, out: &std::path::Path) -> std::process::Output {
    gna(&[
        "generate",
        &corpus("gna/event-log.yaml"),
        "--lang",
        lang,
        "--module",
        "--out",
        out.to_str().unwrap(),
    ])
}

/// GNA-T-0079: a Rust host crate of edition 2021 builds with the module
/// files of `--module` and the printed manifest lines, and no other change.
#[test]
fn a_rust_module_builds_in_a_host_crate() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("rust-module-host");
    let _ = std::fs::remove_dir_all(root.join("src"));
    let output = generate_module("rust", &root.join("src/stream"));
    assert!(output.status.success(), "{output:?}");
    let lines = String::from_utf8_lossy(&output.stdout).into_owned();
    for manifest in ["Cargo.toml", "lib.rs"] {
        assert!(
            !root.join("src/stream").join(manifest).exists(),
            "{manifest}"
        );
    }
    std::fs::write(
        root.join("Cargo.toml"),
        format!(
            "[package]\nname = \"host\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n{lines}\n[workspace]\n"
        ),
    )
    .unwrap();
    std::fs::write(
        root.join("src/lib.rs"),
        "//! A REST SDK with a stream module.\n\npub mod stream;\n\n\
         pub fn config() -> stream::Config {\n    stream::Config::new(stream::LiveClient::url(\"wss://example.com\"))\n}\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO"))
        .args(["check", "--quiet"])
        .current_dir(&root)
        .env("CARGO_TARGET_DIR", root.join("target"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{lines}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// GNA-T-0079: the Python and TypeScript modules have no manifest, and the
/// printed lines name what the host needs.
#[test]
fn python_and_typescript_modules_print_what_the_host_needs() {
    let out = scratch("python-module");
    let output = generate_module("python", &out);
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(r#""pydantic>=2.12", "websockets>=14""#),
        "{stdout}"
    );
    assert!(out.join("event_log/_runtime/_client.py").exists());
    assert!(!out.join("pyproject.toml").exists());

    let out = scratch("typescript-module");
    let output = generate_module("typescript", &out);
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("ES2018 or later"), "{stdout}");
    for file in ["index.ts", "client.ts", "types.ts", "runtime.ts"] {
        assert!(out.join(file).exists(), "{file}");
    }
    for file in ["package.json", "tsconfig.json"] {
        assert!(!out.join(file).exists(), "{file}");
    }
}

/// `--enum-names` names the values of an integer enum that the document
/// does not name. A pointer to no schema fails with the pointer.
#[test]
fn enum_names_name_the_values_of_an_integer_enum() {
    let dir = scratch("enum-names");
    std::fs::create_dir_all(&dir).unwrap();
    let names = dir.join("names.yaml");
    let side = "#/channels/orders/messages/order/payload/properties/side";
    std::fs::write(&names, format!("\"{side}\": {{ 0: Buy, 1: Sell }}\n")).unwrap();
    let out = gna(&[
        "ir",
        &corpus("gna/integer-enums.yaml"),
        "--enum-names",
        names.to_str().unwrap(),
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let ir = String::from_utf8(out.stdout).unwrap();
    assert!(ir.contains("\"Buy\""), "{ir}");

    std::fs::write(&names, "\"#/components/schemas/Nope\": { 0: A }\n").unwrap();
    let out = gna(&[
        "ir",
        &corpus("gna/integer-enums.yaml"),
        "--enum-names",
        names.to_str().unwrap(),
    ]);
    assert!(!out.status.success());
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(
        stderr.contains("/components/schemas/Nope") && stderr.contains("no schema here"),
        "{stderr}"
    );
}
