import subprocess
import sys

import angreal


@angreal.command(name="test", about="Run the test suite")
def task_test():
    """Run the cargo tests of the workspace."""
    result = subprocess.run(["cargo", "test", "--workspace"])
    sys.exit(result.returncode)
