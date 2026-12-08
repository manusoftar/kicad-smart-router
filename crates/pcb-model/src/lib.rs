//! Data model shared by the engine, the sidecar CLI and (through JSON) the Python side.
//! No KiCad types and no Python types appear here.

pub mod design;
pub mod geometry;
pub mod protocol;
pub mod routing;
pub mod solution;
pub mod validate;
pub mod verify;

/// Version of the `Design` JSON schema. Bumped on any breaking change.
pub const SCHEMA_VERSION: u32 = 0;

pub use design::*;
pub use solution::*;
pub use validate::{DesignError, validate_design};
pub use verify::{finalize, verify_solution};

/// Test fixtures; compiled for this crate's tests and for dependants that enable `testutil`.
#[cfg(any(test, feature = "testutil"))]
pub mod testutil;

#[cfg(test)]
mod tests;
