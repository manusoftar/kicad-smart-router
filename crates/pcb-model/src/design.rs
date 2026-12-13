//! Neutral, KiCad-independent description of a board. This is the *input* contract of the engine.
//! Anything the engine needs must be expressible here; the engine never sees KiCad objects.

use pcb_geom::{Nm, Point};
use serde::{Deserialize, Serialize};

pub type LayerId = u16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Front,
    Back,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Design {
    /// Must equal [`crate::SCHEMA_VERSION`]; a mismatch is rejected, never guessed at.
    pub schema_version: u32,
    pub board: Board,
    pub constraints: Constraints,
    pub footprints: Vec<Footprint>,
    pub nets: Vec<Net>,
    #[serde(default)]
    pub existing_copper: ExistingCopper,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Board {
    /// Closed polygon, implicit closing edge.
    pub outline: Vec<Point>,
    #[serde(default)]
    pub keepouts: Vec<Keepout>,
    pub layers: Vec<CopperLayer>,
    pub mode: BoardMode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CopperLayer {
    pub id: LayerId,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Keepout {
    pub polygon: Vec<Point>,
    pub no_components: bool,
    pub no_copper: bool,
    /// No tracks or vias.
    #[serde(default)]
    pub no_tracks: bool,
    /// Copper layers `no_copper` and `no_tracks` apply to; `None` = all.
    #[serde(default)]
    pub layers: Option<Vec<LayerId>>,
}

impl Keepout {
    pub fn covers_layer(&self, layer: LayerId) -> bool {
        self.layers.as_ref().is_none_or(|l| l.contains(&layer))
    }
}

/// Manufacturing mode. Treated as a hard constraint everywhere downstream.
///
/// KiCad itself cannot express a one-layer board (it requires an even copper layer count), so
/// `SingleSided` is a convention this tool enforces: only `copper_layer` may carry tracks, and
/// there are no vias or jumpers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BoardMode {
    SingleSided {
        copper_layer: LayerId,
        /// Side the components are mounted on (normally the opposite of the copper side).
        component_side: Side,
    },
    DoubleSided,
    Multilayer,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Constraints {
    pub min_track_width: Nm,
    /// Width to route with (the default netclass's). `None` = `min_track_width`.
    #[serde(default)]
    pub track_width: Option<Nm>,
    pub min_clearance: Nm,
    pub via_diameter: Nm,
    pub via_drill: Nm,
    pub min_annular_ring: Nm,
    pub edge_clearance: Nm,
    /// Least distance kept between the courtyards of two footprints (and between a courtyard and
    /// the board edge, half of it): room for silkscreen text and for hands. 0 = they may touch.
    #[serde(default)]
    pub courtyard_gap: Nm,
    /// Ignored (and rejected if true) in single-sided mode.
    pub allow_vias: bool,
    /// Wire jumpers: never allowed in single-sided mode.
    #[serde(default)]
    pub allow_jumpers: bool,
}

/// Pose convention (KiCad's, verified against KiCad 10.0.8): Y points down and a positive
/// rotation is counter-clockwise on screen. Pad coordinates are local to the footprint, defined
/// "at rotation 0 on the front side". A placed footprint maps local to board coordinates as
/// `board = position + Rot(MirrorY_if_back(local), rotation)`: back-side footprints are mirrored
/// top-to-bottom first. Pad shapes are stored relative to the pad's own `offset`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Footprint {
    pub id: String,
    pub reference: String,
    pub position: Point,
    pub rotation_mdeg: i32,
    pub side: Side,
    /// Locked footprints must not move (KiCad's own lock flag).
    pub locked: bool,
    /// `None` = any rotation allowed.
    #[serde(default)]
    pub allowed_rotations_mdeg: Option<Vec<i32>>,
    /// `None` = may stay on its side only (flipping is opt-in).
    #[serde(default)]
    pub allowed_sides: Option<Vec<Side>>,
    /// Courtyard polygon relative to `position`, at rotation 0 on the front side.
    pub courtyard: Vec<Point>,
    pub pads: Vec<Pad>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pad {
    pub id: String,
    /// Relative to the footprint origin, rotation 0, front side.
    pub offset: Point,
    pub shape: PadShape,
    pub layers: Vec<LayerId>,
    #[serde(default)]
    pub drill: Option<Nm>,
    /// Net id; `None` for unconnected pads / mounting holes.
    #[serde(default)]
    pub net: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PadShape {
    Circle { diameter: Nm },
    Rect { width: Nm, height: Nm },
    Oval { width: Nm, height: Nm },
    Polygon { points: Vec<Point> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Net {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub netclass: Option<String>,
    /// This net's own rules (its netclass in KiCad); `None` = the board-wide value.
    #[serde(default)]
    pub track_width: Option<Nm>,
    #[serde(default)]
    pub clearance: Option<Nm>,
    #[serde(default)]
    pub via_diameter: Option<Nm>,
    #[serde(default)]
    pub via_drill: Option<Nm>,
}

impl Design {
    /// Width to route `net` with.
    pub fn net_width(&self, net: &Net) -> Nm {
        let c = &self.constraints;
        net.track_width
            .or(c.track_width)
            .unwrap_or(0)
            .max(c.min_track_width)
    }

    /// Clearance `net` demands; between two nets the larger demand applies.
    pub fn net_clearance(&self, net: &Net) -> Nm {
        net.clearance
            .unwrap_or(0)
            .max(self.constraints.min_clearance)
    }

    /// The largest clearance any net demands: what placement keeps between footprints.
    pub fn max_clearance(&self) -> Nm {
        self.nets
            .iter()
            .map(|n| self.net_clearance(n))
            .fold(self.constraints.min_clearance, Nm::max)
    }

    /// `(diameter, drill)` of the vias of `net`.
    pub fn net_via(&self, net: &Net) -> (Nm, Nm) {
        let c = &self.constraints;
        (
            net.via_diameter.unwrap_or(c.via_diameter),
            net.via_drill.unwrap_or(c.via_drill),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ExistingCopper {
    #[serde(default)]
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub vias: Vec<Via>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    /// Identity of an *existing* track (KiCad item id) so a result can name it for removal.
    /// `None` for tracks the engine creates.
    #[serde(default)]
    pub id: Option<String>,
    pub net: String,
    pub layer: LayerId,
    pub start: Point,
    pub end: Point,
    pub width: Nm,
    /// Locked copper is never touched.
    #[serde(default)]
    pub locked: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Via {
    /// See [`Track::id`].
    #[serde(default)]
    pub id: Option<String>,
    pub net: String,
    pub position: Point,
    pub diameter: Nm,
    pub drill: Nm,
    #[serde(default)]
    pub locked: bool,
}

/// Run parameters. Kept separate from the design so the same design can be re-run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    pub seed: u64,
    /// When true the result must be bit-identical for the same input and seed: budgets are
    /// iteration counts and parallel reduction order is fixed.
    #[serde(default)]
    pub deterministic: bool,
    #[serde(default)]
    pub budget: Budget,
    #[serde(default)]
    pub threads: Option<usize>,
    /// Move footprints. Off = route the layout exactly as it is.
    #[serde(default = "yes")]
    pub placement: bool,
    /// Route the nets. Off = placement only.
    #[serde(default = "yes")]
    pub routing: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Budget {
    #[serde(default)]
    pub max_seconds: Option<f64>,
    #[serde(default)]
    pub max_iterations: Option<u64>,
}
