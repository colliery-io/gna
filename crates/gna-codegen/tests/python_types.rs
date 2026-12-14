//! The Python type emitter (GNA-T-0008): a golden file per corpus document,
//! ty on every output, and an import and round trip in a venv with pydantic.

mod common;

use std::path::Path;
use std::process::Command;

fn emit(path: &Path) -> String {
    let ir = common::ir(path);
    let model = common::model(&ir);
    gna_codegen::python::types(&model, &ir.info.title, &ir.info.version)
}

#[test]
fn python_types_of_each_corpus_document() {
    insta::glob!("../../../corpus", "**/*.{yml,yaml,json}", |path| {
        if common::skipped(path) {
            return;
        }
        insta::assert_snapshot!(emit(path));
    });
}

const ROUND_TRIP: &str = r#"
import importlib, pkgutil
import gna_check
for module in pkgutil.iter_modules(gna_check.__path__):
    importlib.import_module(f"gna_check.{module.name}")

from pydantic import TypeAdapter
from gna_check.d_asyncapi_rust_chat_api_json import ChatInbound, ChatInboundUnknown, ChatOutbound, UserJoin

inbound = TypeAdapter(ChatInbound)
msg = inbound.validate_python({"type": "user.join", "username": "robin", "room": "lobby"})
assert isinstance(msg, UserJoin), msg

raw = {"type": "user.wave", "username": "sam"}
unknown = inbound.validate_python(raw)
assert isinstance(unknown, ChatInboundUnknown), unknown
assert unknown.model_dump() == raw, unknown.model_dump()

outbound = TypeAdapter(ChatOutbound)
sent = outbound.dump_python(UserJoin(username="robin", room="lobby"), mode="json")
assert sent["type"] == "user.join" and sent["username"] == "robin", sent
print("round trip ok")
"#;

#[test]
fn python_types_pass_ty_and_import() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("python-types-check");
    let pkg = root.join("gna_check");
    let _ = std::fs::remove_dir_all(&pkg);
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(pkg.join("__init__.py"), "").unwrap();
    for path in common::documents() {
        let module = common::module_name(&path);
        std::fs::write(pkg.join(format!("{module}.py")), emit(&path)).unwrap();
    }
    std::fs::write(root.join("round_trip.py"), ROUND_TRIP).unwrap();

    let (uv, venv) = common::python_venv(&root, false);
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
            .arg("gna_check")
            .current_dir(&root),
    );
    let out = common::run(
        Command::new(venv.join("bin/python"))
            .args(["-W", "error", "round_trip.py"])
            .current_dir(&root),
    );
    assert!(out.contains("round trip ok"), "{out}");
}
