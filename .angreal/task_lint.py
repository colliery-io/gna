import subprocess
import sys

import angreal


@angreal.command(name="lint", about="Run the format check and clippy")
def task_lint():
    """Run cargo fmt --check and clippy with warnings denied."""
    fmt = subprocess.run(["cargo", "fmt", "--all", "--check"])
    if fmt.returncode != 0:
        print("Formatting issues found. Run 'cargo fmt --all' to fix.")
        sys.exit(fmt.returncode)
    clippy = subprocess.run(
        ["cargo", "clippy", "--workspace", "--all-targets", "--", "-D", "warnings"]
    )
    sys.exit(clippy.returncode)
