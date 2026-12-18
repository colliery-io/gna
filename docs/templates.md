# Template contract

Contract version: 9

Each file of a generated package comes from an entry of a template set, one set per language (GNA-A-0004). A **rendered** entry is a [MiniJinja](https://docs.rs/minijinja) template (`*.j2`). A **copied** entry (the runtime) is written as it is. `gna generate --templates <dir>` replaces entries by name, and `gna templates --lang <lang> --out <dir>` writes the built-in set. The README tells how to use them.

This document lists the variables that each rendered entry gets. That list is the contract for override templates.

## Rendering

- The blocks trim their newline (`trim_blocks`) and their leading spaces (`lstrip_blocks`).
- There is no escaping: the output is plain text, whatever the file name.
- The final newline of a template is dropped. End a template with an empty line to end the file with a newline.

## Versioning

Every rendered entry gets `ir_version`, the contract version above. It is the same number as `gna_ir::IR_VERSION`. A template can check it, for example:

```jinja
{% if ir_version != 9 %}{{ raise("written for contract version 9") }}{% endif %}
```

A change that removes or renames a variable, or changes its kind, bumps `IR_VERSION` and this version. A new variable does not. The test `the_template_contract_is_documented` (crates/gna-codegen/tests/template_contract.rs) fails when the list below and the code differ. To make the list again, run the test with `GNA_UPDATE_CONTRACT=1`.

## Runtime files

A copied entry can be replaced too, for example to change how the runtime connects. A replacement must give what the other files use. This interface is versioned with the contract version above. The tests `the_rust_transport_contract_compiles` and `the_runtime_imports_are_documented` (crates/gna-codegen/tests/runtime_contract.rs) fail when the code and this section differ.

### Rust

`runtime/mod.rs` and its modules are the runtime: the `Client`, `Config` and `Error` that the generated `client.rs` uses. The modules are `client.rs` (the client and its two halves), `config.rs`, `error.rs`, `requests.rs` (requests that wait for a reply), `session.rs` (the connection task) and `url.rs`. `mod.rs` exports their public names. Replace these files together, or not at all.

`runtime/native.rs` (native targets) and `runtime/browser.rs` (wasm32) are the transport: the socket, the timers and the task. To change only the transport, replace one of them with a module that has these items. `Frame` and `Incoming` come from `mod.rs` as `super::`:

- `Frame`: `Text(String)`, `Binary(Vec<u8>)`, `Ping` and `Close`.
- `Incoming`: `Text(String)`, `Binary(Vec<u8>)`, `Close(Option<Close>)`, `Other`, `TooLarge(String)` and `Failed(String)`.

<!-- runtime-rust:begin -->
```rust
//! A transport of the gna runtime: the items that runtime/mod.rs calls.
use std::future::Future;
use std::time::Duration;

use super::{Auth, Config, Error, Frame, Handshake, Incoming};

/// True when the transport can send pings for the heartbeat.
pub(crate) const PINGS: bool = true;

/// A point in time, with `now()` and `elapsed()`.
pub(crate) type Instant = std::time::Instant;

/// Run the task of the connection. On wasm32 the future is not `Send`.
pub(crate) fn spawn(future: impl Future<Output = ()> + Send + 'static) {
    let _ = future;
    todo!()
}

/// Wait for `delay`.
pub(crate) async fn sleep(delay: Duration) {
    let _ = delay;
    todo!()
}

/// A tick each period; the first one after a full period.
pub(crate) struct Ticker;

impl Ticker {
    pub(crate) fn new(period: Duration) -> Self {
        let _ = period;
        todo!()
    }

    pub(crate) async fn tick(&mut self) {
        todo!()
    }
}

/// A seed for the jitter of the backoff.
pub(crate) fn seed() -> u64 {
    todo!()
}

/// What the transport needs for TLS, made once per client. A unit struct
/// when there is nothing to set up: a binding of `()` is
/// `clippy::let_unit_value` in the session code.
pub(crate) struct Tls;

pub(crate) fn tls(config: &Config) -> Result<Tls, Error> {
    let _ = config;
    todo!()
}

/// The result of a handshake: a connection, or a redirect to follow.
pub(crate) enum Opened {
    Done(Conn, Handshake),
    Redirect(String),
}

/// Open a connection to `url` with the headers, query and subprotocols of
/// `config` and `auth`. A refused handshake (HTTP 4xx) is
/// `Error::Refused`; an auth hook error is not handled here.
pub(crate) async fn handshake(
    config: &Config,
    tls: &Tls,
    auth: &Auth,
    url: &str,
) -> Result<Opened, Error> {
    let _ = (config, tls, auth, url);
    todo!()
}

/// An open connection, split into its two halves.
pub(crate) struct Conn;

impl Conn {
    pub(crate) fn split(self) -> (ConnSink, ConnStream) {
        todo!()
    }
}

pub(crate) struct ConnSink;

impl ConnSink {
    /// Send a frame. An error means that the connection is gone.
    pub(crate) async fn send(&mut self, frame: Frame) -> Result<(), ()> {
        let _ = frame;
        todo!()
    }
}

pub(crate) struct ConnStream;

impl ConnStream {
    /// The next frame. `None` when the connection is lost.
    pub(crate) async fn next(&mut self) -> Option<Incoming> {
        todo!()
    }
}
```
<!-- runtime-rust:end -->

### Python

`_runtime/__init__.py` and its modules (`_client.py`, `_config.py`, `_errors.py`, `_requests.py`, `_session.py`) are the runtime. A replacement must export these names, which the generated `client.py` and `__init__.py` import:

<!-- runtime-python:begin -->
- `Auth`
- `AuthStopError`
- `Backoff`
- `BufferFullError`
- `Client`
- `Close`
- `ClosedByServerError`
- `ClosedError`
- `Config`
- `ConnectError`
- `ConnectionLostError`
- `Correlation`
- `DecodeError`
- `Dropped`
- `DuplicateIdError`
- `EncodeError`
- `GaveUpError`
- `GnaError`
- `Handshake`
- `Heartbeat`
- `InOrder`
- `MessageTooLargeError`
- `ReadError`
- `RefusedError`
- `RequestTimeoutError`
- `State`
- `ws_base`
<!-- runtime-python:end -->

The generated client calls these members of `Client`: `connect` (a class method), `send`, `try_send`, `request`, `request_in_order`, `recv`, `close`, `state`, `dropped`, `handshake` and `skip_undecodable`. `Config` must be a dataclass with `stop_on_close`, `end_on_close` and `max_message_bytes`, because the client sets them with `dataclasses.replace`. `max_message_bytes` is `None` when the caller did not set it: the client then sets the document's value.

### TypeScript

`runtime.ts` is the runtime. A replacement must export these names, which the generated `client.ts` and `index.ts` import:

<!-- runtime-typescript:begin -->
- `Auth`
- `AuthStopError`
- `Backoff`
- `BufferFullError`
- `Client`
- `Close`
- `ClosedByServerError`
- `ClosedError`
- `Config`
- `ConnectError`
- `ConnectionLostError`
- `DecodeError`
- `Dropped`
- `DuplicateIdError`
- `EncodeError`
- `GaveUpError`
- `GnaError`
- `Handshake`
- `MessageTooLargeError`
- `ReadError`
- `RefusedError`
- `RequestTimeoutError`
- `State`
- `WebSocketConstructor`
- `wsBase`
<!-- runtime-typescript:end -->

The generated client calls these members of `Client`: `connect` (static), `send`, `trySend`, `recv`, `close`, `state`, `dropped` and `handshake`, and iterates the client with `for await`. `Config` must have `stopOnClose`, `endOnClose` and `maxMessageBytes`.

## Variables

A path names a variable: `a.b` is the field `b` of the map `a`, and `a[]` is an item of the list `a`. The kind is the kind of value seen there when the whole corpus is generated. `none` means that the value can be missing. Variants of a union share one path, so some fields are present only for some variants: check them with `is defined` or `is none`.

<!-- contract:begin -->
### Rust

Copied as they are: `runtime/mod.rs`, `runtime/client.rs`, `runtime/config.rs`, `runtime/error.rs`, `runtime/requests.rs`, `runtime/session.rs`, `runtime/url.rs`, `runtime/native.rs`, `runtime/browser.rs`.

#### `Cargo.toml.j2`

| Variable | Kind |
|---|---|
| `description` | string |
| `description_lit` | string |
| `extra_dependencies` | string |
| `ir_version` | number |
| `name` | string |
| `name_lit` | string |
| `runtime_dependencies` | string |
| `runtime_sections` | string |
| `types_only` | bool |
| `version` | string |
| `version_lit` | string |

#### `lib.rs.j2`

| Variable | Kind |
|---|---|
| `ir_version` | number |
| `title` | string |
| `types_only` | bool |
| `version` | string |

#### `types.rs.j2`

| Variable | Kind |
|---|---|
| `base64` | bool |
| `ir_version` | number |
| `items` | list |
| `items[]` | map |
| `items[].content` | none, string |
| `items[].doc` | list |
| `items[].doc[]` | string |
| `items[].expected` | string |
| `items[].fields` | list |
| `items[].fields[]` | map |
| `items[].fields[].attrs` | list |
| `items[].fields[].attrs[]` | string |
| `items[].fields[].doc` | list |
| `items[].fields[].doc[]` | string |
| `items[].fields[].name` | string |
| `items[].fields[].ty` | string |
| `items[].kind` | string |
| `items[].name` | string |
| `items[].named` | list |
| `items[].named[]` | list |
| `items[].named[][]` | number, string |
| `items[].tag` | none, string |
| `items[].ty` | string |
| `items[].unknown` | string |
| `items[].values` | list |
| `items[].values[]` | number |
| `items[].variants` | list |
| `items[].variants[]` | list, map |
| `items[].variants[].name` | string |
| `items[].variants[].tag` | none, string |
| `items[].variants[].ty` | string |
| `items[].variants[][]` | string |
| `title` | string |
| `version` | string |

#### `client.rs.j2`

| Variable | Kind |
|---|---|
| `auth` | list |
| `auth[]` | map |
| `auth[].doc` | list |
| `auth[].doc[]` | string |
| `auth[].kind` | string |
| `auth[].name` | string |
| `auth[].param` | none, string |
| `auth[].scheme` | string |
| `clients` | list |
| `clients[]` | map |
| `clients[].address` | string |
| `clients[].binary` | string |
| `clients[].binary_patterns` | list |
| `clients[].binary_patterns[]` | string |
| `clients[].channel` | string |
| `clients[].doc` | list |
| `clients[].doc[]` | string |
| `clients[].end_codes` | list |
| `clients[].end_codes[]` | number |
| `clients[].has_inbound` | bool |
| `clients[].has_outbound` | bool |
| `clients[].inbound` | string |
| `clients[].max_message_bytes` | none, number |
| `clients[].name` | string |
| `clients[].outbound` | string |
| `clients[].params` | list |
| `clients[].params[]` | list |
| `clients[].params[][]` | string |
| `clients[].path` | string |
| `clients[].requests` | list |
| `clients[].requests[]` | map |
| `clients[].requests[].fifo` | bool |
| `clients[].requests[].fifo_tag` | string |
| `clients[].requests[].fifo_values` | list |
| `clients[].requests[].fifo_values[]` | string |
| `clients[].requests[].method` | string |
| `clients[].requests[].pointer` | string |
| `clients[].requests[].reply` | string |
| `clients[].requests[].reply_pointer` | string |
| `clients[].requests[].request` | string |
| `clients[].requests[].string_id` | bool |
| `clients[].requests[].ty` | string |
| `clients[].requests[].variant` | string |
| `clients[].sends` | list |
| `clients[].sends[]` | map |
| `clients[].sends[].method` | string |
| `clients[].sends[].ty` | string |
| `clients[].sends[].variant` | string |
| `clients[].stop_codes` | list |
| `clients[].stop_codes[]` | number |
| `ir_version` | number |
| `server_functions` | list |
| `server_functions[]` | map |
| `server_functions[].name` | string |
| `server_functions[].params` | list |
| `server_functions[].params[]` | map |
| `server_functions[].params[].allowed` | list |
| `server_functions[].params[].allowed[]` | string |
| `server_functions[].params[].ident` | string |
| `server_functions[].params[].name` | string |
| `server_functions[].params[].placeholder` | string |
| `server_functions[].server` | string |
| `server_functions[].template` | string |
| `server_functions[].url` | string |
| `servers` | list |
| `servers[]` | list |
| `servers[][]` | string |
| `title` | string |
| `version` | string |

### Python

Copied as they are: `_runtime/__init__.py`, `_runtime/_client.py`, `_runtime/_config.py`, `_runtime/_errors.py`, `_runtime/_requests.py`, `_runtime/_session.py`.

#### `pyproject.toml.j2`

| Variable | Kind |
|---|---|
| `dependencies` | string |
| `description` | string |
| `description_lit` | string |
| `ir_version` | number |
| `module` | string |
| `name` | string |
| `name_lit` | string |
| `types_only` | bool |
| `version` | string |
| `version_lit` | string |

#### `__init__.py.j2`

| Variable | Kind |
|---|---|
| `ir_version` | number |
| `title` | string |
| `types_only` | bool |
| `version` | string |

#### `types.py.j2`

| Variable | Kind |
|---|---|
| `aliases` | list |
| `aliases[]` | map |
| `aliases[].discriminator` | map, none |
| `aliases[].discriminator.attr_tag` | string |
| `aliases[].discriminator.json_tag` | string |
| `aliases[].discriminator.known` | list |
| `aliases[].discriminator.known[]` | string |
| `aliases[].discriminator.name` | string |
| `aliases[].doc` | none, string |
| `aliases[].name` | string |
| `aliases[].value` | string |
| `base64` | bool |
| `byte_list` | bool |
| `class_names` | list |
| `class_names[]` | string |
| `classes` | list |
| `classes[]` | map |
| `classes[].doc` | none, string |
| `classes[].extra_allow` | bool |
| `classes[].fields` | list |
| `classes[].fields[]` | map |
| `classes[].fields[].annotation` | string |
| `classes[].fields[].default` | none, string |
| `classes[].fields[].doc` | none, string |
| `classes[].fields[].name` | string |
| `classes[].name` | string |
| `int_enums` | list |
| `int_enums[]` | map |
| `int_enums[].doc` | none, string |
| `int_enums[].members` | list |
| `int_enums[].members[]` | list |
| `int_enums[].members[][]` | number, string |
| `int_enums[].name` | string |
| `ir_version` | number |
| `title` | string |
| `unknown_tag` | string |
| `version` | string |

#### `client.py.j2`

| Variable | Kind |
|---|---|
| `auth` | list |
| `auth[]` | map |
| `auth[].doc` | string |
| `auth[].kind` | string |
| `auth[].name` | string |
| `auth[].param` | none, string |
| `auth[].scheme` | string |
| `clients` | list |
| `clients[]` | map |
| `clients[].address` | string |
| `clients[].binary` | string |
| `clients[].binary_expr` | string |
| `clients[].binary_tag` | none, string |
| `clients[].binary_tags` | list |
| `clients[].binary_tags[]` | string |
| `clients[].channel` | string |
| `clients[].doc` | none, string |
| `clients[].end_codes` | list |
| `clients[].end_codes[]` | number |
| `clients[].inbound` | none, string |
| `clients[].max_message_bytes` | none, number |
| `clients[].name` | string |
| `clients[].outbound` | none, string |
| `clients[].params` | list |
| `clients[].params[]` | list |
| `clients[].params[][]` | string |
| `clients[].path` | string |
| `clients[].requests` | list |
| `clients[].requests[]` | map |
| `clients[].requests[].adapter` | string |
| `clients[].requests[].expr` | string |
| `clients[].requests[].fifo` | bool |
| `clients[].requests[].fifo_tag` | string |
| `clients[].requests[].fifo_values` | list |
| `clients[].requests[].fifo_values[]` | string |
| `clients[].requests[].method` | string |
| `clients[].requests[].pointer` | string |
| `clients[].requests[].reply` | string |
| `clients[].requests[].reply_pointer` | string |
| `clients[].requests[].request` | string |
| `clients[].requests[].string_id` | string |
| `clients[].requests[].ty` | string |
| `clients[].requests[].variant` | string |
| `clients[].sends` | list |
| `clients[].sends[]` | map |
| `clients[].sends[].make` | string |
| `clients[].sends[].method` | string |
| `clients[].sends[].ty` | string |
| `clients[].sends[].variant` | string |
| `clients[].sends[].wrap` | none, string |
| `clients[].snake` | string |
| `clients[].stop_codes` | list |
| `clients[].stop_codes[]` | number |
| `ir_version` | number |
| `server_functions` | list |
| `server_functions[]` | map |
| `server_functions[].name` | string |
| `server_functions[].params` | list |
| `server_functions[].params[]` | map |
| `server_functions[].params[].allowed` | list |
| `server_functions[].params[].allowed[]` | string |
| `server_functions[].params[].default` | none, string |
| `server_functions[].params[].ident` | string |
| `server_functions[].params[].name` | string |
| `server_functions[].params[].placeholder` | string |
| `server_functions[].params[].raw` | string |
| `server_functions[].server` | string |
| `server_functions[].template` | string |
| `server_functions[].url` | string |
| `servers` | list |
| `servers[]` | list |
| `servers[][]` | string |
| `title` | string |
| `version` | string |

### TypeScript

Copied as they are: `runtime.ts`.

#### `package.json.j2`

| Variable | Kind |
|---|---|
| `description` | string |
| `description_lit` | string |
| `ir_version` | number |
| `name` | string |
| `name_lit` | string |
| `types_only` | bool |
| `version` | string |
| `version_lit` | string |

#### `tsconfig.json.j2`

| Variable | Kind |
|---|---|
| `ir_version` | number |
| `types_only` | bool |

#### `index.ts.j2`

| Variable | Kind |
|---|---|
| `ir_version` | number |
| `title` | string |
| `types_only` | bool |
| `version` | string |

#### `types.ts.j2`

| Variable | Kind |
|---|---|
| `base64` | bool |
| `ir_version` | number |
| `items` | list |
| `items[]` | map |
| `items[].doc` | list |
| `items[].doc[]` | string |
| `items[].entries` | list |
| `items[].entries[]` | list |
| `items[].entries[][]` | number, string |
| `items[].fields` | list |
| `items[].fields[]` | map |
| `items[].fields[].doc` | list |
| `items[].fields[].doc[]` | string |
| `items[].fields[].key` | string |
| `items[].fields[].optional` | bool |
| `items[].fields[].ty` | string |
| `items[].index` | bool |
| `items[].kind` | string |
| `items[].members` | list |
| `items[].members[]` | map |
| `items[].members[].nested` | none, string |
| `items[].members[].tag` | none, string |
| `items[].members[].ty` | string |
| `items[].name` | string |
| `items[].tag_key` | none, string |
| `items[].tag_lit` | none, string |
| `items[].ty` | string |
| `items[].unknown` | string |
| `title` | string |
| `version` | string |

#### `client.ts.j2`

| Variable | Kind |
|---|---|
| `auth` | list |
| `auth[]` | map |
| `auth[].doc` | list |
| `auth[].doc[]` | string |
| `auth[].kind` | string |
| `auth[].name` | string |
| `auth[].param` | none, string |
| `auth[].scheme` | string |
| `clients` | list |
| `clients[]` | map |
| `clients[].address` | string |
| `clients[].binary_expr` | string |
| `clients[].channel` | string |
| `clients[].doc` | list |
| `clients[].doc[]` | string |
| `clients[].end_codes` | list |
| `clients[].end_codes[]` | number |
| `clients[].inbound` | none, string |
| `clients[].max_message_bytes` | none, number |
| `clients[].name` | string |
| `clients[].outbound` | none, string |
| `clients[].params` | list |
| `clients[].params[]` | list |
| `clients[].params[][]` | string |
| `clients[].path` | string |
| `clients[].requests` | list |
| `clients[].requests[]` | map |
| `clients[].requests[].expr` | string |
| `clients[].requests[].fifo` | bool |
| `clients[].requests[].fifo_tag` | string |
| `clients[].requests[].fifo_values` | list |
| `clients[].requests[].fifo_values[]` | string |
| `clients[].requests[].method` | string |
| `clients[].requests[].pointer` | string |
| `clients[].requests[].reply` | string |
| `clients[].requests[].reply_pointer` | string |
| `clients[].requests[].request` | string |
| `clients[].requests[].string_id` | string |
| `clients[].requests[].ty` | string |
| `clients[].requests[].variant` | string |
| `clients[].sends` | list |
| `clients[].sends[]` | map |
| `clients[].sends[].make` | string |
| `clients[].sends[].method` | string |
| `clients[].sends[].ty` | string |
| `clients[].sends[].variant` | string |
| `clients[].sends[].wrap` | none, string |
| `clients[].stop_codes` | list |
| `clients[].stop_codes[]` | number |
| `imports` | list |
| `imports[]` | string |
| `ir_version` | number |
| `server_functions` | list |
| `server_functions[]` | map |
| `server_functions[].name` | string |
| `server_functions[].params` | list |
| `server_functions[].params[]` | map |
| `server_functions[].params[].allowed` | list |
| `server_functions[].params[].allowed[]` | string |
| `server_functions[].params[].default` | none, string |
| `server_functions[].params[].ident` | string |
| `server_functions[].params[].name` | string |
| `server_functions[].params[].placeholder` | string |
| `server_functions[].params[].raw` | string |
| `server_functions[].server` | string |
| `server_functions[].template` | string |
| `server_functions[].url` | string |
| `servers` | list |
| `servers[]` | list |
| `servers[][]` | string |
| `title` | string |
| `version` | string |

<!-- contract:end -->
