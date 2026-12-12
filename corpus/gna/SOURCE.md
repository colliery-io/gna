# Source

Small AsyncAPI documents written for Gná, to test its own extensions where no real document uses them. Licence: Apache-2.0, as Gná.

| Document | Tests |
|---|---|
| `mixed-frames.yaml` | `x-gna-frame` on some messages of a channel: the generated clients send each message in its frame type (GNA-T-0024). |
| `rust-types.yaml` | `x-rust-type`: the Rust SDK uses an existing type for a schema (GNA-T-0028). |
