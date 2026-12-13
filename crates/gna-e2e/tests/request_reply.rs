//! Request/reply end to end (GNA-T-0087): the generated Kraken client
//! (corpus/asyncapi-spec/3.0/kraken-websocket-request-reply-message-filter-in-reply-asyncapi.yml,
//! `reqid` as the correlation ID) against the mock, in three languages:
//!
//! - `order`: a subscribe whose reply comes after 300 ms and a ping whose
//!   reply comes at once both get their own reply; the ping returns first.
//! - `timeout`: a ping with no reply in time fails with the timeout error; a
//!   pushed pong with an unknown ID and then the late reply reach `recv`.
//! - `lost`: a drop after the request went out fails it with the
//!   connection-lost error.
//!
//! Each test also compiles or type-checks the blocks of docs/clients.md after
//! a `<!-- check: kraken -->` line (GNA-T-0089).

mod common;

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use gna_codegen::package::{File, PackageOptions};
use gna_mock::{ConnectionScript, Mock, Reply, Script, Step};
use serde_json::{Value, json};

const DOC: &str =
    "asyncapi-spec/3.0/kraken-websocket-request-reply-message-filter-in-reply-asyncapi.yml";

fn document() -> common::Document {
    common::documents()
        .into_iter()
        .find(|d| d.rel == DOC)
        .expect("the Kraken document")
}

/// The code blocks of a language in docs/clients.md after a
/// `<!-- check: kraken -->` line: the line of the fence, and the code.
fn doc_blocks(lang: &str) -> Vec<(usize, String)> {
    let doc = std::fs::read_to_string(common::root().join("docs/clients.md")).unwrap();
    let lines: Vec<&str> = doc.lines().collect();
    let fence = format!("```{lang}");
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim_end() == fence {
            let marked = i > 0 && lines[i - 1].trim() == "<!-- check: kraken -->";
            let start = i;
            let mut code = String::new();
            i += 1;
            while lines[i].trim_end() != "```" {
                code.push_str(lines[i]);
                code.push('\n');
                i += 1;
            }
            if marked {
                out.push((start + 1, code));
            }
        }
        i += 1;
    }
    assert!(
        !out.is_empty(),
        "no kraken {lang} blocks in docs/clients.md"
    );
    out
}

fn correlate(value: Value) -> Step {
    Step::Correlate {
        value,
        from: "/reqid".into(),
        to: None,
    }
}

fn reply(tag: &str, steps: Vec<Step>) -> Reply {
    Reply {
        tag: Some(json!(tag)),
        steps,
    }
}

/// The mocks of the scenarios, in the order of the driver's arguments.
async fn mocks(doc: &common::Document) -> Vec<Mock> {
    let status = json!({ "event": "subscriptionStatus", "errorMessage": "no such pair" });
    let pong = json!({ "event": "pong" });
    let order = Script {
        connections: vec![ConnectionScript {
            replies: vec![
                reply(
                    "subscribe",
                    vec![Step::Later {
                        ms: 300,
                        steps: vec![correlate(status)],
                    }],
                ),
                reply("ping", vec![correlate(pong.clone())]),
            ],
            ..Default::default()
        }],
    };
    let timeout = Script {
        connections: vec![ConnectionScript {
            on_connect: vec![Step::Send(json!({ "event": "pong", "reqid": 999 }))],
            replies: vec![reply(
                "ping",
                vec![Step::Later {
                    ms: 300,
                    steps: vec![correlate(pong)],
                }],
            )],
            ..Default::default()
        }],
    };
    let lost = Script {
        connections: vec![
            ConnectionScript {
                replies: vec![reply("ping", vec![Step::Drop])],
                ..Default::default()
            },
            ConnectionScript::default(),
        ],
    };
    let mut out = Vec::new();
    for script in [order, timeout, lost] {
        out.push(Mock::start(doc.ir.clone(), script).await.unwrap());
    }
    out
}

fn urls(mocks: &[Mock]) -> Vec<String> {
    mocks
        .iter()
        .map(|m| m.channel_url("currencyExchange").unwrap())
        .collect()
}

fn write(root: &Path, files: Vec<File>) {
    let _ = std::fs::remove_dir_all(root);
    for file in files {
        let target = root.join(&file.path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, file.contents).unwrap();
    }
}

fn check(lang: &str, out: std::process::Output) {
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
        ["order", "timeout", "lost"],
        "{lang}:\n{stdout}\n{stderr}"
    );
}

const RUST_DRIVER: &str = r#"
use std::time::{Duration, Instant};

use kraken::client::CurrencyExchangeClient;
use kraken::types::*;
use kraken::{Backoff, Config, Error};

const WAIT: Duration = Duration::from_secs(10);

fn config(url: &str) -> Config {
    Config::new(url).backoff(Backoff {
        initial: Duration::from_millis(20),
        max: Duration::from_millis(100),
        factor: 2.0,
    })
}

fn subscribe() -> Subscribe {
    Subscribe { pair: None, reqid: None, subscription: None }
}

async fn order(url: &str) -> Result<(), String> {
    let client = CurrencyExchangeClient::connect_with(config(url)).await.map_err(|e| format!("connect: {e}"))?;
    let start = Instant::now();
    let slow = async { (client.request_subscribe(subscribe()).await, start.elapsed()) };
    let fast = async { (client.request_ping(Ping { reqid: None }).await, start.elapsed()) };
    let ((slow, slow_at), (fast, fast_at)) = tokio::join!(slow, fast);
    match slow {
        Ok(SubscribeReply::SubscriptionStatus(_)) => {}
        other => return Err(format!("subscribe: {other:?}")),
    }
    match fast {
        Ok(PingReply::Pong(_)) => {}
        other => return Err(format!("ping: {other:?}")),
    }
    if fast_at >= slow_at {
        return Err(format!("not out of order: {fast_at:?} {slow_at:?}"));
    }
    client.close();
    Ok(())
}

async fn timeout(url: &str) -> Result<(), String> {
    let mut client = CurrencyExchangeClient::connect_with(config(url)).await.map_err(|e| format!("connect: {e}"))?;
    match client.request_ping_with(Ping { reqid: None }, Some(Duration::from_millis(100))).await {
        Err(Error::Timeout) => {}
        other => return Err(format!("request: {other:?}")),
    }
    for want in [999, 1] {
        match tokio::time::timeout(WAIT, client.recv()).await {
            Ok(Some(Ok(CurrencyExchangeInbound::Pong(p)))) if p.reqid == Some(want) => {}
            other => return Err(format!("recv {want}: {other:?}")),
        }
    }
    client.close();
    Ok(())
}

async fn lost(url: &str) -> Result<(), String> {
    let client = CurrencyExchangeClient::connect_with(config(url)).await.map_err(|e| format!("connect: {e}"))?;
    let result = tokio::time::timeout(WAIT, client.request_ping(Ping { reqid: None })).await;
    client.close();
    match result {
        Ok(Err(Error::ConnectionLost)) => Ok(()),
        other => Err(format!("{other:?}")),
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let results = [
        ("order", order(&args[0]).await),
        ("timeout", timeout(&args[1]).await),
        ("lost", lost(&args[2]).await),
    ];
    for (case, result) in results {
        println!("{}", serde_json::json!({ "case": case, "ok": result.is_ok(), "error": result.err() }));
    }
}
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn request_reply_works_in_rust() {
    let doc = document();
    let root = common::scratch("request-reply-rust");
    let options = PackageOptions {
        name: Some("kraken".into()),
        ..Default::default()
    };
    write(
        &root.join("kraken"),
        gna_codegen::rust::package(&doc.ir, &doc.model, &options),
    );
    let driver = root.join("driver");
    std::fs::create_dir_all(driver.join("src")).unwrap();
    std::fs::write(
        driver.join("Cargo.toml"),
        "[package]\nname = \"driver\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n\
         [dependencies]\nkraken = { path = \"../kraken\" }\nserde_json = \"1\"\n\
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
        "//! The kraken Rust blocks of docs/clients.md (GNA-T-0089).\n\
         #![allow(unused)]\n\
         use kraken::types::*;\n\
         use kraken::*;\n",
    );
    for (line, code) in doc_blocks("rust") {
        docs.push_str(&format!(
            "\n// docs/clients.md line {line}\n\
             async fn block_{line}() -> Result<(), Error> {{\n{code}Ok(())\n}}\n"
        ));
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
    check("rust", out);
}

const PYTHON_DRIVER: &str = r#"
import asyncio, json, sys, time

from kraken import (
    Backoff, Config, ConnectionLostError, CurrencyExchangeClient, RequestTimeoutError,
)
from kraken.types import Ping, PingReplyUnknown, Pong, Subscribe, SubscribeReplyUnknown

WAIT = 10.0
FAST = Backoff(initial=0.02, max=0.1, factor=2.0)


def config(url):
    return Config(url, backoff=FAST)


async def order(url):
    client = await CurrencyExchangeClient.connect_with(config(url))
    try:
        start = time.monotonic()
        at = {}

        async def ask(name, call):
            reply = await call
            at[name] = time.monotonic() - start
            return reply

        slow, fast = await asyncio.wait_for(
            asyncio.gather(ask("slow", client.request_subscribe(Subscribe())), ask("fast", client.request_ping(Ping()))),
            WAIT,
        )
        if isinstance(slow, SubscribeReplyUnknown):
            raise RuntimeError(f"subscribe: {slow!r}")
        if not isinstance(fast, Pong):
            raise RuntimeError(f"ping: {fast!r}")
        if at["fast"] >= at["slow"]:
            raise RuntimeError(f"not out of order: {at}")
    finally:
        await client.close()


async def timeout(url):
    client = await CurrencyExchangeClient.connect_with(config(url))
    try:
        try:
            await client.request_ping(Ping(), timeout=0.1)
            raise RuntimeError("no timeout")
        except RequestTimeoutError:
            pass
        for want in (999, 1):
            got = await asyncio.wait_for(client.recv(), WAIT)
            if not isinstance(got, Pong) or got.reqid != want:
                raise RuntimeError(f"recv {want}: {got!r}")
    finally:
        await client.close()


async def lost(url):
    client = await CurrencyExchangeClient.connect_with(config(url))
    try:
        await asyncio.wait_for(client.request_ping(Ping()), WAIT)
        raise RuntimeError("no error")
    except ConnectionLostError:
        pass
    finally:
        await client.close()


async def main():
    for case, run, url in zip(["order", "timeout", "lost"], [order, timeout, lost], sys.argv[1:]):
        try:
            await run(url)
            print(json.dumps({"case": case, "ok": True}), flush=True)
        except Exception as e:
            print(json.dumps({"case": case, "ok": False, "error": f"{type(e).__name__}: {e}"}), flush=True)


asyncio.run(main())
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn request_reply_works_in_python() {
    let doc = document();
    let root = common::scratch("request-reply-python");
    let pkg = root.join("pkg");
    let options = PackageOptions {
        name: Some("kraken".into()),
        ..Default::default()
    };
    write(
        &pkg,
        gna_codegen::python::package(&doc.ir, &doc.model, &options),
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
    // The kraken Python blocks of docs/clients.md pass ty (GNA-T-0089).
    let mut docs = String::from(
        "\"\"\"The kraken Python blocks of docs/clients.md (GNA-T-0089).\"\"\"\n\
         from kraken import ConnectionLostError, CurrencyExchangeClient, RequestTimeoutError\n\
         from kraken.types import Ping, Pong\n",
    );
    for (line, code) in doc_blocks("python") {
        let body: String = code.lines().map(|l| format!("    {l}\n")).collect();
        docs.push_str(&format!(
            "\n\n# docs/clients.md line {line}\nasync def block_{line}() -> None:\n{body}"
        ));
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
    check("python", out);
}

const TS_DRIVER: &str = r#"
import {
  ConnectionLostError, CurrencyExchangeClient, RequestTimeoutError, type ConnectOptions,
} from "./kraken/src/index.js";

const WAIT = 10_000;
const base: ConnectOptions = { backoff: { initial: 20, max: 100, factor: 2 } };

function within<T>(p: Promise<T>): Promise<T> {
  return Promise.race([p, new Promise<T>((_, reject) => setTimeout(() => reject(new Error("timed out")), WAIT))]);
}

async function order(url: string): Promise<void> {
  const client = await CurrencyExchangeClient.connectWith({ ...base, url });
  try {
    const start = Date.now();
    const at: Record<string, number> = {};
    const ask = async <T>(name: string, call: Promise<T>) => {
      const reply = await call;
      at[name] = Date.now() - start;
      return reply as any;
    };
    const [slow, fast] = await within(Promise.all([ask("slow", client.requestSubscribe({})), ask("fast", client.requestPing({}))]));
    if (slow.event !== "subscriptionStatus") throw new Error(`subscribe: ${JSON.stringify(slow)}`);
    if (fast.event !== "pong") throw new Error(`ping: ${JSON.stringify(fast)}`);
    if (at.fast! >= at.slow!) throw new Error(`not out of order: ${JSON.stringify(at)}`);
  } finally {
    await client.close();
  }
}

async function timeout(url: string): Promise<void> {
  const client = await CurrencyExchangeClient.connectWith({ ...base, url });
  try {
    try {
      await client.requestPing({}, { timeoutMs: 100 });
      throw new Error("no timeout");
    } catch (e) {
      if (!(e instanceof RequestTimeoutError)) throw e;
    }
    for (const want of [999, 1]) {
      const got = (await within(client.recv())) as any;
      if (got.event !== "pong" || got.reqid !== want) throw new Error(`recv ${want}: ${JSON.stringify(got)}`);
    }
  } finally {
    await client.close();
  }
}

async function lost(url: string): Promise<void> {
  const client = await CurrencyExchangeClient.connectWith({ ...base, url });
  try {
    await within(client.requestPing({}));
    throw new Error("no error");
  } catch (e) {
    if (!(e instanceof ConnectionLostError)) throw e;
  } finally {
    await client.close();
  }
}

const runs: [string, (url: string) => Promise<void>][] = [["order", order], ["timeout", timeout], ["lost", lost]];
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
async fn request_reply_works_in_typescript() {
    let doc = document();
    let root = common::scratch("request-reply-typescript");
    let src = root.join("src");
    let _ = std::fs::remove_dir_all(&src);
    let _ = std::fs::remove_dir_all(root.join("dist"));
    write(
        &src.join("kraken"),
        gna_codegen::typescript::package(&doc.ir, &doc.model, &PackageOptions::default()),
    );
    std::fs::write(src.join("driver.ts"), TS_DRIVER).unwrap();
    // The kraken TypeScript blocks of docs/clients.md compile (GNA-T-0089).
    std::fs::create_dir_all(src.join("docs")).unwrap();
    for (line, code) in doc_blocks("ts") {
        std::fs::write(
            src.join(format!("docs/block_{line}.ts")),
            format!(
                "// docs/clients.md line {line} (GNA-T-0089)\n\
                 import {{ CurrencyExchangeClient, RequestTimeoutError }} from \"../kraken/src/index.js\";\n{code}"
            ),
        )
        .unwrap();
    }
    // tsc and the node types come from the runtime's dev dependencies.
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
    tokio::time::sleep(Duration::from_millis(50)).await;
    check("typescript", out);
}
