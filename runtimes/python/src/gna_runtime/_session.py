"""What follows a session: one open connection that ended."""

from __future__ import annotations

import enum
from dataclasses import dataclass

from ._config import Close, Config
from ._errors import ClosedByServerError, GnaError, MessageTooLargeError


@dataclass(frozen=True)
class _Ended:
    """How a session ended."""

    close: Close | None = None
    """The close frame of the server."""
    too_large: str | None = None
    """A message was over `max_message_bytes`: the text of the error."""
    read_error: str | None = None
    """A read failed: the detail. The caller gets a `ReadError`."""
    cause: str = "the connection dropped"
    """The cause for the log, when there is no close frame and no read error."""


class _Next(enum.Enum):
    """What follows a session that ended with no error."""

    CLOSED = "closed"
    """The caller closed the client."""
    END = "end"
    """End the stream with no error: the server closed with a code of
    `end_on_close`."""
    RECONNECT = "reconnect"
    """Wait, then connect again."""


def _after_session(ended: _Ended, config: Config, closed: bool) -> _Next | GnaError:
    """Decide what follows a session that ended. An error stops the client. The
    rules, in order; the Rust (`after_session`) and TypeScript (`afterSession`)
    runtimes have the same ones (Rust has rule 2 before rule 1):

    1. a client that the caller closed stays closed;
    2. an error that a reconnect does not mend (a message over the size limit)
       stops the client;
    3. a close code of `end_on_close` ends the stream with no error;
    4. a close code of `stop_on_close` stops the client with
       `ClosedByServerError`;
    5. anything else reconnects.
    """
    if closed:
        return _Next.CLOSED
    if ended.too_large is not None:
        return MessageTooLargeError(ended.too_large)
    close = ended.close
    if close is not None and close.code in config.end_on_close:
        return _Next.END
    if close is not None and close.code in config.stop_on_close:
        return ClosedByServerError(close.code, close.reason)
    return _Next.RECONNECT
