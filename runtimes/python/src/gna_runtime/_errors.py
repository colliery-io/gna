"""The errors of the Gná Python runtime."""

from __future__ import annotations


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


class GaveUpError(GnaError):
    """The client stopped after the attempt limit."""

    def __init__(self, attempts: int) -> None:
        super().__init__(f"the client stopped after {attempts} failed attempts")
        self.attempts = attempts
