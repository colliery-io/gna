//! Round trip of every corpus channel with the generated TypeScript SDKs
//! (GNA-T-0017). The packages compile with `tsc --strict` and run in node.

mod common;

use std::process::Command;

use gna_codegen::package::PackageOptions;

const DRIVER: &str = r#"
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { resolve } from "node:path";

const WAIT = 5000;
const within = (p) => {
  let timer;
  return Promise.race([p, new Promise((_, no) => { timer = setTimeout(() => no(new Error("timed out")), WAIT); })])
    .finally(() => clearTimeout(timer));
};

async function run(spec) {
  const base = resolve("dist", spec.module, "src");
  const clientMod = await import(pathToFileURL(resolve(base, "client.js")).href);
  const types = await import(pathToFileURL(resolve(base, "types.js")).href);
  const client = await clientMod[spec.client].connectWith({ url: spec.url });
  const isUnknown = (msg) =>
    spec.inbound_tag ? msg[spec.inbound_tag] === types.unknownMessage : msg && msg.unknown === types.unknownMessage;
  try {
    if (spec.inbound_union) {
      for (let i = 0; i < spec.inbound_count; i++) {
        let msg;
        try {
          msg = await within(client.recv());
        } catch (e) {
          throw new Error(`inbound message ${i}: ${e}`);
        }
        if (isUnknown(msg)) throw new Error(`inbound message ${i} decoded as unknown: ${JSON.stringify(msg.raw)}`);
      }
      if (spec.has_unknown) {
        const msg = await within(client.recv());
        if (!isUnknown(msg)) throw new Error(`the unknown message gave ${JSON.stringify(msg)}`);
      }
    }
    if (spec.outbound_union) {
      for (const sample of spec.outbound) client.send(sample);
    }
  } finally {
    await client.close();
  }
}

const specs = JSON.parse(readFileSync(process.argv[2], "utf8"));
for (const spec of specs) {
  try {
    await run(spec);
    console.log(JSON.stringify({ case: spec.case, ok: true }));
  } catch (e) {
    console.log(JSON.stringify({ case: spec.case, ok: false, error: String(e) }));
  }
}
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_corpus_channel_round_trips_in_typescript() {
    let docs = common::documents();
    let cases = common::cases(&docs);
    let root = common::scratch("typescript-round-trip");
    let pkgs = root.join("pkgs");
    let _ = std::fs::remove_dir_all(&pkgs);
    let _ = std::fs::remove_dir_all(root.join("dist"));
    std::fs::create_dir_all(&pkgs).unwrap();
    for doc in &docs {
        for file in
            gna_codegen::typescript::package(&doc.ir, &doc.model, &PackageOptions::default())
        {
            if !file.path.starts_with("src/") {
                continue;
            }
            let target = pkgs.join(&doc.module).join(&file.path);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(target, file.contents).unwrap();
        }
    }

    // The runtime, built, as node_modules/@colliery-io/gna-runtime.
    let npm = common::tool("npm", ".local/node/bin");
    let node_bin = npm.parent().map(|p| p.to_path_buf()).unwrap_or_default();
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
    common::run(
        Command::new(&npm)
            .args(["run", "--silent", "build"])
            .current_dir(&runtime)
            .env("PATH", &path_env),
    );
    let scope = root.join("node_modules/@colliery-io");
    std::fs::create_dir_all(&scope).unwrap();
    let link = scope.join("gna-runtime");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&runtime, &link).unwrap();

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
    "outDir": "dist",
    "rootDir": "pkgs",
    "skipLibCheck": true
  },
  "include": ["pkgs"]
}"#,
    )
    .unwrap();
    std::fs::write(root.join("driver.mjs"), DRIVER).unwrap();
    common::run(
        Command::new(runtime.join("node_modules/.bin/tsc"))
            .args(["-p", "."])
            .current_dir(&root)
            .env("PATH", &path_env),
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
    let out = tokio::process::Command::new(node_bin.join("node"))
        .arg("driver.mjs")
        .arg(&spec_file)
        .current_dir(&root)
        .env("PATH", &path_env)
        .output()
        .await
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        out.status.success(),
        "the driver failed:\n{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    common::check("typescript", &docs, &cases, &mocks, &stdout).await;
}
