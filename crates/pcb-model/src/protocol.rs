//! Wire protocol between a host (the Python adapter) and the sidecar executable.
//!
//! Request: the first line on stdin is one JSON document (a [`Request`]). Response:
//! newline-delimited JSON [`Event`]s on stdout. stderr is free text for humans.
//! Cancellation: the host sends a `{"type":"cancel"}` line on stdin, or kills the process.
//! End-of-input alone does NOT cancel, so `cat request.json | pcb-engine-cli optimize` works.

use crate::design::{Config, Design};
use crate::solution::Solution;
use serde::{Deserialize, Serialize};

/// Bumped on any breaking change to the request or event shapes.
pub const PROTOCOL_VERSION: u32 = 0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub protocol_version: u32,
    pub design: Design,
    pub config: Config,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// Always the first event: lets the host verify versions before trusting anything else.
    Hello {
        protocol_version: u32,
        schema_version: u32,
        engine_version: String,
    },
    Progress {
        stage: String,
        /// 0.0..=1.0 when known.
        fraction: Option<f64>,
        message: String,
    },
    Result {
        solution: Solution,
    },
    Error {
        code: ErrorCode,
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    BadRequest,
    ProtocolVersion,
    InvalidDesign,
    Cancelled,
    Internal,
}

/// Info printed by `pcb-engine-cli version`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VersionInfo {
    pub engine_version: String,
    pub protocol_version: u32,
    pub schema_version: u32,
}
