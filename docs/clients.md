# Generated clients

This page tells you how to set up a generated client. It is for the points that the README does not cover.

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

You can put a generated client in a package that you have already, for example a REST SDK that also has a stream.

### Rust

Generate the crate, then copy `src/client.rs`, `src/types.rs` and the folder `src/runtime/` into a module of your crate, for example `src/stream/`. Declare them in `src/stream/mod.rs`:

```rust
pub mod client;
pub mod runtime;
pub mod types;
```

The generated code reaches its runtime and its types with `super::`, so it works at the root of a crate or in a module, with no template change.

Copy these from the generated `Cargo.toml` into your `Cargo.toml`:

- the dependencies, with the same versions. Use the version of `tokio-tungstenite` that the generated crate uses (0.30 now). Two versions in one build compile, but they do not share types.
- the `[target.…]` dependency sections, when you build for wasm32.
- the features `tls` and `preserve_order`, and the `default` list. Without the `tls` feature, the client cannot open `wss://` URLs.

Generated crates use edition 2024 and need Rust 1.88 or later (`rust-version = "1.88"`).

### Python

Copy the generated module folder, with its `_runtime/` folder, into your package. All imports in it are relative. Add these to the dependencies of your package:

- `pydantic>=2.12`
- `websockets>=14` (not needed for a types-only package)

The package needs Python 3.10 or later.

### TypeScript

Copy `src/index.ts`, `src/types.ts`, `src/client.ts` and `src/runtime.ts` into a folder of your package. Your `tsconfig.json` must have:

- `target` ES2018 or later: the client uses async iterators.
- `lib` with `dom`, or Node types, for `WebSocket`.

The imports between the files are relative and end in `.js` (`./runtime.js`), as ES modules need. Keep the `.js`. With `moduleResolution` `node16`, `nodenext` or `bundler`, TypeScript finds the `.ts` file. A CommonJS package (`"type": "commonjs"`, `module` `node16` or `nodenext`) compiles them to `require("./runtime.js")`, which also works.

## Message size

`max_message_bytes` (TypeScript: `maxMessageBytes`) is the largest message that a client accepts. The default is 64 MiB. It is also the worst-case buffer of one connection: one connection can hold one message of that size in memory. A larger message stops the client with a `MessageTooLarge` error and no reconnect.

To raise the limit, set `x-gna-max-message-bytes` on the channel or the server in the document, or set it in `Config`:

```rust
let config = Config::new(url).max_message_bytes(256 << 20);
```

```python
config = Config(url, max_message_bytes=256 << 20)
```

```ts
const options = { url, maxMessageBytes: 256 * 1024 * 1024 };
```

The client uses the larger of the two values. So `Config` can raise the limit of the document, but cannot lower it. To lower the limit below the value of the document, change the document and generate again. To lower it below 64 MiB when the document gives no value, set it in `Config`.

Where the client cannot set the limit, it ignores this value, and the WebSocket implementation sets the limit:

- Rust on wasm32: the browser.
- TypeScript: the value applies only when you give the `ws` package in `Config.webSocket`. The browser `WebSocket` and the global `WebSocket` of Node have no setting.
