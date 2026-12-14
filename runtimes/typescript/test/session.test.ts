// What follows a session that ended (GNA-T-0103). The Rust and Python
// runtimes test the same table.

import assert from "node:assert/strict";
import { test } from "node:test";

import { ClosedByServerError, MessageTooLargeError, afterSession, type Ended } from "../src/index.js";

const config = { endOnClose: [1000, 4000], stopOnClose: [4000, 4401] };
const close = (code: number): Ended => ({ code, reason: "r", tooLarge: null, readError: null });
const dropped = close(1006);
const tooLarge: Ended = { ...dropped, tooLarge: "big" };

test("a closed client stays closed", () => {
  for (const ended of [close(1000), close(4401), tooLarge, dropped]) {
    assert.equal(afterSession(ended, config, true), "closed");
  }
});

test("a message over the limit stops", () => {
  assert.ok(afterSession(tooLarge, config, false) instanceof MessageTooLargeError);
  assert.ok(afterSession({ ...close(1000), tooLarge: "big" }, config, false) instanceof MessageTooLargeError);
});

test("an end code ends the stream and wins over a stop code", () => {
  assert.equal(afterSession(close(1000), config, false), "end");
  assert.equal(afterSession(close(4000), config, false), "end");
});

test("a stop code stops", () => {
  const error = afterSession(close(4401), config, false);
  assert.ok(error instanceof ClosedByServerError);
  assert.deepEqual([error.code, error.reason], [4401, "r"]);
});

test("anything else reconnects", () => {
  assert.equal(afterSession(close(1011), config, false), "reconnect");
  assert.equal(afterSession(dropped, config, false), "reconnect");
  assert.equal(afterSession({ ...dropped, readError: "bad frame" }, config, false), "reconnect");
  assert.equal(afterSession(dropped, {}, false), "reconnect");
});
