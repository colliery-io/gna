//! Round trip of every corpus channel with the generated Python SDKs
//! (GNA-T-0017).

mod common;

use std::process::Command;

use gna_codegen::package::PackageOptions;

const DRIVER: &str = r#"
import asyncio, importlib, json, sys

from pydantic import TypeAdapter

from gna_runtime import Config

WAIT = 5.0


async def run(spec):
    client_mod = importlib.import_module(f"{spec['module']}.client")
    types_mod = importlib.import_module(f"{spec['module']}.types")
    client = await getattr(client_mod, spec["client"]).connect_with(Config(spec["url"]))
    try:
        if spec["inbound_union"]:
            unknown = getattr(types_mod, spec["inbound_union"] + spec["inbound_unknown"])
            for i in range(spec["inbound_count"]):
                try:
                    msg = await asyncio.wait_for(client.recv(), WAIT)
                except Exception as e:
                    raise RuntimeError(f"inbound message {i}: {type(e).__name__}: {e}")
                if isinstance(msg, unknown):
                    raise RuntimeError(f"inbound message {i} decoded as unknown: {msg.model_dump()}")
            if spec["has_unknown"]:
                msg = await asyncio.wait_for(client.recv(), WAIT)
                if not isinstance(msg, unknown):
                    raise RuntimeError(f"the unknown message gave {msg!r}")
        if spec["outbound_union"]:
            adapter = TypeAdapter(getattr(types_mod, spec["outbound_union"]))
            for i, sample in enumerate(spec["outbound"]):
                try:
                    message = adapter.validate_python(sample)
                except Exception as e:
                    raise RuntimeError(f"outbound sample {i} does not decode: {e}")
                await client.send(message)
    finally:
        await client.close()


async def main():
    specs = json.load(open(sys.argv[1]))
    for spec in specs:
        try:
            await run(spec)
            print(json.dumps({"case": spec["case"], "ok": True}), flush=True)
        except Exception as e:
            print(json.dumps({"case": spec["case"], "ok": False, "error": str(e)}), flush=True)


asyncio.run(main())
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_corpus_channel_round_trips_in_python() {
    let docs = common::documents();
    let cases = common::cases(&docs);
    let root = common::scratch("python-round-trip");
    let pkgs = root.join("pkgs");
    let _ = std::fs::remove_dir_all(&pkgs);
    std::fs::create_dir_all(&pkgs).unwrap();
    let runtime = common::root().join("runtimes/python");
    for doc in &docs {
        let options = PackageOptions {
            name: Some(doc.module.clone()),
            ..Default::default()
        };
        for file in gna_codegen::python::package(&doc.ir, &doc.model, &options) {
            let Some(rel) = file.path.strip_prefix("src/") else {
                continue;
            };
            let target = pkgs.join(rel);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(target, file.contents).unwrap();
        }
    }
    std::fs::write(pkgs.join("driver.py"), DRIVER).unwrap();

    let uv = common::tool("uv", ".local/bin");
    let venv = root.join(".venv");
    // A new venv each run: one from a cache can point at an interpreter
    // that is gone (GNA-T-0043).
    let _ = std::fs::remove_dir_all(&venv);
    common::run(Command::new(&uv).args(["venv", "--quiet"]).arg(&venv));
    common::run(
        Command::new(&uv)
            .args(["pip", "install", "--quiet", "--python"])
            .arg(venv.join("bin/python"))
            .arg("pydantic>=2.12")
            .arg("-e")
            .arg(&runtime),
    );

    let mut mocks = Vec::new();
    let mut specs = Vec::new();
    for case in &cases {
        let doc = &docs[case.doc];
        let mock = common::mock(doc, case).await;
        specs.push(common::spec(
            doc,
            case,
            mock.channel_url(&case.channel.name).unwrap(),
        ));
        mocks.push(mock);
    }
    let spec_file = root.join("specs.json");
    std::fs::write(&spec_file, serde_json::to_string(&specs).unwrap()).unwrap();
    let out = tokio::process::Command::new(venv.join("bin/python"))
        .arg("driver.py")
        .arg(&spec_file)
        .current_dir(&pkgs)
        .output()
        .await
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        out.status.success(),
        "the driver failed:\n{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    common::check("python", &docs, &cases, &mocks, &stdout).await;
}
