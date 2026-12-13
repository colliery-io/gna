//! Scenarios of the generated event-log client (corpus/gna/event-log.yaml)
//! against the mock, in three languages:
//!
//! - `limit`: a `max_message_bytes` set in `Config` wins over the
//!   document's value, also when it is lower (GNA-T-0067).
//! - `default`: with no value in `Config`, the document's value (128 MiB)
//!   is the limit, so a 65 MiB message arrives (GNA-T-0067).
//! - `hello`: a typed `on_open` hello is sent first on each connection,
//!   also after a reconnect (GNA-T-0068).
//!
//! Each test also compiles or type-checks the code blocks of its language in
//! docs/clients.md against the same package (GNA-T-0069). A block after a
//! `<!-- no-check -->` line is not checked; a block after
//! `<!-- check: kraken -->` is checked by request_reply.rs (GNA-T-0089).

mod common;

use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use gna_codegen::package::{File, PackageOptions};
use gna_mock::{ConnectionScript, Event, Mock, Reply, Script, Step};
use serde_json::{Value, json};

const MIB: usize = 1 << 20;

fn document() -> common::Document {
    common::documents()
        .into_iter()
        .find(|d| d.rel.ends_with("gna/event-log.yaml"))
        .expect("corpus/gna/event-log.yaml")
}

fn record() -> Value {
    json!({ "kind": "record", "seq": 0, "data": {} })
}

/// The mocks of the scenarios, in the order of the driver's arguments.
async fn mocks(doc: &common::Document) -> Vec<Mock> {
    let padded = |bytes| Script {
        connections: vec![ConnectionScript {
            on_connect: vec![Step::SendPadded {
                value: record(),
                bytes,
            }],
            ..Default::default()
        }],
    };
    let hello = Script {
        connections: vec![
            // The first connection drops after the hello.
            ConnectionScript {
                replies: vec![Reply {
                    tag: Some(json!("hello")),
                    steps: vec![Step::Drop],
                }],
                ..Default::default()
            },
            ConnectionScript::default(),
        ],
    };
    let mut out = Vec::new();
    for script in [padded(2 * MIB), padded(65 * MIB), hello] {
        out.push(Mock::start(doc.ir.clone(), script).await.unwrap());
    }
    out
}

fn urls(mocks: &[Mock]) -> Vec<String> {
    mocks
        .iter()
        .map(|m| m.channel_url("live").unwrap())
        .collect()
}

/// The code blocks of a language in docs/clients.md: the line of the
/// fence, and the code.
fn doc_blocks(lang: &str) -> Vec<(usize, String)> {
    let doc = std::fs::read_to_string(common::root().join("docs/clients.md")).unwrap();
    let lines: Vec<&str> = doc.lines().collect();
    let fence = format!("```{lang}");
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim_end() == fence {
            let skip = i > 0
                && (lines[i - 1].trim() == "<!-- no-check -->"
                    || lines[i - 1].trim().starts_with("<!-- check:"));
            let start = i;
            let mut code = String::new();
            i += 1;
            while lines[i].trim_end() != "```" {
                code.push_str(lines[i]);
                code.push('\n');
                i += 1;
            }
            if !skip {
                out.push((start + 1, code));
            }
        }
        i += 1;
    }
    assert!(!out.is_empty(), "no {lang} blocks in docs/clients.md");
    out
}

/// Write the files of a package under `root`.
fn write(root: &Path, files: Vec<File>) {
    let _ = std::fs::remove_dir_all(root);
    for file in files {
        let target = root.join(&file.path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, file.contents).unwrap();
    }
}

/// Check the driver's output and the hello scenario's mock.
async fn check(lang: &str, out: std::process::Output, hello: &Mock) {
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(
        out.status.success(),
        "{lang}: the driver failed:\n{stdout}\n{stderr}"
    );
    let mut seen = Vec::new();
    for line in stdout.lines().filter(|l| l.starts_with('{')) {
        let result: Value = serde_json::from_str(line).unwrap();
        assert_eq!(result["ok"], true, "{lang}: {result}");
        seen.push(result["case"].as_str().unwrap().to_owned());
    }
    assert_eq!(
        seen,
        ["limit", "default", "hello"],
        "{lang}:\n{stdout}\n{stderr}"
    );

    // The hello is the first message of each connection.
    let first = |connection: usize| {
        hello.events().into_iter().find_map(|e| match e {
            Event::Received {
                connection: c,
                message,
                ..
            } if c == connection => Some(message),
            _ => None,
        })
    };
    let expected = json!({ "type": "hello", "from": "stored" });
    assert_eq!(
        first(0),
        Some(expected.clone()),
        "{lang}: {:?}",
        hello.events()
    );
    assert_eq!(first(1), Some(expected), "{lang}: {:?}", hello.events());
}

const RUST_DRIVER: &str = r#"
use std::time::Duration;

use event_log::client::LiveClient;
use event_log::types::{Ack, Hello, LiveInbound, LiveOutbound, Start, StartStored};
use event_log::{Backoff, Config, Error};

const WAIT: Duration = Duration::from_secs(10);

fn config(url: &str) -> Config {
    Config::new(url).backoff(Backoff {
        initial: Duration::from_millis(20),
        max: Duration::from_millis(100),
        factor: 2.0,
    })
}

async fn limit(url: &str) -> Result<(), String> {
    let mut client = LiveClient::connect_with(config(url).max_message_bytes(1 << 20))
        .await
        .map_err(|e| format!("connect: {e}"))?;
    match tokio::time::timeout(WAIT, client.recv()).await {
        Ok(Some(Err(Error::MessageTooLarge(_)))) => Ok(()),
        Ok(Some(Err(e))) => Err(format!("an error that is not MessageTooLarge: {e}")),
        Ok(Some(Ok(_))) => Err("the message arrived".into()),
        Ok(None) => Err("the client ended".into()),
        Err(_) => Err("timed out".into()),
    }
}

async fn default(url: &str) -> Result<(), String> {
    let mut client = LiveClient::connect_with(config(url))
        .await
        .map_err(|e| format!("connect: {e}"))?;
    let got = match tokio::time::timeout(WAIT, client.recv()).await {
        Ok(Some(Ok(LiveInbound::Record(_)))) => Ok(()),
        Ok(Some(Ok(_))) => Err("not a record".into()),
        Ok(Some(Err(e))) => Err(format!("{e}")),
        Ok(None) => Err("the client ended".into()),
        Err(_) => Err("timed out".into()),
    };
    client.close();
    got
}

async fn hello(url: &str) -> Result<(), String> {
    let config = LiveClient::with_on_open(config(url), |_| {
        vec![LiveOutbound::Hello(Hello {
            from: Start::Stored(StartStored::Stored),
        })]
    });
    let client = LiveClient::connect_with(config)
        .await
        .map_err(|e| format!("connect: {e}"))?;
    client.send_ack(Ack { seq: 1 }).map_err(|e| format!("send: {e}"))?;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    client.close();
    Ok(())
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let results = [
        ("limit", limit(&args[0]).await),
        ("default", default(&args[1]).await),
        ("hello", hello(&args[2]).await),
    ];
    for (case, result) in results {
        println!(
            "{}",
            serde_json::json!({ "case": case, "ok": result.is_ok(), "error": result.err() })
        );
    }
}
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_event_log_scenarios_pass_in_rust() {
    let doc = document();
    let root = common::scratch("event-log-rust");
    let options = PackageOptions {
        name: Some("event-log".into()),
        ..Default::default()
    };
    write(
        &root.join("event-log"),
        gna_codegen::rust::package(&doc.ir, &doc.model, &options),
    );
    let driver = root.join("driver");
    std::fs::create_dir_all(driver.join("src")).unwrap();
    std::fs::write(
        driver.join("Cargo.toml"),
        "[package]\nname = \"driver\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n\
         [dependencies]\nevent-log = { path = \"../event-log\" }\nserde_json = \"1\"\n\
         tokio = { version = \"1\", features = [\"rt-multi-thread\", \"macros\", \"time\"] }\n\n\
         [workspace]\n",
    )
    .unwrap();
    std::fs::write(
        driver.join("src/main.rs"),
        format!("{RUST_DRIVER}\nmod docs;\n"),
    )
    .unwrap();
    let mut docs = String::from(
        "//! The Rust blocks of docs/clients.md (GNA-T-0069).\n\
         #![allow(unused)]\n\
         use event_log::types::*;\n\
         use event_log::*;\n",
    );
    for (line, code) in doc_blocks("rust") {
        let _ = write!(
            docs,
            "\n// docs/clients.md line {line}\n\
             async fn block_{line}() -> Result<(), Error> {{\n\
             let url = \"ws://127.0.0.1:9\";\n{code}Ok(())\n}}\n"
        );
    }
    std::fs::write(driver.join("src/docs.rs"), docs).unwrap();
    let target = root.join("target");
    common::run(
        Command::new(env!("CARGO"))
            .args(["build", "--quiet"])
            .current_dir(&driver)
            .env("CARGO_TARGET_DIR", &target),
    );
    let mocks = mocks(&doc).await;
    let out = tokio::process::Command::new(target.join("debug/driver"))
        .args(urls(&mocks))
        .output()
        .await
        .unwrap();
    check("rust", out, &mocks[2]).await;
}

const PYTHON_DRIVER: &str = r#"
import asyncio, json, sys

from event_log import Backoff, Config, LiveClient, MessageTooLargeError
from event_log.types import Ack, Hello, Record

WAIT = 10.0
FAST = Backoff(initial=0.02, max=0.1, factor=2.0)


async def limit(url):
    client = await LiveClient.connect_with(Config(url, backoff=FAST, max_message_bytes=1 << 20))
    try:
        await asyncio.wait_for(client.recv(), WAIT)
    except MessageTooLargeError:
        return
    finally:
        await client.close()
    raise RuntimeError("the message arrived")


async def default(url):
    client = await LiveClient.connect_with(Config(url, backoff=FAST))
    try:
        got = await asyncio.wait_for(client.recv(), WAIT)
        if not isinstance(got, Record):
            raise RuntimeError(f"not a record: {type(got).__name__}")
    finally:
        await client.close()


async def hello(url):
    config = LiveClient.with_on_open(Config(url, backoff=FAST), lambda h: [Hello(from_="stored")])
    client = await LiveClient.connect_with(config)
    await client.send_ack(Ack(seq=1))
    await asyncio.sleep(1.5)
    await client.close()


async def main():
    for case, run, url in zip(["limit", "default", "hello"], [limit, default, hello], sys.argv[1:]):
        try:
            await run(url)
            print(json.dumps({"case": case, "ok": True}), flush=True)
        except Exception as e:
            print(json.dumps({"case": case, "ok": False, "error": f"{type(e).__name__}: {e}"}), flush=True)


asyncio.run(main())
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_event_log_scenarios_pass_in_python() {
    let doc = document();
    let root = common::scratch("event-log-python");
    let pkg = root.join("pkg");
    write(
        &pkg,
        gna_codegen::python::package(&doc.ir, &doc.model, &PackageOptions::default()),
    );
    std::fs::write(root.join("driver.py"), PYTHON_DRIVER).unwrap();
    let uv = common::tool("uv", ".local/bin");
    let venv = root.join(".venv");
    // A new venv each run (GNA-T-0043).
    let _ = std::fs::remove_dir_all(&venv);
    common::run(Command::new(&uv).args(["venv", "--quiet"]).arg(&venv));
    common::run(
        Command::new(&uv)
            .args(["pip", "install", "--quiet", "--python"])
            .arg(venv.join("bin/python"))
            .arg("pydantic>=2.12")
            .arg("websockets>=14"),
    );
    // The Python blocks of docs/clients.md pass ty (GNA-T-0069).
    let mut docs = String::from(
        "\"\"\"The Python blocks of docs/clients.md (GNA-T-0069).\"\"\"\n\
         from event_log import Backoff, Config, LiveClient\n\
         from event_log.types import Hello\n",
    );
    for (line, code) in doc_blocks("python") {
        let body: String = code.lines().map(|l| format!("    {l}\n")).collect();
        let _ = write!(
            docs,
            "\n\n# docs/clients.md line {line}\n\
             async def block_{line}() -> None:\n    url = \"ws://127.0.0.1:9\"\n{body}"
        );
    }
    std::fs::write(pkg.join("src/docs_check.py"), docs).unwrap();
    common::run(
        Command::new(&uv)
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
            .arg("docs_check.py")
            .current_dir(pkg.join("src")),
    );

    let mocks = mocks(&doc).await;
    let out = tokio::process::Command::new(venv.join("bin/python"))
        .arg(root.join("driver.py"))
        .args(urls(&mocks))
        .env("PYTHONPATH", pkg.join("src"))
        .output()
        .await
        .unwrap();
    check("python", out, &mocks[2]).await;
}

const TS_DRIVER: &str = r#"
import { WebSocket as Ws } from "ws";
import { LiveClient, MessageTooLargeError, type ConnectOptions } from "./event-log/src/index.js";

const WAIT = 10_000;
const base: ConnectOptions = {
  backoff: { initial: 20, max: 100, factor: 2 },
  // The limit applies only with `ws` (docs/clients.md).
  webSocket: Ws as unknown as ConnectOptions["webSocket"],
};

function within<T>(p: Promise<T>): Promise<T> {
  return Promise.race([p, new Promise<T>((_, reject) => setTimeout(() => reject(new Error("timed out")), WAIT))]);
}

async function limit(url: string): Promise<void> {
  const client = await LiveClient.connectWith({ ...base, url, maxMessageBytes: 1 << 20 });
  try {
    await within(client.recv());
  } catch (e) {
    if (e instanceof MessageTooLargeError) return;
    throw e;
  } finally {
    await client.close();
  }
  throw new Error("the message arrived");
}

async function defaultLimit(url: string): Promise<void> {
  const client = await LiveClient.connectWith({ ...base, url });
  try {
    const got = await within(client.recv());
    if (got?.kind !== "record") throw new Error(`not a record: ${String(got?.kind)}`);
  } finally {
    await client.close();
  }
}

async function hello(url: string): Promise<void> {
  const options = LiveClient.withOnOpen({ ...base, url }, () => [{ type: "hello", from: "stored" }]);
  const client = await LiveClient.connectWith(options);
  client.sendAck({ seq: 1 });
  await new Promise((resolve) => setTimeout(resolve, 1500));
  await client.close();
}

const runs: [string, (url: string) => Promise<void>][] = [["limit", limit], ["default", defaultLimit], ["hello", hello]];
const urls = process.argv.slice(2);
for (const [i, [name, run]] of runs.entries()) {
  try {
    await run(urls[i]!);
    console.log(JSON.stringify({ case: name, ok: true }));
  } catch (e) {
    console.log(JSON.stringify({ case: name, ok: false, error: String(e) }));
  }
}
process.exit(0);
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_event_log_scenarios_pass_in_typescript() {
    let doc = document();
    let root = common::scratch("event-log-typescript");
    let src = root.join("src");
    let _ = std::fs::remove_dir_all(&src);
    let _ = std::fs::remove_dir_all(root.join("dist"));
    write(
        &src.join("event-log"),
        gna_codegen::typescript::package(&doc.ir, &doc.model, &PackageOptions::default()),
    );
    std::fs::write(src.join("driver.ts"), TS_DRIVER).unwrap();
    // The TypeScript blocks of docs/clients.md compile (GNA-T-0069): one
    // module each, compiled with the driver and not run.
    std::fs::create_dir_all(src.join("docs")).unwrap();
    for (line, code) in doc_blocks("ts") {
        std::fs::write(
            src.join(format!("docs/block_{line}.ts")),
            format!(
                "// docs/clients.md line {line} (GNA-T-0069)\n\
                 import {{ LiveClient }} from \"../event-log/src/index.js\";\n\
                 const url = \"ws://127.0.0.1:9\";\n{code}"
            ),
        )
        .unwrap();
    }

    // tsc, ws and the node types come from the runtime's dev dependencies.
    let npm = common::tool("npm", ".local/node/bin");
    let node_bin = npm.parent().map(Path::to_path_buf).unwrap_or_default();
    let node = node_bin.join("node");
    let path_env = format!(
        "{}:{}",
        node_bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let runtime = common::root().join("runtimes/typescript");
    if !runtime.join("node_modules").exists() {
        common::run(
            Command::new(&npm)
                .args(["ci", "--silent", "--no-audit", "--no-fund"])
                .current_dir(&runtime)
                .env("PATH", &path_env),
        );
    }
    // `ws` and its types come from the runtime's dev dependencies.
    let modules = root.join("node_modules");
    let _ = std::fs::remove_file(&modules);
    let _ = std::fs::remove_dir_all(&modules);
    std::os::unix::fs::symlink(runtime.join("node_modules"), &modules).unwrap();
    std::fs::write(
        root.join("package.json"),
        r#"{ "type": "module", "private": true }"#,
    )
    .unwrap();
    std::fs::write(
        root.join("tsconfig.json"),
        r#"{
  "compilerOptions": {
    "strict": true,
    "target": "es2022",
    "module": "nodenext",
    "moduleResolution": "nodenext",
    "lib": ["es2022", "dom"],
    "types": ["node"],
    "outDir": "dist",
    "rootDir": "src",
    "skipLibCheck": true
  },
  "include": ["src"]
}"#,
    )
    .unwrap();
    common::run(
        Command::new(runtime.join("node_modules/.bin/tsc"))
            .args(["-p", "."])
            .current_dir(&root)
            .env("PATH", &path_env),
    );
    let mocks = mocks(&doc).await;
    let out = tokio::process::Command::new(node)
        .arg(root.join("dist/driver.js"))
        .args(urls(&mocks))
        .current_dir(&root)
        .env("PATH", &path_env)
        .output()
        .await
        .unwrap();
    // Let the mock record the last events.
    tokio::time::sleep(Duration::from_millis(100)).await;
    check("typescript", out, &mocks[2]).await;
}
