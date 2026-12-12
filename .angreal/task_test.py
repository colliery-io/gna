import os
import shutil
import subprocess
import sys

import angreal

ROOT = os.path.dirname(angreal.get_root())


def _uv():
    found = shutil.which("uv")
    return found or os.path.expanduser("~/.local/bin/uv")


def _run(cmd, cwd=ROOT):
    print("+", " ".join(cmd), flush=True)
    result = subprocess.run(cmd, cwd=cwd)
    if result.returncode != 0:
        sys.exit(result.returncode)


@angreal.command(name="test", about="Run the test suite: Rust, then the Python runtime")
def task_test():
    """Run the cargo tests, then the tests and the type check of the Python runtime."""
    _run(["cargo", "test", "--workspace"])
    _run(["cargo", "build", "-p", "gna-mock"])
    python = os.path.join(ROOT, "runtimes", "python")
    _run([_uv(), "run", "--quiet", "--group", "dev", "pytest", "-q", "tests"], cwd=python)
    _run(
        [_uv(), "run", "--quiet", "--group", "dev", "--with", "ty==1.4.0", "ty", "check", "src", "tests"],
        cwd=python,
    )
