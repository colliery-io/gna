//! The Rust emitter.
//!
//! The emitter turns the type model into a view of ready-made strings, and a
//! MiniJinja template lays them out. The output uses serde and serde_json
//! only, and need not be rustfmt-clean (COLLIERY-I-0709).
//!
//! A channel union is an enum with an unknown variant and hand-written
//! `Serialize` and `Deserialize`: serde's internal tagging has no fallback
//! case. The tag is not a field of a member struct; the union writes it on
//! serialize and reads it on deserialize.

mod client;
mod names;
mod package;
mod types;

pub(crate) use client::binary_mode;
pub use client::{client, client_with};
pub use package::{
    INDEXMAP_DEPENDENCY, PRESERVE_ORDER_FEATURE, package, package_with, runtime_dependencies,
    runtime_files, uses_map,
};
pub use types::{types, types_with};
