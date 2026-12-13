//! Round trip of every corpus channel with the generated Rust SDKs
//! (GNA-T-0017): each inbound sample decodes to its message, an unknown tag
//! decodes to the unknown case, and each outbound sample encodes, goes out
//! and is accepted by the mock.

mod common;

use std::fmt::Write as _;
use std::process::Command;

use common::{Case, Document};

fn driver_case(doc: &Document, case: &Case) -> String {
    let client = case.channel.client_name.as_ref().unwrap();
    let mut body = format!(
        "async fn {id}(spec: &Value) -> Result<(), String> {{\n\
         \x20   use crate::{module}::client::{client} as C;\n\
         \x20   #[allow(unused_imports)]\n\
         \x20   use crate::{module}::types::*;\n\
         \x20   let url = spec[\"url\"].as_str().unwrap();\n\
         \x20   #[allow(unused_mut)]\n\
         \x20   let mut client = C::connect_with(crate::runtime::Config::new(url)).await.map_err(|e| format!(\"connect: {{e}}\"))?;\n",
        id = case.id,
        module = doc.module,
    );
    if let (Some(inbound), Some(unknown)) = (&case.channel.inbound, &case.inbound_unknown) {
        let _ = write!(
            body,
            "    for i in 0..spec[\"inbound_count\"].as_u64().unwrap() {{\n\
             \x20       match tokio::time::timeout(WAIT, client.recv()).await {{\n\
             \x20           Err(_) => return Err(format!(\"inbound message {{i}}: timed out\")),\n\
             \x20           Ok(None) => return Err(format!(\"inbound message {{i}}: the client stopped\")),\n\
             \x20           Ok(Some(Err(e))) => return Err(format!(\"inbound message {{i}}: {{e}}\")),\n\
             \x20           Ok(Some(Ok({inbound}::{unknown}(v)))) => return Err(format!(\"inbound message {{i}} decoded as unknown: {{v}}\")),\n\
             \x20           Ok(Some(Ok(_))) => {{}}\n\
             \x20       }}\n\
             \x20   }}\n\
             \x20   if spec[\"has_unknown\"] == true {{\n\
             \x20       match tokio::time::timeout(WAIT, client.recv()).await {{\n\
             \x20           Ok(Some(Ok({inbound}::{unknown}(_)))) => {{}}\n\
             \x20           other => return Err(format!(\"the unknown message gave {{other:?}}\")),\n\
             \x20       }}\n\
             \x20   }}\n"
        );
    }
    if let Some(outbound) = &case.channel.outbound {
        let _ = write!(
            body,
            "    for (i, v) in spec[\"outbound\"].as_array().unwrap().iter().enumerate() {{\n\
             \x20       let message: {outbound} = serde_json::from_value(v.clone()).map_err(|e| format!(\"outbound sample {{i}} does not decode: {{e}}\"))?;\n\
             \x20       client.send(&message).map_err(|e| format!(\"send {{i}}: {{e}}\"))?;\n\
             \x20   }}\n"
        );
    }
    body.push_str(
        "    let mut state = client.state();\n\
         \x20   client.close();\n\
         \x20   let _ = tokio::time::timeout(WAIT, state.wait_for(|s| *s == crate::runtime::State::Closed)).await;\n\
         \x20   Ok(())\n\
         }\n",
    );
    body
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_corpus_channel_round_trips_in_rust() {
    let docs = common::documents();
    let cases = common::cases(&docs);
    let root = common::scratch("rust-round-trip");
    let src = root.join("src");
    let _ = std::fs::remove_dir_all(&src);
    std::fs::create_dir_all(&src).unwrap();
    // The copied runtime (GNA-A-0004), as in a generated crate.
    let (runtime_deps, runtime_sections) = gna_codegen::rust::runtime_dependencies();
    for file in gna_codegen::rust::runtime_files() {
        let target = root.join(&file.path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, file.contents).unwrap();
    }
    std::fs::write(
        root.join("Cargo.toml"),
        format!(
            "[package]\nname = \"rust-round-trip\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n\
             [dependencies]\n{runtime_deps}serde = {{ version = \"1\", features = [\"derive\"] }}\n\
             serde_json = \"1\"\nindexmap = {{ version = \"2\", features = [\"serde\"] }}\ntokio = {{ version = \"1\", features = [\"rt-multi-thread\", \"macros\", \"time\"] }}\n\
             {runtime_sections}\n[workspace]\n"
        ),
    )
    .unwrap();

    let mut main = String::from(
        "#![allow(dead_code)]\nmod runtime;\nuse serde_json::Value;\nuse std::time::Duration;\n\n\
         const WAIT: Duration = Duration::from_secs(5);\n\n",
    );
    for doc in &docs {
        let dir = src.join(&doc.module);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("mod.rs"),
            "pub mod client;\npub mod types;\nuse crate::runtime;\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("types.rs"),
            gna_codegen::rust::types(&doc.model, &doc.ir.info.title, &doc.ir.info.version),
        )
        .unwrap();
        std::fs::write(
            dir.join("client.rs"),
            gna_codegen::rust::client(&doc.ir, &doc.model),
        )
        .unwrap();
        let _ = writeln!(main, "mod {};", doc.module);
    }
    main.push_str(
        "\n#[tokio::main]\nasync fn main() {\n\
         \x20   let path = std::env::args().nth(1).unwrap();\n\
         \x20   let specs: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();\n\
         \x20   for spec in specs {\n\
         \x20       let id = spec[\"case\"].as_str().unwrap().to_owned();\n\
         \x20       let result = run(&id, &spec).await;\n\
         \x20       println!(\"{}\", serde_json::json!({ \"case\": id, \"ok\": result.is_ok(), \"error\": result.err() }));\n\
         \x20   }\n\
         }\n\nasync fn run(id: &str, spec: &Value) -> Result<(), String> {\n    match id {\n",
    );
    for case in &cases {
        let _ = writeln!(main, "        {0:?} => {0}(spec).await,", case.id);
    }
    main.push_str("        _ => Err(\"no such case\".into()),\n    }\n}\n\n");
    for case in &cases {
        main.push_str(&driver_case(&docs[case.doc], case));
        main.push('\n');
    }
    std::fs::write(src.join("main.rs"), main).unwrap();

    let target = root.join("target");
    common::run(
        Command::new(env!("CARGO"))
            .args(["build", "--quiet"])
            .current_dir(&root)
            .env("CARGO_TARGET_DIR", &target),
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
    let out = tokio::process::Command::new(target.join("debug/rust-round-trip"))
        .arg(&spec_file)
        .output()
        .await
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        out.status.success(),
        "the driver failed:\n{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    common::check("rust", &docs, &cases, &mocks, &stdout).await;
}
