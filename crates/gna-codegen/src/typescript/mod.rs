//! The TypeScript emitter: plain types, with no runtime validation library.
//!
//! The emitter turns the type model into a view of ready-made strings, and a
//! MiniJinja template lays them out. The output need not be prettier-clean
//! (COLLIERY-I-0709).
//!
//! A tagged union is a discriminated union plus an unknown member whose tag
//! is the module's `unknownMessage` symbol, so a `switch` on the tag still
//! narrows. `decode<Union>` checks only the tag: it is not full validation.

mod client;
mod names;
mod package;
mod types;

pub use client::{client, client_with};
pub use package::{package, package_with};
pub use types::{types, types_with};
