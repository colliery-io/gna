# Gná

Gná generates client SDKs for Python, Rust and TypeScript from AsyncAPI documents.

Each SDK is a package that you can publish: a crate, a pyproject package or an npm package with types. Each SDK carries its own copy of the gna runtime (the connection, reconnect, heartbeat and auth), so it needs no package of ours: only third-party libraries (Rust: tokio, tokio-tungstenite, rustls, serde; Python: websockets, pydantic; TypeScript: none). To get a runtime fix, generate the SDK again. The runtime sources and their tests are in `crates/gna-runtime`, `runtimes/python` and `runtimes/typescript` (GNA-A-0004).

Two generated Python packages in one environment each have their own `_runtime`, so their error classes are different types: catch the errors of the package that raised them.

Status: early work. The commands `gna generate` and `gna ir` are not implemented yet.

## Build

```sh
cargo build
```

## Development

The tasks use [angreal](https://github.com/angreal/angreal):

- `angreal test`: run the test suite.
- `angreal lint`: run the format check and clippy.

## Licence

Apache-2.0. See [LICENSE](LICENSE).
