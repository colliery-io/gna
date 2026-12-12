//! The emitters of Gná. Each one reads the type [`model`] of an IR and
//! writes code for one language.

pub mod model;
pub mod package;
pub mod python;
pub mod rust;
pub mod templates;
pub mod typescript;
