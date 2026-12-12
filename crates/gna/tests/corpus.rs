//! Checks the test corpus (GNA-T-0002): each document has a source, and each
//! source of the corpus has documents.

use std::fs;
use std::path::{Path, PathBuf};

fn corpus_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus")
}

/// Each AsyncAPI document of the corpus, found by its extension.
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

/// The AsyncAPI version that a document declares, read without a parser.
fn declared_version(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).unwrap();
    text.lines().find_map(|line| {
        let line = line.trim().trim_end_matches(',');
        let rest = line
            .strip_prefix("asyncapi:")
            .or_else(|| line.strip_prefix("\"asyncapi\":"))?;
        Some(rest.trim().trim_matches(['\'', '"']).to_string())
    })
}

fn has_source(path: &Path) -> bool {
    path.ancestors()
        .skip(1)
        .take_while(|dir| dir.starts_with(corpus_root()))
        .any(|dir| dir.join("SOURCE.md").is_file())
}

#[test]
fn each_document_declares_a_version_and_has_a_source() {
    let docs = documents(&corpus_root());
    assert!(!docs.is_empty());
    for doc in &docs {
        assert!(
            declared_version(doc).is_some(),
            "no asyncapi version: {doc:?}"
        );
        assert!(has_source(doc), "no SOURCE.md for {doc:?}");
    }
}

#[test]
fn the_spec_examples_match_their_folder() {
    for folder in ["2.6", "3.0", "3.1"] {
        let docs = documents(&corpus_root().join("asyncapi-spec").join(folder));
        assert!(!docs.is_empty(), "no documents in {folder}");
        for doc in docs {
            let version = declared_version(&doc).unwrap();
            assert!(version.starts_with(folder), "{doc:?} declares {version}");
        }
    }
}

#[test]
fn each_source_has_documents() {
    for source in ["asyncapi-rust", "chanx"] {
        assert!(
            !documents(&corpus_root().join(source)).is_empty(),
            "no documents from {source}"
        );
    }
}
