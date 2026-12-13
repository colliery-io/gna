//! The TypeScript client and package emitter (GNA-T-0016): a golden file per
//! corpus document, and `tsc --strict` on every generated package.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use gna_codegen::package::{File, PackageOptions};

fn package(path: &Path, options: &PackageOptions) -> Vec<File> {
    let ir = common::ir(path);
    let model = common::model(&ir);
    gna_codegen::typescript::package(&ir, &model, options)
}

#[test]
fn typescript_client_of_each_corpus_document() {
    insta::glob!("../../../corpus", "**/*.{yml,yaml,json}", |path| {
        if common::skipped(path) {
            return;
        }
        let files = package(path, &PackageOptions::default());
        let shown: String = files
            .iter()
            .filter(|f| f.path == "package.json" || f.path == "src/client.ts")
            .map(|f| format!("==> {} <==\n{}\n", f.path, f.contents))
            .collect();
        insta::assert_snapshot!(shown);
    });
}

fn node_tool(name: &str) -> PathBuf {
    let local = Path::new(&std::env::var("HOME").unwrap())
        .join(".local/node/bin")
        .join(name);
    if local.exists() { local } else { name.into() }
}

/// Every generated package compiles with `tsc --strict` on its own: it
/// carries its runtime (GNA-A-0004).
#[test]
fn typescript_packages_pass_tsc_strict() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("typescript-packages-check");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    for path in common::documents() {
        let module = common::module_name(&path);
        for file in package(&path, &PackageOptions::default()) {
            if !file.path.starts_with("src/") {
                continue;
            }
            let target = root.join("pkgs").join(&module).join(&file.path);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(target, file.contents).unwrap();
        }
    }
    // GNA-T-0090: the server helpers take their variables by name; one with
    // a default is optional.
    std::fs::write(
        root.join("pkgs/check_servers.ts"),
        "import { servers, serverRegional, serverCustom } from \"./d_gna_server_variables_yaml/src/index.js\";\nexport const urls: string[] = [servers.regional, serverRegional({}), serverRegional({ region: \"us\" }), serverCustom({ host: \"h:1\" })];\n",
    )
    .unwrap();
    // GNA-T-0057: a typed on_open hook takes the outbound union.
    std::fs::write(
        root.join("pkgs/check_on_open.ts"),
        "import { LiveClient } from \"./d_gna_event_log_yaml/src/index.js\";\nexport const options = LiveClient.withOnOpen({ backoff: { initial: 1, max: 1, factor: 1 } }, () => [{ type: \"hello\", from: \"now\" }]);\n",
    )
    .unwrap();
    // GNA-T-0061: every error class comes from a package's index.
    std::fs::write(
        root.join("pkgs/check_exports.ts"),
        "import {\n  GnaError, AuthStopError, BufferFullError, ClosedByServerError, ClosedError, ConnectError, DecodeError,\n  EncodeError, GaveUpError, MessageTooLargeError, ReadError, RefusedError, RequestTimeoutError, ConnectionLostError,\n  DuplicateIdError, wsBase, DeliveryClient,\n} from \"./d_colliery_cloacina_yaml/src/index.js\";\nexport const all = [GnaError, AuthStopError, BufferFullError, ClosedByServerError, ClosedError, ConnectError, DecodeError, EncodeError, GaveUpError, MessageTooLargeError, ReadError, RefusedError, RequestTimeoutError, ConnectionLostError, DuplicateIdError, wsBase, DeliveryClient];\n",
    )
    .unwrap();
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
    "noEmit": true,
    "allowImportingTsExtensions": true,
    "skipLibCheck": true
  },
  "include": ["pkgs"]
}"#,
    )
    .unwrap();
    let out = Command::new(node_tool("npx"))
        .args(["--yes", "-p", "typescript@5", "tsc", "-p", "."])
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
