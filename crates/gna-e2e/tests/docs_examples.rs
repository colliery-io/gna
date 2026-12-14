//! The code examples of docs/clients.md compile or type-check against
//! generated packages (GNA-T-0069, GNA-T-0089). A block with no mark is
//! checked against the event-log package; a block after
//! `<!-- check: kraken -->` against the Kraken package; a block after
//! `<!-- no-check -->` is not checked. Each block becomes one function or
//! module, named by its line in the doc, so an error names the block.

mod common;

use gna_codegen::package::PackageOptions;

/// A generated package that examples are checked against.
struct Target {
    /// The package name, and the mark in the doc (`None`: no mark).
    name: &'static str,
    mark: Option<&'static str>,
    document: &'static str,
    rust_preamble: &'static str,
    python_preamble: &'static str,
    typescript_imports: &'static str,
    /// The examples use a `url` variable.
    url: bool,
}

const TARGETS: [Target; 2] = [
    Target {
        name: "event-log",
        mark: None,
        document: "gna/event-log.yaml",
        rust_preamble: "use event_log::types::*;\nuse event_log::*;\n",
        python_preamble: "from event_log import Backoff, Config, LiveClient\nfrom event_log.types import Hello\n",
        typescript_imports: "import { LiveClient } from \"../event-log/index.js\";\n",
        url: true,
    },
    Target {
        name: "kraken",
        mark: Some("kraken"),
        document: "asyncapi-spec/3.0/kraken-websocket-request-reply-message-filter-in-reply-asyncapi.yml",
        rust_preamble: "use kraken::types::*;\nuse kraken::*;\n",
        python_preamble: "from kraken import ConnectionLostError, CurrencyExchangeClient, RequestTimeoutError\nfrom kraken.types import Ping, Pong\n",
        typescript_imports: "import { CurrencyExchangeClient, RequestTimeoutError } from \"../kraken/index.js\";\n",
        url: false,
    },
];

fn document(rel: &str) -> common::Document {
    common::documents()
        .into_iter()
        .find(|d| d.rel == rel)
        .unwrap_or_else(|| panic!("no corpus document {rel}"))
}

fn options(target: &Target) -> PackageOptions {
    PackageOptions {
        name: Some(target.name.into()),
        ..Default::default()
    }
}

/// The module name of a target: `event-log` is `event_log`.
fn module(target: &Target) -> String {
    target.name.replace('-', "_")
}

#[test]
fn the_rust_examples_compile() {
    let root = common::scratch("docs-rust");
    let mut main = String::from("#![allow(unused)]\nfn main() {}\n");
    let mut sources = Vec::new();
    for target in &TARGETS {
        let doc = document(target.document);
        common::write_package(
            &root.join(target.name),
            gna_codegen::rust::package(&doc.ir, &doc.model, &options(target)),
        );
        let mut text = format!("//! Examples of docs/clients.md.\n{}", target.rust_preamble);
        let url = if target.url {
            "let url = \"ws://127.0.0.1:9\";\n"
        } else {
            ""
        };
        for (line, code) in common::doc_blocks("rust", target.mark) {
            text.push_str(&format!(
                "\n// docs/clients.md line {line}\n\
                 async fn block_{line}() -> Result<(), Error> {{\n{url}{code}Ok(())\n}}\n"
            ));
        }
        let name = format!("{}_docs", module(target));
        main.push_str(&format!("mod {name};\n"));
        sources.push((format!("{name}.rs"), text));
    }
    sources.push(("main.rs".to_owned(), main));
    let sources: Vec<(&str, &str)> = sources
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let deps: Vec<&str> = TARGETS.iter().map(|t| t.name).collect();
    common::rust_driver(&root, &deps, &sources);
}

#[test]
fn the_python_examples_pass_ty() {
    let root = common::scratch("docs-python");
    let src = root.join("src");
    let _ = std::fs::remove_dir_all(&src);
    std::fs::create_dir_all(&src).unwrap();
    for target in &TARGETS {
        let doc = document(target.document);
        common::write_modules(
            &src,
            gna_codegen::python::package(&doc.ir, &doc.model, &options(target)),
        );
        let mut text = format!(
            "\"\"\"Examples of docs/clients.md.\"\"\"\n{}",
            target.python_preamble
        );
        let url = if target.url {
            "    url = \"ws://127.0.0.1:9\"\n"
        } else {
            ""
        };
        for (line, code) in common::doc_blocks("python", target.mark) {
            let body: String = code.lines().map(|l| format!("    {l}\n")).collect();
            text.push_str(&format!(
                "\n\n# docs/clients.md line {line}\nasync def block_{line}() -> None:\n{url}{body}"
            ));
        }
        std::fs::write(src.join(format!("{}_docs.py", module(target))), text).unwrap();
    }
    let python = common::Python::new(&root);
    for target in &TARGETS {
        python.ty(&src, &format!("{}_docs.py", module(target)));
    }
}

#[test]
fn the_typescript_examples_compile() {
    let root = common::scratch("docs-typescript");
    let src = root.join("src");
    let _ = std::fs::remove_dir_all(&src);
    let _ = std::fs::remove_dir_all(root.join("dist"));
    std::fs::create_dir_all(src.join("docs")).unwrap();
    for target in &TARGETS {
        let doc = document(target.document);
        common::write_modules(
            &src.join(target.name),
            gna_codegen::typescript::package(&doc.ir, &doc.model, &options(target)),
        );
        let url = if target.url {
            "const url = \"ws://127.0.0.1:9\";\n"
        } else {
            ""
        };
        // One module for each block: the blocks use the same names.
        for (line, code) in common::doc_blocks("ts", target.mark) {
            std::fs::write(
                src.join(format!("docs/{}_{line}.ts", module(target))),
                format!(
                    "// docs/clients.md line {line}\n{}{url}{code}",
                    target.typescript_imports
                ),
            )
            .unwrap();
        }
    }
    common::Node::new().tsc(&root, "src", true);
}
