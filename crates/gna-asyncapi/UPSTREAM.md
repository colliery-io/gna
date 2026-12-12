# Upstream

This crate is a copy of `roas-asyncapi` 0.6.1, from https://github.com/sv-tools/roas, tag `roas-asyncapi/v0.6.1`, commit e6992e1259455727d93c788c5b14bd1a0468fc48. Licence: MIT OR Apache-2.0 (`LICENSE-MIT`, `LICENSE-APACHE`). `README.md` is the upstream README.

To compare with a later upstream version, diff `src` and `tests` against `crates/roas-asyncapi` of that tag.

## Changes in Gná

- The crate name is `gna-asyncapi`, and `publish = false`.
- The features `v2_6`, `v3_0` and `v3_1` are all on by default.
- `src/test_yaml.rs` is now `src/yaml.rs`, a public module. `load` uses it as well as the tests.
- New module `src/load.rs`: load a document of any version as v3.1, with the rules that Gná relaxes (GNA-T-0004).
- New test `tests/corpus_test.rs`: the Gná corpus loads.
