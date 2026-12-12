import os
import shutil
import subprocess
import sys

import angreal

ROOT = os.path.dirname(angreal.get_root())


def _uv():
    found = shutil.which("uv")
    return found or os.path.expanduser("~/.local/bin/uv")


def _npm():
    found = shutil.which("npm")
    return found or os.path.expanduser("~/.local/node/bin/npm")


def _run(cmd, cwd=ROOT):
    print("+", " ".join(cmd), flush=True)
    result = subprocess.run(cmd, cwd=cwd)
    if result.returncode != 0:
        sys.exit(result.returncode)


@angreal.command(name="test", about="Run the test suite: Rust, then the Python and TypeScript runtimes")
def task_test():
    """Run the cargo tests, then the tests of the Python and TypeScript runtimes."""
    _run(["cargo", "test", "--workspace"])
    _run(["cargo", "build", "-p", "gna-mock"])
    python = os.path.join(ROOT, "runtimes", "python")
    _run([_uv(), "run", "--quiet", "--group", "dev", "pytest", "-q", "tests"], cwd=python)
    _run(
        [_uv(), "run", "--quiet", "--group", "dev", "--with", "ty==1.4.0", "ty", "check", "src", "tests"],
        cwd=python,
    )
    typescript = os.path.join(ROOT, "runtimes", "typescript")
    _run([_npm(), "ci", "--silent", "--no-audit", "--no-fund"], cwd=typescript)
    _run([_npm(), "test", "--silent"], cwd=typescript)
