//! An insta snapshot of the IR of each corpus document (GNA-T-0005).

use std::path::Path;

use gna_asyncapi::load::load_path;

fn corpus() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus")
}

/// The entries of a list file of the corpus: path and a part of the error.
fn listed(file: &str) -> Vec<(String, String)> {
    std::fs::read_to_string(corpus().join(file))
        .unwrap()
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| {
            let (path, error) = l.split_once(" | ").expect("<path> | <error>");
            (path.trim().to_owned(), error.trim().to_owned())
        })
        .collect()
}

#[test]
fn each_unsupported_document_fails_with_its_error() {
    let unsupported = listed("expected-unsupported.txt");
    assert!(!unsupported.is_empty());
    for (path, expected) in unsupported {
        let loaded = load_path(&corpus().join(&path)).unwrap_or_else(|e| panic!("{path}: {e}"));
        match gna_ir::normalize(&loaded, Default::default()) {
            Ok(_) => panic!("{path} has an IR, but it is in expected-unsupported.txt"),
            Err(e) => assert!(e.to_string().contains(&expected), "{path}: {e}"),
        }
    }
}

#[test]
fn ir_of_each_corpus_document() {
    let skip: Vec<String> = listed("expected-invalid.txt")
        .into_iter()
        .chain(listed("expected-unsupported.txt"))
        .map(|(path, _)| path)
        .collect();
    insta::glob!("../../../corpus", "**/*.{yml,yaml,json}", |path| {
        let relative = path
            .to_str()
            .unwrap()
            .split("/corpus/")
            .nth(1)
            .unwrap()
            .to_owned();
        if skip.contains(&relative) {
            return;
        }
        let loaded = load_path(path).unwrap_or_else(|e| panic!("{relative}: {e}"));
        let ir = gna_ir::normalize(&loaded, Default::default())
            .unwrap_or_else(|e| panic!("{relative}: {e}"));
        insta::assert_json_snapshot!(ir);
    });
}
