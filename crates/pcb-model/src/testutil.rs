//! Shared fixtures for unit tests.

use crate::design::*;
use crate::solution::*;
use pcb_geom::Point;

pub fn pt(x_mm: i64, y_mm: i64) -> Point {
    Point::new(x_mm * 1_000_000, y_mm * 1_000_000)
}

fn pad(id: &str, x_mm: i64, net: &str) -> Pad {
    Pad {
        id: id.into(),
        offset: pt(x_mm, 0),
        shape: PadShape::Circle {
            diameter: 1_600_000,
        },
        layers: vec![1],
        drill: Some(800_000),
        net: Some(net.into()),
    }
}

fn footprint(id: &str, x_mm: i64, locked: bool) -> Footprint {
    Footprint {
        id: id.into(),
        reference: id.to_uppercase(),
        position: pt(x_mm, 10),
        rotation_mdeg: 0,
        side: Side::Front,
        locked,
        allowed_rotations_mdeg: Some(vec![0, 90_000, 180_000, 270_000]),
        allowed_sides: None,
        courtyard: vec![pt(-3, -2), pt(3, -2), pt(3, 2), pt(-3, 2)],
        pads: vec![pad("1", -2, "n1"), pad("2", 2, "n2")],
    }
}

/// A tiny valid single-sided design: 2 layers exist in KiCad terms, only layer 1 is used.
pub fn single_sided_design() -> Design {
    Design {
        schema_version: crate::SCHEMA_VERSION,
        board: Board {
            outline: vec![pt(0, 0), pt(50, 0), pt(50, 30), pt(0, 30)],
            keepouts: vec![],
            layers: vec![
                CopperLayer {
                    id: 1,
                    name: "B.Cu".into(),
                },
                CopperLayer {
                    id: 0,
                    name: "F.Cu".into(),
                },
            ],
            mode: BoardMode::SingleSided {
                copper_layer: 1,
                component_side: Side::Front,
            },
        },
        constraints: Constraints {
            min_track_width: 250_000,
            track_width: None,
            min_clearance: 200_000,
            via_diameter: 800_000,
            via_drill: 400_000,
            min_annular_ring: 150_000,
            edge_clearance: 300_000,
            courtyard_gap: 0,
            allow_vias: false,
            allow_jumpers: false,
        },
        footprints: vec![footprint("u1", 10, false), footprint("u2", 30, true)],
        nets: vec![
            Net {
                id: "n1".into(),
                name: "N1".into(),
                netclass: None,
                track_width: None,
                clearance: None,
                via_diameter: None,
                via_drill: None,
            },
            Net {
                id: "n2".into(),
                name: "N2".into(),
                netclass: None,
                track_width: None,
                clearance: None,
                via_diameter: None,
                via_drill: None,
            },
        ],
        existing_copper: ExistingCopper::default(),
    }
}

pub fn empty_solution(d: &Design, status: Status) -> Solution {
    Solution {
        status,
        placements: d
            .footprints
            .iter()
            .map(|f| Placement {
                footprint: f.id.clone(),
                position: f.position,
                rotation_mdeg: f.rotation_mdeg,
                side: f.side,
            })
            .collect(),
        routes: vec![],
        unrouted: vec![],
        removed_copper: vec![],
        diagnostics: vec![],
        engine_version: "test".into(),
        seed: 0,
    }
}

pub fn track(net: &str, layer: u16) -> Track {
    Track {
        id: None,
        net: net.into(),
        layer,
        start: pt(1, 1),
        end: pt(5, 1),
        width: 250_000,
        locked: false,
    }
}
