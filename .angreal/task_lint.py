import os
import shutil
import subprocess
import sys

import angreal

ROOT = os.path.dirname(angreal.get_root())

# The limit of a function: cyclomatic complexity and length in lines
# (GNA-T-0105). The exceptions, each with its reason, are in
# complexity-exceptions.txt. The version is pinned: the counts of lizard for
# Rust are approximate and can move between versions.
LIZARD = "lizard@1.26.1"
MAX_COMPLEXITY = "15"
MAX_LINES = "100"
# Our code. Not gna-asyncapi (vendored), and not tests.
SOURCES = [
    "crates/gna/src",
    "crates/gna-ir/src",
    "crates/gna-codegen/src",
    "crates/gna-mock/src",
    "crates/gna-runtime/src",
    "runtimes/python/src",
    "runtimes/typescript/src",
]


def _uv():
    found = shutil.which("uv")
    return found or os.path.expanduser("~/.local/bin/uv")


def _complexity():
    return subprocess.run(
        [
            _uv(), "tool", "run", LIZARD, *SOURCES,
            "-l", "rust", "-l", "python", "-l", "typescript",
            "-C", MAX_COMPLEXITY, "-L", MAX_LINES,
            "-W", "complexity-exceptions.txt",
            "--warnings_only",
        ],
        cwd=ROOT,
    )


@angreal.command(name="lint", about="Run the format check, clippy and the complexity check")
def task_lint():
    """Run cargo fmt --check, clippy with warnings denied, and the complexity check."""
    fmt = subprocess.run(["cargo", "fmt", "--all", "--check"])
    if fmt.returncode != 0:
        print("Formatting issues found. Run 'cargo fmt --all' to fix.")
        sys.exit(fmt.returncode)
    clippy = subprocess.run(
        ["cargo", "clippy", "--workspace", "--all-targets", "--", "-D", "warnings"]
    )
    if clippy.returncode != 0:
        sys.exit(clippy.returncode)
    complexity = _complexity()
    if complexity.returncode != 0:
        print(
            f"A function is above complexity {MAX_COMPLEXITY} or {MAX_LINES} lines. "
            "Split it, or add it to complexity-exceptions.txt with a reason."
        )
    sys.exit(complexity.returncode)
