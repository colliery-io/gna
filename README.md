# Gná

Gná generates client SDKs for Python, Rust and TypeScript from AsyncAPI documents.

Each SDK is a package that you can publish: a crate, a pyproject package or an npm package with types. Each SDK carries its own copy of the gna runtime (the connection, reconnect, heartbeat and auth), so it needs no package of ours: only third-party libraries (Rust: tokio, tokio-tungstenite, rustls, serde; Python: websockets, pydantic; TypeScript: none). To get a runtime fix, generate the SDK again. The runtime sources and their tests are in `crates/gna-runtime`, `runtimes/python` and `runtimes/typescript` (GNA-A-0004).

Two generated Python packages in one environment each have their own `_runtime`, so their error classes are different types: catch the errors of the package that raised them.

Status: early work, before alpha.

## Use

```sh
# Generate an SDK package.
gna generate api.yaml --lang python --out ./api-sdk

# Print the intermediate representation (IR) of a document as JSON.
gna ir api.yaml
```

`gna generate --help` lists the options: the package name and version, the side that the document describes, typed formats, a types-only package, and extra Rust dependencies.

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
