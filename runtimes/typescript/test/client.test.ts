// The TypeScript runtime against the mock server (GNA-T-0013).

import assert from "node:assert/strict";
import { afterEach, test } from "node:test";

import {
  AuthStopError, BufferFullError, DecodeError, MessageTooLargeError, RequestTimeoutError, ConnectionLostError, DuplicateIdError, type Correlation, type InOrder, Client, type WebSocketConstructor, ClosedByServerError, ClosedError, ConnectError, GaveUpError, backoffDelay, basic, bearer, wsBase, type Backoff, type State,
} from "../src/index.js";
import { Mock, connections, received } from "./mock.js";

const FAST: Backoff = { initial: 20, max: 100, factor: 2 };
const WAIT = 5000;

const clients: Client[] = [];
afterEach(async () => {
  // A failed test must not leave a client that reconnects forever.
  await Promise.all(clients.splice(0).map((c) => c.close()));
});

async function open(config: Parameters<typeof Client.connect>[0]): Promise<Client> {
  const client = await Client.connect(config);
  clients.push(client);
  return client;
}

const join = (name: string) => ({ type: "user.join", username: name, room: "lobby" });

function within<T>(p: Promise<T>, ms = WAIT): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<T>((_, no) => {
    timer = setTimeout(() => no(new Error("timed out")), ms);
  });
  return Promise.race([p, timeout]).finally(() => clearTimeout(timer));
}

async function until(client: Client, state: State): Promise<void> {
  const deadline = Date.now() + WAIT;
  while (client.state !== state) {
    if (Date.now() > deadline) throw new Error(`state stayed ${client.state}`);
    await new Promise((r) => setTimeout(r, 5));
  }
}

test("backoff grows to its cap with jitter", () => {
  const b = { initial: 100, max: 1000, factor: 2 };
  assert.equal(backoffDelay(b, 1, 1), 100);
  assert.equal(backoffDelay(b, 3, 1), 400);
  assert.equal(backoffDelay(b, 10, 1), 1000);
  assert.equal(backoffDelay(b, 3, 0), 200);
});

test("it connects, sends and receives", async () => {
  const mock = await Mock.start({ connections: [{ on_connect: [{ send: join("sam") }] }] });
  try {
    const client = await open({ url: mock.channelUrl() });
    assert.equal(((await within(client.recv())) as any).username, "sam");
    client.send(join("robin"));
    assert.ok(await mock.waitFor((e) => received(e).some((m) => m.username === "robin")));
    await client.close();
  } finally {
    mock.stop();
  }
});

test("it reconnects after a drop", async () => {
  const mock = await Mock.start({
    connections: [{ on_connect: [{ sleep_ms: 50 }, "drop"] }, { on_connect: [{ send: join("again") }] }],
  });
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST });
    assert.equal(((await within(client.recv())) as any).username, "again");
    assert.ok(await mock.waitFor((e) => connections(e) === 2));
    await client.close();
  } finally {
    mock.stop();
  }
});

test("the idle timeout finds a dead connection", async () => {
  const mock = await Mock.start({
    connections: [{ stall_after_ms: 0 }, { on_connect: [{ send: join("alive") }] }],
  });
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST, idleTimeout: 200 });
    assert.equal(((await within(client.recv())) as any).username, "alive");
    await client.close();
  } finally {
    mock.stop();
  }
});

test("auth goes on the handshake", async () => {
  const mock = await Mock.start();
  try {
    const config = bearer({ url: mock.channelUrl(), query: { key: "a b" }, protocols: ["token.t1"] }, "t0ken");
    const client = await open(config);
    assert.ok(await mock.waitFor((e) => connections(e) === 1));
    const connected = mock.events.find((e) => e.event === "connected")!;
    assert.equal(connected.headers.authorization, "Bearer t0ken");
    assert.equal(connected.query, "key=a%20b");
    assert.equal(connected.headers["sec-websocket-protocol"], "token.t1");
    await client.close();
  } finally {
    mock.stop();
  }
});

test("a failed first connect rejects", async () => {
  const mock = await Mock.start({ connections: [{ refuse_handshake: 401 }] });
  try {
    await assert.rejects(Client.connect({ url: mock.channelUrl() }), ConnectError);
  } finally {
    mock.stop();
  }
});

test("sends wait while reconnecting and go out in order", async () => {
  const mock = await Mock.start({ connections: [{ on_connect: ["drop"] }, {}] });
  try {
    const client = await open({ url: mock.channelUrl(), backoff: { initial: 300, max: 300, factor: 1 } });
    await until(client, "reconnecting");
    client.send(join("one"));
    client.send(join("two"));
    assert.ok(await mock.waitFor((e) => received(e).length === 2));
    assert.deepEqual(received(mock.events).map((m) => m.username), ["one", "two"]);
    await client.close();
  } finally {
    mock.stop();
  }
});

test("a full buffer fails the send", async () => {
  const mock = await Mock.start({ connections: [{ on_connect: ["drop"] }] });
  try {
    const client = await open({
      url: mock.channelUrl(), sendBuffer: 1, backoff: { initial: 10_000, max: 10_000, factor: 1 },
    });
    await until(client, "reconnecting");
    client.send(join("one"));
    assert.throws(() => client.send(join("two")), BufferFullError);
    await client.close();
  } finally {
    mock.stop();
  }
});

test("it gives up after the attempt limit", async () => {
  const mock = await Mock.start();
  const client = await open({ url: mock.channelUrl(), backoff: FAST, maxAttempts: 2 });
  mock.stop(); // Nothing listens any more: every reconnect fails.
  await assert.rejects(within(client.recv()), (e: unknown) => e instanceof GaveUpError && e.attempts === 2);
  await assert.rejects(within(client.recv()), ClosedError);
});

test("close stops the client", async () => {
  const mock = await Mock.start();
  try {
    const client = await open({ url: mock.channelUrl() });
    await client.close();
    const messages: unknown[] = [];
    for await (const m of client) messages.push(m);
    assert.deepEqual(messages, []);
    assert.throws(() => client.send(join("late")), ClosedError);
    assert.ok(await mock.waitFor((e) => e.some((x) => x.event === "disconnected")));
    assert.equal(connections(mock.events), 1);
  } finally {
    mock.stop();
  }
});

test("the handshake protocol and on-open messages", async () => {
  const mock = await Mock.start({ connections: [{ on_connect: ["drop"] }, {}] });
  try {
    const client = await open({
      url: mock.channelUrl(),
      protocols: ["chat.v1"],
      backoff: { initial: 300, max: 300, factor: 1 },
      onOpen: async () => [join("hello")],
    });
    assert.equal(client.handshake?.protocol, "chat.v1");
    await until(client, "reconnecting");
    client.send(join("queued"));
    assert.ok(
      await mock.waitFor((e) => {
        const names = e.filter((x) => x.event === "received" && x.connection === 1).map((x) => x.message.username);
        return names.length === 2;
      }),
    );
    const names = mock.events
      .filter((x) => x.event === "received" && x.connection === 1)
      .map((x) => x.message.username);
    assert.deepEqual(names, ["hello", "queued"]);
  } finally {
    mock.stop();
  }
});

test("the auth hook gives a fresh ticket for each handshake", async () => {
  const mock = await Mock.start({ connections: [{ on_connect: ["drop"] }, {}] });
  try {
    let n = 0;
    await open({ url: mock.channelUrl(), backoff: FAST, auth: async () => ({ query: { token: `t${++n}` } }) });
    assert.ok(await mock.waitFor((e) => connections(e) === 2));
    const queries = mock.events.filter((e) => e.event === "connected").map((e) => e.query);
    assert.deepEqual(queries, ["token=t1", "token=t2"]);
  } finally {
    mock.stop();
  }
});

test("a failed auth hook fails the first connect", async () => {
  const mock = await Mock.start();
  try {
    await assert.rejects(
      Client.connect({ url: mock.channelUrl(), auth: () => { throw new Error("no ticket"); } }),
      (e: unknown) => e instanceof ConnectError && String(e).includes("no ticket"),
    );
  } finally {
    mock.stop();
  }
});

test("an auth hook can stop the client", async () => {
  const mock = await Mock.start({ connections: [{ on_connect: ["drop"] }] });
  try {
    let calls = 0;
    const client = await open({
      url: mock.channelUrl(), backoff: FAST,
      auth: () => {
        calls += 1;
        if (calls > 1) throw new AuthStopError("the key is revoked");
        return {};
      },
    });
    await assert.rejects(within(client.recv()), (e: unknown) => e instanceof AuthStopError);
    assert.equal(calls, 2);
  } finally {
    mock.stop();
  }
});

test("an auth stop fails connect even with retries", async () => {
  const mock = await Mock.start();
  try {
    await assert.rejects(
      within(Client.connect({
        url: mock.channelUrl(), backoff: FAST, retryFirstConnect: true,
        auth: () => { throw new AuthStopError("the key is revoked"); },
      })),
      (e: unknown) => e instanceof AuthStopError,
    );
  } finally {
    mock.stop();
  }
});

test("another auth throw is retried", async () => {
  const mock = await Mock.start({ connections: [{ on_connect: ["drop"] }, { on_connect: [{ send: join("in") }] }] });
  try {
    let calls = 0;
    const client = await open({
      url: mock.channelUrl(), backoff: FAST,
      auth: () => {
        calls += 1;
        if (calls === 2) throw new Error("the ticket service is busy");
        return {};
      },
    });
    assert.equal(((await within(client.recv())) as any).username, "in");
  } finally {
    mock.stop();
  }
});

test("basic auth goes on the handshake", async () => {
  const mock = await Mock.start();
  try {
    await open(basic({ url: mock.channelUrl() }, "robin", "pw"));
    assert.ok(await mock.waitFor((e) => connections(e) === 1));
    const connected = mock.events.find((e) => e.event === "connected")!;
    assert.equal(connected.headers.authorization, "Basic cm9iaW46cHc=");
  } finally {
    mock.stop();
  }
});

test("a close code reaches the caller and the client reconnects", async () => {
  const mock = await Mock.start({ connections: [{ on_connect: [{ close: 4001 }] }, { on_connect: [{ send: join("back") }] }] });
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST });
    assert.equal(((await within(client.recv())) as any).username, "back");
    assert.equal(client.lastClose?.code, 4001);
  } finally {
    mock.stop();
  }
});

test("a stop code ends the client with the code", async () => {
  const mock = await Mock.start({ connections: [{ on_connect: [{ close: 4404 }] }] });
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST, stopOnClose: [4404] });
    await assert.rejects(within(client.recv()), (e: unknown) => e instanceof ClosedByServerError && e.code === 4404);
    assert.equal(connections(mock.events), 1);
  } finally {
    mock.stop();
  }
});

test("the first connect can retry", async () => {
  const mock = await Mock.start({ connections: [{ refuse_handshake: 401 }, { on_connect: [{ send: join("first") }] }] });
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST, retryFirstConnect: true });
    assert.equal(((await within(client.recv())) as any).username, "first");
  } finally {
    mock.stop();
  }
});

test("a redirect is followed, or the attempt fails", async () => {
  const mock = await Mock.start({ connections: [{ redirect_to: "/ws/chat?replica=2" }, { on_connect: [{ send: join("moved") }] }] });
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST, retryFirstConnect: true });
    // Node's WebSocket may follow the 307 itself; if it does not, the retry
    // reaches the second connection. Either way a message arrives.
    assert.equal(((await within(client.recv())) as any).username, "moved");
  } finally {
    mock.stop();
  }
});

test("trySend gives false when not connected and sends when connected", async () => {
  const mock = await Mock.start({ connections: [{ on_connect: [{ sleep_ms: 100 }, "drop"] }] });
  try {
    const client = await open({ url: mock.channelUrl(), backoff: { initial: 10_000, max: 10_000, factor: 1 } });
    assert.equal(client.trySend(join("now")), true);
    await until(client, "reconnecting");
    assert.equal(client.trySend(join("rest")), false);
  } finally {
    mock.stop();
  }
});

test("with replay off no message crosses a reconnect", async () => {
  const mock = await Mock.start({ connections: [{ on_connect: ["drop"] }, { on_connect: [{ send: join("after") }] }] });
  try {
    const client = await open({ url: mock.channelUrl(), backoff: { initial: 300, max: 300, factor: 1 }, replay: false });
    await until(client, "reconnecting");
    client.send(join("stale"));
    assert.equal(((await within(client.recv())) as any).username, "after");
    await new Promise((r) => setTimeout(r, 100));
    assert.equal(client.dropped.outbound, 1);
    assert.deepEqual(received(mock.events), []);
  } finally {
    mock.stop();
  }
});

test("a full receiver drops inbound messages when asked", async () => {
  const flood = Array.from({ length: 400 }, (_, i) => ({ send: join(`m${i}`) }));
  const mock = await Mock.start({ connections: [{ on_connect: flood }] });
  try {
    const client = await open({ url: mock.channelUrl(), dropInboundWhenFull: true, inboundCapacity: 100 });
    assert.ok(await mock.waitFor((e) => e.filter((x) => x.event === "sent").length === 400));
    await new Promise((r) => setTimeout(r, 300));
    assert.equal(client.dropped.inbound, 300);
    assert.equal(((await within(client.recv())) as any).username, "m0");
  } finally {
    mock.stop();
  }
});

test("a binary send goes out in a binary frame, and a binary frame decodes", async () => {
  const mock = await Mock.start({ connections: [{ on_connect: [{ send_binary: join("from-server") }] }] });
  try {
    const client = await open({ url: mock.channelUrl() });
    assert.equal(((await within(client.recv())) as any).username, "from-server");
    client.send(join("bin"), { binary: true });
    client.send(join("txt"));
    assert.ok(await mock.waitFor((e) => received(e).length === 2));
    const frames = mock.events.filter((e) => e.event === "received").map((e) => [e.message.username, e.binary ?? false]);
    assert.deepEqual(frames, [["bin", true], ["txt", false]]);
  } finally {
    mock.stop();
  }
});

test("a full receiver reconnects when asked and drops nothing", async () => {
  const flood = Array.from({ length: 300 }, (_, i) => ({ send: join(`m${i}`) }));
  const mock = await Mock.start({ connections: [{ on_connect: flood }, {}] });
  try {
    const client = await open({
      url: mock.channelUrl(), backoff: FAST, inboundCapacity: 100, reconnectWhenInboundFull: true,
    });
    await new Promise((r) => setTimeout(r, 300));
    assert.equal(connections(mock.events), 1);
    const names: string[] = [];
    for (let i = 0; i <= 100; i++) names.push(((await within(client.recv())) as any).username);
    assert.deepEqual(names, Array.from({ length: 101 }, (_, i) => `m${i}`));
    assert.ok(await mock.waitFor((e) => connections(e) === 2));
    assert.equal(client.dropped.inbound, 0);
  } finally {
    mock.stop();
  }
});

test("a message that is not JSON reaches recv by default", async () => {
  const mock = await Mock.start({ connections: [{ on_connect: [{ send_text: "not json" }, { send: join("ok") }] }] });
  try {
    const client = await open({ url: mock.channelUrl() });
    await assert.rejects(within(client.recv()), (e: unknown) => e instanceof DecodeError);
    assert.equal(client.dropped.undecodable, 0);
  } finally {
    mock.stop();
  }
});

test("skipUndecodable skips and counts", async () => {
  const mock = await Mock.start({ connections: [{ on_connect: [{ send_text: "not json" }, { send: join("ok") }] }] });
  try {
    const client = await open({ url: mock.channelUrl(), skipUndecodable: true });
    assert.equal(((await within(client.recv())) as any).username, "ok");
    assert.equal(client.dropped.undecodable, 1);
  } finally {
    mock.stop();
  }
});

test("an injected WebSocket constructor is used, with the handshake headers", async () => {
  const mock = await Mock.start({ connections: [{ on_connect: [{ send: join("ok") }] }] });
  try {
    const calls: Array<{ url: string; headers?: Record<string, string> }> = [];
    // The form of the `ws` package: (url, protocols, { headers }).
    class Injected {
      constructor(url: string, protocols?: string[], options?: { headers?: Record<string, string> }) {
        calls.push({ url, headers: options?.headers });
        return new WebSocket(url, { protocols, headers: options?.headers } as unknown as string[]);
      }
    }
    const client = await open({
      url: mock.channelUrl(), headers: { "x-key": "k1" },
      webSocket: Injected as unknown as WebSocketConstructor,
    });
    assert.equal(((await within(client.recv())) as any).username, "ok");
    assert.equal(calls.length, 1);
    assert.equal(calls[0].headers?.["x-key"], "k1");
    assert.ok(await mock.waitFor((e) => connections(e) === 1));
    const connected = mock.events.find((e) => e.event === "connected") as any;
    assert.equal(connected.headers["x-key"], "k1");
  } finally {
    mock.stop();
  }
});

test("heartbeat is ignored with the global WebSocket", async () => {
  const mock = await Mock.start();
  try {
    const client = await open({ url: mock.channelUrl(), heartbeat: { interval: 20, timeout: 20 } });
    await new Promise((r) => setTimeout(r, 150));
    assert.equal(client.state, "open");
    assert.equal(connections(mock.events), 1);
  } finally {
    mock.stop();
  }
});

test("an error with no close event fails the attempt (Node 22)", async () => {
  // Node 22's WebSocket fires only `error` when the handshake fails (GNA-T-0043).
  const mock = await Mock.start({ connections: [{ refuse_handshake: 401 }] });
  try {
    class ErrorOnly {
      constructor(url: string, protocols?: string[]) {
        const socket = new WebSocket(url, protocols);
        const add = socket.addEventListener.bind(socket) as (t: string, l: (e: any) => void, o?: unknown) => void;
        let opened = false;
        add("open", () => (opened = true));
        (socket as any).addEventListener = (type: string, listener: (e: any) => void, options?: unknown) => {
          if (type === "close") add(type, (e) => opened && listener(e), options);
          else add(type, listener, options);
        };
        return socket;
      }
    }
    await assert.rejects(
      within(Client.connect({ url: mock.channelUrl(), webSocket: ErrorOnly as unknown as WebSocketConstructor })),
      ConnectError,
    );
  } finally {
    mock.stop();
  }
});

test("a 20 MiB message arrives with the global WebSocket", async () => {
  // GNA-T-0051: Node's WebSocket has no size setting; check that it takes one.
  const mock = await Mock.start({ connections: [{ on_connect: [{ send_padded: { value: join("big"), bytes: 20 * 1024 * 1024 } }] }] });
  try {
    const client = await open({ url: mock.channelUrl() });
    const got = (await within(client.recv())) as any;
    assert.equal(got.username, "big");
  } finally {
    mock.stop();
  }
});

test("onReconnect gets the cause of each end", async () => {
  // GNA-T-0052. The global WebSocket gives no detail of a read error, so an
  // invalid frame is a drop here; ws.test.ts covers ReadError.
  const mock = await Mock.start({
    connections: [{ on_connect: [{ close: 4001 }] }, { on_connect: ["drop"] }, { on_connect: [{ send: join("back") }] }],
  });
  try {
    const causes: string[] = [];
    const client = await open({ url: mock.channelUrl(), backoff: FAST, onReconnect: (c) => causes.push(c) });
    assert.equal(((await within(client.recv())) as any).username, "back");
    assert.ok(causes[0].startsWith("the server closed the connection: code 4001"), causes.join(" | "));
    assert.equal(causes[1], "the connection dropped", causes.join(" | "));
  } finally {
    mock.stop();
  }
});

test("an end code ends the iteration cleanly", async () => {
  // GNA-T-0053
  const mock = await Mock.start({ connections: [{ on_connect: [{ send: join("last") }, { close: 1000 }] }] });
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST, endOnClose: [1000] });
    const got: string[] = [];
    await within((async () => {
      for await (const m of client) got.push((m as any).username);
    })());
    assert.deepEqual(got, ["last"]);
    await new Promise((r) => setTimeout(r, 100));
    assert.equal(connections(mock.events), 1);
  } finally {
    mock.stop();
  }
});

test("close returns within closeTimeout with a peer that does not answer", async () => {
  // GNA-T-0054
  const mock = await Mock.start({ connections: [{ stall_after_ms: 0 }] });
  try {
    const client = await Client.connect({ url: mock.channelUrl(), closeTimeout: 200 });
    const started = Date.now();
    await within(client.close(), 2000);
    assert.ok(Date.now() - started < 2000);
  } finally {
    mock.stop();
  }
});

test("http bases become websocket bases", () => {
  // GNA-T-0062
  assert.equal(wsBase("https://h/api"), "wss://h/api");
  assert.equal(wsBase("http://h"), "ws://h");
  assert.equal(wsBase("wss://h/v1"), "wss://h/v1");
  assert.equal(wsBase("ws://h"), "ws://h");
});

// GNA-T-0076: Node's global WebSocket has no size limit. The client checks
// the size after a message arrives, and warns once when a limit is set.
const paddedJoin = (bytes: number) => ({
  connections: [{ on_connect: [{ send_padded: { value: join("big"), bytes } }] }],
});

test("global WebSocket: a message over the limit stops the client, with one warning", async (t) => {
  const warn = t.mock.method(console, "warn", () => {});
  const mock = await Mock.start(paddedJoin(2 * 1024 * 1024));
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST, maxMessageBytes: 1024 * 1024 });
    await assert.rejects(within(client.recv()), (e: unknown) => e instanceof MessageTooLargeError);
    await new Promise((r) => setTimeout(r, 200));
    assert.equal(connections(mock.events), 1);
    assert.equal(warn.mock.callCount(), 1);
    assert.match(String(warn.mock.calls[0]?.arguments[0]), /checked only after a message arrives/);
  } finally {
    mock.stop();
  }
});

test("global WebSocket: the size is in UTF-8 bytes", async (t) => {
  t.mock.method(console, "warn", () => {});
  // 400 three-byte characters: fewer than 1000 UTF-16 units, more than 1000 bytes.
  const mock = await Mock.start({
    connections: [{ on_connect: [{ send: { ...join("x"), room: "€".repeat(400) } }] }],
  });
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST, maxMessageBytes: 1000 });
    await assert.rejects(within(client.recv()), (e: unknown) => e instanceof MessageTooLargeError);
  } finally {
    mock.stop();
  }
});

test("global WebSocket: no limit set, no warning, and a message under 64 MiB arrives", async (t) => {
  const warn = t.mock.method(console, "warn", () => {});
  const mock = await Mock.start(paddedJoin(2 * 1024 * 1024));
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST });
    assert.equal(((await within(client.recv())) as any).username, "big");
    assert.equal(warn.mock.callCount(), 0);
  } finally {
    mock.stop();
  }
});

// Request/reply (GNA-T-0084). The chat channel stands in: a `user.join` reply
// carries the correlation ID in `username`.
const byText: Correlation = { request: "/text", reply: "/username" };
const byUsername: Correlation = { request: "/username", reply: "/username" };

const chatMessage = (text?: string) => ({
  type: "chat.message",
  room: "lobby",
  timestamp: 1,
  username: "sam",
  ...(text === undefined ? {} : { text }),
});

const replyFrom = (from: string) => ({
  correlate: { value: { type: "user.join", room: "lobby" }, from, to: "/username" },
});

const replies = (...items: Array<[string, unknown[]]>) => ({
  connections: [{ replies: items.map(([tag, steps]) => ({ tag, steps })) }],
});

test("requests get their own replies out of order", async () => {
  const mock = await Mock.start(
    replies(
      ["chat.message", [{ later: { ms: 300, steps: [replyFrom("/text")] } }]],
      ["user.join", [replyFrom("/username")]],
    ),
  );
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST });
    const order: string[] = [];
    const ask = async (message: unknown, correlation: Correlation, name: string) => {
      const reply = await client.request(message, correlation);
      order.push(name);
      return reply as any;
    };
    const [slow, fast] = await within(Promise.all([ask(chatMessage(), byText, "slow"), ask(join("b-1"), byUsername, "fast")]));
    assert.deepEqual(order, ["fast", "slow"]);
    assert.equal(fast.username, "b-1");
    const id = slow.username as string;
    assert.equal(id.length, 36);
    assert.equal(id[14], "4");
    const sent = received(mock.events).filter((m: any) => m.type === "chat.message");
    assert.equal((sent[0] as any).text, id);
    // A matched reply does not reach recv.
    await assert.rejects(within(client.recv(), 200), /timed out/);
  } finally {
    mock.stop();
  }
});

test("a request times out and its late reply reaches recv", async () => {
  const mock = await Mock.start(replies(["chat.message", [{ later: { ms: 300, steps: [replyFrom("/text")] } }]]));
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST });
    await assert.rejects(client.request(chatMessage("late-1"), byText, { timeoutMs: 100 }), (e: unknown) => e instanceof RequestTimeoutError);
    assert.equal(((await within(client.recv())) as any).username, "late-1");
    assert.equal(client.dropped.lateReplies, 1);
  } finally {
    mock.stop();
  }
});

test("the config timeout applies", async () => {
  const mock = await Mock.start({});
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST, requestTimeout: 100 });
    await assert.rejects(within(client.request(join("x"), byUsername)), (e: unknown) => e instanceof RequestTimeoutError);
  } finally {
    mock.stop();
  }
});

test("a drop after the request went out fails it", async () => {
  const mock = await Mock.start({ connections: [{ replies: [{ tag: "user.join", steps: ["drop"] }] }, {}] });
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST });
    await assert.rejects(within(client.request(join("lost"), byUsername)), (e: unknown) => e instanceof ConnectionLostError);
    await mock.waitFor((e) => connections(e) === 2);
    await new Promise((r) => setTimeout(r, 200));
    assert.equal(received(mock.events).length, 1);
  } finally {
    mock.stop();
  }
});

test("close fails a waiting request", async () => {
  const mock = await Mock.start({});
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST });
    const pending = client.request(join("w"), byUsername);
    await new Promise((r) => setTimeout(r, 100));
    await client.close();
    await assert.rejects(pending, (e: unknown) => e instanceof ClosedError);
  } finally {
    mock.stop();
  }
});

test("a duplicate id in flight is refused, and an abort frees it", async () => {
  const mock = await Mock.start({});
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST });
    const abort = new AbortController();
    const first = client.request(join("dup"), byUsername, { signal: abort.signal });
    await assert.rejects(client.request(join("dup"), byUsername), (e: unknown) => e instanceof DuplicateIdError);
    abort.abort();
    await assert.rejects(first);
    await assert.rejects(client.request(join("dup"), byUsername, { timeoutMs: 50 }), (e: unknown) => e instanceof RequestTimeoutError);
  } finally {
    mock.stop();
  }
});

test("integer ids count up", async () => {
  const integer: Correlation = { request: "/reqid", reply: "/reqid", stringId: false };
  const mock = await Mock.start(replies(["user.join", [{ correlate: { value: join("r"), from: "/reqid" } }]]));
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST });
    const one = (await within(client.request(join("a"), integer))) as any;
    const two = (await within(client.request(join("b"), integer))) as any;
    assert.deepEqual([one.reqid, two.reqid], [1, 2]);
  } finally {
    mock.stop();
  }
});

test("a reply skips a full receiver that drops", async () => {
  const mock = await Mock.start({
    connections: [
      {
        on_connect: [{ send: join("1") }, { send: join("2") }],
        replies: [{ tag: "user.join", steps: [replyFrom("/username")] }],
      },
    ],
  });
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST, inboundCapacity: 1, dropInboundWhenFull: true });
    await new Promise((r) => setTimeout(r, 100));
    const reply = (await within(client.request(join("me"), byUsername))) as any;
    assert.equal(reply.username, "me");
    assert.equal(client.dropped.inbound, 1);
  } finally {
    mock.stop();
  }
});

// In order, with no correlation ID (GNA-T-0088): an echoed chat message is the reply.
const echoes: InOrder = { tag: "type", values: ["chat.message"] };

test("in-order replies match requests in order", async () => {
  const mock = await Mock.start({
    connections: [
      {
        on_connect: [{ later: { ms: 50, steps: [{ send: join("push") }] } }],
        // Immediate echoes: the mock answers in the order it reads.
        replies: [{ tag: "chat.message", steps: ["echo"] }],
      },
    ],
  });
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST });
    const [a, b] = (await within(
      Promise.all([client.requestInOrder(chatMessage("a"), echoes), client.requestInOrder(chatMessage("b"), echoes)]),
    )) as any[];
    assert.deepEqual([a.text, b.text], ["a", "b"]);
    assert.equal(((await within(client.recv())) as any).username, "push");
  } finally {
    mock.stop();
  }
});

test("an in-order request that timed out keeps its place", async () => {
  const mock = await Mock.start(replies(["chat.message", [{ later: { ms: 300, steps: ["echo"] } }]]));
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST });
    await assert.rejects(client.requestInOrder(chatMessage("a"), echoes, { timeoutMs: 100 }), (e: unknown) => e instanceof RequestTimeoutError);
    const b = (await within(client.requestInOrder(chatMessage("b"), echoes))) as any;
    assert.equal(b.text, "b");
    assert.equal(((await within(client.recv())) as any).text, "a");
    assert.equal(client.dropped.lateReplies, 1);
  } finally {
    mock.stop();
  }
});

test("a drop fails the in-order requests in flight", async () => {
  const mock = await Mock.start({
    connections: [{ replies: [{ tag: "chat.message", steps: [{ later: { ms: 100, steps: ["drop"] } }] }] }, {}],
  });
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST });
    const results = await within(
      Promise.allSettled([client.requestInOrder(chatMessage("a"), echoes), client.requestInOrder(chatMessage("b"), echoes)]),
    );
    for (const r of results) {
      assert.equal(r.status, "rejected");
      assert.ok((r as PromiseRejectedResult).reason instanceof ConnectionLostError, String((r as PromiseRejectedResult).reason));
    }
  } finally {
    mock.stop();
  }
});
