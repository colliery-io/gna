"""What follows a session that ended (GNA-T-0103). The Rust and TypeScript
runtimes test the same table."""

from __future__ import annotations

from gna_runtime import ClosedByServerError, Close, Config, MessageTooLargeError
from gna_runtime._session import _Ended, _Next, _after_session

CONFIG = Config(url="ws://h", end_on_close=frozenset({1000, 4000}), stop_on_close=frozenset({4000, 4401}))


def close(code: int) -> _Ended:
    return _Ended(close=Close(code=code, reason="r"))


def after(ended: _Ended, closed: bool = False) -> object:
    return _after_session(ended, CONFIG, closed)


def test_a_closed_client_stays_closed() -> None:
    assert after(close(1000), closed=True) is _Next.CLOSED
    assert after(close(4401), closed=True) is _Next.CLOSED
    assert after(_Ended(too_large="big"), closed=True) is _Next.CLOSED
    assert after(_Ended(), closed=True) is _Next.CLOSED


def test_a_message_over_the_limit_stops() -> None:
    assert isinstance(after(_Ended(too_large="big")), MessageTooLargeError)
    # The server echoed the close frame: the error still wins.
    assert isinstance(after(_Ended(close=Close(1000, ""), too_large="big")), MessageTooLargeError)


def test_an_end_code_ends_the_stream_and_wins_over_a_stop_code() -> None:
    assert after(close(1000)) is _Next.END
    assert after(close(4000)) is _Next.END


def test_a_stop_code_stops() -> None:
    error = after(close(4401))
    assert isinstance(error, ClosedByServerError)
    assert (error.code, error.reason) == (4401, "r")


def test_anything_else_reconnects() -> None:
    assert after(close(1011)) is _Next.RECONNECT
    assert after(_Ended()) is _Next.RECONNECT
    assert after(_Ended(read_error="bad frame")) is _Next.RECONNECT
    assert after(_Ended(cause="no answer to the heartbeat")) is _Next.RECONNECT
