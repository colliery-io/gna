"""Run the `gna-mock` binary for a test, and read its events."""

from __future__ import annotations

import json
import os
import subprocess
import tempfile
import threading
import time
from pathlib import Path
from typing import Any, Callable

ROOT = Path(__file__).resolve().parents[3]
CHAT = ROOT / "corpus" / "asyncapi-rust" / "chat_api.json"


def mock_binary() -> str:
    return os.environ.get("GNA_MOCK", str(ROOT / "target" / "debug" / "gna-mock"))


class Mock:
    def __init__(self, script: dict[str, Any] | None = None, document: Path = CHAT) -> None:
        self._script = tempfile.NamedTemporaryFile("w", suffix=".json", delete=False)
        json.dump(script or {}, self._script)
        self._script.close()
        self._process = subprocess.Popen(
            [mock_binary(), str(document), "--script", self._script.name],
            stdout=subprocess.PIPE,
            text=True,
        )
        assert self._process.stdout is not None
        first = self._process.stdout.readline().strip()
        assert first.startswith("listening "), first
        self.url = first.removeprefix("listening ")
        self.events: list[dict[str, Any]] = []
        self._thread = threading.Thread(target=self._read, daemon=True)
        self._thread.start()

    def _read(self) -> None:
        assert self._process.stdout is not None
        for line in self._process.stdout:
            self.events.append(json.loads(line))

    def channel_url(self, path: str = "ws/chat") -> str:
        return f"{self.url}/{path}"

    def wait_for(self, done: Callable[[list[dict[str, Any]]], bool], timeout: float = 5.0) -> bool:
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if done(self.events):
                return True
            time.sleep(0.01)
        return done(self.events)

    def stop(self) -> None:
        self._process.kill()
        self._process.wait()
        os.unlink(self._script.name)

    def __enter__(self) -> Mock:
        return self

    def __exit__(self, *exc: object) -> None:
        self.stop()


def connections(events: list[dict[str, Any]]) -> int:
    return sum(1 for e in events if e["event"] == "connected")
