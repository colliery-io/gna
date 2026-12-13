//! The release version check (GNA-T-0070): scripts/release-version.sh gives
//! the version of Cargo.toml, refuses a tag that does not match it, and
//! `gna --version` gives the same version.

use std::path::Path;
use std::process::{Command, Output};

fn script(args: &[&str]) -> Output {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/release-version.sh");
    Command::new("sh").arg(path).args(args).output().unwrap()
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

#[test]
fn the_script_gives_the_version_of_the_crate() {
    let out = script(&[]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(stdout(&out), env!("CARGO_PKG_VERSION"));
}

#[test]
fn a_tag_that_matches_the_version_passes() {
    let tag = format!("v{}", env!("CARGO_PKG_VERSION"));
    let out = script(&[&tag]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(stdout(&out), env!("CARGO_PKG_VERSION"));
}

#[test]
fn a_tag_that_does_not_match_the_version_fails() {
    for tag in ["v999.0.0", env!("CARGO_PKG_VERSION"), "vx"] {
        let out = script(&[tag]);
        assert!(!out.status.success(), "{tag}: {out:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("does not match"), "{tag}: {stderr}");
    }
}

#[test]
fn gna_version_gives_the_version_of_cargo_toml() {
    let out = Command::new(env!("CARGO_BIN_EXE_gna"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(stdout(&out), format!("gna {}", env!("CARGO_PKG_VERSION")));
}
