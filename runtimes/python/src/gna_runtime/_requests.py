"""Requests and their replies: how a reply is matched to its request
(GNA-A-0005)."""

from __future__ import annotations

import asyncio
from dataclasses import dataclass
from typing import Any


@dataclass(frozen=True)
class Correlation:
    """Where a request and its reply hold the correlation ID: JSON pointers,
    such as `/reqid` (GNA-T-0083)."""

    request: str
    reply: str
    string_id: bool = True
    """A string ID (a UUID) when the client makes one; else an integer."""


@dataclass(frozen=True)
class InOrder:
    """How an in-order reply is known: the value of its `tag` property is one of
    `values`. No tag: each inbound value is a reply (GNA-T-0088)."""

    tag: str | None
    values: tuple[Any, ...] = ()


_FIFO_KEY = "fifo#"
"""The key of an in-order request in the outbox. A JSON ID never starts so."""


class _FifoWaiting:
    """An in-order request. `future` is None once it timed out or was cancelled
    after it went out: it keeps its place for its late reply."""

    def __init__(self, ident: int, replies: InOrder, future: asyncio.Future[Any]) -> None:
        self.ident = ident
        self.replies = replies
        self.future: asyncio.Future[Any] | None = future
        self.sent = False


class _Waiting:
    """A request that waits for its reply."""

    def __init__(self, reply: str, future: asyncio.Future[Any]) -> None:
        self.reply = reply
        self.future = future
        self.sent = False
        """The request went out on the current connection."""


def _pointer_get(value: Any, pointer: str) -> Any:
    """The value at a JSON pointer, or None."""
    current = value
    for raw in pointer.split("/")[1:]:
        token = raw.replace("~1", "/").replace("~0", "~")
        if isinstance(current, dict) and token in current:
            current = current[token]
        elif isinstance(current, list) and token.isdigit() and int(token) < len(current):
            current = current[int(token)]
        else:
            return None
    return current


def _pointer_set(value: dict[str, Any], pointer: str, new: Any) -> None:
    """Set the value at a JSON pointer, making objects on the way."""
    tokens = [t.replace("~1", "/").replace("~0", "~") for t in pointer.split("/")[1:]]
    current: Any = value
    for token in tokens[:-1]:
        if not isinstance(current.get(token), dict):
            current[token] = {}
        current = current[token]
    current[tokens[-1]] = new
