"""The WebSocket client of the Gná Python runtime.

A `Client` holds one WebSocket connection and keeps it up: it reconnects
with exponential backoff and jitter, checks the connection with a
heartbeat, and sends auth on each handshake.

Behaviour shared with the Rust and TypeScript runtimes (GNA-A-0003):

- while the client reconnects, sends wait in a buffer (100 messages by
  default) and go out in order after it reconnects; a full buffer fails the
  send with `BufferFullError`;
- the client stops reconnecting when it is closed, when the server refuses a
  handshake with an HTTP 4xx status, or after the attempt limit;
- the first connect does not retry: a bad URL or bad auth fails at once.

Options amend these rules, with the defaults above kept (GNA-A-0004): close
codes that stop the client, a refusal limit, a retry of the first connect.
websockets follows handshake redirects itself.
"""

from __future__ import annotations

import asyncio
import base64
import copy
import enum
import json
import logging
import random
import urllib.parse
import uuid
from collections import deque
from dataclasses import dataclass, field, replace
import inspect
from typing import Any, Awaitable, Callable, Union

from websockets.asyncio.client import ClientConnection
from websockets.asyncio.client import connect as ws_connect
from websockets.exceptions import ConnectionClosed, InvalidStatus
from websockets.typing import Subprotocol


_log = logging.getLogger("gna_runtime")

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


class GnaError(Exception):
    """An error of the Gná runtime."""


class ConnectError(GnaError):
    """The connection could not open."""


class RefusedError(GnaError):
    """The server refused the handshake with an HTTP 4xx status."""

    def __init__(self, status: int) -> None:
        super().__init__(f"the server refused the handshake: HTTP {status}")
        self.status = status


class BufferFullError(GnaError):
    """The send buffer is full while the client reconnects."""


class ClosedError(GnaError):
    """The client is closed."""


class DecodeError(GnaError):
    """A message from the server did not decode."""


class EncodeError(GnaError):
    """A message did not encode."""


class ClosedByServerError(GnaError):
    """The server closed with a code of `Config.stop_on_close`."""

    def __init__(self, code: int, reason: str) -> None:
        super().__init__(f"the server closed the connection with code {code}: {reason}")
        self.code = code
        self.reason = reason


class AuthStopError(GnaError):
    """Raise it in an auth hook to stop the client, for example when the key
    is revoked. `connect` or `recv` raises it. Any other exception from the
    hook fails only the attempt."""


class ReadError(GnaError):
    """A read failed for a reason other than a lost connection, such as a
    protocol error of the server. The client reconnects after it
    (GNA-T-0052)."""


class MessageTooLargeError(GnaError):
    """A message was larger than `Config.max_message_bytes`. It stops the
    client: a reconnect would get the same message again (GNA-T-0051)."""


class RequestTimeoutError(GnaError):
    """No reply came within the request's timeout (GNA-T-0083)."""


class ConnectionLostError(GnaError):
    """The connection dropped after the request went out, so its reply is lost.
    The client reconnects; it does not send the request again."""


class DuplicateIdError(GnaError):
    """A request with this correlation ID is already waiting."""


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


class GaveUpError(GnaError):
    """The client stopped after the attempt limit."""

    def __init__(self, attempts: int) -> None:
        super().__init__(f"the client stopped after {attempts} failed attempts")
        self.attempts = attempts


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


_END = object()


def _frame(text: str, binary: bool) -> str | bytes:
    """The data of a frame: bytes go in a binary frame, str in a text frame."""
    return text.encode() if binary else text


class Client:
    """A connection that sends and receives JSON messages.

    Use `await Client.connect(config)`, or `async with await Client.connect(config)`.
    """

    def __init__(self, config: Config) -> None:
        self._config = config
        # JSON text, whether it goes in a binary frame, and the correlation ID
        # of a request.
        self._outbox: deque[tuple[str, bool, str | None]] = deque()
        # Requests that wait for their reply, by the ID as JSON (GNA-T-0083).
        self._waiting: dict[str, _Waiting] = {}
        # IDs (and reply pointers) of requests that timed out or were
        # cancelled, to count a late reply.
        self._expired: deque[tuple[str, str]] = deque(maxlen=256)
        self._counter = 0
        self._late_replies = 0
        # In-order requests, oldest first (GNA-T-0088).
        self._fifo: deque[_FifoWaiting] = deque()
        self._inbound: asyncio.Queue[object] = asyncio.Queue()
        self._dropped_outbound = 0
        self._dropped_inbound = 0
        self._full_reconnect = False
        self._undecodable = 0
        self._wake = asyncio.Event()
        self._shutdown = asyncio.Event()
        self._connected = False
        self._closed = False
        self._state = State.CONNECTING
        self._task: asyncio.Task[None] | None = None
        self._handshake: Handshake | None = None
        self._last_close: Close | None = None
        self._first: asyncio.Future[None] | None = None
        self._random = random.Random()

    @classmethod
    async def connect(cls, config: Config) -> Client:
        """Open the connection. Raises when the first connection fails."""
        client = cls(config)
        first: asyncio.Future[None] = asyncio.get_running_loop().create_future()
        client._task = asyncio.create_task(client._run(first))
        await first
        return client

    async def __aenter__(self) -> Client:
        return self

    async def __aexit__(self, *exc: object) -> None:
        await self.close()

    @property
    def state(self) -> State:
        return self._state

    @property
    def last_close(self) -> Close | None:
        """The last close frame from the server, with its code."""
        return self._last_close

    @property
    def handshake(self) -> Handshake | None:
        """What the server answered to the current connection's handshake."""
        return self._handshake

    async def send(self, message: Any, *, binary: bool = False) -> None:
        """Queue a JSON value. It goes out at once when the client is
        connected, or after it reconnects (GNA-A-0003). With `binary`, the
        JSON goes in a binary frame, for a server that reads binary frames."""
        if self._closed:
            raise ClosedError("the client is closed")
        try:
            text = json.dumps(message)
        except (TypeError, ValueError) as e:
            raise EncodeError(str(e)) from e
        self._enqueue(text, binary, None)

    def _enqueue(self, text: str, binary: bool, key: str | None) -> None:
        limit = self._config.open_queue_limit if self._connected else self._config.send_buffer
        if limit is not None and len(self._outbox) >= limit:
            raise BufferFullError("the send buffer is full")
        self._outbox.append((text, binary, key))
        self._wake.set()

    async def request(
        self, message: Any, correlation: Correlation, *, timeout: float | None = None
    ) -> Any:
        """Send a request and wait for its reply (GNA-T-0083, GNA-A-0005). The correlation ID
        goes at `correlation.request` in the message: the caller's value when it
        is there and not None, else one the client makes. The reply is the
        inbound value with the same ID at `correlation.reply`; it goes only here,
        not to `recv`. `timeout` (seconds) defaults to `Config.request_timeout`.
        Raises `RequestTimeoutError`; `ConnectionLostError` when the connection
        dropped after the request went out (one still queued goes out after the
        reconnect); `ClosedError` when the client closes. Cancelling the call
        stops the wait."""
        if self._closed:
            raise ClosedError("the client is closed")
        message = copy.deepcopy(message)
        ident = _pointer_get(message, correlation.request)
        if ident is None:
            ident = self._next_id(correlation.string_id)
            _pointer_set(message, correlation.request, ident)
        key = json.dumps(ident)
        if key in self._waiting:
            raise DuplicateIdError(f"a request with correlation ID {key} is already waiting")
        try:
            text = json.dumps(message)
        except (TypeError, ValueError) as e:
            raise EncodeError(str(e)) from e
        future: asyncio.Future[Any] = asyncio.get_running_loop().create_future()
        waiting = _Waiting(correlation.reply, future)
        self._waiting[key] = waiting
        try:
            self._enqueue(text, False, key)
            limit = self._config.request_timeout if timeout is None else timeout
            try:
                return await asyncio.wait_for(future, limit)
            except asyncio.TimeoutError:
                raise RequestTimeoutError(f"no reply within {limit} s") from None
        finally:
            if self._waiting.get(key) is waiting:
                del self._waiting[key]
                self._expired.append((key, correlation.reply))

    async def request_in_order(
        self, message: Any, replies: InOrder, *, timeout: float | None = None
    ) -> Any:
        """Send a request whose reply comes in order, with no correlation ID
        (GNA-T-0088): the next inbound value that `replies` matches answers the
        oldest waiting request. A request that timed out keeps its place, so
        its late reply goes to `recv`. Timeouts, reconnects and close work as
        for `request`."""
        if self._closed:
            raise ClosedError("the client is closed")
        try:
            text = json.dumps(message)
        except (TypeError, ValueError) as e:
            raise EncodeError(str(e)) from e
        self._counter += 1
        future: asyncio.Future[Any] = asyncio.get_running_loop().create_future()
        entry = _FifoWaiting(self._counter, replies, future)
        key = f"{_FIFO_KEY}{entry.ident}"
        self._fifo.append(entry)
        try:
            self._enqueue(text, False, key)
        except GnaError:
            self._fifo.remove(entry)
            raise
        limit = self._config.request_timeout if timeout is None else timeout
        try:
            return await asyncio.wait_for(future, limit)
        except asyncio.TimeoutError:
            raise RequestTimeoutError(f"no reply within {limit} s") from None
        finally:
            if entry in self._fifo:
                if entry.sent:
                    entry.future = None
                else:
                    self._fifo.remove(entry)
                    self._outbox = deque(o for o in self._outbox if o[2] != key)

    def _next_id(self, string_id: bool) -> Any:
        self._counter += 1
        return str(uuid.uuid4()) if string_id else self._counter

    def _take_reply(self, value: Any) -> bool:
        """Give an inbound value to its request, when it is a reply. A late reply
        is counted and goes on to `recv`."""
        if not self._waiting and not self._expired and not self._fifo:
            return False
        # In order (GNA-T-0088): a value of a reply type answers the oldest
        # request.
        if self._fifo:
            front = self._fifo[0]
            tag = front.replies.tag
            if tag is None or (isinstance(value, dict) and value.get(tag) in front.replies.values):
                self._fifo.popleft()
                if front.future is None:
                    self._late_replies += 1
                    return False
                if not front.future.done():
                    front.future.set_result(value)
                return True
        for pointer in {w.reply for w in self._waiting.values()}:
            ident = _pointer_get(value, pointer)
            if ident is None:
                continue
            key = json.dumps(ident)
            waiting = self._waiting.get(key)
            if waiting is not None and waiting.reply == pointer:
                del self._waiting[key]
                if not waiting.future.done():
                    waiting.future.set_result(value)
                return True
        for entry in self._expired:
            key, pointer = entry
            ident = _pointer_get(value, pointer)
            if ident is not None and json.dumps(ident) == key:
                self._expired.remove(entry)
                self._late_replies += 1
                break
        return False

    def _fail_requests(self, error: GnaError, sent_only: bool = False) -> None:
        """Fail the waiting requests (only those that went out, with
        `sent_only`)."""
        for key, waiting in list(self._waiting.items()):
            if sent_only and not waiting.sent:
                continue
            del self._waiting[key]
            if not waiting.future.done():
                waiting.future.set_exception(error)
        for entry in list(self._fifo):
            if sent_only and not entry.sent:
                continue
            self._fifo.remove(entry)
            if entry.future is not None and not entry.future.done():
                entry.future.set_exception(error)

    async def try_send(self, message: Any, *, binary: bool = False) -> bool:
        """Send only when connected. False when not connected: the caller can
        send the message another way."""
        if not self._connected:
            return False
        await self.send(message, binary=binary)
        return True

    @property
    def dropped(self) -> Dropped:
        """Messages dropped: outbound with `replay` off, inbound with
        `drop_inbound_when_full`, undecodable with `skip_undecodable`."""
        return Dropped(
            outbound=self._dropped_outbound,
            inbound=self._dropped_inbound,
            undecodable=self._undecodable,
            late_replies=self._late_replies,
        )

    def skip_undecodable(self) -> bool:
        """For a typed client: a message did not decode. With
        `Config.skip_undecodable`, count it and give True (skip it); else
        give False (raise the error)."""
        if not self._config.skip_undecodable:
            return False
        self._undecodable += 1
        return True

    async def recv(self) -> Any:
        """The next JSON value. Raises `ClosedError` when the client stopped,
        or the error that stopped it."""
        item = await self._inbound.get()
        if item is _END:
            self._inbound.put_nowait(_END)
            raise ClosedError("the client is closed")
        if isinstance(item, GnaError):
            raise item
        return item

    def __aiter__(self) -> Client:
        return self

    async def __anext__(self) -> Any:
        try:
            return await self.recv()
        except ClosedError:
            raise StopAsyncIteration from None

    async def close(self) -> None:
        """Close the connection. It does not reconnect."""
        self._closed = True
        self._shutdown.set()
        self._fail_requests(ClosedError("the client is closed"))
        if self._task is not None:
            await self._task

    def _limit(self) -> int:
        """The largest message to accept, in bytes."""
        limit = self._config.max_message_bytes
        return DEFAULT_MAX_MESSAGE_BYTES if limit is None else max(limit, 1)

    def _set(self, state: State) -> None:
        self._state = state

    def _url(self, query: dict[str, str]) -> str:
        url = self._config.url
        if query:
            sep = "&" if "?" in url else "?"
            url += sep + urllib.parse.urlencode(query, quote_via=urllib.parse.quote)
        return url

    async def _open(self) -> ClientConnection:
        hb = self._config.heartbeat
        auth = Auth()
        if self._config.auth is not None:
            try:
                got = self._config.auth()
                auth = await got if inspect.isawaitable(got) else got
            except AuthStopError:
                raise
            except Exception as e:
                raise ConnectError(f"the auth hook failed: {e}") from e
        protocols = [*self._config.protocols, *auth.protocols]
        try:
            return await ws_connect(
                self._url({**self._config.query, **auth.query}),
                additional_headers={**self._config.headers, **auth.headers},
                subprotocols=[Subprotocol(p) for p in protocols] or None,
                ping_interval=hb.interval if hb else None,
                ping_timeout=hb.timeout if hb else None,
                # A dead server sends no close frame: do not wait long for it.
                # websockets uses this after a heartbeat timeout too, so it is
                # no longer than the heartbeat's timeout.
                close_timeout=min(self._config.close_timeout, hb.timeout) if hb else self._config.close_timeout,
                max_size=self._limit(),
                open_timeout=10,
            )
        except InvalidStatus as e:
            status = e.response.status_code
            if 400 <= status < 500:
                raise RefusedError(status) from e
            raise ConnectError(str(e)) from e
        except Exception as e:
            raise ConnectError(str(e)) from e

    async def _run(self, first: asyncio.Future[None]) -> None:
        self._first = first
        attempt = 0
        refusals = 0
        while True:
            try:
                ws = await self._open()
            except (RefusedError, ConnectError, AuthStopError) as e:
                refused = isinstance(e, RefusedError)
                refusals = refusals + 1 if refused else 0
                stop = (refused and refusals >= max(self._config.max_refusals, 1)) or isinstance(
                    e, AuthStopError
                )
                if stop or (not first.done() and not self._config.retry_first_connect):
                    self._finish(e)
                    return
                attempt += 1
                if not await self._wait(attempt):
                    return
                continue
            attempt = 0
            refusals = 0
            response = ws.response
            self._handshake = Handshake(
                headers={k.lower(): v for k, v in response.headers.raw_items()} if response else {},
                protocol=ws.subprotocol,
            )
            opening: list[str] = []
            if self._config.on_open is not None:
                messages = self._config.on_open(self._handshake)
                if inspect.isawaitable(messages):
                    messages = await messages
                opening = [json.dumps(m) for m in messages]
            if not self._config.replay and first.done():
                # No message crosses a reconnect: drop and count what waited.
                self._dropped_outbound += len(self._outbox)
                self._outbox.clear()
                # The requests among them are lost too.
                self._fail_requests(ConnectionLostError("the request did not cross the reconnect"))
            self._connected = True
            self._set(State.OPEN)
            if not first.done():
                first.set_result(None)
            await self._session(ws, opening)
            self._connected = False
            # The reply to a request that went out is lost with the connection
            # (GNA-T-0083); one still queued goes out after the reconnect.
            self._fail_requests(
                ConnectionLostError("the connection dropped after the request went out"),
                sent_only=True,
            )
            rcvd = ws.protocol.close_rcvd
            if rcvd is not None:
                self._last_close = Close(code=rcvd.code, reason=rcvd.reason)
            if self._closed:
                self._set(State.CLOSED)
                self._inbound.put_nowait(_END)
                return
            sent = ws.protocol.close_sent
            if sent is not None and sent.code == 1009:
                # websockets closed with 1009: a message was over max_size.
                self._finish(MessageTooLargeError(
                    f"a message is larger than max_message_bytes "
                    f"({self._limit()}); raise the limit"
                ))
                return
            # Each end of a session logs its cause (GNA-T-0052).
            if rcvd is not None:
                _log.info("the server closed the connection: code %s %s", rcvd.code, rcvd.reason)
            elif self._full_reconnect:
                _log.info("the connection ended: the receiver is full")
            elif sent is not None and sent.code == 1011:
                _log.info("the connection ended: no answer to the heartbeat")
            elif sent is not None:
                detail = f"close code {sent.code}: {sent.reason}"
                _log.warning("the connection ended: a read failed: %s", detail)
                # The caller gets the error; the client reconnects.
                self._inbound.put_nowait(ReadError(f"a read failed ({detail}); the client reconnects"))
            else:
                _log.info("the connection ended: the connection dropped")
            self._full_reconnect = False
            if rcvd is not None and rcvd.code in self._config.end_on_close:
                # A clean end: `recv` raises ClosedError, iteration stops.
                self._closed = True
                self._set(State.CLOSED)
                self._inbound.put_nowait(_END)
                return
            if rcvd is not None and rcvd.code in self._config.stop_on_close:
                self._finish(ClosedByServerError(rcvd.code, rcvd.reason))
                return
            attempt += 1
            if not await self._wait(attempt):
                return

    async def _wait(self, attempt: int) -> bool:
        """Wait before reconnect attempt `attempt`. False when the client stops."""
        limit = self._config.max_attempts
        if limit is not None and attempt > limit:
            self._finish(GaveUpError(limit))
            return False
        self._set(State.RECONNECTING)
        delay = self._config.backoff.delay(attempt, self._random.random())
        try:
            await asyncio.wait_for(self._shutdown.wait(), timeout=delay)
        except asyncio.TimeoutError:
            pass
        # With `reconnect_when_inbound_full`, wait for room before reconnecting.
        while (
            self._config.reconnect_when_inbound_full
            and not self._closed
            and self._inbound.qsize() >= self._config.inbound_capacity
        ):
            try:
                await asyncio.wait_for(self._shutdown.wait(), timeout=0.05)
            except asyncio.TimeoutError:
                pass
        if self._closed:
            self._set(State.CLOSED)
            if self._first is not None and not self._first.done():
                self._first.set_exception(ClosedError("the client is closed"))
            self._inbound.put_nowait(_END)
            return False
        self._set(State.CONNECTING)
        return True

    def _finish(self, error: GnaError) -> None:
        """Stop with an error: `connect` raises it while the first connection is
        not made yet, else `recv` does."""
        self._closed = True
        self._set(State.CLOSED)
        self._fail_requests(ClosedError("the client stopped"))
        if self._first is not None and not self._first.done():
            self._first.set_exception(error)
        else:
            self._inbound.put_nowait(error)
        self._inbound.put_nowait(_END)

    async def _session(self, ws: ClientConnection, opening: list[str]) -> None:
        """One open connection, until it ends. The on-open messages go first."""
        try:
            for text in opening:
                await ws.send(text)
        except ConnectionClosed:
            return
        reader = asyncio.create_task(self._read(ws))
        shutdown = asyncio.create_task(self._shutdown.wait())
        try:
            while True:
                # Send what waits, in order.
                while self._outbox:
                    text, binary, key = self._outbox[0]
                    try:
                        await ws.send(_frame(text, binary))
                    except ConnectionClosed:
                        return
                    self._outbox.popleft()
                    if key is not None and key in self._waiting:
                        self._waiting[key].sent = True
                    elif key is not None and key.startswith(_FIFO_KEY):
                        for entry in self._fifo:
                            if f"{_FIFO_KEY}{entry.ident}" == key:
                                entry.sent = True
                self._wake.clear()
                if self._outbox:
                    continue
                wake = asyncio.create_task(self._wake.wait())
                done, _ = await asyncio.wait(
                    {wake, shutdown, reader}, return_when=asyncio.FIRST_COMPLETED
                )
                wake.cancel()
                if shutdown in done:
                    # Send what waits before the close frame.
                    try:
                        while self._outbox:
                            text, binary, _ = self._outbox.popleft()
                            await ws.send(_frame(text, binary))
                    except ConnectionClosed:
                        return
                    await ws.close()
                    return
                if reader in done:
                    return
        finally:
            shutdown.cancel()
            reader.cancel()

    async def _read(self, ws: ClientConnection) -> None:
        try:
            async for data in ws:
                try:
                    item: object = json.loads(data)
                except ValueError as e:
                    if self.skip_undecodable():
                        continue
                    item = DecodeError(str(e))
                else:
                    if self._take_reply(item):
                        continue
                full = self._inbound.qsize() >= self._config.inbound_capacity
                if full and self._config.reconnect_when_inbound_full:
                    # Keep this message, then close; the server sends again
                    # what was not acked.
                    self._inbound.put_nowait(item)
                    self._full_reconnect = True
                    # Abort, not close: frames still in flight would hold up
                    # a close handshake.
                    ws.transport.abort()
                    return
                if full and self._config.drop_inbound_when_full:
                    self._dropped_inbound += 1
                    continue
                self._inbound.put_nowait(item)
        except ConnectionClosed:
            pass
