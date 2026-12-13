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

/// Every generated package passes ty and imports on its own: it carries its
/// runtime (GNA-A-0004), with pydantic and websockets installed.
#[test]
fn python_packages_pass_ty_and_import() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("python-packages-check");
    let pkgs = root.join("pkgs");
    let _ = std::fs::remove_dir_all(&pkgs);
    std::fs::create_dir_all(&pkgs).unwrap();
    let mut modules = Vec::new();
    for path in common::documents() {
        let module = common::module_name(&path);
        let options = PackageOptions {
            name: Some(module.clone()),
            version: None,
            ..Default::default()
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
    // A new venv each run: one from a cache can point at an interpreter
    // that is gone (GNA-T-0043).
    let _ = std::fs::remove_dir_all(&venv);
    run(Command::new(&uv).args(["venv", "--quiet"]).arg(&venv));
    run(Command::new(&uv)
        .args(["pip", "install", "--quiet", "--python"])
        .arg(venv.join("bin/python"))
        .arg("pydantic>=2.12")
        .arg("websockets>=14"));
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
    let mut imports: String = modules
        .iter()
        .map(|m| format!("import {m}.client\n"))
        .collect();
    // GNA-T-0030: an optional field that is not nullable is left out when
    // None; a required nullable field is sent as null.
    imports.push_str(
        "from d_colliery_cloacina_yaml.types import DeliveryReactorCheckpoint, DeliveryPush\n\
         cp = DeliveryReactorCheckpoint(epoch=1, protocol_version=1, reactor_name='r', state=b'x', version=1)\n\
         dumped = cp.model_dump(mode='json')\n\
         assert 'firings' not in dumped, dumped\n\
         push = DeliveryPush(id=1, kind='k', payload_b64=b'x', protocol_version=1, recipient='r', tenant_id=None)\n\
         assert push.model_dump(mode='json')['tenant_id'] is None\n\
         import asyncio\n\
         from d_gna_mixed_frames_yaml._runtime import DecodeError\n\
         from d_gna_mixed_frames_yaml.client import FeedClient\n\
         class Fake:\n\
         \x20   def __init__(self, skip):\n\
         \x20       self.values = [{'kind': 'note'}, {'kind': 'note', 'text': 'hi'}]\n\
         \x20       self.skip = skip\n\
         \x20       self.skipped = 0\n\
         \x20   async def recv(self):\n\
         \x20       return self.values.pop(0)\n\
         \x20   def skip_undecodable(self):\n\
         \x20       self.skipped += self.skip\n\
         \x20       return self.skip\n\
         fake = Fake(True)\n\
         got = asyncio.run(FeedClient(fake).recv())\n\
         assert got.text == 'hi' and fake.skipped == 1, got\n\
         try:\n\
         \x20   asyncio.run(FeedClient(Fake(False)).recv())\n\
         \x20   raise SystemExit('no DecodeError')\n\
         except DecodeError:\n\
         \x20   pass\n\
         # GNA-T-0061: every error class from the package root; no imports leak.\n\
         import d_colliery_cloacina_yaml as pkg\n\
         for name in ['GnaError', 'ConnectError', 'RefusedError', 'BufferFullError', 'ClosedError', 'DecodeError', 'EncodeError', 'ClosedByServerError', 'AuthStopError', 'ReadError', 'MessageTooLargeError', 'GaveUpError', 'RequestTimeoutError', 'ConnectionLostError', 'DuplicateIdError', 'DeliveryClient', 'DeliveryPush']:\n\
         \x20   assert name in pkg.__all__ and hasattr(pkg, name), name\n\
         for name in ['BaseModel', 'Annotated', 'Literal', 'TypeAdapter', 'Field']:\n\
         \x20   assert name not in pkg.__all__, name\n\
         # GNA-T-0090: server variables.\n\
         import d_gna_server_variables_yaml as sv\n\
         assert sv.SERVERS['regional'] == 'wss://eu.example.com:443/v1', sv.SERVERS\n\
         assert 'custom' not in sv.SERVERS\n\
         assert sv.server_regional(region='us') == 'wss://us.example.com:443/v1'\n\
         assert sv.server_custom(host='h:1') == 'ws://h:1'\n\
         try:\n\
         \x20   sv.server_regional(region='mars')\n\
         \x20   raise AssertionError('mars was accepted')\n\
         except ValueError:\n\
         \x20   pass\n\
         # GNA-T-0057: the typed on_open hook encodes as send does.\n\
         import d_gna_event_log_yaml as el\n\
         cfg = el.LiveClient.with_on_open(el.Config('ws://x'), lambda h: [el.Hello(from_='now')])\n\
         sent = asyncio.run(cfg.on_open(el.Handshake(headers={}, protocol=None)))\n\
         assert sent == [{'type': 'hello', 'from': 'now'}], sent\n\
         from d_colliery_cloacina_yaml import *\n\
         assert 'BaseModel' not in dir() and 'TypeAdapter' not in dir()\n",
    );
    run(Command::new(venv.join("bin/python"))
        .args(["-W", "error", "-c", &imports])
        .current_dir(&pkgs));
}

/// The colliery documents with `--typed-formats`: UUID and datetime types
/// pass ty, import, and decode a brokkr sample.
#[test]
fn python_packages_with_typed_formats_pass_ty_and_import() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("python-typed-formats-check");
    let pkgs = root.join("pkgs");
    let _ = std::fs::remove_dir_all(&pkgs);
    std::fs::create_dir_all(&pkgs).unwrap();
    let mut modules = Vec::new();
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
            name: Some(module.clone()),
            version: None,
            ..Default::default()
        };
        for file in gna_codegen::python::package(&ir, &model, &options) {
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
    // A new venv each run: one from a cache can point at an interpreter
    // that is gone (GNA-T-0043).
    let _ = std::fs::remove_dir_all(&venv);
    run(Command::new(&uv).args(["venv", "--quiet"]).arg(&venv));
    run(Command::new(&uv)
        .args(["pip", "install", "--quiet", "--python"])
        .arg(venv.join("bin/python"))
        .arg("pydantic>=2.12")
        .arg("websockets>=14"));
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
    let mut script: String = modules
        .iter()
        .map(|m| format!("import {m}.client\n"))
        .collect();
    script.push_str(
        "import uuid, datetime\n\
         from pydantic import TypeAdapter\n\
         from d_colliery_brokkr_yaml.types import Heartbeat\n\
         hb = TypeAdapter(Heartbeat).validate_python({'agent_id': '00000000-0000-4000-8000-000000000000', 'sent_at': '2026-01-01T00:00:00Z'})\n\
         assert isinstance(hb.agent_id, uuid.UUID), hb\n",
    );
    run(Command::new(venv.join("bin/python"))
        .args(["-W", "error", "-c", &script])
        .current_dir(&pkgs));
}
