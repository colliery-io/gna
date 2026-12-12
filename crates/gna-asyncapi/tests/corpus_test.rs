//! Every document of the Gná test corpus loads as v3.1 (GNA-T-0004).

use std::fs;
use std::path::{Path, PathBuf};

use gna_asyncapi::load::{SourceVersion, load_path};

fn corpus_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus")
}

fn documents(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(documents(&path));
        } else if matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("yml" | "yaml" | "json")
        ) {
            found.push(path);
        }
    }
    found.sort();
    found
}

/// The documents of `expected-invalid.txt`: path and a part of the error.
fn expected_invalid() -> Vec<(PathBuf, String)> {
    fs::read_to_string(corpus_root().join("expected-invalid.txt"))
        .unwrap()
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| {
            let (path, error) = l.split_once(" | ").expect("<path> | <error>");
            (corpus_root().join(path.trim()), error.trim().to_owned())
        })
        .collect()
}

#[test]
fn every_corpus_document_loads_except_the_expected_invalid() {
    let invalid = expected_invalid();
    let docs = documents(&corpus_root());
    assert!(!docs.is_empty());
    let failures: Vec<String> = docs
        .iter()
        .filter(|doc| !invalid.iter().any(|(p, _)| p == *doc))
        .filter_map(|doc| {
            load_path(doc).err().map(|e| {
                format!(
                    "{}: {e}",
                    doc.strip_prefix(corpus_root()).unwrap().display()
                )
            })
        })
        .collect();
    assert!(
        failures.is_empty(),
        "{} of {} documents did not load:\n{}",
        failures.len(),
        docs.len(),
        failures.join("\n")
    );
}

#[test]
fn each_expected_invalid_document_fails_with_its_error() {
    let invalid = expected_invalid();
    assert!(!invalid.is_empty());
    for (path, expected) in invalid {
        let error = match load_path(&path) {
            Ok(_) => panic!("{path:?} loaded, but it is in expected-invalid.txt"),
            Err(e) => e.to_string(),
        };
        assert!(error.contains(&expected), "{path:?}: {error}");
    }
}

#[test]
fn asyncapi_rust_documents_load_with_a_warning() {
    let loaded = load_path(&corpus_root().join("asyncapi-rust/chat_api.json")).unwrap();
    assert_eq!(loaded.warnings.len(), 1, "{:?}", loaded.warnings);
    assert!(loaded.warnings[0].contains("channel `chat`"));
}

#[test]
fn every_2_6_document_converts_to_3_1() {
    for doc in documents(&corpus_root().join("asyncapi-spec/2.6")) {
        let loaded = load_path(&doc).unwrap_or_else(|e| panic!("{doc:?}: {e}"));
        assert_eq!(loaded.source_version, SourceVersion::V2_6);
        assert_eq!(loaded.document.asyncapi.to_string(), "3.1.0", "{doc:?}");
        assert!(
            !loaded.document.channels.is_empty(),
            "{doc:?} lost its channels"
        );
    }
}
