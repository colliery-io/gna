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

/// A workspace at `root` with one generated crate per corpus document.
fn write_corpus_packages(root: &Path) {
    let _ = std::fs::remove_dir_all(root.join("crates"));
    let mut members = Vec::new();
    for path in common::documents() {
        let module = common::module_name(&path);
        let options = PackageOptions {
            name: Some(module.replace('_', "-")),
            version: None,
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
}

fn cargo_in(root: &Path, args: &[&str]) {
    let out = Command::new(env!("CARGO"))
        .args(args)
        .current_dir(root)
        .env("CARGO_TARGET_DIR", root.join("target"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "cargo {}\n{}\n{}",
        args.join(" "),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Every generated crate compiles against the runtime in this repository.
#[test]
fn rust_packages_pass_cargo_check() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("rust-packages-check");
    write_corpus_packages(&root);
    cargo_in(&root, &["check", "--workspace", "--quiet"]);
}

/// Clippy finds neither `result_large_err` (`try_send` gives the message
/// back in a `Box`) nor `let_unit_value` (the `Tls` of the native transport
/// without the `tls` feature) in a generated crate, with or without `tls`.
#[test]
fn rust_packages_pass_these_clippy_lints() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("rust-packages-clippy");
    write_corpus_packages(&root);
    let lints = [
        "--",
        "-A",
        "warnings",
        "-D",
        "clippy::result_large_err",
        "-D",
        "clippy::let_unit_value",
    ];
    for features in [None, Some("--no-default-features")] {
        let mut args = vec!["clippy", "--workspace", "--quiet"];
        args.extend(features);
        args.extend(lints);
        cargo_in(&root, &args);
    }
}

/// The generated clients of the colliery documents compile for wasm32,
/// with the browser transport of the runtime (GNA-T-0039).
#[test]
fn rust_packages_check_for_wasm32() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("rust-packages-wasm32");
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

/// GNA-T-0060: a free-form object keeps the key order it came in.
#[test]
fn a_rust_map_keeps_its_key_order() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("rust-key-order");
    let _ = std::fs::remove_dir_all(root.join("crates"));
    let doc = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/gna/event-log.yaml");
    let options = PackageOptions {
        name: Some("event-log".into()),
        ..Default::default()
    };
    for file in package(&doc, &options) {
        let target = root.join("crates/event-log").join(&file.path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, file.contents).unwrap();
    }
    // GNA-T-0090: the server helpers run in the same check crate.
    let servers_doc =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/gna/server-variables.yaml");
    let servers_options = PackageOptions {
        name: Some("server-variables".into()),
        ..Default::default()
    };
    for file in package(&servers_doc, &servers_options) {
        let target = root.join("crates/server-variables").join(&file.path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, file.contents).unwrap();
    }
    let check = root.join("crates/check");
    std::fs::create_dir_all(check.join("src")).unwrap();
    std::fs::write(
        check.join("Cargo.toml"),
        "[package]\nname = \"check\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[dependencies]\n\
         event-log = { path = \"../event-log\" }\nserver-variables = { path = \"../server-variables\" }\nserde_json = \"1\"\n",
    )
    .unwrap();
    std::fs::write(
        check.join("src/main.rs"),
        r##"fn main() {
    let text = r#"{"kind":"record","seq":1,"data":{"z":1,"a":2,"m":3}}"#;
    let message: event_log::types::LiveInbound = serde_json::from_str(text).unwrap();
    let back = serde_json::to_string(&message).unwrap();
    let order: Vec<usize> = ["\"z\"", "\"a\"", "\"m\""].iter().map(|k| back.find(k).unwrap()).collect();
    assert!(order[0] < order[1] && order[1] < order[2], "{back}");
    // GNA-T-0058: a const member takes only its own value.
    let start: event_log::types::Start = serde_json::from_str("\"stored\"").unwrap();
    assert!(matches!(start, event_log::types::Start::Stored(_)), "{start:?}");
    // GNA-T-0057: the typed on_open hook encodes as send does.
    use event_log::types::{Hello, LiveOutbound, Start, StartNow};
    let config = event_log::client::LiveClient::with_on_open(event_log::Config::new("ws://x"), |_| {
        vec![LiveOutbound::Hello(Hello { from: Start::Now(StartNow::Now) })]
    });
    let hook = config.on_open.as_ref().unwrap();
    let values = (hook.0)(&event_log::Handshake::default());
    assert_eq!(values[0]["type"], "hello", "{values:?}");
    assert_eq!(values[0]["from"], "now", "{values:?}");
    // GNA-T-0090: server variables.
    use server_variables::servers;
    assert_eq!(servers::REGIONAL, "wss://eu.example.com:443/v1");
    assert_eq!(servers::regional("us", "8443"), "wss://us.example.com:8443/v1");
    assert_eq!(servers::custom("127.0.0.1:9000"), "ws://127.0.0.1:9000");
    let refused = std::panic::catch_unwind(|| servers::regional("mars", "443"));
    assert!(refused.is_err());
    println!("key order kept");
}
"##,
    )
    .unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nresolver = \"2\"\nmembers = [\"crates/event-log\", \"crates/check\"]\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO"))
        .args(["run", "--quiet", "-p", "check"])
        .current_dir(&root)
        .env("CARGO_TARGET_DIR", root.join("target"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && stdout.contains("key order kept"),
        "{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// GNA-T-0063: a generated client compiles as a submodule of another crate
/// (`host::stream`), with no template override: it reaches its runtime and
/// its types with `super::`. The host crate uses edition 2021 (GNA-T-0075).
#[test]
fn a_rust_client_compiles_as_a_submodule() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("rust-submodule");
    let _ = std::fs::remove_dir_all(root.join("src"));
    let doc = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/colliery/cloacina.yaml");
    let options = PackageOptions {
        name: Some("host".into()),
        ..Default::default()
    };
    for file in package(&doc, &options) {
        let path = match file.path.as_str() {
            // The host crate keeps the generated manifest, deps and features.
            "Cargo.toml" => root.join("Cargo.toml"),
            "src/lib.rs" => continue,
            other => root
                .join("src/stream")
                .join(other.strip_prefix("src/").unwrap()),
        };
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut contents = file.contents;
        if path.ends_with("Cargo.toml") {
            // GNA-T-0075: a host crate of edition 2021 builds the client too.
            assert!(contents.contains("edition = \"2024\""), "{contents}");
            contents = contents.replace("edition = \"2024\"", "edition = \"2021\"");
            contents.push_str("\n[workspace]\n");
        }
        std::fs::write(path, contents).unwrap();
    }
    std::fs::write(
        root.join("src/lib.rs"),
        "//! A REST SDK with a stream module.\n\npub mod stream;\n",
    )
    .unwrap();
    std::fs::write(
        root.join("src/stream/mod.rs"),
        "pub mod client;\npub mod runtime;\npub mod types;\n",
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
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
