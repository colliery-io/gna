# Generated clients

This page tells you how to set up a generated client. It is for the points that the README does not cover.

## Servers and server variables

The `servers` constant of a client has the URL of each `ws` or `wss` server of the document. A server variable, such as `{region}` in `{region}.example.com`, has its `default` there. A server with variables also has a function that takes them: Rust `servers::regional(region, port)`, Python `server_regional(region="us")`, TypeScript `serverRegional({ region: "us" })`. In Python and TypeScript a variable with a default is optional. A value that is not in the variable's `enum` is refused (Rust panics). A server with a variable that has no default has no constant, only the function.

## Close codes are per channel

`x-gna-stop-close-codes` and `x-gna-end-close-codes` go on a channel. The client of that channel adds the codes to its `Config` when it connects. The client of a different channel does not get them.

When one server uses the same close codes on more than one channel, put the extension on each channel. Or add the codes in `Config` yourself. The client adds the codes of the document to the codes that you give:

```rust
let config = Config::new(LiveClient::url("wss://example.com"))
    .stop_on_close([4401, 4404])
    .end_on_close([1000]);
let client = LiveClient::connect_with(config).await?;
```

```python
config = Config(LiveClient.url("wss://example.com"), stop_on_close=frozenset({4401, 4404}), end_on_close=frozenset({1000}))
client = await LiveClient.connect_with(config)
```

```ts
const client = await LiveClient.connectWith({ url: LiveClient.url("wss://example.com"), stopOnClose: [4401, 4404], endOnClose: [1000] });
```

A stop code stops the client with an error and no reconnect. An end code ends the stream with no error: `recv` gives `None` in Rust, and the iteration ends in Python and TypeScript.

## A message on each connect

When the server needs a message after each connect, such as a hello with a cursor, give a typed hook. The client calls it after each handshake, also after a reconnect, and sends what it returns before other messages. The hook returns messages of the outbound union of the channel, and the client encodes them as `send` does:

```rust
let config = LiveClient::with_on_open(Config::new(url), |_handshake| {
    vec![LiveOutbound::Hello(Hello { from: Start::Stored(StartStored::Stored) })]
});
```

```python
config = LiveClient.with_on_open(Config(url), lambda handshake: [Hello(from_="stored")])
```

```ts
const options = LiveClient.withOnOpen({}, () => [{ type: "hello", from: "stored" }]);
const client = await LiveClient.connect("wss://example.com", options);
```

The Python hook can also be `async`.

## Request and reply

A client gets a `request_x` method for a message that it sends in an operation with a `reply`, when the reply comes on the same channel. The method sends the message and waits for its reply. The return type is a union of the reply messages, with an unknown member.

The client matches a reply to its request by a correlation ID. Give the ID with a `correlationId` on the request message and on the reply messages, in the payload:

```yaml
correlationId:
  location: '$message.payload#/reqid'
```

The client sets the ID when the message has none: an integer counter, or a UUID when the field is a string. A message can have its own ID, but two requests that wait at the same time must have different IDs.

The examples use the Kraken document of the corpus (`ping` replies with `pong`):

<!-- check: kraken -->
```rust
let client = CurrencyExchangeClient::connect("wss://example.com").await?;
match client.request_ping(Ping { reqid: None }).await? {
    PingReply::Pong(pong) => println!("pong {:?}", pong.reqid),
    PingReply::Unknown(other) => println!("{other}"),
}
let late = client
    .request_ping_with(Ping { reqid: None }, Some(std::time::Duration::from_secs(5)))
    .await;
if let Err(Error::Timeout) = late {
    // No reply within 5 s.
}
```

<!-- check: kraken -->
```python
client = await CurrencyExchangeClient.connect("wss://example.com")
reply = await client.request_ping(Ping())
if isinstance(reply, Pong):
    print(reply.reqid)
try:
    await client.request_ping(Ping(), timeout=5.0)
except RequestTimeoutError:
    pass
```

<!-- check: kraken -->
```ts
const client = await CurrencyExchangeClient.connect("wss://example.com");
const reply = await client.requestPing({});
if (reply.event === "pong") console.log(reply.reqid);
try {
  await client.requestPing({}, { timeoutMs: 5000 });
} catch (e) {
  if (!(e instanceof RequestTimeoutError)) throw e;
}
```

How a request behaves:

- **Timeout.** The default is 30 s: `request_timeout` in `Config` (TypeScript: `requestTimeout`, in milliseconds). A call can give its own. After the timeout the call fails with `Timeout` (Python and TypeScript: `RequestTimeoutError`).
- **What reaches `recv`.** A reply that matches a waiting request goes only to that request. A reply that comes after its request timed out goes to `recv`, and the client counts it in `dropped` (`late_replies`). A message of a reply type with an ID that no request waits for, such as a push from the server, goes to `recv` too.
- **Reconnect.** When the connection drops after a request went out, its reply is lost: the request fails with `ConnectionLost` (`ConnectionLostError`). The client does not send it again. A request that still waits in the send queue goes out after the reconnect. `close` fails each waiting request with `Closed`.
- **Cancel.** Drop the future (Rust), cancel the task (Python), or give an `AbortSignal` (TypeScript).
- **A full receiver.** A matched reply never takes room in the receiver. But with the default receiver (wait for room), a full receiver stops the client from reading, so a reply behind unread messages waits until you read them.

A server that answers each request in order, with no ID, can use `x-gna-reply-order: fifo` on the operation. Then the next message of a reply type answers the oldest waiting request. A request that timed out keeps its place, so its late reply goes to `recv` and not to the next request. A push of a reply type would be taken as a reply: use this mode only when the server sends reply messages only as replies.

gna makes no `request_x` method, and `gna generate` writes a warning, for:

- a reply on a different channel;
- a `reply.address`: WebSocket has no reply address;
- a reply with no `correlationId` in the payload (a header has no meaning over WebSocket), unless the operation has `x-gna-reply-order: fifo`.

The reply messages still join the union of the channel, so `recv` decodes them.

## A discriminator

When the messages of a schema differ by the value of one property, declare that property in the parent schema, in `properties` and in `required`, and name it in `discriminator`. Give each `oneOf` member a `const` value for it:

```yaml
Control:
  type: object
  required: [kind, control]
  properties:
    kind: { const: control }
    control: { type: string }
  discriminator: control
  oneOf:
    - type: object
      required: [control, session]
      properties:
        control: { const: welcome }
        session: { type: string }
    - type: object
      required: [control]
      properties:
        control: { const: slow }
```

gna makes one type per member and a union that reads `control` to choose the member. The member names come from the parent name and the `const` values (`ControlWelcome`, `ControlSlow`), or from the `title` of a member when it has one. The union also gets a member for a value that the document does not list (`ControlUnknown`). `corpus/gna/event-log.yaml` has the full example.

## A client inside an existing SDK

You can put a generated client in a package that you have already, for example a REST SDK that also has a stream. `gna generate --module` writes only the module files, with no manifest, and prints the lines that your manifest needs:

```sh
gna generate api.yaml --lang rust --module --out src/stream
```

Generate again with the same command to update the module. Do not edit the files: your changes go away.

### Rust

`--module` writes `mod.rs`, `client.rs`, `types.rs` and the folder `runtime/`. Declare the module in your crate (`pub mod stream;`), and add the printed lines to your `Cargo.toml`:

- the dependencies, with the same versions. Keep the version of `tokio-tungstenite` that gna gives (0.30 now). Two versions in one build compile, but they do not share types.
- the `[target.…]` dependency sections, for native and wasm32 builds.
- the features `tls` and `preserve_order`. Merge the `default` list with yours. Without the `tls` feature, the client cannot open `wss://` URLs.

The generated code reaches its runtime and its types with `super::`, so it works at the root of a crate or in a module, with no template change. Generated crates use edition 2024 and need Rust 1.88 or later (`rust-version = "1.88"`). A host crate can use edition 2021 or 2024: the generated code builds in both.

### Python

`--module --out src/mypackage` writes the module folder, with its `_runtime/` folder, in `src/mypackage/`. All imports in it are relative. Add the printed lines to the `[project]` table of your `pyproject.toml`:

- `pydantic>=2.12`
- `websockets>=14` (not needed for a types-only package)

The package needs Python 3.10 or later.

### TypeScript

`--module` writes `index.ts`, `types.ts`, `client.ts` and `runtime.ts`. The module needs no npm dependency. Your `tsconfig.json` must have:

- `target` ES2018 or later: the client uses async iterators.
- `lib` with `dom`, or Node types, for `WebSocket`.

The imports between the files are relative and end in `.js` (`./runtime.js`), as ES modules need. Keep the `.js`. With `moduleResolution` `node16`, `nodenext` or `bundler`, TypeScript finds the `.ts` file. A CommonJS package (`"type": "commonjs"`, `module` `node16` or `nodenext`) compiles them to `require("./runtime.js")`, which also works.

## Message size

`max_message_bytes` (TypeScript: `maxMessageBytes`) is the largest message that a client accepts. The default is 64 MiB. It is also the worst-case buffer of one connection: one connection can hold one message of that size in memory. A larger message stops the client with a `MessageTooLarge` error and no reconnect.

To change the limit, set `x-gna-max-message-bytes` on the channel or the server in the document, or set it in `Config`:

```rust
let config = Config::new(url).max_message_bytes(256 << 20);
```

```python
config = Config(url, max_message_bytes=256 << 20)
```

```ts
const options = { url, maxMessageBytes: 256 * 1024 * 1024 };
```

A value in `Config` wins over the value of the document, also when it is lower. With no value in `Config`, the limit is the value of the document, else 64 MiB.

What each WebSocket does with the limit:

- Rust (native) and Python: the client refuses a message over the limit before it reads all of it.
- TypeScript with the `ws` package in `Config.webSocket`: the same, with `maxPayload` of `ws`.
- TypeScript with the browser `WebSocket` or the global `WebSocket` of Node: these have no setting. The client checks the size after the message arrives, and stops with `MessageTooLargeError`. The message is then already in memory, so the limit does not limit memory. When a limit is set (in the document or in `Config`), the client writes a warning once, at connect. To limit memory in Node, give the `ws` package.
- Rust on wasm32: the browser sets the limit, and the client ignores this value.
