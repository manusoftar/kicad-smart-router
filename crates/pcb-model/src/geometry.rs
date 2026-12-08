//! Board-coordinate shapes of placed footprints, and the placement legality rules.
//!
//! Both the engine and the independent verifier derive shapes from here, so they cannot disagree
//! about *where* a pad or courtyard is. They do disagree on purpose about *how* conflicts are
//! found: the engine uses incremental, cached checks; [`placement_violations`] is a plain
//! all-pairs re-check.
//!
//! Shapes are conservative: a pad is represented by the bounding box of its shape after the
//! transform, never by something smaller.

use crate::design::{Design, Footprint, Pad, PadShape, Side};
use crate::solution::{Placement, Solution, Violation, ViolationCode};
use pcb_geom::{
    Nm, Point, Rect, polygon_strictly_inside, polygons_intersect, rotate, segment_intersects_rect,
};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Pose {
    pub position: Point,
    pub rotation_mdeg: i32,
    pub side: Side,
}

impl Pose {
    pub fn of_footprint(f: &Footprint) -> Self {
        Pose {
            position: f.position,
            rotation_mdeg: f.rotation_mdeg,
            side: f.side,
        }
    }

    pub fn of_placement(p: &Placement) -> Self {
        Pose {
            position: p.position,
            rotation_mdeg: p.rotation_mdeg,
            side: p.side,
        }
    }

    /// Same pose up to a full turn of rotation.
    pub fn same_as(&self, o: &Pose) -> bool {
        self.position == o.position
            && self.side == o.side
            && self.rotation_mdeg.rem_euclid(360_000) == o.rotation_mdeg.rem_euclid(360_000)
    }

    /// `board = position + Rot(MirrorY_if_back(local), rotation)` (see [`Footprint`]).
    pub fn to_board(&self, local: Point) -> Point {
        let l = match self.side {
            Side::Front => local,
            Side::Back => Point::new(local.x, -local.y),
        };
        self.position + rotate(l, self.rotation_mdeg)
    }
}

/// Bounding box of a pad's shape, relative to the pad's own offset.
pub fn pad_shape_rect(shape: &PadShape) -> Rect {
    let half = |w: Nm, h: Nm| Rect {
        min: Point::new(-w / 2, -h / 2),
        max: Point::new(w - w / 2, h - h / 2),
    };
    match shape {
        PadShape::Circle { diameter } => half(*diameter, *diameter),
        PadShape::Rect { width, height } | PadShape::Oval { width, height } => {
            half(*width, *height)
        }
        PadShape::Polygon { points } => {
            Rect::bounding(points).unwrap_or(Rect::bounding(&[Point::default()]).expect("1 pt"))
        }
    }
}

/// Board-coordinate bounding box of a placed pad (box of the transformed shape-box corners).
pub fn placed_pad_rect(pad: &Pad, pose: &Pose) -> Rect {
    let r = pad_shape_rect(&pad.shape).translate(pad.offset);
    let corners: Vec<Point> = r
        .to_polygon()
        .into_iter()
        .map(|c| pose.to_board(c))
        .collect();
    Rect::bounding(&corners).expect("4 corners")
}

/// Board-coordinate courtyard. A footprint without a usable courtyard (fewer than 3 points) gets
/// the bounding box of its pads instead.
pub fn placed_courtyard(f: &Footprint, pose: &Pose) -> Vec<Point> {
    if f.courtyard.len() >= 3 {
        return f.courtyard.iter().map(|&c| pose.to_board(c)).collect();
    }
    let rects: Vec<Point> = f
        .pads
        .iter()
        .flat_map(|p| {
            let r = placed_pad_rect(p, pose);
            [r.min, r.max]
        })
        .collect();
    Rect::bounding(&rects)
        .unwrap_or(Rect {
            min: pose.position,
            max: pose.position,
        })
        .to_polygon()
}

/// Everything about a placed footprint that matters for footprint-to-footprint conflicts.
#[derive(Debug, Clone)]
pub struct PlacedShape {
    pub courtyard: Vec<Point>,
    /// Pad boxes with their copper layers, in the footprint's pad order.
    pub pads: Vec<(Rect, Vec<u16>)>,
    pub side: Side,
    /// Has a drilled pad: its leads or holes occupy both sides of the board.
    pub through_hole: bool,
    /// Box around the courtyard and all pads.
    pub bounds: Rect,
}

impl PlacedShape {
    pub fn new(f: &Footprint, pose: &Pose) -> Self {
        let courtyard = placed_courtyard(f, pose);
        let pads: Vec<(Rect, Vec<u16>)> = f
            .pads
            .iter()
            .map(|p| (placed_pad_rect(p, pose), p.layers.clone()))
            .collect();
        let mut pts = courtyard.clone();
        pts.extend(pads.iter().flat_map(|(r, _)| [r.min, r.max]));
        PlacedShape {
            bounds: Rect::bounding(&pts).expect("courtyard is never empty"),
            courtyard,
            pads,
            side: pose.side,
            through_hole: f.pads.iter().any(|p| p.drill.is_some()),
        }
    }

    /// The same shape moved by `by` (no re-rotation).
    pub fn translated(&self, by: Point) -> Self {
        PlacedShape {
            courtyard: self.courtyard.iter().map(|&p| p + by).collect(),
            pads: self
                .pads
                .iter()
                .map(|(r, l)| (r.translate(by), l.clone()))
                .collect(),
            side: self.side,
            through_hole: self.through_hole,
            bounds: self.bounds.translate(by),
        }
    }
}

/// Two footprints conflict when their courtyards touch (same side, or either is through-hole),
/// or any two of their pads on a shared copper layer are closer than `clearance`.
pub fn shapes_conflict(a: &PlacedShape, b: &PlacedShape, clearance: Nm) -> bool {
    if !a.bounds.inflate(clearance).intersects(&b.bounds) {
        return false;
    }
    let courtyards_matter = a.side == b.side || a.through_hole || b.through_hole;
    if courtyards_matter && polygons_intersect(&a.courtyard, &b.courtyard) {
        return true;
    }
    a.pads.iter().any(|(ra, la)| {
        let grown = ra.inflate(clearance - 1);
        b.pads
            .iter()
            .any(|(rb, lb)| grown.intersects(rb) && la.iter().any(|l| lb.contains(l)))
    })
}

/// An existing copper item that stays on the board, as an obstacle.
#[derive(Debug, Clone)]
pub struct CopperObstacle {
    pub id: Option<String>,
    pub locked: bool,
    /// Copper layers the item occupies (`None` = a through via, all layers).
    pub layer: Option<u16>,
    pub a: Point,
    pub b: Point,
    /// Half the track width or via diameter.
    pub half_width: Nm,
}

/// Every existing track and via, as obstacles.
pub fn copper_obstacles(d: &Design) -> Vec<CopperObstacle> {
    let tracks = d.existing_copper.tracks.iter().map(|t| CopperObstacle {
        id: t.id.clone(),
        locked: t.locked,
        layer: Some(t.layer),
        a: t.start,
        b: t.end,
        half_width: t.width / 2,
    });
    let vias = d.existing_copper.vias.iter().map(|v| CopperObstacle {
        id: v.id.clone(),
        locked: v.locked,
        layer: None,
        a: v.position,
        b: v.position,
        half_width: v.diameter / 2,
    });
    tracks.chain(vias).collect()
}

/// The pad and the copper item are closer than `clearance` (conservatively, by boxes).
pub fn pad_hits_copper(pad: &Pad, pad_rect: &Rect, c: &CopperObstacle, clearance: Nm) -> bool {
    let shares_layer = match c.layer {
        None => true,
        Some(l) => pad.layers.contains(&l),
    };
    shares_layer && segment_intersects_rect(c.a, c.b, &pad_rect.inflate(clearance + c.half_width))
}

/// The copper item touches the pad: the item is electrically attached to it.
pub fn copper_touches_pad(pad: &Pad, pad_rect: &Rect, c: &CopperObstacle) -> bool {
    pad_hits_copper(pad, pad_rect, c, 0)
}

/// Placement legality of every footprint whose pose changed. Footprints left where they were are
/// not judged: a pre-existing problem in the user's own layout is not the engine's violation.
///
/// Rules: courtyard strictly inside the outline; no conflict with any other footprint (see
/// [`shapes_conflict`]); courtyard outside every `no_components` keep-out; pads outside every
/// `no_copper` keep-out;
/// pads at least `edge_clearance` inside the outline; pads clear (by `min_clearance`) of every
/// existing copper item that is not removed; no locked copper attached to a moved footprint.
pub fn placement_violations(d: &Design, s: &Solution) -> Vec<Violation> {
    let mut out = Vec::new();
    let placed: HashMap<&str, Pose> = s
        .placements
        .iter()
        .map(|p| (p.footprint.as_str(), Pose::of_placement(p)))
        .collect();
    let poses: Vec<Pose> = d
        .footprints
        .iter()
        .map(|f| {
            placed
                .get(f.id.as_str())
                .copied()
                .unwrap_or(Pose::of_footprint(f))
        })
        .collect();
    let moved: Vec<bool> = d
        .footprints
        .iter()
        .zip(&poses)
        .map(|(f, p)| !p.same_as(&Pose::of_footprint(f)))
        .collect();
    if !moved.iter().any(|&m| m) {
        return out;
    }
    let shapes: Vec<PlacedShape> = d
        .footprints
        .iter()
        .zip(&poses)
        .map(|(f, p)| PlacedShape::new(f, p))
        .collect();
    let removed: HashSet<&str> = s.removed_copper.iter().map(String::as_str).collect();
    let copper = copper_obstacles(d);
    let c = &d.constraints;
    let mut v = |code, message: String| out.push(Violation { code, message });

    for (i, f) in d.footprints.iter().enumerate() {
        if !moved[i] {
            continue;
        }
        let r = &f.reference;
        if !polygon_strictly_inside(&shapes[i].courtyard, &d.board.outline) {
            v(
                ViolationCode::OutsideBoard,
                format!("{r}: courtyard is not inside the board outline"),
            );
        }
        for (j, other) in d.footprints.iter().enumerate() {
            // Each pair once; a pair of two moved footprints is reported by the lower index.
            if j == i || (moved[j] && j < i) {
                continue;
            }
            if shapes_conflict(&shapes[i], &shapes[j], c.min_clearance) {
                v(
                    ViolationCode::CourtyardOverlap,
                    format!("{r}: overlaps {}", other.reference),
                );
            }
        }
        for k in &d.board.keepouts {
            if k.no_components && polygons_intersect(&shapes[i].courtyard, &k.polygon) {
                v(
                    ViolationCode::InKeepout,
                    format!("{r}: courtyard is inside a no-components keep-out"),
                );
            }
        }
        let original = Pose::of_footprint(f);
        for pad in &f.pads {
            let pr = placed_pad_rect(pad, &poses[i]);
            if !polygon_strictly_inside(
                &pr.inflate(c.edge_clearance).to_polygon(),
                &d.board.outline,
            ) {
                v(
                    ViolationCode::EdgeClearance,
                    format!(
                        "{r}/{}: pad closer than edge_clearance to the outline",
                        pad.id
                    ),
                );
            }
            for k in &d.board.keepouts {
                if k.no_copper && polygons_intersect(&pr.to_polygon(), &k.polygon) {
                    v(
                        ViolationCode::InKeepout,
                        format!("{r}/{}: pad is inside a no-copper keep-out", pad.id),
                    );
                }
            }
            let old = placed_pad_rect(pad, &original);
            for item in &copper {
                let kept = item.id.as_deref().is_none_or(|id| !removed.contains(id));
                if item.locked && copper_touches_pad(pad, &old, item) {
                    v(
                        ViolationCode::LockedCopperDetached,
                        format!(
                            "{r}/{}: moved away from locked copper attached to it",
                            pad.id
                        ),
                    );
                }
                if kept && pad_hits_copper(pad, &pr, item, c.min_clearance) {
                    v(
                        ViolationCode::CopperConflict,
                        format!("{r}/{}: pad too close to existing copper", pad.id),
                    );
                }
            }
        }
    }
    out
}
