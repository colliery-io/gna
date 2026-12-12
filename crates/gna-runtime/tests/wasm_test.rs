//! The Rust runtime built for wasm32 runs against the mock server
//! (GNA-T-0039). This test starts the mock servers, then runs
//! `browser_test.rs` with `wasm-pack test --node`, with the mock URLs given
//! at build time. It needs wasm-pack and Node 22+ (a global WebSocket).
#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use gna_mock::{ConnectionScript, Mock, Reply, Script, Step};
use serde_json::{Value, json};

fn chat_ir() -> gna_ir::Ir {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/asyncapi-rust/chat_api.json");
    gna_ir::normalize(
        &gna_asyncapi::load::load_path(&path).unwrap(),
        Default::default(),
    )
    .unwrap()
}

fn join(name: &str) -> Value {
    json!({ "type": "user.join", "username": name, "room": "lobby" })
}

fn one(script: ConnectionScript) -> Script {
    Script {
        connections: vec![script],
    }
}

/// A tool from PATH, or from a directory under the home directory.
fn tool(name: &str, home_dir: &str) -> PathBuf {
    let home = Path::new(&std::env::var("HOME").unwrap_or_default()).join(home_dir);
    if home.join(name).exists() {
        home.join(name)
    } else {
        name.into()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_runtime_works_on_wasm32() {
    let frames = Mock::start(
        chat_ir(),
        Script {
            connections: vec![ConnectionScript {
                on_connect: vec![Step::Send(join("text")), Step::SendBinary(join("binary"))],
                replies: vec![Reply {
                    tag: None,
                    steps: vec![Step::Echo],
                }],
                ..Default::default()
            }],
        },
    )
    .await
    .unwrap();
    let drop = Mock::start(
        chat_ir(),
        Script {
            connections: vec![
                ConnectionScript {
                    on_connect: vec![Step::SleepMs(50), Step::Drop],
                    ..Default::default()
                },
                ConnectionScript {
                    on_connect: vec![Step::Send(join("again"))],
                    ..Default::default()
                },
            ],
        },
    )
    .await
    .unwrap();
    let close = Mock::start(
        chat_ir(),
        one(ConnectionScript {
            on_connect: vec![Step::Close(4001)],
            ..Default::default()
        }),
    )
    .await
    .unwrap();
    let refuse = Mock::start(
        chat_ir(),
        one(ConnectionScript {
            refuse_handshake: Some(401),
            ..Default::default()
        }),
    )
    .await
    .unwrap();

    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    // A target directory of its own: the outer cargo holds the shared one.
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("wasm-test-target");
    let node_bin = tool("node", ".local/node/bin");
    let path = match node_bin.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => format!(
            "{}:{}",
            dir.display(),
            std::env::var("PATH").unwrap_or_default()
        ),
        _ => std::env::var("PATH").unwrap_or_default(),
    };
    let out = tokio::process::Command::new(tool("wasm-pack", ".cargo/bin"))
        .args(["test", "--node"])
        .arg(root)
        .args(["--test", "browser_test"])
        .env("CARGO_TARGET_DIR", &target)
        .env("PATH", path)
        .env("GNA_WASM_FRAMES", frames.channel_url("chat").unwrap())
        .env("GNA_WASM_DROP", drop.channel_url("chat").unwrap())
        .env("GNA_WASM_CLOSE", close.channel_url("chat").unwrap())
        .env("GNA_WASM_REFUSE", refuse.channel_url("chat").unwrap())
        .output()
        .await
        .expect("wasm-pack runs (cargo install wasm-pack)");
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "wasm-pack test failed:\n{text}");
    assert!(text.contains("5 passed"), "{text}");
    // GNA_WASM_SHOW=1 prints the output of the wasm tests.
    if std::env::var("GNA_WASM_SHOW").is_ok() {
        println!("{text}");
    }
}
