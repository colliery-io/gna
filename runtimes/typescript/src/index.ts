// The runtime of the TypeScript SDKs that Gná generates.
//
// A `Client` holds one WebSocket connection with the global `WebSocket`
// (Node 22+ and browsers), or the constructor in `Config.webSocket`, and
// keeps it up: it reconnects with exponential
// backoff and jitter, and sends auth on each handshake.
//
// Behaviour shared with the Rust and Python runtimes (GNA-A-0003):
// - while the client reconnects, sends wait in a buffer (100 messages by
//   default) and go out in order after it reconnects; a full buffer fails the
//   send with `BufferFullError`;
// - the client stops reconnecting when it is closed or after `maxAttempts`;
// - the first connect does not retry.
// Options amend these rules, with the defaults kept (GNA-A-0004): close codes
// that stop the client, and a retry of the first connect.
//
// Two limits of the standard WebSocket API:
// - it cannot send pings and hides the server's pings, so the heartbeat is an
//   idle timeout, off by default;
// - it gives no handshake status, so a refused handshake looks like any other
//   failure and counts toward `maxAttempts`.
// With the `ws` package in `Config.webSocket`, the runtime uses what `ws`
// gives (GNA-T-0038): the handshake status (`RefusedError`, `maxRefusals`),
// the response headers, and pings (`heartbeat`).

/** The wait before a reconnect attempt, in milliseconds. */
export interface Backoff {
  initial: number;
  max: number;
  factor: number;
}

export const defaultBackoff: Backoff = { initial: 250, max: 30_000, factor: 2 };

/**
 * The wait before reconnect attempt `attempt` (1 is the first):
 * `initial * factor ** (attempt - 1)`, at most `max`, times a value from 0.5
 * to 1.
 */
export function backoffDelay(backoff: Backoff, attempt: number, random: number): number {
  const base = backoff.initial * backoff.factor ** Math.max(attempt - 1, 0);
  const r = Math.min(Math.max(random, 0), 1);
  return Math.min(base, backoff.max) * (0.5 + 0.5 * r);
}

export interface Config {
  url: string;
  /** Query parameters added to the URL of each handshake. */
  query?: Record<string, string>;
  /** Subprotocols of each handshake. A token can go here in a browser. */
  protocols?: string[];
  /** Headers of each handshake. Node only: browsers cannot set them. */
  headers?: Record<string, string>;
  backoff?: Backoff;
  /**
   * Reconnect when no message comes for this many milliseconds. Off by
   * default: turn it on when the server sends regular messages.
   */
  idleTimeout?: number | null;
  /** The most messages that wait while the client reconnects. */
  sendBuffer?: number;
  /** Stop after this many failed reconnect attempts in a row. */
  maxAttempts?: number | null;
  /**
   * Messages to send first on each connection, before those that wait, such
   * as a `hello`. It can be async.
   */
  onOpen?: (handshake: Handshake) => unknown[] | Promise<unknown[]>;
  /**
   * A hook that runs before each handshake, the first and each reconnect,
   * such as one that mints a single-use ticket. A throw fails the attempt;
   * a throw of `AuthStopError` stops the client.
   */
  auth?: () => Auth | Promise<Auth>;
  /** Close codes from the server that stop the client (no reconnect). */
  stopOnClose?: number[];
  /**
   * Close codes from the server that end the client with no error: the
   * iteration is done, as for a stream that ends on purpose (GNA-T-0053).
   * A code here wins over `stopOnClose`.
   */
  endOnClose?: number[];
  /**
   * Stop after this many refused handshakes (HTTP 4xx) in a row (default 1,
   * GNA-A-0003). Only with `ws`: the standard API gives no status.
   */
  maxRefusals?: number;
  /**
   * Send a ping each `interval` ms and reconnect when no pong comes in
   * `timeout` ms. Only with `ws`: the standard API cannot send pings, so it
   * is ignored there (use `idleTimeout`).
   */
  heartbeat?: { interval: number; timeout: number } | null;
  /**
   * The largest message to accept, in bytes. Unset: the document's value,
   * else 64 MiB. A value set here wins over the document's (GNA-T-0067). With `ws`
   * it is its `maxPayload`: `ws` refuses the message before it is read. A
   * browser or Node's global WebSocket has no setting: the client checks the
   * size after the message arrives, and warns once at connect when a limit is
   * set (GNA-T-0076). A larger message stops the client with
   * `MessageTooLargeError` (GNA-T-0051).
   */
  maxMessageBytes?: number;
  /**
   * Called with the cause each time a connection ends and the client
   * reconnects, such as "the connection dropped" (GNA-T-0052).
   */
  onReconnect?: (cause: string) => void;
  /** How long a request waits for its reply, in milliseconds (30 000 by default, GNA-T-0084). */
  requestTimeout?: number;
  /**
   * How long `close()` waits for the server's close frame, in milliseconds
   * (5000 by default). Then the socket is dropped (GNA-T-0054).
   */
  closeTimeout?: number;
  /**
   * Retry the first connect too, like a reconnect. Off by default
   * (GNA-A-0003). The standard API gives no handshake status, so a refused
   * handshake counts as a failed attempt toward `maxAttempts`.
   */
  retryFirstConnect?: boolean;
  /**
   * Send what waits across a reconnect (default, GNA-A-0003). `false`: no
   * message crosses a reconnect; what waited is dropped and counted.
   */
  replay?: boolean;
  /**
   * Keep at most `inboundCapacity` unread messages, and drop and count the
   * rest. Off by default: unread messages are kept.
   */
  dropInboundWhenFull?: boolean;
  /**
   * Close and reconnect when `inboundCapacity` messages wait unread, so the
   * server sends again what was not acked and nothing unread is dropped. The
   * reconnect waits until there is room again.
   */
  reconnectWhenInboundFull?: boolean;
  inboundCapacity?: number;
  /**
   * Skip a message that is not JSON, and count it in `Dropped.undecodable`.
   * Off by default: `recv` rejects with `DecodeError`. The generated
   * decoders check only the tag, so they do not fail.
   */
  skipUndecodable?: boolean;
  /**
   * The WebSocket constructor. The global `WebSocket` by default. Give one
   * where there is no global, such as the `ws` package on Node 20. It is
   * called as `new webSocket(url, protocols, { headers })`, the form of `ws`.
   */
  webSocket?: WebSocketConstructor;
}

/**
 * The part of a WebSocket that the runtime uses. The global `WebSocket` and
 * that of `ws` both have it.
 */
export interface WebSocketLike {
  readonly readyState: number;
  readonly protocol: string;
  binaryType: string;
  send(data: string | Uint8Array): void;
  close(code?: number, reason?: string): void;
  // A method, so that the overloads of `ws` and the DOM fit.
  addEventListener(type: string, listener: (event: any) => void, options?: { once?: boolean }): void;
}

/** A WebSocket constructor, such as the global one or that of `ws`. */
export type WebSocketConstructor = new (
  url: string,
  protocols?: string[],
  options?: { headers?: Record<string, string>; maxPayload?: number },
) => WebSocketLike;

/** The Node events and methods of a `ws` socket, when it has them. */
interface WsExtras {
  on(event: string, listener: (...args: any[]) => void): unknown;
  ping?: () => void;
  terminate?: () => void;
}

function wsExtras(socket: WebSocketLike): WsExtras | null {
  const s = socket as unknown as Partial<WsExtras>;
  return typeof s.on === "function" ? (s as WsExtras) : null;
}

// The values of `WebSocket.readyState`, so that no global is needed.
const OPEN = 1;
const CLOSED = 3;

/** Counts of dropped messages. */
export interface Dropped {
  outbound: number;
  inbound: number;
  /** Messages that were not JSON, with `skipUndecodable`. */
  undecodable: number;
  /** Replies that came after their request timed out or was aborted. They go to `recv`. */
  lateReplies: number;
}

/**
 * Where a request and its reply hold the correlation ID: JSON pointers, such
 * as `/reqid` (GNA-T-0084).
 */
export interface Correlation {
  request: string;
  reply: string;
  /** A string ID (a UUID) when the client makes one; else an integer. Default true. */
  stringId?: boolean;
}

function pointerTokens(pointer: string): string[] {
  return pointer.split("/").slice(1).map((t) => t.replace(/~1/g, "/").replace(/~0/g, "~"));
}

function pointerGet(value: unknown, pointer: string): unknown {
  let current: unknown = value;
  for (const token of pointerTokens(pointer)) {
    if (current !== null && typeof current === "object" && token in (current as object)) {
      current = (current as Record<string, unknown>)[token];
    } else {
      return undefined;
    }
  }
  return current;
}

function pointerSet(value: Record<string, unknown>, pointer: string, next: unknown): void {
  const tokens = pointerTokens(pointer);
  let current: Record<string, unknown> = value;
  for (const token of tokens.slice(0, -1)) {
    const child = current[token];
    if (child === null || typeof child !== "object") current[token] = {};
    current = current[token] as Record<string, unknown>;
  }
  current[tokens[tokens.length - 1]!] = next;
}

function uuid(): string {
  const c = (globalThis as { crypto?: { randomUUID?: () => string } }).crypto;
  if (c?.randomUUID) return c.randomUUID();
  const hex = Array.from({ length: 32 }, () => Math.floor(Math.random() * 16).toString(16));
  hex[12] = "4";
  hex[16] = (8 + Math.floor(Math.random() * 4)).toString(16);
  const s = hex.join("");
  return `${s.slice(0, 8)}-${s.slice(8, 12)}-${s.slice(12, 16)}-${s.slice(16, 20)}-${s.slice(20)}`;
}

/**
 * How an in-order reply is known: the value of its `tag` property is one of
 * `values`. No tag: each inbound value is a reply (GNA-T-0088).
 */
export interface InOrder {
  tag: string | null;
  values: unknown[];
}

/** The key of an in-order request in the outbox. A JSON ID never starts so. */
const FIFO_KEY = "fifo#";

/** An in-order request; `entry` is null once it timed out after it went out. */
interface FifoWaiting {
  id: number;
  replies: InOrder;
  sent: boolean;
  entry: { resolve: (value: unknown) => void; reject: (error: Error) => void } | null;
}

interface Waiting {
  reply: string;
  sent: boolean;
  resolve: (value: unknown) => void;
  reject: (error: Error) => void;
}

/**
 * A WebSocket base URL from a server URL: `https://` becomes `wss://` and
 * `http://` becomes `ws://`; other URLs stay as they are. The generated
 * clients build their URLs with it, so a REST base URL works too (GNA-T-0062).
 */
export function wsBase(server: string): string {
  if (server.startsWith("https://")) return "wss://" + server.slice("https://".length);
  if (server.startsWith("http://")) return "ws://" + server.slice("http://".length);
  return server;
}

/** A close frame from the server. */
export interface Close {
  code: number;
  reason: string;
}

/** Auth for one handshake. It adds to the query, subprotocols and headers. */
export interface Auth {
  query?: Record<string, string>;
  protocols?: string[];
  /** Node only: browsers cannot set handshake headers. */
  headers?: Record<string, string>;
}

/** Add `Authorization: Basic <user:password>` to the handshake headers (Node only). */
export function basic(config: Config, user: string, password: string): Config {
  const value = btoa(String.fromCharCode(...new TextEncoder().encode(`${user}:${password}`)));
  return { ...config, headers: { ...config.headers, Authorization: `Basic ${value}` } };
}

/**
 * What the server answered to a handshake. The standard WebSocket API hides
 * the response headers, so `headers` is empty there; with `ws` it holds them,
 * by lower-case name.
 */
export interface Handshake {
  protocol: string | null;
  headers: Record<string, string>;
}

/** Add `Authorization: Bearer <token>` to the handshake headers (Node only). */
export function bearer(config: Config, token: string): Config {
  return { ...config, headers: { ...config.headers, Authorization: `Bearer ${token}` } };
}

export type State = "connecting" | "open" | "reconnecting" | "closed";

export class GnaError extends Error {
  constructor(message: string) {
    super(message);
    this.name = new.target.name;
  }
}
export class ConnectError extends GnaError {}
export class BufferFullError extends GnaError {}
export class ClosedError extends GnaError {}
export class DecodeError extends GnaError {}
export class EncodeError extends GnaError {}
export class ClosedByServerError extends GnaError {
  constructor(readonly code: number, readonly reason: string) {
    super(`the server closed the connection with code ${code}: ${reason}`);
  }
}
/**
 * Throw it in an auth hook to stop the client, for example when the key is
 * revoked. `connect` or `recv` gets it. Any other throw fails only the attempt.
 */
export class AuthStopError extends GnaError {}
/** The server refused the handshake with an HTTP 4xx status (with `ws` only). */
export class RefusedError extends GnaError {
  constructor(readonly status: number) {
    super(`the server refused the handshake: HTTP ${status}`);
  }
}
/**
 * A read failed for a reason other than a lost connection, such as a
 * protocol error of the server. The client reconnects after it (GNA-T-0052).
 */
export class ReadError extends GnaError {}

/** No reply came within the request's timeout (GNA-T-0084). */
export class RequestTimeoutError extends GnaError {}

/** The connection dropped after the request went out, so its reply is lost (GNA-T-0084). */
export class ConnectionLostError extends GnaError {}

/** A request with this correlation ID is already waiting (GNA-T-0084). */
export class DuplicateIdError extends GnaError {}

/** A message was larger than `Config.maxMessageBytes` (close code 1009). */
export class MessageTooLargeError extends GnaError {}

/**
 * The size of a message in bytes: UTF-8 bytes of a text message, the length
 * of a binary one. Counts the text only when its length cannot settle the
 * answer: each UTF-16 unit is 1 to 3 UTF-8 bytes.
 */
function messageBytes(data: unknown, limit: number): number {
  if (typeof data !== "string") return (data as ArrayBuffer).byteLength ?? 0;
  if (data.length > limit || data.length * 3 <= limit) return data.length;
  return new TextEncoder().encode(data).length;
}

/** The default of `Config.maxMessageBytes`: 64 MiB. */
export const defaultMaxMessageBytes = 64 * 1024 * 1024;

export class GaveUpError extends GnaError {
  constructor(readonly attempts: number) {
    super(`the client stopped after ${attempts} failed attempts`);
  }
}

/** One connection attempt: its socket, and what the events of the socket said. */
interface Attempt {
  readonly socket: WebSocketLike;
  readonly extras: WsExtras | null;
  /** The first connect of the client. */
  readonly first: boolean;
  /** An attempt that is not the newest one is ignored. */
  readonly generation: number;
  /** The promise of `open`. */
  readonly resolve: () => void;
  readonly reject: (error: GnaError) => void;
  opened: boolean;
  /**
   * The attempt ends once: on the close event, or on an error before the
   * socket opens. Node 22's WebSocket fires only `error` when a handshake
   * fails, with no `close` (GNA-T-0043).
   */
  ended: boolean;
  /**
   * `ws` reports a message over maxPayload as an error, then a close with
   * 1006, not 1009.
   */
  tooLarge: boolean;
  /**
   * An error after open with a message is a read error (`ws` gives one).
   * Node's global WebSocket also fires a bare error on a plain drop, so an
   * error with no message is a drop.
   */
  readError: string | null;
  /** The HTTP status of a handshake that the server refused. */
  refused: number | null;
  /** The headers of the handshake response. */
  headers: Record<string, string>;
}

/** How a session (one open connection) ended. */
export interface Ended {
  /** The close code; 1006 when no close frame came. */
  code: number;
  reason: string;
  /** A message was over the size limit: the text of the error. */
  tooLarge: string | null;
  /** A read failed: the detail. The caller gets a `ReadError`. */
  readError: string | null;
}

/**
 * Decide what follows a session that ended. An error stops the client. The
 * rules, in order; the Rust (`after_session`) and Python (`_after_session`)
 * runtimes have the same ones (Rust has rule 2 before rule 1):
 *
 * 1. a client that the caller closed stays closed;
 * 2. an error that a reconnect does not mend (a message over the size limit)
 *    stops the client;
 * 3. a close code of `endOnClose` ends the stream with no error;
 * 4. a close code of `stopOnClose` stops the client with
 *    `ClosedByServerError`;
 * 5. anything else reconnects.
 *
 * @internal
 */
export function afterSession(
  ended: Ended,
  config: Pick<Config, "endOnClose" | "stopOnClose">,
  closed: boolean,
): "closed" | "end" | "reconnect" | GnaError {
  if (closed) return "closed";
  if (ended.tooLarge !== null) return new MessageTooLargeError(ended.tooLarge);
  if ((config.endOnClose ?? []).includes(ended.code)) return "end";
  if ((config.stopOnClose ?? []).includes(ended.code)) return new ClosedByServerError(ended.code, ended.reason);
  return "reconnect";
}

/** The cause of an end, for `onReconnect` (GNA-T-0052). */
function endCause(ended: Ended): string {
  if (ended.readError !== null) return `a read failed: ${ended.readError}`;
  if (ended.code === 1006) return "the connection dropped";
  return `the server closed the connection: code ${ended.code}${ended.reason ? ` ${ended.reason}` : ""}`;
}

/** The headers of a handshake response, with lower-case names. */
function responseHeaders(headers: Record<string, string | string[] | undefined> = {}): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [name, value] of Object.entries(headers)) {
    if (value !== undefined) out[name.toLowerCase()] = Array.isArray(value) ? value.join(", ") : value;
  }
  return out;
}


type Item = { value: unknown } | { error: GnaError } | { end: true };

/** A connection that sends and receives JSON values. */
export class Client {
  private readonly config: Config;
  /** JSON text, and whether it goes in a binary frame. */
  private readonly outbox: Array<{ text: string; binary: boolean; request?: string }> = [];
  /** Requests that wait for their reply, by the ID as JSON (GNA-T-0084). */
  private readonly waiting = new Map<string, Waiting>();
  /** IDs and reply pointers of requests that timed out or were aborted (newest 256). */
  private readonly expired: Array<[string, string]> = [];
  private counter = 0;
  private lateReplies = 0;
  /** In-order requests, oldest first (GNA-T-0088). */
  private fifo: FifoWaiting[] = [];
  private readonly inbox: Item[] = [];
  private waiters: Array<(item: Item) => void> = [];
  private socket: WebSocketLike | null = null;
  private connected = false;
  private closed = false;
  private _state: State = "connecting";
  private attempt = 0;
  private refusals = 0;
  private pinger: ReturnType<typeof setInterval> | null = null;
  private pongWait: ReturnType<typeof setTimeout> | null = null;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private idle: ReturnType<typeof setTimeout> | null = null;
  /** Events of an older socket are ignored. */
  private generation = 0;
  private _handshake: Handshake | null = null;
  private _lastClose: Close | null = null;
  private droppedOutbound = 0;
  private droppedInbound = 0;
  private undecodable = 0;
  /** The `connect` call that waits for the first connection. */
  private first: { resolve: () => void; reject: (e: GnaError) => void } | null = null;

  private constructor(config: Config) {
    this.config = config;
  }

  /** Open the connection. Rejects when the first connection fails. */
  static async connect(config: Config): Promise<Client> {
    // A limit that the WebSocket cannot apply before a message is read
    // (GNA-T-0076): say so once, at connect.
    if (config.maxMessageBytes !== undefined && !config.webSocket) {
      console.warn(
        `gna: maxMessageBytes (${config.maxMessageBytes}) is checked only after a message arrives: ` +
          "this WebSocket has no size limit. Give the ws package in Config.webSocket to limit memory.",
      );
    }
    const client = new Client(config);
    await new Promise<void>((resolve, reject) => {
      client.first = { resolve, reject };
      client.open(true).catch((e) => client.fail(e instanceof GnaError ? e : new ConnectError(String(e))));
    });
    return client;
  }

  /** The last close frame from the server, with its code. */
  get lastClose(): Close | null {
    return this._lastClose;
  }

  /** Stop with an error: `connect` gets it before the first connection, else `recv`. */
  private fail(error: GnaError): void {
    this.closed = true;
    if (this.first) {
      const first = this.first;
      this.first = null;
      this._state = "closed";
      first.reject(error);
      return;
    }
    this.push({ error });
    this.end();
  }

  get state(): State {
    return this._state;
  }

  /** What the server answered to the current connection's handshake. */
  get handshake(): Handshake | null {
    return this._handshake;
  }

  /**
   * Queue a JSON value. It goes out at once when the client is connected, or
   * after it reconnects (GNA-A-0003).
   */
  /**
   * With `binary`, the JSON goes in a binary frame, for a server that reads
   * binary frames.
   */
  send(message: unknown, options: { binary?: boolean } = {}): void {
    if (this.closed) throw new ClosedError("the client is closed");
    let text: string;
    try {
      text = JSON.stringify(message);
    } catch (e) {
      throw new EncodeError(String(e));
    }
    if (!this.connected && this.outbox.length >= (this.config.sendBuffer ?? 100)) {
      throw new BufferFullError("the send buffer is full while the client reconnects");
    }
    this.outbox.push({ text, binary: options.binary ?? false });
    this.flush();
  }

  /**
   * Send only when connected. `false` when not connected: the caller can send
   * the message another way.
   */
  trySend(message: unknown, options: { binary?: boolean } = {}): boolean {
    if (!this.connected) return false;
    this.send(message, options);
    return true;
  }

  /**
   * Messages dropped: outbound with `replay` off, inbound with
   * `dropInboundWhenFull`, undecodable with `skipUndecodable`.
   */
  get dropped(): Dropped {
    return {
      outbound: this.droppedOutbound,
      inbound: this.droppedInbound,
      undecodable: this.undecodable,
      lateReplies: this.lateReplies,
    };
  }

  /**
   * Send a request and wait for its reply (GNA-T-0084, GNA-A-0005). The correlation ID goes
   * at `correlation.request` in the message: the caller's value when it is
   * there and not null, else one the client makes. The reply is the inbound
   * value with the same ID at `correlation.reply`; it goes only here, not to
   * `recv`. `timeoutMs` defaults to `Config.requestTimeout`. Rejects with
   * `RequestTimeoutError`; `ConnectionLostError` when the connection dropped
   * after the request went out (one still queued goes out after the
   * reconnect); `ClosedError` when the client closes. An `AbortSignal` stops
   * the wait.
   */
  request(
    message: unknown,
    correlation: Correlation,
    options: { timeoutMs?: number; signal?: AbortSignal } = {},
  ): Promise<unknown> {
    if (this.closed) return Promise.reject(new ClosedError("the client is closed"));
    const copy = JSON.parse(JSON.stringify(message ?? {})) as Record<string, unknown>;
    let id = pointerGet(copy, correlation.request);
    if (id === undefined || id === null) {
      this.counter += 1;
      id = correlation.stringId === false ? this.counter : uuid();
      pointerSet(copy, correlation.request, id);
    }
    const key = JSON.stringify(id);
    if (this.waiting.has(key)) {
      return Promise.reject(new DuplicateIdError(`a request with correlation ID ${key} is already waiting`));
    }
    return new Promise<unknown>((resolve, reject) => {
      let timer: ReturnType<typeof setTimeout> | null = null;
      const forget = () => {
        if (timer) clearTimeout(timer);
        options.signal?.removeEventListener("abort", onAbort);
      };
      const expire = () => {
        if (this.waiting.get(key) !== entry) return;
        this.waiting.delete(key);
        this.expired.push([key, correlation.reply]);
        if (this.expired.length > 256) this.expired.shift();
      };
      const onAbort = () => {
        forget();
        expire();
        reject(options.signal?.reason ?? new Error("aborted"));
      };
      const entry: Waiting = {
        reply: correlation.reply,
        sent: false,
        resolve: (value) => {
          forget();
          resolve(value);
        },
        reject: (error) => {
          forget();
          reject(error);
        },
      };
      if (options.signal?.aborted) {
        reject(options.signal.reason ?? new Error("aborted"));
        return;
      }
      this.waiting.set(key, entry);
      options.signal?.addEventListener("abort", onAbort, { once: true });
      const limit = options.timeoutMs ?? this.config.requestTimeout ?? 30_000;
      timer = setTimeout(() => {
        expire();
        forget();
        reject(new RequestTimeoutError(`no reply within ${limit} ms`));
      }, limit);
      try {
        if (!this.connected && this.outbox.length >= (this.config.sendBuffer ?? 100)) {
          throw new BufferFullError("the send buffer is full while the client reconnects");
        }
        this.outbox.push({ text: JSON.stringify(copy), binary: false, request: key });
        this.flush();
      } catch (e) {
        this.waiting.delete(key);
        entry.reject(e as Error);
      }
    });
  }

  /**
   * Send a request whose reply comes in order, with no correlation ID
   * (GNA-T-0088): the next inbound value that `replies` matches answers the
   * oldest waiting request. A request that timed out keeps its place, so its
   * late reply goes to `recv`. Timeouts, reconnects and close work as for
   * `request`.
   */
  requestInOrder(
    message: unknown,
    replies: InOrder,
    options: { timeoutMs?: number; signal?: AbortSignal } = {},
  ): Promise<unknown> {
    if (this.closed) return Promise.reject(new ClosedError("the client is closed"));
    let text: string;
    try {
      text = JSON.stringify(message);
    } catch (e) {
      return Promise.reject(new EncodeError(String(e)));
    }
    this.counter += 1;
    const id = this.counter;
    const key = `${FIFO_KEY}${id}`;
    return new Promise<unknown>((resolve, reject) => {
      let timer: ReturnType<typeof setTimeout> | null = null;
      const forget = () => {
        if (timer) clearTimeout(timer);
        options.signal?.removeEventListener("abort", onAbort);
      };
      // The wait ends with no reply: keep the place of a request that went out.
      const leave = () => {
        const index = this.fifo.indexOf(waiting);
        if (index < 0) return;
        if (waiting.sent) {
          waiting.entry = null;
        } else {
          this.fifo.splice(index, 1);
          const at = this.outbox.findIndex((o) => o.request === key);
          if (at >= 0) this.outbox.splice(at, 1);
        }
      };
      const onAbort = () => {
        forget();
        leave();
        reject(options.signal?.reason ?? new Error("aborted"));
      };
      const waiting: FifoWaiting = {
        id,
        replies,
        sent: false,
        entry: {
          resolve: (value) => {
            forget();
            resolve(value);
          },
          reject: (error) => {
            forget();
            reject(error);
          },
        },
      };
      if (options.signal?.aborted) {
        reject(options.signal.reason ?? new Error("aborted"));
        return;
      }
      if (!this.connected && this.outbox.length >= (this.config.sendBuffer ?? 100)) {
        reject(new BufferFullError("the send buffer is full while the client reconnects"));
        return;
      }
      this.fifo.push(waiting);
      options.signal?.addEventListener("abort", onAbort, { once: true });
      const limit = options.timeoutMs ?? this.config.requestTimeout ?? 30_000;
      timer = setTimeout(() => {
        forget();
        leave();
        reject(new RequestTimeoutError(`no reply within ${limit} ms`));
      }, limit);
      this.outbox.push({ text, binary: false, request: key });
      this.flush();
    });
  }

  /** Give an inbound value to its request, when it is a reply. A late reply is counted and goes on. */
  private takeReply(value: unknown): boolean {
    if (this.waiting.size === 0 && this.expired.length === 0 && this.fifo.length === 0) return false;
    const inOrder = this.takeInOrder(value);
    if (inOrder !== null) return inOrder;
    if (this.takeCorrelated(value)) return true;
    this.countLate(value);
    return false;
  }

  /**
   * In order (GNA-T-0088): a value of a reply type answers the oldest
   * request. Null when the value is not such a reply; false when its request
   * no longer waits (a late reply).
   */
  private takeInOrder(value: unknown): boolean | null {
    const front = this.fifo[0];
    if (!front) return null;
    const tag = front.replies.tag;
    const answers =
      tag === null ||
      (value !== null &&
        typeof value === "object" &&
        front.replies.values.some((v) => JSON.stringify(v) === JSON.stringify((value as Record<string, unknown>)[tag])));
    if (!answers) return null;
    this.fifo.shift();
    if (front.entry === null) {
      this.lateReplies += 1;
      return false;
    }
    front.entry.resolve(value);
    return true;
  }

  /** Give a value to the request that waits for its correlation ID. */
  private takeCorrelated(value: unknown): boolean {
    const pointers = new Set(Array.from(this.waiting.values(), (w) => w.reply));
    for (const pointer of pointers) {
      const id = pointerGet(value, pointer);
      if (id === undefined) continue;
      const key = JSON.stringify(id);
      const entry = this.waiting.get(key);
      if (entry && entry.reply === pointer) {
        this.waiting.delete(key);
        entry.resolve(value);
        return true;
      }
    }
    return false;
  }

  /** Count the reply to a request that timed out or was cancelled. */
  private countLate(value: unknown): void {
    const late = this.expired.findIndex(([key, pointer]) => {
      const id = pointerGet(value, pointer);
      return id !== undefined && JSON.stringify(id) === key;
    });
    if (late >= 0) {
      this.expired.splice(late, 1);
      this.lateReplies += 1;
    }
  }

  /** Fail the waiting requests (only those that went out, with `sentOnly`). */
  private failRequests(error: () => Error, sentOnly = false): void {
    for (const [key, entry] of Array.from(this.waiting)) {
      if (sentOnly && !entry.sent) continue;
      this.waiting.delete(key);
      entry.reject(error());
    }
    const keep: FifoWaiting[] = [];
    for (const waiting of this.fifo) {
      if (sentOnly && !waiting.sent) keep.push(waiting);
      else waiting.entry?.reject(error());
    }
    this.fifo = keep;
  }

  /** The next JSON value. Rejects with `ClosedError` when the client stopped. */
  recv(): Promise<unknown> {
    return new Promise((resolve, reject) => {
      const take = (item: Item) => {
        if ("value" in item) resolve(item.value);
        else if ("error" in item) reject(item.error);
        else {
          this.inbox.unshift(item);
          reject(new ClosedError("the client is closed"));
        }
      };
      const item = this.inbox.shift();
      if (item) take(item);
      else this.waiters.push(take);
    });
  }

  async *[Symbol.asyncIterator](): AsyncIterator<unknown> {
    while (true) {
      try {
        yield await this.recv();
      } catch (e) {
        if (e instanceof ClosedError) return;
        throw e;
      }
    }
  }

  /** Close the connection. It does not reconnect. */
  async close(): Promise<void> {
    if (this.closed) return;
    this.closed = true;
    if (this.timer) clearTimeout(this.timer);
    this.clearIdle();
    this.stopPings();
    const socket = this.socket;
    if (socket && socket.readyState !== CLOSED) {
      await new Promise<void>((resolve) => {
        // A peer that does not answer must not hold `close()`.
        const timer = setTimeout(() => {
          wsExtras(socket)?.terminate?.();
          resolve();
        }, this.config.closeTimeout ?? 5000);
        socket.addEventListener(
          "close",
          () => {
            clearTimeout(timer);
            resolve();
          },
          { once: true },
        );
        socket.close(1000);
      });
    }
    this.end();
  }

  private push(item: Item, keep = false): void {
    const waiter = this.waiters.shift();
    if (waiter) {
      waiter(item);
      return;
    }
    if (
      !keep &&
      "value" in item &&
      this.config.dropInboundWhenFull &&
      this.inbox.length >= (this.config.inboundCapacity ?? 256)
    ) {
      this.droppedInbound += 1;
      return;
    }
    this.inbox.push(item);
  }

  private end(): void {
    this._state = "closed";
    this.failRequests(() => new ClosedError("the client is closed"));
    if (!this.inbox.some((i) => "end" in i)) this.push({ end: true });
    // Every later `recv` sees the end too.
    const rest = this.waiters;
    this.waiters = [];
    for (const w of rest) w({ end: true });
  }

  private url(extra: Record<string, string> = {}): string {
    const query = { ...this.config.query, ...extra };
    if (!query || Object.keys(query).length === 0) return this.config.url;
    const params = new URLSearchParams(query).toString().replace(/\+/g, "%20");
    return this.config.url + (this.config.url.includes("?") ? "&" : "?") + params;
  }

  private async open(first: boolean): Promise<void> {
    let auth: Auth = {};
    try {
      auth = (await this.config.auth?.()) ?? {};
    } catch (e) {
      if (e instanceof AuthStopError) {
        this.fail(e);
        return;
      }
      if (first && !this.config.retryFirstConnect) {
        throw new ConnectError(`the auth hook failed: ${e}`);
      }
      this.retry();
      return;
    }
    return new Promise((resolve, reject) => {
      let socket: WebSocketLike;
      try {
        socket = this.newSocket(auth);
      } catch (e) {
        reject(new ConnectError(String(e)));
        return;
      }
      // Binary frames hold JSON too; read them as bytes.
      socket.binaryType = "arraybuffer";
      this.socket = socket;
      this.listen({
        socket,
        extras: wsExtras(socket),
        first,
        generation: ++this.generation,
        resolve,
        reject,
        opened: false,
        ended: false,
        tooLarge: false,
        readError: null,
        refused: null,
        headers: {},
      });
    });
  }

  /** A socket for the URL, the subprotocols and the headers of the config and the auth hook. */
  private newSocket(auth: Auth): WebSocketLike {
    const protocols = [...(this.config.protocols ?? []), ...(auth.protocols ?? [])];
    const headers = { ...this.config.headers, ...auth.headers };
    const init: Record<string, unknown> = {};
    if (protocols.length > 0) init.protocols = protocols;
    if (Object.keys(headers).length > 0) init.headers = headers;
    const url = this.url(auth.query);
    const custom = this.config.webSocket;
    if (custom) {
      return new custom(url, protocols.length > 0 ? protocols : undefined, {
        headers,
        maxPayload: this.config.maxMessageBytes ?? defaultMaxMessageBytes,
      });
    }
    if (Object.keys(init).length === 0) return new WebSocket(url);
    // The init object is Node's (undici's) form; browsers take protocols.
    return (globalThis as { process?: unknown }).process !== undefined
      ? new WebSocket(url, init as unknown as string[])
      : new WebSocket(url, protocols);
  }

  /** Whether this attempt is the newest one. */
  private current(attempt: Attempt): boolean {
    return attempt.generation === this.generation;
  }

  /** Listen to the events of an attempt's socket. */
  private listen(attempt: Attempt): void {
    const { socket, extras } = attempt;
    // `ws` also needs an error listener, or an error event ends the process.
    socket.addEventListener("error", (event: { error?: { code?: string; message?: string }; message?: string }) => {
      const message = event?.error?.message || event?.message || null;
      if (attempt.opened && event?.error?.code === "WS_ERR_UNSUPPORTED_MESSAGE_LENGTH") attempt.tooLarge = true;
      else if (attempt.opened && message) attempt.readError = message;
      if (attempt.opened || attempt.ended) return;
      attempt.ended = true;
      this.onEnd(attempt, { code: 1006, reason: "" });
    });
    extras?.on("unexpected-response", (_req: unknown, res: { statusCode?: number }) => {
      attempt.refused = res.statusCode ?? null;
      // Abort the handshake; a close event follows.
      extras.terminate?.();
    });
    extras?.on("upgrade", (res: { headers?: Record<string, string | string[] | undefined> }) => {
      attempt.headers = responseHeaders(res.headers);
    });
    extras?.on("pong", () => this.clearPongWait());
    socket.addEventListener("open", () => this.onOpen(attempt));
    socket.addEventListener("message", (event: { data: unknown }) => this.onMessage(attempt, event.data));
    socket.addEventListener("close", (event: { code: number; reason: string }) => {
      if (attempt.ended) return;
      attempt.ended = true;
      this.onEnd(attempt, event);
    });
  }

  /** The socket opened: send the on-open messages, then what waits. */
  private async onOpen(attempt: Attempt): Promise<void> {
    if (!this.current(attempt)) return;
    const { socket } = attempt;
    attempt.opened = true;
    this.attempt = 0;
    this.refusals = 0;
    const handshake: Handshake = { protocol: socket.protocol || null, headers: attempt.headers };
    this._handshake = handshake;
    this.touch();
    this.startPings(attempt.extras);
    // The on-open messages go first, before those that wait.
    let opening: unknown[] = [];
    try {
      opening = (await this.config.onOpen?.(handshake)) ?? [];
    } catch (e) {
      this.push({ error: new GnaError(`onOpen failed: ${e}`) });
    }
    if (!this.current(attempt) || socket.readyState !== OPEN) return;
    if (this.config.replay === false && !attempt.first) {
      // No message crosses a reconnect: drop and count what waited.
      this.droppedOutbound += this.outbox.length;
      this.outbox.length = 0;
      // The requests among them are lost too.
      this.failRequests(() => new ConnectionLostError("the request did not cross the reconnect"));
    }
    for (const message of opening) socket.send(JSON.stringify(message));
    this.connected = true;
    this._state = "open";
    this.flush();
    if (this.first) {
      this.first.resolve();
      this.first = null;
    }
    attempt.resolve();
  }

  /** A message came: a reply goes to its request, any other value to the inbox. */
  private onMessage(attempt: Attempt, raw: unknown): void {
    if (!this.current(attempt)) return;
    this.touch();
    if (this.overLimit(attempt, raw)) return;
    const data = typeof raw === "string" ? raw : new TextDecoder().decode(raw as ArrayBuffer);
    const full = this.inbox.length >= (this.config.inboundCapacity ?? 256);
    let value: unknown;
    try {
      value = JSON.parse(data);
    } catch (e) {
      if (this.config.skipUndecodable) {
        this.undecodable += 1;
        return;
      }
      this.push({ error: new DecodeError(String(e)) });
      return;
    }
    // A reply goes to its request, not to the inbox (GNA-T-0084).
    if (this.takeReply(value)) return;
    this.push({ value }, full && this.config.reconnectWhenInboundFull === true);
    if (full && this.config.reconnectWhenInboundFull) {
      // Keep this message, leave the socket, reconnect when there is room.
      this.leave();
      attempt.socket.close(1000);
      this.reconnecting("the receiver is full");
      if (!this.closed) this.retry();
    }
  }

  /**
   * A WebSocket that is not `ws` has no size limit: check it here
   * (GNA-T-0076). The message is already in memory. True when the message
   * is over the limit: the client stops.
   */
  private overLimit(attempt: Attempt, raw: unknown): boolean {
    if (this.config.webSocket) return false;
    const limit = this.config.maxMessageBytes ?? defaultMaxMessageBytes;
    if (messageBytes(raw, limit) <= limit) return false;
    this.leave();
    // Browsers let a client close only with 1000 or 3000-4999.
    attempt.socket.close(1000, "message too large");
    this.fail(new MessageTooLargeError(`a message is larger than the limit of ${limit} bytes`));
    return true;
  }

  /** Leave the current socket: its later events are ignored. */
  private leave(): void {
    this.generation += 1;
    this.connected = false;
    this.clearIdle();
  }

  /** An attempt ended: its socket closed, or it did not open. */
  private onEnd(attempt: Attempt, event: { code: number; reason: string }): void {
    if (!this.current(attempt)) return;
    this.connected = false;
    this.clearIdle();
    this.stopPings();
    if (!attempt.opened) {
      this.connectFailed(attempt);
      return;
    }
    const tooLarge = event.code === 1009 || attempt.tooLarge;
    const ended: Ended = {
      code: event.code,
      reason: event.reason,
      // 1009: a message was too big. A reconnect would get it again.
      tooLarge: tooLarge
        ? `a message is larger than the limit (close code 1009${event.reason ? `: ${event.reason}` : ""})`
        : null,
      readError: attempt.readError,
    };
    if (ended.code !== 1006) this._lastClose = { code: ended.code, reason: ended.reason };
    const after = afterSession(ended, this.config, this.closed);
    if (after === "closed") return;
    if (after instanceof GnaError) {
      this.fail(after);
      return;
    }
    if (after === "end") {
      // A clean end: `recv` rejects with ClosedError, iteration is done.
      this.closed = true;
      this.end();
      return;
    }
    if (ended.readError !== null) {
      // The caller gets the error; the client reconnects.
      this.push({ error: new ReadError(`a read failed: ${ended.readError}; the client reconnects`) });
    }
    this.reconnecting(endCause(ended));
    attempt.resolve();
    this.retry();
  }

  /**
   * A connect that did not open (GNA-A-0003): stop when the server refused
   * `maxRefusals` handshakes in a row, or when it is the first connect and
   * `retryFirstConnect` is off; else try again.
   */
  private connectFailed(attempt: Attempt): void {
    const { first, refused } = attempt;
    const retryFirst = this.config.retryFirstConnect;
    if (refused !== null && refused >= 400 && refused < 500) {
      this.refusals += 1;
      const error = new RefusedError(refused);
      if (this.refusals >= Math.max(this.config.maxRefusals ?? 1, 1) || (first && !retryFirst)) {
        if (first) attempt.reject(error);
        else this.fail(error);
        return;
      }
      if (this.closed) return;
      attempt.resolve();
      this.retry();
      return;
    }
    this.refusals = 0;
    if (first && !retryFirst) {
      attempt.reject(new ConnectError(`cannot connect to ${this.config.url}`));
      return;
    }
    if (this.closed) return;
    this.reconnecting("the connection did not open");
    attempt.resolve();
    this.retry();
  }

  private retry(): void {
    this.attempt += 1;
    const limit = this.config.maxAttempts ?? null;
    if (limit !== null && this.attempt > limit) {
      this.fail(new GaveUpError(limit));
      return;
    }
    this._state = "reconnecting";
    const delay = backoffDelay(this.config.backoff ?? defaultBackoff, this.attempt, Math.random());
    const reconnect = () => {
      this.timer = null;
      if (this.closed) return;
      // With `reconnectWhenInboundFull`, wait for room before reconnecting.
      if (this.config.reconnectWhenInboundFull && this.inbox.length >= (this.config.inboundCapacity ?? 256)) {
        this.timer = setTimeout(reconnect, 50);
        return;
      }
      this._state = "connecting";
      this.open(false).catch(() => {});
    };
    this.timer = setTimeout(reconnect, delay);
  }

  private flush(): void {
    const socket = this.socket;
    if (!this.connected || !socket || socket.readyState !== OPEN) return;
    while (this.outbox.length > 0) {
      const out = this.outbox.shift()!;
      socket.send(out.binary ? new TextEncoder().encode(out.text) : out.text);
      if (out.request !== undefined) {
        const entry = this.waiting.get(out.request);
        if (entry) entry.sent = true;
        const waiting = this.fifo.find((w) => `${FIFO_KEY}${w.id}` === out.request);
        if (waiting) waiting.sent = true;
      }
    }
  }

  private touch(): void {
    const timeout = this.config.idleTimeout ?? null;
    if (timeout === null) return;
    this.clearIdle();
    this.idle = setTimeout(() => {
      // Nothing came for too long: the connection is dead. A dead server
      // answers no close frame, so leave the socket and reconnect now.
      this.idle = null;
      this.dead("no message within idleTimeout");
    }, timeout);
  }

  private clearIdle(): void {
    if (this.idle) clearTimeout(this.idle);
    this.idle = null;
  }

  /** The connection is dead: leave the socket and reconnect now. */
  /** Tell `onReconnect` the cause of an end. */
  private reconnecting(cause: string): void {
    // The reply to a request that went out is lost with the connection
    // (GNA-T-0084); one still queued goes out after the reconnect.
    this.failRequests(() => new ConnectionLostError(`the connection ended (${cause}) after the request went out`), true);
    try {
      this.config.onReconnect?.(cause);
    } catch {
      // A hook that throws must not stop the client.
    }
  }

  private dead(reason: string): void {
    this.reconnecting(reason);
    const socket = this.socket;
    this.generation += 1;
    this.connected = false;
    this.clearIdle();
    this.stopPings();
    socket?.close(4000, reason);
    if (!this.closed) this.retry();
  }

  private startPings(extras: WsExtras | null): void {
    const heartbeat = this.config.heartbeat ?? null;
    if (heartbeat === null || !extras?.ping) return;
    const ping = extras.ping.bind(extras);
    this.stopPings();
    this.pinger = setInterval(() => {
      if (this.pongWait) return;
      try {
        ping();
      } catch {
        return;
      }
      this.pongWait = setTimeout(() => {
        this.pongWait = null;
        this.dead("no answer to the heartbeat");
      }, heartbeat.timeout);
    }, heartbeat.interval);
  }

  private clearPongWait(): void {
    if (this.pongWait) clearTimeout(this.pongWait);
    this.pongWait = null;
  }

  private stopPings(): void {
    if (this.pinger) clearInterval(this.pinger);
    this.pinger = null;
    this.clearPongWait();
  }
}
