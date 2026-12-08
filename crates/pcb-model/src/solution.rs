//! Engine output contract.

use crate::design::{Side, Track, Via};
use pcb_geom::Point;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Every net is connected and every hard-constraint check passed.
    Complete,
    /// Valid but some nets are unrouted (listed in `unrouted`).
    Incomplete,
    /// The solution breaks a hard constraint; it must not be applied.
    Invalid,
    /// The engine has no implementation for this request yet. Nothing was optimized.
    NotImplemented,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    pub footprint: String,
    pub position: Point,
    pub rotation_mdeg: i32,
    pub side: Side,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Route {
    pub net: String,
    pub tracks: Vec<Track>,
    pub vias: Vec<Via>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Unrouted {
    pub net: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Solution {
    pub status: Status,
    pub placements: Vec<Placement>,
    pub routes: Vec<Route>,
    pub unrouted: Vec<Unrouted>,
    /// Ids of *existing* tracks/vias the engine removes (to be re-routed). Locked copper may
    /// never appear here; the verifier enforces it.
    #[serde(default)]
    pub removed_copper: Vec<String>,
    pub diagnostics: Vec<String>,
    pub engine_version: String,
    pub seed: u64,
}

/// A broken hard constraint found by [`crate::verify::verify_solution`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Violation {
    pub code: ViolationCode,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViolationCode {
    ViaInSingleSided,
    WrongLayerInSingleSided,
    UnknownNet,
    UnknownFootprint,
    LockedFootprintMoved,
    RotationNotAllowed,
    SideNotAllowed,
    UnknownLayer,
    CompleteWithUnrouted,
    RemovedLockedCopper,
    UnknownRemoval,
    /// Placement legality (judged only for footprints whose pose changed).
    OutsideBoard,
    CourtyardOverlap,
    InKeepout,
    EdgeClearance,
    CopperConflict,
    LockedCopperDetached,
    /// Routed copper (judged on the engine's new tracks and vias).
    Clearance,
    TrackTooNarrow,
    NetNotConnected,
}
