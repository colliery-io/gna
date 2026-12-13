// The TypeScript runtime with the `ws` package as its WebSocket (GNA-T-0037).
// `Config.webSocket` takes the `ws` class with no cast.

import assert from "node:assert/strict";
import { afterEach, test } from "node:test";

import { WebSocket as Ws } from "ws";

import { Client, MessageTooLargeError, ReadError, RefusedError, type Backoff, type Config } from "../src/index.js";
import { Mock, connections, received } from "./mock.js";

const FAST: Backoff = { initial: 20, max: 100, factor: 2 };
const WAIT = 5000;

const clients: Client[] = [];
afterEach(async () => {
  await Promise.all(clients.splice(0).map((c) => c.close()));
});

async function open(config: Config): Promise<Client> {
  const client = await Client.connect({ ...config, webSocket: Ws });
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

test("ws: headers go on the handshake, and text and binary frames decode", async () => {
  const mock = await Mock.start({
    connections: [{ on_connect: [{ send: join("text") }, { send_binary: join("binary") }] }],
  });
  try {
    const client = await open({ url: mock.channelUrl(), headers: { "x-key": "k1" } });
    assert.equal(((await within(client.recv())) as any).username, "text");
    assert.equal(((await within(client.recv())) as any).username, "binary");
    assert.ok(await mock.waitFor((e) => connections(e) === 1));
    const connected = mock.events.find((e) => e.event === "connected") as any;
    assert.equal(connected.headers["x-key"], "k1");
  } finally {
    mock.stop();
  }
});

test("ws: text and binary sends reach the server", async () => {
  const mock = await Mock.start();
  try {
    const client = await open({ url: mock.channelUrl() });
    client.send(join("one"));
    client.send(join("two"), { binary: true });
    assert.ok(await mock.waitFor((e) => received(e).length === 2));
    const got = mock.events.filter((e) => e.event === "received") as any[];
    assert.deepEqual(got.map((e) => [e.message.username, e.binary === true]), [["one", false], ["two", true]]);
  } finally {
    mock.stop();
  }
});

test("ws: the client reconnects after a drop", async () => {
  const mock = await Mock.start({
    connections: [{ on_connect: [{ sleep_ms: 50 }, "drop"] }, { on_connect: [{ send: join("again") }] }],
  });
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST });
    assert.equal(((await within(client.recv())) as any).username, "again");
    assert.ok(await mock.waitFor((e) => connections(e) === 2));
  } finally {
    mock.stop();
  }
});

test("ws: close waits for the close handshake", async () => {
  const mock = await Mock.start();
  try {
    const client = await open({ url: mock.channelUrl() });
    await within(client.close());
    assert.equal(client.state, "closed");
  } finally {
    mock.stop();
  }
});

test("ws: no global WebSocket is needed (Node 20)", async () => {
  const mock = await Mock.start({
    connections: [{ on_connect: [{ sleep_ms: 50 }, "drop"] }, { on_connect: [{ send: join("again") }] }],
  });
  const g = globalThis as Record<string, unknown>;
  const saved = { WebSocket: g.WebSocket, MessageEvent: g.MessageEvent, CloseEvent: g.CloseEvent };
  delete g.WebSocket;
  delete g.MessageEvent;
  delete g.CloseEvent;
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST });
    assert.equal(((await within(client.recv())) as any).username, "again");
    await within(client.close());
  } finally {
    Object.assign(g, saved);
    mock.stop();
  }
});


test("ws: a refused first handshake rejects connect with its status", async () => {
  const mock = await Mock.start({ connections: [{ refuse_handshake: 401 }] });
  try {
    await assert.rejects(
      within(Client.connect({ url: mock.channelUrl(), webSocket: Ws })),
      (e: unknown) => e instanceof RefusedError && e.status === 401,
    );
  } finally {
    mock.stop();
  }
});

test("ws: a refused reconnect stops the client", async () => {
  const mock = await Mock.start({ connections: [{ on_connect: ["drop"] }, { refuse_handshake: 403 }] });
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST });
    await assert.rejects(within(client.recv()), (e: unknown) => e instanceof RefusedError && e.status === 403);
  } finally {
    mock.stop();
  }
});

test("ws: fewer refusals than maxRefusals are retried", async () => {
  const mock = await Mock.start({
    connections: [{ on_connect: ["drop"] }, { refuse_handshake: 403 }, { on_connect: [{ send: join("in") }] }],
  });
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST, maxRefusals: 2 });
    assert.equal(((await within(client.recv())) as any).username, "in");
  } finally {
    mock.stop();
  }
});

test("ws: the handshake holds the response headers", async () => {
  const mock = await Mock.start({ connections: [{ response_headers: { "X-Capabilities": "a,b" } }] });
  try {
    const client = await open({ url: mock.channelUrl() });
    assert.equal(client.handshake?.headers["x-capabilities"], "a,b");
  } finally {
    mock.stop();
  }
});

test("ws: pings keep a quiet connection up", async () => {
  const mock = await Mock.start();
  try {
    let pongs = 0;
    class Counting extends Ws {
      constructor(...args: ConstructorParameters<typeof Ws>) {
        super(...args);
        this.on("pong", () => (pongs += 1));
      }
    }
    await Client.connect({ url: mock.channelUrl(), webSocket: Counting, heartbeat: { interval: 30, timeout: 100 } })
      .then((c) => clients.push(c));
    await new Promise((r) => setTimeout(r, 300));
    assert.ok(pongs >= 3, `pongs: ${pongs}`);
    assert.equal(connections(mock.events), 1);
  } finally {
    mock.stop();
  }
});

test("ws: a missing pong reconnects", async () => {
  const mock = await Mock.start({ connections: [{ stall_after_ms: 0 }, { on_connect: [{ send: join("back") }] }] });
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST, heartbeat: { interval: 30, timeout: 60 } });
    assert.equal(((await within(client.recv())) as any).username, "back");
    assert.ok(await mock.waitFor((e) => connections(e) === 2));
  } finally {
    mock.stop();
  }
});

const padded = (bytes: number) => ({
  connections: [{ on_connect: [{ send_padded: { value: join("big"), bytes } }] }],
});

test("ws: a 20 MiB message arrives with the default limit", async () => {
  const mock = await Mock.start(padded(20 * 1024 * 1024));
  try {
    const client = await open({ url: mock.channelUrl() });
    const got = (await within(client.recv())) as any;
    assert.equal(got.username, "big");
    assert.ok(got.pad.length > 20_000_000);
  } finally {
    mock.stop();
  }
});

test("ws: a message over the limit stops the client, with no warning", async (t) => {
  // ws applies the limit before it reads a message (GNA-T-0076).
  const warn = t.mock.method(console, "warn", () => {});
  const mock = await Mock.start(padded(2 * 1024 * 1024));
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST, maxMessageBytes: 1024 * 1024 });
    await assert.rejects(within(client.recv()), (e: unknown) => e instanceof MessageTooLargeError);
    await new Promise((r) => setTimeout(r, 200));
    assert.equal(connections(mock.events), 1);
    assert.equal(warn.mock.callCount(), 0);
  } finally {
    mock.stop();
  }
});

test("ws: a read error carries the reason of ws", async () => {
  const mock = await Mock.start({ connections: [{ on_connect: ["send_invalid_utf8"] }, { on_connect: [{ send: join("back") }] }] });
  try {
    const causes: string[] = [];
    const client = await open({ url: mock.channelUrl(), backoff: FAST, onReconnect: (c) => causes.push(c) });
    await assert.rejects(within(client.recv()), (e: unknown) => e instanceof ReadError && /UTF-8/.test(String(e)));
    assert.ok(causes[0]?.startsWith("a read failed"), causes.join(" | "));
    assert.equal(((await within(client.recv())) as any).username, "back");
  } finally {
    mock.stop();
  }
});

test("ws: close returns within closeTimeout with a peer that does not answer", async () => {
  const mock = await Mock.start({ connections: [{ stall_after_ms: 0 }] });
  try {
    const client = await Client.connect({ url: mock.channelUrl(), webSocket: Ws, closeTimeout: 200 });
    await within(client.close(), 2000);
  } finally {
    mock.stop();
  }
});

test("ws: a request gets its reply (GNA-T-0084)", async () => {
  const mock = await Mock.start({
    connections: [
      {
        replies: [
          {
            tag: "user.join",
            steps: [{ correlate: { value: { type: "user.join", room: "lobby" }, from: "/username", to: "/username" } }],
          },
        ],
      },
    ],
  });
  try {
    const client = await open({ url: mock.channelUrl(), backoff: FAST });
    const reply = (await within(client.request(join("ws-1"), { request: "/username", reply: "/username" }))) as any;
    assert.equal(reply.username, "ws-1");
  } finally {
    mock.stop();
  }
});
