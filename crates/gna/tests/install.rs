//! install.sh (GNA-T-0072), run against a local folder of release files
//! (`file://` URLs): a good install, a bad checksum, an OS with no binary.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const VERSION: &str = "9.8.7";

/// The release target of this machine, as install.sh names it.
fn target() -> String {
    let arch = std::env::consts::ARCH;
    match std::env::consts::OS {
        "macos" => format!("{arch}-apple-darwin"),
        "linux" => format!("{arch}-unknown-linux-musl"),
        os => panic!("no release target for {os}"),
    }
}

/// A folder like a GitHub releases URL, with the tarball of this machine
/// (holding the gna of this build) and SHA256SUMS.
fn releases(name: &str, sums: Option<&str>) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&root);
    let stage = root.join("stage");
    let download = root.join(format!("releases/download/v{VERSION}"));
    std::fs::create_dir_all(&stage).unwrap();
    std::fs::create_dir_all(&download).unwrap();
    std::fs::copy(env!("CARGO_BIN_EXE_gna"), stage.join("gna")).unwrap();
    let file = format!("gna-{VERSION}-{}.tar.gz", target());
    run(Command::new("tar")
        .arg("-czf")
        .arg(download.join(&file))
        .arg("-C")
        .arg(&stage)
        .arg("gna"));
    let sums = match sums {
        Some(s) => s.to_owned(),
        None => {
            let out = run(Command::new("shasum")
                .args(["-a", "256", &file])
                .current_dir(&download));
            String::from_utf8_lossy(&out.stdout).into_owned()
        }
    };
    std::fs::write(download.join("SHA256SUMS"), sums).unwrap();
    root
}

fn run(cmd: &mut Command) -> Output {
    let out = cmd.output().unwrap();
    assert!(out.status.success(), "{cmd:?}: {out:?}");
    out
}

fn install(root: &Path, path: Option<&str>) -> Output {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../install.sh");
    let mut cmd = Command::new("sh");
    cmd.arg(script)
        .args(["--version", VERSION, "--dir"])
        .arg(root.join("bin"))
        .env(
            "GNA_RELEASES_URL",
            format!("file://{}", root.join("releases").display()),
        );
    if let Some(path) = path {
        cmd.env("PATH", path);
    }
    cmd.output().unwrap()
}

#[test]
fn the_script_installs_gna_from_a_release() {
    let root = releases("install-good", None);
    let out = install(&root, None);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{out:?}");
    assert!(stdout.contains("is not on your PATH"), "{stdout}");
    let version = run(Command::new(root.join("bin/gna")).arg("--version"));
    assert_eq!(
        String::from_utf8_lossy(&version.stdout).trim(),
        format!("gna {}", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn the_script_refuses_a_bad_checksum() {
    let file = format!("gna-{VERSION}-{}.tar.gz", target());
    let root = releases(
        "install-bad",
        Some(&format!("{}  {file}\n", "0".repeat(64))),
    );
    let out = install(&root, None);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{out:?}");
    assert!(stderr.contains("does not match SHA256SUMS"), "{stderr}");
    assert!(!root.join("bin/gna").exists());
}

#[test]
fn the_script_refuses_an_os_with_no_binary() {
    let root = releases("install-os", None);
    // A uname that says FreeBSD, first on PATH.
    let shim = root.join("shim");
    std::fs::create_dir_all(&shim).unwrap();
    std::fs::write(
        shim.join("uname"),
        "#!/bin/sh\ncase $1 in -s) echo FreeBSD ;; *) echo x86_64 ;; esac\n",
    )
    .unwrap();
    run(Command::new("chmod").arg("755").arg(shim.join("uname")));
    let path = format!(
        "{}:{}",
        shim.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let out = install(&root, Some(&path));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{out:?}");
    assert!(
        stderr.contains("no gna binary for the OS FreeBSD"),
        "{stderr}"
    );
}
