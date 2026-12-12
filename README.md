# Gná

Gná generates client SDKs for Python, Rust and TypeScript from AsyncAPI documents.

Each SDK is a package that you can publish: a crate, a pyproject package or an npm package with types. Each SDK uses a small runtime library, `gna-runtime`, for the connection, reconnect, heartbeat and auth.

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
