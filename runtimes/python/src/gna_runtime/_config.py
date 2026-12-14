"""The configuration of a client, and the values it reports."""

from __future__ import annotations

import base64
import enum
from dataclasses import dataclass, field, replace
from typing import Any, Awaitable, Callable, Union

DEFAULT_MAX_MESSAGE_BYTES = 64 << 20
"""The default of `Config.max_message_bytes`: 64 MiB."""


def ws_base(server: str) -> str:
    """A WebSocket base URL from a server URL: `https://` becomes `wss://` and
    `http://` becomes `ws://`; other URLs stay as they are. The generated
    clients build their URLs with it, so a REST base URL works too
    (GNA-T-0062)."""
    if server.startswith("https://"):
        return "wss://" + server[len("https://"):]
    if server.startswith("http://"):
        return "ws://" + server[len("http://"):]
    return server


@dataclass(frozen=True)
class Backoff:
    """The wait before a reconnect attempt, in seconds:
    `initial * factor ** (attempt - 1)`, at most `max`, times a random value
    from 0.5 to 1."""

    initial: float = 0.25
    max: float = 30.0
    factor: float = 2.0

    def delay(self, attempt: int, rnd: float) -> float:
        base = self.initial * self.factor ** max(attempt - 1, 0)
        return min(base, self.max) * (0.5 + 0.5 * min(max(rnd, 0.0), 1.0))


@dataclass(frozen=True)
class Heartbeat:
    """The client sends a ping each `interval` seconds. With no pong within
    `timeout` seconds, the connection is dead."""

    interval: float = 15.0
    timeout: float = 10.0


@dataclass(frozen=True)
class Handshake:
    """What the server answered to a handshake."""

    headers: dict[str, str]
    """The headers of the upgrade answer, names in lower case."""
    protocol: str | None
    """The subprotocol that the server chose."""

    def header(self, name: str) -> str | None:
        return self.headers.get(name.lower())


@dataclass(frozen=True)
class Close:
    """A close frame from the server."""

    code: int
    reason: str


@dataclass(frozen=True)
class Auth:
    """Auth for one handshake. It adds to the headers, query and subprotocols
    of the config."""

    headers: dict[str, str] = field(default_factory=dict)
    query: dict[str, str] = field(default_factory=dict)
    protocols: list[str] = field(default_factory=list)


AuthHook = Callable[[], Union[Auth, Awaitable[Auth]]]
"""A hook that runs before each handshake, the first and each reconnect, such
as one that mints a single-use ticket. It can be async; an exception fails
the attempt, and `AuthStopError` stops the client."""

OnOpen = Callable[[Handshake], Union[list[Any], Awaitable[list[Any]]]]
"""A hook that runs after each handshake and gives the messages to send
first, such as a `hello`. It can be async."""


@dataclass(frozen=True)
class Config:
    """How to connect."""

    url: str
    headers: dict[str, str] = field(default_factory=dict)
    """Headers of each handshake, for example `Authorization`."""
    query: dict[str, str] = field(default_factory=dict)
    """Query parameters added to the URL of each handshake."""
    backoff: Backoff = field(default_factory=Backoff)
    heartbeat: Heartbeat | None = field(default_factory=Heartbeat)
    """`None` turns the heartbeat off."""
    send_buffer: int = 100
    """The most messages that wait while the client reconnects."""
    max_attempts: int | None = None
    """Stop after this many failed reconnect attempts in a row."""
    protocols: list[str] = field(default_factory=list)
    """Subprotocols of each handshake."""
    on_open: OnOpen | None = None
    """Messages to send first on each connection, before those that wait."""
    auth: AuthHook | None = None
    """A hook that gives auth for each handshake."""
    stop_on_close: frozenset[int] = frozenset()
    """Close codes from the server that stop the client (no reconnect)."""
    end_on_close: frozenset[int] = frozenset()
    """Close codes from the server that end the client with no error: the
    iteration stops, as for a stream that ends on purpose (GNA-T-0053). A code
    here wins over `stop_on_close`."""
    max_refusals: int = 1
    """Stop after this many refused handshakes (HTTP 4xx) in a row (GNA-A-0003)."""
    retry_first_connect: bool = False
    """Retry the first connect too, like a reconnect (off by default, GNA-A-0003)."""
    replay: bool = True
    """Send what waits across a reconnect (GNA-A-0003). Off: no message crosses a
    reconnect; what waited is dropped and counted."""
    open_queue_limit: int | None = None
    """The most messages that wait while connected. No limit by default."""
    drop_inbound_when_full: bool = False
    """Keep at most `inbound_capacity` unread messages, and drop and count the
    rest. Off by default: unread messages are kept."""
    inbound_capacity: int = 256
    """The most unread messages for `drop_inbound_when_full` and
    `reconnect_when_inbound_full`."""
    reconnect_when_inbound_full: bool = False
    """Close and reconnect when `inbound_capacity` messages wait unread, so the
    server sends again what was not acked and nothing unread is dropped. The
    reconnect waits until there is room again."""
    skip_undecodable: bool = False
    """Skip a message that does not decode, and count it in
    `Dropped.undecodable`. Off by default: `recv` raises `DecodeError`."""
    close_timeout: float = 5.0
    """How long `close` waits for the server's close frame, in seconds
    (GNA-T-0054)."""
    max_message_bytes: int | None = None
    """The largest message to accept, in bytes. `None`: the document's value,
    else `DEFAULT_MAX_MESSAGE_BYTES` (64 MiB). A value set here wins over the
    document's (GNA-T-0067). A larger message stops the client with
    `MessageTooLargeError`."""
    request_timeout: float = 30.0
    """How long a request waits for its reply, in seconds. A call can give its
    own (GNA-T-0083)."""

    def bearer(self, token: str) -> Config:
        """A copy with `Authorization: Bearer <token>` on each handshake."""
        return replace(self, headers={**self.headers, "Authorization": f"Bearer {token}"})

    def basic(self, user: str, password: str) -> Config:
        """A copy with `Authorization: Basic <user:password>` on each handshake."""
        value = base64.b64encode(f"{user}:{password}".encode()).decode()
        return replace(self, headers={**self.headers, "Authorization": f"Basic {value}"})


@dataclass(frozen=True)
class Dropped:
    """Counts of dropped messages."""

    outbound: int
    inbound: int
    undecodable: int = 0
    """Messages that did not decode, with `skip_undecodable`."""
    late_replies: int = 0
    """Replies that came after their request timed out or was cancelled. They
    go to `recv`."""


class State(enum.Enum):
    CONNECTING = "connecting"
    OPEN = "open"
    RECONNECTING = "reconnecting"
    CLOSED = "closed"
