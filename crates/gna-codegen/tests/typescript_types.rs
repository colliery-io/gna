//! The TypeScript type emitter (GNA-T-0009): a golden file per corpus
//! document, `tsc --strict` on every output, and a round trip with node.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

fn emit(path: &Path) -> String {
    let ir = common::ir(path);
    let model = common::model(&ir);
    gna_codegen::typescript::types(&model, &ir.info.title, &ir.info.version)
}

#[test]
fn typescript_types_of_each_corpus_document() {
    insta::glob!("../../../corpus", "**/*.{yml,yaml,json}", |path| {
        if common::skipped(path) {
            return;
        }
        insta::assert_snapshot!(emit(path));
    });
}

/// A command from PATH or `~/.local/node/bin`.
fn node_tool(name: &str) -> PathBuf {
    let local = Path::new(&std::env::var("HOME").unwrap())
        .join(".local/node/bin")
        .join(name);
    if local.exists() { local } else { name.into() }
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

const ROUND_TRIP: &str = r#"
import {
  decodeChatInbound, encodeChatOutbound, unknownMessage, type ChatInbound, type UserJoin,
} from "./d_asyncapi_rust_chat_api_json.js";
import { decodeBase64, encodeBase64, type DeliveryPush } from "./d_colliery_cloacina_yaml.js";
import {
  decodeLiveInbound, encodeLiveInbound, unknownMessage as eventUnknown, type LiveInbound,
} from "./d_gna_event_log_yaml.js";

function check(ok: boolean, what: string): void {
  if (!ok) throw new Error(what);
}

const known: ChatInbound = decodeChatInbound({ type: "user.join", username: "robin", room: "lobby" });
switch (known.type) {
  case "user.join":
    check(known.username === "robin", "narrowed to UserJoin");
    break;
  default:
    throw new Error("user.join did not decode");
}

const raw = { type: "user.wave", username: "sam" };
const unknown = decodeChatInbound(raw);
check(unknown.type === unknownMessage, "an unknown tag decodes to unknown");
if (unknown.type === unknownMessage) check(unknown.raw === raw, "unknown keeps the raw value");

// GNA-T-0056: a message type has no tag; the union adds it.
const join: UserJoin = { username: "robin", room: "lobby" };
const tagged = { ...join, type: "user.join" as const };
check(JSON.stringify(encodeChatOutbound(tagged)) === JSON.stringify(tagged), "encode");
check(encodeChatOutbound({ type: unknownMessage, raw }) === raw, "encode unknown");
// GNA-T-0034: a cloacina push payload decodes to its bytes and back.
const push: DeliveryPush = {
  id: 1, kind: "k", payload_b64: "AAEC/w==", protocol_version: 1, recipient: "r", tenant_id: null,
};
const bytes = decodeBase64(push.payload_b64);
check(bytes.length === 4 && bytes[0] === 0 && bytes[2] === 2 && bytes[3] === 255, "decodeBase64");
check(encodeBase64(bytes) === push.payload_b64, "encodeBase64");
// GNA-T-0055: a switch on the outer tag narrows a nested union, its unknown
// included, and the inner unknown keeps the outer tag.
function describe(m: LiveInbound): string {
  switch (m.kind) {
    case "control":
      return m.control === eventUnknown ? "control:unknown" : `control:${m.control}`;
    case "record":
      return `record:${m.seq}`;
    default:
      return "other";
  }
}
check(describe(decodeLiveInbound({ kind: "control", control: "welcome", session: "s" })) === "control:welcome", "nested known");
const odd = { kind: "control", control: "brand_new" };
const oddMessage = decodeLiveInbound(odd);
check(describe(oddMessage) === "control:unknown", "nested unknown narrows");
check(oddMessage.kind === "control", "the nested unknown keeps the outer tag");
check(encodeLiveInbound(oddMessage) === odd, "the nested unknown encodes its raw value");
check(describe(decodeLiveInbound({ kind: "record", seq: 3, data: {} })) === "record:3", "record");
console.log("round trip ok");
"#;

#[test]
fn typescript_types_pass_tsc_strict() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("typescript-types-check");
    let src = root.join("src");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&src).unwrap();
    for path in common::documents() {
        let module = common::module_name(&path);
        std::fs::write(src.join(format!("{module}.ts")), emit(&path)).unwrap();
    }
    std::fs::write(src.join("round_trip.ts"), ROUND_TRIP).unwrap();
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
    "outDir": "dist",
    "skipLibCheck": true
  },
  "include": ["src"]
}"#,
    )
    .unwrap();
    run(Command::new(node_tool("npx"))
        .args(["--yes", "-p", "typescript@5", "tsc", "-p", "."])
        .current_dir(&root));
    let out = run(Command::new(node_tool("node"))
        .arg("dist/round_trip.js")
        .current_dir(&root));
    assert!(out.contains("round trip ok"), "{out}");
}
