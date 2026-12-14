//! The Python emitter: pydantic v2 models.
//!
//! The emitter turns the type model into a view of ready-made strings, and a
//! MiniJinja template lays them out. The output need not be ruff-clean
//! (COLLIERY-I-0709).
//!
//! A tagged union is an `Annotated` union with a callable `Discriminator`:
//! a tag that the union does not name selects the union's unknown model,
//! which keeps the raw fields. pydantic's `Field(discriminator=...)` has no
//! such fallback.

mod client;
mod names;
mod package;
mod types;

pub use client::{client, client_with};
pub use package::{package, package_with};
pub use types::{types, types_with};
