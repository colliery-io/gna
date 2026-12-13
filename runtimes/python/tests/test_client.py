"""The Python runtime against the mock server (GNA-T-0012)."""

from __future__ import annotations

import asyncio
import logging
from typing import Any

import pytest
from mock import Mock, connections

from gna_runtime import (
    ClosedByServerError,
    Auth,
    AuthStopError,
    ConnectError,
    Handshake,
    Backoff,
    BufferFullError,
    Client,
    ClosedError,
    Config,
    DecodeError,
    GaveUpError,
    MessageTooLargeError,
    ReadError,
    Heartbeat,
    RefusedError,
    State,
    ws_base,
)

FAST = Backoff(initial=0.02, max=0.1, factor=2.0)
WAIT = 5.0


def join(name: str) -> dict[str, Any]:
    return {"type": "user.join", "username": name, "room": "lobby"}


def received(events: list[dict[str, Any]]) -> list[Any]:
    return [e["message"] for e in events if e["event"] == "received"]


async def until(client: Client, state: State) -> None:
    async def poll() -> None:
        while client.state != state:
            await asyncio.sleep(0.005)

    await asyncio.wait_for(poll(), WAIT)


def test_it_connects_sends_and_receives() -> None:
    with Mock({"connections": [{"on_connect": [{"send": join("sam")}]}]}) as mock:

        async def main() -> None:
            async with await Client.connect(Config(mock.channel_url())) as client:
                assert (await asyncio.wait_for(client.recv(), WAIT))["username"] == "sam"
                await client.send(join("robin"))
                assert await asyncio.to_thread(mock.wait_for, lambda e: join("robin") in received(e))

        asyncio.run(main())


def test_it_reconnects_after_a_drop() -> None:
    script = {
        "connections": [
            {"on_connect": [{"sleep_ms": 50}, "drop"]},
            {"on_connect": [{"send": join("again")}]},
        ]
    }
    with Mock(script) as mock:

        async def main() -> None:
            async with await Client.connect(Config(mock.channel_url(), backoff=FAST)) as client:
                assert (await asyncio.wait_for(client.recv(), WAIT))["username"] == "again"
            assert await asyncio.to_thread(mock.wait_for, lambda e: connections(e) == 2)

        asyncio.run(main())


def test_the_heartbeat_finds_a_dead_connection() -> None:
    script = {
        "connections": [
            {"stall_after_ms": 0},
            {"on_connect": [{"send": join("alive")}]},
        ]
    }
    with Mock(script) as mock:

        async def main() -> None:
            config = Config(mock.channel_url(), backoff=FAST, heartbeat=Heartbeat(interval=0.1, timeout=0.1))
            async with await Client.connect(config) as client:
                assert (await asyncio.wait_for(client.recv(), WAIT))["username"] == "alive"

        asyncio.run(main())


def test_auth_goes_on_the_handshake() -> None:
    with Mock() as mock:

        async def main() -> None:
            config = Config(mock.channel_url(), query={"key": "a b"}).bearer("t0ken")
            async with await Client.connect(config):
                assert await asyncio.to_thread(mock.wait_for, lambda e: connections(e) == 1)

        asyncio.run(main())
        connected = next(e for e in mock.events if e["event"] == "connected")
        assert connected["headers"]["authorization"] == "Bearer t0ken"
        assert connected["query"] == "key=a%20b"


def test_a_refused_first_handshake_fails_connect() -> None:
    with Mock({"connections": [{"refuse_handshake": 401}]}) as mock:

        async def main() -> None:
            with pytest.raises(RefusedError) as err:
                await Client.connect(Config(mock.channel_url()))
            assert err.value.status == 401

        asyncio.run(main())


def test_a_refused_reconnect_stops_the_client() -> None:
    script = {"connections": [{"on_connect": ["drop"]}, {"refuse_handshake": 403}]}
    with Mock(script) as mock:

        async def main() -> None:
            client = await Client.connect(Config(mock.channel_url(), backoff=FAST))
            with pytest.raises(RefusedError):
                await asyncio.wait_for(client.recv(), WAIT)
            with pytest.raises(ClosedError):
                await asyncio.wait_for(client.recv(), WAIT)
            assert client.state == State.CLOSED

        asyncio.run(main())


def test_sends_wait_while_reconnecting_and_go_out_in_order() -> None:
    script = {"connections": [{"on_connect": ["drop"]}, {}]}
    with Mock(script) as mock:

        async def main() -> None:
            config = Config(mock.channel_url(), backoff=Backoff(initial=0.3, max=0.3, factor=1.0))
            async with await Client.connect(config) as client:
                await until(client, State.RECONNECTING)
                await client.send(join("one"))
                await client.send(join("two"))
                assert await asyncio.to_thread(mock.wait_for, lambda e: len(received(e)) == 2)
            assert [m["username"] for m in received(mock.events)] == ["one", "two"]

        asyncio.run(main())


def test_a_full_buffer_fails_the_send() -> None:
    with Mock({"connections": [{"on_connect": ["drop"]}]}) as mock:

        async def main() -> None:
            config = Config(mock.channel_url(), send_buffer=1, backoff=Backoff(initial=10, max=10, factor=1))
            client = await Client.connect(config)
            await until(client, State.RECONNECTING)
            await client.send(join("one"))
            with pytest.raises(BufferFullError):
                await client.send(join("two"))
            await client.close()

        asyncio.run(main())


def test_it_gives_up_after_the_attempt_limit() -> None:
    mock = Mock()

    async def main() -> None:
        client = await Client.connect(Config(mock.channel_url(), backoff=FAST, max_attempts=2))
        mock.stop()  # Nothing listens any more: every reconnect fails.
        with pytest.raises(GaveUpError) as err:
            await asyncio.wait_for(client.recv(), WAIT)
        assert err.value.attempts == 2

    asyncio.run(main())


def test_close_stops_the_client() -> None:
    with Mock() as mock:

        async def main() -> None:
            client = await Client.connect(Config(mock.channel_url()))
            await client.close()
            messages = [m async for m in client]
            assert messages == []
            with pytest.raises(ClosedError):
                await client.send(join("late"))

        asyncio.run(main())
        assert mock.wait_for(lambda e: any(x["event"] == "disconnected" for x in e))
        assert connections(mock.events) == 1


def test_close_sends_what_waits_first() -> None:
    with Mock() as mock:

        async def main() -> None:
            client = await Client.connect(Config(mock.channel_url()))
            for name in ["a", "b", "c"]:
                await client.send(join(name))
            await client.close()

        asyncio.run(main())
        assert mock.wait_for(lambda e: len(received(e)) == 3)


def test_the_handshake_answer_and_on_open() -> None:
    script = {
        "connections": [
            {"response_headers": {"x-capabilities": "telemetry"}, "on_connect": [{"sleep_ms": 50}, "drop"]},
            {},
        ]
    }
    with Mock(script) as mock:

        async def main() -> None:
            seen: list[str | None] = []

            def hello(h: Handshake) -> list[Any]:
                seen.append(h.header("X-Capabilities"))
                return [join("hello")]

            config = Config(mock.channel_url(), backoff=FAST, protocols=["chat.v1"], on_open=hello)
            async with await Client.connect(config) as client:
                assert client.handshake is not None
                assert client.handshake.protocol == "chat.v1"
                await until(client, State.RECONNECTING)
                await client.send(join("queued"))
                assert await asyncio.to_thread(
                    mock.wait_for, lambda e: [m["username"] for m in received(e)][-2:] == ["hello", "queued"]
                )
            assert seen[0] == "telemetry"

        asyncio.run(main())
        connected = next(e for e in mock.events if e["event"] == "connected")
        assert connected["headers"]["sec-websocket-protocol"] == "chat.v1"


def test_the_auth_hook_gives_a_fresh_ticket_for_each_handshake() -> None:
    with Mock({"connections": [{"on_connect": ["drop"]}, {}]}) as mock:

        async def main() -> None:
            count = 0

            async def ticket() -> Auth:
                nonlocal count
                count += 1
                return Auth(query={"token": f"t{count}"})

            async with await Client.connect(Config(mock.channel_url(), backoff=FAST, auth=ticket)):
                assert await asyncio.to_thread(mock.wait_for, lambda e: connections(e) == 2)

        asyncio.run(main())
        queries = [e["query"] for e in mock.events if e["event"] == "connected"]
        assert queries == ["token=t1", "token=t2"]


def test_a_failed_auth_hook_fails_the_first_connect() -> None:
    with Mock() as mock:

        def broken() -> Auth:
            raise RuntimeError("no ticket")

        async def main() -> None:
            with pytest.raises(ConnectError, match="no ticket"):
                await Client.connect(Config(mock.channel_url(), auth=broken))

        asyncio.run(main())


def test_an_auth_hook_can_stop_the_client() -> None:
    with Mock({"connections": [{"on_connect": ["drop"]}]}) as mock:

        async def main() -> None:
            calls = 0

            def hook() -> Auth:
                nonlocal calls
                calls += 1
                if calls > 1:
                    raise AuthStopError("the key is revoked")
                return Auth()

            client = await Client.connect(Config(mock.channel_url(), backoff=FAST, auth=hook))
            with pytest.raises(AuthStopError, match="the key is revoked"):
                await asyncio.wait_for(client.recv(), WAIT)
            assert calls == 2

        asyncio.run(main())


def test_an_auth_stop_fails_connect_even_with_retries() -> None:
    with Mock() as mock:

        def hook() -> Auth:
            raise AuthStopError("the key is revoked")

        async def main() -> None:
            config = Config(mock.channel_url(), backoff=FAST, auth=hook, retry_first_connect=True)
            with pytest.raises(AuthStopError):
                await asyncio.wait_for(Client.connect(config), WAIT)

        asyncio.run(main())


def test_another_auth_error_is_retried() -> None:
    script = {"connections": [{"on_connect": ["drop"]}, {"on_connect": [{"send": join("in")}]}]}
    with Mock(script) as mock:

        async def main() -> None:
            calls = 0

            def hook() -> Auth:
                nonlocal calls
                calls += 1
                if calls == 2:
                    raise RuntimeError("the ticket service is busy")
                return Auth()

            async with await Client.connect(Config(mock.channel_url(), backoff=FAST, auth=hook)) as client:
                got = await asyncio.wait_for(client.recv(), WAIT)
                assert got["username"] == "in"

        asyncio.run(main())


def test_basic_auth_goes_on_the_handshake() -> None:
    with Mock() as mock:

        async def main() -> None:
            async with await Client.connect(Config(mock.channel_url()).basic("robin", "pw")):
                assert await asyncio.to_thread(mock.wait_for, lambda e: connections(e) == 1)

        asyncio.run(main())
        connected = next(e for e in mock.events if e["event"] == "connected")
        assert connected["headers"]["authorization"] == "Basic cm9iaW46cHc="


def test_a_close_code_reaches_the_caller_and_the_client_reconnects() -> None:
    script = {"connections": [{"on_connect": [{"close": 4001}]}, {"on_connect": [{"send": join("back")}]}]}
    with Mock(script) as mock:

        async def main() -> None:
            async with await Client.connect(Config(mock.channel_url(), backoff=FAST)) as client:
                assert (await asyncio.wait_for(client.recv(), WAIT))["username"] == "back"
                assert client.last_close is not None and client.last_close.code == 4001

        asyncio.run(main())


def test_a_stop_code_ends_the_client_with_the_code() -> None:
    with Mock({"connections": [{"on_connect": [{"close": 4404}]}]}) as mock:

        async def main() -> None:
            config = Config(mock.channel_url(), backoff=FAST, stop_on_close=frozenset({4404}))
            client = await Client.connect(config)
            with pytest.raises(ClosedByServerError) as err:
                await asyncio.wait_for(client.recv(), WAIT)
            assert err.value.code == 4404

        asyncio.run(main())
        assert connections(mock.events) == 1


def test_refusals_below_the_limit_are_retried() -> None:
    script = {
        "connections": [
            {"on_connect": ["drop"]},
            {"refuse_handshake": 401},
            {"refuse_handshake": 401},
            {"on_connect": [{"send": join("in")}]},
        ]
    }
    with Mock(script) as mock:

        async def main() -> None:
            async with await Client.connect(Config(mock.channel_url(), backoff=FAST, max_refusals=3)) as client:
                assert (await asyncio.wait_for(client.recv(), WAIT))["username"] == "in"

        asyncio.run(main())


def test_the_first_connect_can_retry() -> None:
    script = {"connections": [{"refuse_handshake": 401}, {"on_connect": [{"send": join("first")}]}]}
    with Mock(script) as mock:

        async def main() -> None:
            config = Config(mock.channel_url(), backoff=FAST, max_refusals=2, retry_first_connect=True)
            async with await Client.connect(config) as client:
                assert (await asyncio.wait_for(client.recv(), WAIT))["username"] == "first"

        asyncio.run(main())


def test_a_redirect_is_followed() -> None:
    script = {"connections": [{"redirect_to": "/ws/chat?replica=2"}, {"on_connect": [{"send": join("moved")}]}]}
    with Mock(script) as mock:

        async def main() -> None:
            async with await Client.connect(Config(mock.channel_url())) as client:
                assert (await asyncio.wait_for(client.recv(), WAIT))["username"] == "moved"

        asyncio.run(main())
        connected = next(e for e in mock.events if e["event"] == "connected")
        assert connected["query"] == "replica=2"


def test_try_send_gives_false_when_not_connected() -> None:
    with Mock({"connections": [{"on_connect": ["drop"]}]}) as mock:

        async def main() -> None:
            config = Config(mock.channel_url(), backoff=Backoff(initial=10, max=10, factor=1))
            client = await Client.connect(config)
            await until(client, State.RECONNECTING)
            assert await client.try_send(join("rest")) is False
            await client.close()

        asyncio.run(main())


def test_try_send_sends_when_connected() -> None:
    with Mock() as mock:

        async def main() -> None:
            async with await Client.connect(Config(mock.channel_url())) as client:
                assert await client.try_send(join("now")) is True
                assert await asyncio.to_thread(mock.wait_for, lambda e: len(received(e)) == 1)

        asyncio.run(main())


def test_with_replay_off_no_message_crosses_a_reconnect() -> None:
    script = {"connections": [{"on_connect": ["drop"]}, {"on_connect": [{"send": join("after")}]}]}
    with Mock(script) as mock:

        async def main() -> None:
            config = Config(mock.channel_url(), backoff=Backoff(initial=0.3, max=0.3, factor=1), replay=False)
            async with await Client.connect(config) as client:
                await until(client, State.RECONNECTING)
                await client.send(join("stale"))
                assert (await asyncio.wait_for(client.recv(), WAIT))["username"] == "after"
                await asyncio.sleep(0.1)
                assert client.dropped.outbound == 1
            assert received(mock.events) == []

        asyncio.run(main())


def test_the_open_queue_limit_applies_while_connected() -> None:
    with Mock() as mock:

        async def main() -> None:
            async with await Client.connect(Config(mock.channel_url(), open_queue_limit=0)) as client:
                with pytest.raises(BufferFullError):
                    await client.send(join("x"))

        asyncio.run(main())


def test_a_full_receiver_drops_inbound_messages_when_asked() -> None:
    flood = [{"send": join(f"m{i}")} for i in range(400)]
    with Mock({"connections": [{"on_connect": flood}]}) as mock:

        async def main() -> None:
            config = Config(mock.channel_url(), drop_inbound_when_full=True, inbound_capacity=100)
            async with await Client.connect(config) as client:
                assert await asyncio.to_thread(mock.wait_for, lambda e: sum(x["event"] == "sent" for x in e) == 400)
                await asyncio.sleep(0.3)
                assert client.dropped.inbound == 300
                assert (await client.recv())["username"] == "m0"

        asyncio.run(main())


def test_a_binary_send_goes_out_in_a_binary_frame() -> None:
    with Mock({"connections": [{"on_connect": [{"send_binary": join("from-server")}]}]}) as mock:

        async def main() -> None:
            async with await Client.connect(Config(mock.channel_url())) as client:
                assert (await asyncio.wait_for(client.recv(), WAIT))["username"] == "from-server"
                await client.send(join("bin"), binary=True)
                await client.send(join("txt"))
                assert await asyncio.to_thread(mock.wait_for, lambda e: len(received(e)) == 2)

        asyncio.run(main())
        frames = [(e["message"]["username"], e.get("binary", False)) for e in mock.events if e["event"] == "received"]
        assert frames == [("bin", True), ("txt", False)]


def test_a_full_receiver_reconnects_when_asked_and_drops_nothing() -> None:
    flood = [{"send": join(f"m{i}")} for i in range(300)]
    with Mock({"connections": [{"on_connect": flood}, {}]}) as mock:

        async def main() -> None:
            config = Config(mock.channel_url(), backoff=FAST, inbound_capacity=100, reconnect_when_inbound_full=True)
            async with await Client.connect(config) as client:
                # Nothing is read yet: the client closes at 100 unread and waits.
                await asyncio.sleep(0.3)
                assert connections(mock.events) == 1
                names = [(await asyncio.wait_for(client.recv(), WAIT))["username"] for _ in range(101)]
                assert names == [f"m{i}" for i in range(101)]
                assert await asyncio.to_thread(mock.wait_for, lambda e: connections(e) == 2)
                assert client.dropped.inbound == 0

        asyncio.run(main())


def test_a_message_that_is_not_json_reaches_recv_by_default() -> None:
    script = {"connections": [{"on_connect": [{"send_text": "not json"}, {"send": join("ok")}]}]}
    with Mock(script) as mock:

        async def main() -> None:
            async with await Client.connect(Config(mock.channel_url())) as client:
                with pytest.raises(DecodeError):
                    await asyncio.wait_for(client.recv(), WAIT)
                assert client.dropped.undecodable == 0

        asyncio.run(main())


def test_skip_undecodable_skips_and_counts() -> None:
    script = {"connections": [{"on_connect": [{"send_text": "not json"}, {"send": join("ok")}]}]}
    with Mock(script) as mock:

        async def main() -> None:
            config = Config(mock.channel_url(), skip_undecodable=True)
            async with await Client.connect(config) as client:
                got = await asyncio.wait_for(client.recv(), WAIT)
                assert got["username"] == "ok"
                assert client.dropped.undecodable == 1

        asyncio.run(main())


def padded(nbytes: int) -> dict[str, Any]:
    return {"connections": [{"on_connect": [{"send_padded": {"value": join("big"), "bytes": nbytes}}]}]}


def test_a_3_mib_message_arrives_with_the_default_limit() -> None:
    # GNA-T-0051: websockets' own default is 1 MiB; the runtime's is 64 MiB.
    with Mock(padded(3 << 20)) as mock:

        async def main() -> None:
            async with await Client.connect(Config(mock.channel_url())) as client:
                got = await asyncio.wait_for(client.recv(), WAIT)
                assert got["username"] == "big"
                assert len(got["pad"]) > 3_000_000

        asyncio.run(main())


def test_a_message_over_the_limit_stops_the_client() -> None:
    with Mock(padded(2 << 20)) as mock:

        async def main() -> None:
            config = Config(mock.channel_url(), backoff=FAST, max_message_bytes=1 << 20)
            client = await Client.connect(config)
            with pytest.raises(MessageTooLargeError):
                await asyncio.wait_for(client.recv(), WAIT)
            await asyncio.sleep(0.2)
            assert connections(mock.events) == 1

        asyncio.run(main())


def test_a_read_error_reaches_the_caller_and_each_end_logs_its_cause(caplog: pytest.LogCaptureFixture) -> None:
    # GNA-T-0052
    script = {
        "connections": [
            {"on_connect": ["send_invalid_utf8"]},
            {"on_connect": ["drop"]},
            {"on_connect": [{"send": join("back")}]},
        ]
    }
    with Mock(script) as mock:

        async def main() -> None:
            caplog.set_level(logging.INFO, logger="gna_runtime")
            async with await Client.connect(Config(mock.channel_url(), backoff=FAST)) as client:
                with pytest.raises(ReadError):
                    await asyncio.wait_for(client.recv(), WAIT)
                got = await asyncio.wait_for(client.recv(), WAIT)
                assert got["username"] == "back"

        asyncio.run(main())
        text = caplog.text
        assert "a read failed" in text, text
        assert "the connection dropped" in text, text


def test_an_end_code_ends_the_iteration_cleanly() -> None:
    # GNA-T-0053
    script = {"connections": [{"on_connect": [{"send": join("last")}, {"close": 1000}]}]}
    with Mock(script) as mock:

        async def main() -> None:
            config = Config(mock.channel_url(), backoff=FAST, end_on_close=frozenset({1000}))
            client = await Client.connect(config)
            got = [m["username"] async for m in client]
            assert got == ["last"]
            await asyncio.sleep(0.1)
            assert connections(mock.events) == 1

        asyncio.run(main())


def test_close_ends_within_the_timeout_with_a_peer_that_does_not_read() -> None:
    # GNA-T-0054
    with Mock({"connections": [{"stall_after_ms": 0}]}) as mock:

        async def main() -> None:
            client = await Client.connect(Config(mock.channel_url(), heartbeat=None, close_timeout=0.2))
            await asyncio.wait_for(client.close(), 2)

        asyncio.run(main())


def test_http_bases_become_websocket_bases() -> None:
    # GNA-T-0062
    assert ws_base("https://h/api") == "wss://h/api"
    assert ws_base("http://h") == "ws://h"
    assert ws_base("wss://h/v1") == "wss://h/v1"
    assert ws_base("ws://h") == "ws://h"


# Request/reply (GNA-T-0083). The chat channel stands in: a `user.join` reply
# carries the correlation ID in `username`.

from gna_runtime import (  # noqa: E402
    ConnectionLostError,
    Correlation,
    DuplicateIdError,
    RequestTimeoutError,
)

BY_TEXT = Correlation(request="/text", reply="/username")
BY_USERNAME = Correlation(request="/username", reply="/username")


def chat_message(text: str | None = None) -> dict[str, Any]:
    m: dict[str, Any] = {"type": "chat.message", "room": "lobby", "timestamp": 1, "username": "sam"}
    if text is not None:
        m["text"] = text
    return m


def reply_from(source: str) -> dict[str, Any]:
    return {"correlate": {"value": {"type": "user.join", "room": "lobby"}, "from": source, "to": "/username"}}


def replies(*items: tuple[str, list[Any]]) -> dict[str, Any]:
    return {"connections": [{"replies": [{"tag": tag, "steps": steps} for tag, steps in items]}]}


def test_requests_get_their_own_replies_out_of_order() -> None:
    script = replies(
        ("chat.message", [{"later": {"ms": 300, "steps": [reply_from("/text")]}}]),
        ("user.join", [reply_from("/username")]),
    )
    with Mock(script) as mock:

        async def main() -> None:
            async with await Client.connect(Config(mock.channel_url(), backoff=FAST)) as client:
                order: list[str] = []

                async def ask(message: dict[str, Any], correlation: Correlation, name: str) -> Any:
                    reply = await client.request(message, correlation)
                    order.append(name)
                    return reply

                slow, fast = await asyncio.gather(
                    ask(chat_message(), BY_TEXT, "slow"), ask(join("b-1"), BY_USERNAME, "fast")
                )
                assert order == ["fast", "slow"]
                assert fast["username"] == "b-1"
                ident = slow["username"]
                assert len(ident) == 36 and ident[14] == "4", ident
                sent = [m for m in received(mock.events) if m["type"] == "chat.message"]
                assert sent[0]["text"] == ident
                # A matched reply does not reach recv.
                with pytest.raises(asyncio.TimeoutError):
                    await asyncio.wait_for(client.recv(), 0.2)

        asyncio.run(main())


def test_a_request_times_out_and_its_late_reply_reaches_recv() -> None:
    script = replies(("chat.message", [{"later": {"ms": 300, "steps": [reply_from("/text")]}}]))
    with Mock(script) as mock:

        async def main() -> None:
            async with await Client.connect(Config(mock.channel_url(), backoff=FAST)) as client:
                with pytest.raises(RequestTimeoutError):
                    await client.request(chat_message("late-1"), BY_TEXT, timeout=0.1)
                late = await asyncio.wait_for(client.recv(), WAIT)
                assert late["username"] == "late-1"
                assert client.dropped.late_replies == 1

        asyncio.run(main())


def test_the_config_timeout_applies() -> None:
    with Mock() as mock:

        async def main() -> None:
            config = Config(mock.channel_url(), backoff=FAST, request_timeout=0.1)
            async with await Client.connect(config) as client:
                with pytest.raises(RequestTimeoutError):
                    await asyncio.wait_for(client.request(join("x"), BY_USERNAME), WAIT)

        asyncio.run(main())


def test_a_drop_after_the_request_went_out_fails_it() -> None:
    script = {"connections": [{"replies": [{"tag": "user.join", "steps": ["drop"]}]}, {}]}
    with Mock(script) as mock:

        async def main() -> None:
            async with await Client.connect(Config(mock.channel_url(), backoff=FAST)) as client:
                with pytest.raises(ConnectionLostError):
                    await asyncio.wait_for(client.request(join("lost"), BY_USERNAME), WAIT)
                assert await asyncio.to_thread(mock.wait_for, lambda e: connections(e) == 2)
                await asyncio.sleep(0.2)
                assert len(received(mock.events)) == 1

        asyncio.run(main())


def test_close_fails_a_waiting_request() -> None:
    with Mock() as mock:

        async def main() -> None:
            client = await Client.connect(Config(mock.channel_url(), backoff=FAST))

            async def close_soon() -> None:
                await asyncio.sleep(0.1)
                await client.close()

            results = await asyncio.gather(
                client.request(join("w"), BY_USERNAME), close_soon(), return_exceptions=True
            )
            assert isinstance(results[0], ClosedError), results

        asyncio.run(main())


def test_a_duplicate_id_in_flight_is_refused_and_cancel_stops_the_wait() -> None:
    with Mock() as mock:

        async def main() -> None:
            async with await Client.connect(Config(mock.channel_url(), backoff=FAST)) as client:
                first = asyncio.create_task(client.request(join("dup"), BY_USERNAME))
                await asyncio.sleep(0.05)
                with pytest.raises(DuplicateIdError):
                    await client.request(join("dup"), BY_USERNAME)
                first.cancel()
                with pytest.raises(asyncio.CancelledError):
                    await first
                # The cancelled request no longer waits: the ID is free.
                with pytest.raises(RequestTimeoutError):
                    await client.request(join("dup"), BY_USERNAME, timeout=0.05)

        asyncio.run(main())


def test_integer_ids_count_up() -> None:
    integer = Correlation(request="/reqid", reply="/reqid", string_id=False)
    script = replies(("user.join", [{"correlate": {"value": join("r"), "from": "/reqid"}}]))
    with Mock(script) as mock:

        async def main() -> None:
            async with await Client.connect(Config(mock.channel_url(), backoff=FAST)) as client:
                one = await asyncio.wait_for(client.request(join("a"), integer), WAIT)
                two = await asyncio.wait_for(client.request(join("b"), integer), WAIT)
                assert (one["reqid"], two["reqid"]) == (1, 2)

        asyncio.run(main())


def test_a_reply_skips_a_full_receiver_that_drops() -> None:
    script = {
        "connections": [
            {
                "on_connect": [{"send": join("1")}, {"send": join("2")}],
                "replies": [{"tag": "user.join", "steps": [reply_from("/username")]}],
            }
        ]
    }
    with Mock(script) as mock:

        async def main() -> None:
            config = Config(mock.channel_url(), backoff=FAST, inbound_capacity=1, drop_inbound_when_full=True)
            async with await Client.connect(config) as client:
                await asyncio.sleep(0.1)
                reply = await asyncio.wait_for(client.request(join("me"), BY_USERNAME), WAIT)
                assert reply["username"] == "me"
                assert client.dropped.inbound == 1

        asyncio.run(main())


# In order, with no correlation ID (GNA-T-0088): an echoed chat message is the
# reply.

from gna_runtime import InOrder  # noqa: E402

ECHOES = InOrder(tag="type", values=("chat.message",))


def test_in_order_replies_match_requests_in_order() -> None:
    script = {
        "connections": [
            {
                "on_connect": [{"later": {"ms": 50, "steps": [{"send": join("push")}]}}],
                # Immediate echoes: the mock answers in the order it reads.
                "replies": [{"tag": "chat.message", "steps": ["echo"]}],
            }
        ]
    }
    with Mock(script) as mock:

        async def main() -> None:
            async with await Client.connect(Config(mock.channel_url(), backoff=FAST)) as client:
                a, b = await asyncio.wait_for(
                    asyncio.gather(
                        client.request_in_order(chat_message("a"), ECHOES),
                        client.request_in_order(chat_message("b"), ECHOES),
                    ),
                    WAIT,
                )
                assert (a["text"], b["text"]) == ("a", "b")
                assert (await asyncio.wait_for(client.recv(), WAIT))["username"] == "push"

        asyncio.run(main())


def test_an_in_order_request_that_timed_out_keeps_its_place() -> None:
    script = replies(("chat.message", [{"later": {"ms": 300, "steps": ["echo"]}}]))
    with Mock(script) as mock:

        async def main() -> None:
            async with await Client.connect(Config(mock.channel_url(), backoff=FAST)) as client:
                with pytest.raises(RequestTimeoutError):
                    await client.request_in_order(chat_message("a"), ECHOES, timeout=0.1)
                b = await asyncio.wait_for(client.request_in_order(chat_message("b"), ECHOES), WAIT)
                assert b["text"] == "b"
                assert (await asyncio.wait_for(client.recv(), WAIT))["text"] == "a"
                assert client.dropped.late_replies == 1

        asyncio.run(main())


def test_a_drop_fails_the_in_order_requests_in_flight() -> None:
    script = {
        "connections": [
            {"replies": [{"tag": "chat.message", "steps": [{"later": {"ms": 100, "steps": ["drop"]}}]}]},
            {},
        ]
    }
    with Mock(script) as mock:

        async def main() -> None:
            async with await Client.connect(Config(mock.channel_url(), backoff=FAST)) as client:
                results = await asyncio.wait_for(
                    asyncio.gather(
                        client.request_in_order(chat_message("a"), ECHOES),
                        client.request_in_order(chat_message("b"), ECHOES),
                        return_exceptions=True,
                    ),
                    WAIT,
                )
                assert all(isinstance(r, ConnectionLostError) for r in results), results

        asyncio.run(main())
