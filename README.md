# Gná

Gná generates client SDKs for Python, Rust and TypeScript from AsyncAPI documents.

The clients use WebSocket only. AsyncAPI also describes Kafka, MQTT and other protocols: for such a document, `gna generate` stops with an error when no server has the protocol `ws` or `wss`. `--types-only` writes the message types of any document. `--allow-any-protocol` writes the WebSocket client anyway. A server of another protocol next to WebSocket servers gives a warning.

Each SDK is a package that you can publish: a crate, a pyproject package or an npm package with types. Each SDK carries its own copy of the gna runtime (the connection, reconnect, heartbeat and auth), so it needs no package of ours: only third-party libraries (Rust: tokio, tokio-tungstenite, rustls, serde; Python: websockets, pydantic; TypeScript: none). To get a runtime fix, generate the SDK again. The runtime sources and their tests are in `crates/gna-runtime`, `runtimes/python` and `runtimes/typescript` (GNA-A-0004).

Two generated Python packages in one environment each have their own `_runtime`, so their error classes are different types: catch the errors of the package that raised them.

A generated Rust crate keeps the key order of JSON objects as they were sent: maps are `IndexMap`, and its `preserve_order` feature, on by default, turns on serde_json's `preserve_order`. A Cargo feature applies to the whole build, so serde_json keeps insertion order elsewhere in your program too. To turn it off, depend on the crate with `default-features = false` (and keep the `tls` feature when you need it).

Status: early work, before alpha.

## Install

On macOS or Linux (x86_64 or arm64):

```sh
curl -fsSL https://raw.githubusercontent.com/colliery-io/gna/main/install.sh | sh
```

The script installs the latest release to `~/.local/bin`, and checks the download against the release's `SHA256SUMS`. Options:

```sh
# A given version, to a given folder.
curl -fsSL https://raw.githubusercontent.com/colliery-io/gna/main/install.sh | sh -s -- --version 0.1.0 --dir /usr/local/bin
```

The variables `GNA_VERSION` and `GNA_INSTALL_DIR` do the same.

To install by hand, download `gna-<version>-<target>.tar.gz` and `SHA256SUMS` from the [releases](https://github.com/colliery-io/gna/releases), then:

```sh
shasum -a 256 -c SHA256SUMS --ignore-missing
tar -xzf gna-<version>-<target>.tar.gz gna
mv gna ~/.local/bin/
```

The targets are `x86_64-apple-darwin`, `aarch64-apple-darwin`, `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl`. The Linux binaries are static.

To build from source: `cargo install --git https://github.com/colliery-io/gna gna`.

## Use

```sh
# Generate an SDK package.
gna generate api.yaml --lang python --out ./api-sdk

# Print the intermediate representation (IR) of a document as JSON.
gna ir api.yaml
```

`gna generate --help` lists the options: the package name and version, the side that the document describes, typed formats, a types-only package, and extra Rust dependencies.

### Messages and their tag

A message is built without its tag in each language; the union of the channel adds it (GNA-T-0056). Rust: the enum variant (`ChatOutbound::UserJoin(UserJoin { .. })`). Python: the tag field has its value by default. TypeScript: the interface has no tag field, and the union is `UserJoin & { type: "user.join" }`, so a `switch` on the tag narrows. The `send_x` / `sendX` methods take the message without the tag and add it.

The one difference: a Python message type has the tag field, with its value as the default (`type: Literal["hello"] = "hello"`). Pydantic finds the member of a union from that field, so the field must be on the model. Rust and TypeScript message types have no tag field. You do not give the tag in any language: `Hello(from_="now")` in Python, `Hello { from: .. }` in Rust and `{ from: "now" }` in TypeScript.

### Document extensions

These extensions of an AsyncAPI document change what gna generates:

| Extension | On | What it does |
|---|---|---|
| `x-gna-tag` | a channel | The property that tells the messages of the channel apart, when gna cannot find it. |
| `x-gna-frame` | a channel or a message | `binary` sends the messages in binary frames. The default is `text`. |
| `x-gna-stop-close-codes` | a channel | Close codes of the server that stop the client with an error, with no reconnect. |
| `x-gna-end-close-codes` | a channel | Close codes of the server that end the stream with no error, such as 1000 at the end of a replay: `recv` gives `None` in Rust, and the iteration ends in Python and TypeScript. A code cannot be in both lists. |
| `x-gna-max-message-bytes` | a channel or a server | The largest message that the client accepts, in bytes. The runtimes accept 64 MiB by default. A value in `Config` wins over this value. A larger message stops the client with a `MessageTooLarge` error. |
| `x-gna-reply-order` | an operation with a `reply` | `fifo`: the server answers each request in order, with no correlation ID. The client matches the next reply message to the oldest waiting request. A server push of a reply type would be taken as a reply. |
| `x-rust-type` | a schema | A Rust type to use for the schema, such as a type of your own crate. Add its crate with `--rust-dependency`. |
| `x-enum-varnames` or `x-enumNames` | a schema with `type: integer` and an `enum` | A name for each value of the `enum` that is not `null`, in order. Rust: a `#[repr(i64)]` enum. Python: an `IntEnum`. TypeScript: a `const` object and a type of its values. With no names, Rust has a type that holds one of the values, Python a `Literal` and TypeScript a union of the values. |

### Names for integer enums

A document can give an integer `enum` and name its values only in the description, or not at all. `--enum-names` gives the names in a file, YAML or JSON, without a change to the document. A key is the JSON Pointer of the schema in the document as gna reads it (AsyncAPI 3.x). The names act as `x-enum-varnames` on that schema:

```yaml
"#/components/schemas/SignatureType": { 0: Eoa, 1: PolyProxy, 2: GnosisSafe, 3: Poly1271 }
```

```sh
gna generate api.json --lang rust --out ./api-sdk --enum-names names.yaml
```

The names must be for the values of the `enum`, each value one name. Else `gna` stops with an error that gives the pointer. `gna ir` takes `--enum-names` too.

### Templates

Each file of a generated package comes from a template set per language. Most entries are MiniJinja templates (`*.j2`). The runtime files are copied as they are. To change the generated code, the runtime included, give your own files:

```sh
# Write the built-in set of a language, as a start.
gna templates --lang python --out ./my-templates

# Keep only the files that you change, then generate with them.
gna generate api.yaml --lang python --out ./api-sdk --templates ./my-templates
```

A file in the folder replaces the built-in entry with the same name, for example `client.py.j2` or `_runtime/_client.py`. The other entries stay built in. A name that is not in the set stops generation, and the error lists the names. Files whose names start with a dot are skipped.

The variables that each template gets, and how they are versioned, are in [docs/templates.md](docs/templates.md).

### More

[docs/clients.md](docs/clients.md) tells you how to set close codes per channel, send a message on each connect, write a `discriminator`, put a client inside an existing SDK, and set the largest message size. Generated Rust crates use edition 2024 and need Rust 1.88 or later.

## Build

```sh
cargo build
```

## Development

The tasks use [angreal](https://github.com/angreal/angreal):

- `angreal test`: run the test suite.
- `angreal lint`: run the format check, clippy and the complexity check. A function must not be above cyclomatic complexity 15 or 100 lines. The exceptions are in [complexity-exceptions.txt](complexity-exceptions.txt), each with its reason.

To make a release, see [docs/releasing.md](docs/releasing.md).

## Licence

Apache-2.0. See [LICENSE](LICENSE).
