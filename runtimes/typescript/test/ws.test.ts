// The TypeScript runtime with the `ws` package as its WebSocket (GNA-T-0037).
// `Config.webSocket` takes the `ws` class with no cast.

import assert from "node:assert/strict";
import { afterEach, test } from "node:test";

import { WebSocket as Ws } from "ws";

import { Client, type Backoff, type Config } from "../src/index.js";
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
