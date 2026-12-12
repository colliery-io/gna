use std::process::Command;

fn gna(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_gna"))
        .args(args)
        .output()
        .expect("run gna")
}

#[test]
fn help_lists_the_commands() {
    let out = gna(&["--help"]);
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("generate"), "{stdout}");
    assert!(stdout.contains("ir"), "{stdout}");
}

#[test]
fn stubs_fail_with_a_message() {
    for args in [
        &["ir", "doc.yaml"][..],
        &["generate", "doc.yaml", "--lang", "rust", "--out", "out"][..],
    ] {
        let out = gna(args);
        assert!(!out.status.success(), "{args:?}");
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(stderr.contains("not implemented"), "{stderr}");
    }
}
