//! The cases of the round trip (GNA-T-0017): one per channel of each corpus
//! document that has an IR, with its samples and a mock server.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use gna_codegen::model::{self, ChannelModel, Model, TypeBody};
use gna_ir::Ir;
use gna_mock::{ConnectionScript, Event, Mock, Script, Step};
use serde_json::{Value, json};

pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

pub fn corpus() -> PathBuf {
    root().join("corpus")
}

fn listed(file: &str) -> Vec<String> {
    std::fs::read_to_string(corpus().join(file))
        .unwrap()
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| l.split(" | ").next().unwrap().trim().to_owned())
        .collect()
}

/// A corpus document with an IR.
pub struct Document {
    pub rel: String,
    pub module: String,
    pub ir: Ir,
    pub model: Model,
}

pub fn documents() -> Vec<Document> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, out);
            } else if matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("yml" | "yaml" | "json")
            ) {
                out.push(path);
            }
        }
    }
    let skip: Vec<String> = listed("expected-invalid.txt")
        .into_iter()
        .chain(listed("expected-unsupported.txt"))
        .collect();
    let mut paths = Vec::new();
    walk(&corpus(), &mut paths);
    paths.sort();
    paths
        .into_iter()
        .filter_map(|path| {
            let rel = path
                .strip_prefix(corpus())
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned();
            if skip.contains(&rel) {
                return None;
            }
            let loaded =
                gna_asyncapi::load::load_path(&path).unwrap_or_else(|e| panic!("{rel}: {e}"));
            let ir = gna_ir::normalize(&loaded, Default::default())
                .unwrap_or_else(|e| panic!("{rel}: {e}"));
            let model = model::build(&ir).unwrap_or_else(|e| panic!("{rel}: {e}"));
            let mut module: String = rel
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() {
                        c.to_ascii_lowercase()
                    } else {
                        '_'
                    }
                })
                .collect();
            module.insert_str(0, "d_");
            Some(Document {
                rel,
                module,
                ir,
                model,
            })
        })
        .collect()
}

/// One channel of one document.
pub struct Case {
    pub id: String,
    pub doc: usize,
    pub channel: ChannelModel,
    pub inbound: Vec<Value>,
    /// For each inbound sample: it goes in a binary frame.
    pub inbound_binary: Vec<bool>,
    pub outbound: Vec<Value>,
    /// For each outbound sample: it must arrive in a binary frame.
    pub outbound_binary: Vec<bool>,
    pub unknown: Option<Value>,
    /// The tag property of the inbound union.
    pub inbound_tag: Option<String>,
    /// The name of the unknown case of the inbound union.
    pub inbound_unknown: Option<String>,
}

pub fn cases(docs: &[Document]) -> Vec<Case> {
    let mut out = Vec::new();
    for (d, doc) in docs.iter().enumerate() {
        for channel in &doc.model.channels {
            if channel.client_name.is_none() {
                continue;
            }
            let ir_channel = doc
                .ir
                .channels
                .iter()
                .find(|c| c.name == channel.name)
                .unwrap();
            let unknown_name = channel.inbound.as_ref().and_then(|n| {
                doc.model
                    .types
                    .iter()
                    .find(|t| &t.name == n)
                    .and_then(|t| match &t.body {
                        TypeBody::Tagged { unknown, .. } => Some(unknown.clone()),
                        _ => None,
                    })
            });
            out.push(Case {
                id: format!("c{}", out.len()),
                doc: d,
                channel: channel.clone(),
                inbound: gna_mock::inbound_samples(ir_channel, &doc.ir),
                inbound_binary: gna_mock::inbound_frames(ir_channel),
                outbound: gna_mock::outbound_samples(ir_channel, &doc.ir),
                outbound_binary: gna_mock::outbound_frames(ir_channel),
                unknown: ir_channel
                    .inbound
                    .as_ref()
                    .and_then(gna_mock::unknown_sample),
                inbound_tag: ir_channel.inbound.as_ref().and_then(|u| u.tag.clone()),
                inbound_unknown: unknown_name,
            });
        }
    }
    out
}

/// A mock for a case: on connect it sends each inbound sample, then the
/// unknown one.
pub async fn mock(doc: &Document, case: &Case) -> Mock {
    let mut steps: Vec<Step> = case
        .inbound
        .iter()
        .zip(&case.inbound_binary)
        .map(|(v, binary)| {
            if *binary {
                Step::SendBinary(v.clone())
            } else {
                Step::Send(v.clone())
            }
        })
        .collect();
    if let Some(u) = &case.unknown {
        steps.push(Step::Send(u.clone()));
    }
    let script = Script {
        connections: vec![ConnectionScript {
            on_connect: steps,
            ..Default::default()
        }],
    };
    Mock::start(doc.ir.clone(), script).await.unwrap()
}

/// The spec of a case for a driver.
pub fn spec(doc: &Document, case: &Case, url: String) -> Value {
    json!({
        "case": case.id,
        "module": doc.module,
        "client": case.channel.client_name,
        "url": url,
        "inbound_union": case.channel.inbound,
        "inbound_unknown": case.inbound_unknown,
        "inbound_tag": case.inbound_tag,
        "inbound_count": case.inbound.len(),
        "has_unknown": case.unknown.is_some(),
        "outbound_union": case.channel.outbound,
        "outbound": case.outbound,
    })
}

/// Check every case: the driver said ok, and the mock got each outbound
/// message and rejected none. Panics with every failure, by document,
/// language and channel.
pub async fn check(
    lang: &str,
    docs: &[Document],
    cases: &[Case],
    mocks: &[Mock],
    driver_output: &str,
) {
    let results: Vec<Value> = driver_output
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let mut failures = Vec::new();
    for (case, mock) in cases.iter().zip(mocks) {
        let where_ = format!(
            "{} [{lang}] channel `{}`",
            docs[case.doc].rel, case.channel.name
        );
        match results.iter().find(|r| r["case"] == case.id.as_str()) {
            None => failures.push(format!("{where_}: the driver gave no result")),
            Some(r) if r["ok"] != true => {
                failures.push(format!("{where_}: {}", r["error"].as_str().unwrap_or("?")))
            }
            Some(_) => {}
        }
        let want = case.outbound.len();
        mock.wait_for(Duration::from_secs(5), |e| {
            e.iter()
                .filter(|e| matches!(e, Event::Received { .. }))
                .count()
                >= want
        })
        .await;
        let events = mock.events();
        for e in &events {
            if let Event::Rejected { text, reason, .. } = e {
                failures.push(format!("{where_}: the mock rejected {text}: {reason}"));
            }
        }
        let got: Vec<(&Value, bool)> = events
            .iter()
            .filter_map(|e| match e {
                Event::Received {
                    message, binary, ..
                } => Some((message, *binary)),
                _ => None,
            })
            .collect();
        for (i, sample) in case.outbound.iter().enumerate() {
            let tag = case
                .channel
                .outbound
                .as_ref()
                .and_then(|_| first_tag(docs, case));
            let found = match &tag {
                Some(t) => got.iter().find(|(m, _)| m.get(t) == sample.get(t)),
                None => got.get(i),
            };
            let arrived = found.is_some();
            let want_binary = case.outbound_binary.get(i).copied().unwrap_or(false);
            if let Some((_, binary)) = found
                && *binary != want_binary
            {
                failures.push(format!(
                    "{where_}: outbound message {i} came in a {} frame, not a {} frame",
                    if *binary { "binary" } else { "text" },
                    if want_binary { "binary" } else { "text" },
                ));
            }
            if !arrived {
                failures.push(format!(
                    "{where_}: outbound message {} did not arrive",
                    tag.as_ref()
                        .and_then(|t| sample.get(t))
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| i.to_string())
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases failed in {lang}:\n{}",
        failures.len(),
        cases.len(),
        failures.join("\n")
    );
}

fn first_tag(docs: &[Document], case: &Case) -> Option<String> {
    docs[case.doc]
        .ir
        .channels
        .iter()
        .find(|c| c.name == case.channel.name)
        .and_then(|c| c.outbound.as_ref())
        .and_then(|u| u.tag.clone())
}

pub fn run(cmd: &mut Command) -> String {
    let out = cmd.output().unwrap_or_else(|e| panic!("{cmd:?}: {e}"));
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{cmd:?} failed:\n{text}");
    text
}

/// A tool from PATH, or from a home folder.
pub fn tool(name: &str, home_dir: &str) -> PathBuf {
    let on_path = Command::new(name).arg("--version").output();
    if on_path.is_ok_and(|o| o.status.success()) {
        return name.into();
    }
    Path::new(&std::env::var("HOME").unwrap())
        .join(home_dir)
        .join(name)
}

pub fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
