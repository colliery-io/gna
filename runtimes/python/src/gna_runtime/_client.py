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
import copy
import inspect
import json
import logging
import random
import urllib.parse
import uuid
from collections import deque
from typing import Any

from websockets.asyncio.client import ClientConnection
from websockets.asyncio.client import connect as ws_connect
from websockets.exceptions import ConnectionClosed, InvalidStatus
from websockets.typing import Subprotocol

from ._config import (
    DEFAULT_MAX_MESSAGE_BYTES,
    Auth,
    Close,
    Config,
    Dropped,
    Handshake,
    State,
)
from ._errors import (
    AuthStopError,
    BufferFullError,
    ClosedError,
    ConnectError,
    ConnectionLostError,
    DecodeError,
    DuplicateIdError,
    EncodeError,
    GaveUpError,
    GnaError,
    ReadError,
    RefusedError,
    RequestTimeoutError,
)
from ._session import _Ended, _Next, _after_session
from ._requests import (
    _FIFO_KEY,
    Correlation,
    InOrder,
    _FifoWaiting,
    _pointer_get,
    _pointer_set,
    _Waiting,
)

_log = logging.getLogger("gna_runtime")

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
        in_order = self._take_in_order(value)
        if in_order is not None:
            return in_order
        if self._take_correlated(value):
            return True
        self._count_late(value)
        return False

    def _take_in_order(self, value: Any) -> bool | None:
        """In order (GNA-T-0088): a value of a reply type answers the oldest
        request. None when the value is not such a reply; False when its
        request no longer waits (a late reply)."""
        if not self._fifo:
            return None
        front = self._fifo[0]
        tag = front.replies.tag
        if tag is not None and not (isinstance(value, dict) and value.get(tag) in front.replies.values):
            return None
        self._fifo.popleft()
        if front.future is None:
            self._late_replies += 1
            return False
        if not front.future.done():
            front.future.set_result(value)
        return True

    def _take_correlated(self, value: Any) -> bool:
        """Give a value to the request that waits for its correlation ID."""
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
        return False

    def _count_late(self, value: Any) -> None:
        """Count the reply to a request that timed out or was cancelled."""
        for entry in self._expired:
            key, pointer = entry
            ident = _pointer_get(value, pointer)
            if ident is not None and json.dumps(ident) == key:
                self._expired.remove(entry)
                self._late_replies += 1
                return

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
                refusals = refusals + 1 if isinstance(e, RefusedError) else 0
                if self._connect_stops(e, refusals):
                    self._finish(e)
                    return
            else:
                attempt = 0
                refusals = 0
                opening = await self._opened(ws)
                await self._session(ws, opening)
                self._connected = False
                # The reply to a request that went out is lost with the
                # connection (GNA-T-0083); one still queued goes out after the
                # reconnect.
                self._fail_requests(
                    ConnectionLostError("the connection dropped after the request went out"),
                    sent_only=True,
                )
                ended = self._ended(ws)
                if ended.close is not None:
                    self._last_close = ended.close
                after = _after_session(ended, self._config, self._closed)
                if after is not _Next.CLOSED:
                    self._report(ended)
                if isinstance(after, GnaError):
                    self._finish(after)
                    return
                if after is not _Next.RECONNECT:
                    # Closed, or a clean end: `recv` raises ClosedError,
                    # iteration stops.
                    self._closed = True
                    self._set(State.CLOSED)
                    self._inbound.put_nowait(_END)
                    return
            attempt += 1
            if not await self._wait(attempt):
                return

    def _connect_stops(self, error: GnaError, refusals: int) -> bool:
        """Whether a failed connect stops the client (GNA-A-0003): the auth
        hook said stop, the server refused `max_refusals` handshakes in a row,
        or it is the first connect and `retry_first_connect` is off."""
        refused = isinstance(error, RefusedError)
        if refused and refusals >= max(self._config.max_refusals, 1):
            return True
        if isinstance(error, AuthStopError):
            return True
        first = self._first
        return first is not None and not first.done() and not self._config.retry_first_connect

    async def _opened(self, ws: ClientConnection) -> list[str]:
        """A connection opened: keep its handshake and set the `OPEN` state.
        Gives the messages of the on-open hook, as JSON text."""
        first = self._first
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
        if not self._config.replay and first is not None and first.done():
            # No message crosses a reconnect: drop and count what waited.
            self._dropped_outbound += len(self._outbox)
            self._outbox.clear()
            # The requests among them are lost too.
            self._fail_requests(ConnectionLostError("the request did not cross the reconnect"))
        self._connected = True
        self._set(State.OPEN)
        if first is not None and not first.done():
            first.set_result(None)
        return opening

    def _ended(self, ws: ClientConnection) -> _Ended:
        """How the session of `ws` ended, from its close frames."""
        full, self._full_reconnect = self._full_reconnect, False
        rcvd = ws.protocol.close_rcvd
        sent = ws.protocol.close_sent
        close = Close(code=rcvd.code, reason=rcvd.reason) if rcvd is not None else None
        if sent is not None and sent.code == 1009:
            # websockets closed with 1009: a message was over max_size.
            return _Ended(
                close=close,
                too_large=f"a message is larger than max_message_bytes ({self._limit()}); raise the limit",
            )
        if close is not None:
            return _Ended(close=close)
        if full:
            return _Ended(cause="the receiver is full")
        if sent is not None and sent.code == 1011:
            return _Ended(cause="no answer to the heartbeat")
        if sent is not None:
            return _Ended(read_error=f"close code {sent.code}: {sent.reason}")
        return _Ended()

    def _report(self, ended: _Ended) -> None:
        """Say how a session ended (GNA-T-0052): a log line with the cause, and
        a read error to the receiver."""
        if ended.too_large is not None:
            return
        if ended.close is not None:
            _log.info("the server closed the connection: code %s %s", ended.close.code, ended.close.reason)
        elif ended.read_error is not None:
            _log.warning("the connection ended: a read failed: %s", ended.read_error)
            # The caller gets the error; the client reconnects.
            self._inbound.put_nowait(ReadError(f"a read failed ({ended.read_error}); the client reconnects"))
        else:
            _log.info("the connection ended: %s", ended.cause)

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
                if not await self._flush(ws):
                    return
                self._wake.clear()
                if self._outbox:
                    continue
                wake = asyncio.create_task(self._wake.wait())
                done, _ = await asyncio.wait(
                    {wake, shutdown, reader}, return_when=asyncio.FIRST_COMPLETED
                )
                wake.cancel()
                if shutdown in done:
                    await self._goodbye(ws)
                    return
                if reader in done:
                    return
        finally:
            shutdown.cancel()
            reader.cancel()

    async def _flush(self, ws: ClientConnection) -> bool:
        """Send what waits, in order. False when a send failed: the message
        stays first in the outbox."""
        while self._outbox:
            text, binary, key = self._outbox[0]
            try:
                await ws.send(_frame(text, binary))
            except ConnectionClosed:
                return False
            self._outbox.popleft()
            if key is not None:
                self._sent(key)
        return True

    def _sent(self, key: str) -> None:
        """The request with this key went out on the current connection."""
        if key in self._waiting:
            self._waiting[key].sent = True
        elif key.startswith(_FIFO_KEY):
            for entry in self._fifo:
                if f"{_FIFO_KEY}{entry.ident}" == key:
                    entry.sent = True

    async def _goodbye(self, ws: ClientConnection) -> None:
        """The client closes: send what waits, then the close frame."""
        try:
            while self._outbox:
                text, binary, _ = self._outbox.popleft()
                await ws.send(_frame(text, binary))
        except ConnectionClosed:
            return
        await ws.close()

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
