//! The placement problem in the form the annealer needs: per-part rotation variants, which parts
//! may move, hard legality, a bucket grid for neighbour queries and incremental wirelength.
//!
//! Positions here are always footprint origins in board coordinates.

use pcb_geom::{
    Containment, Nm, Point, Rect, point_in_polygon, polygon_strictly_inside, polygons_intersect,
};
use pcb_model::geometry::{
    CopperObstacle, PlacedShape, Pose, copper_obstacles, copper_touches_pad, pad_hits_copper,
    placed_pad_rect, shapes_conflict,
};
use pcb_model::{Design, Footprint};
use std::collections::HashMap;

/// Upper bound on bucket-grid cells per axis.
const MAX_CELLS: i64 = 256;

/// One allowed orientation of a part, with its shape computed at the origin.
#[derive(Debug, Clone)]
pub struct Variant {
    pub rotation_mdeg: i32,
    pub shape: PlacedShape,
    /// Pad centre relative to the footprint origin, in pad order.
    pub pins: Vec<Point>,
}

/// Why a part is not allowed to move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fixed {
    Locked,
    /// No pad belongs to a net: mounting hole, fiducial, logo. Wirelength says nothing about it.
    NoNets,
    /// Locked copper ends on one of its pads; moving it would break that connection.
    LockedCopper,
    /// Straddles the board outline: almost certainly an intentional edge connector.
    Overhang,
    /// Already conflicts where it is, and there is nowhere legal to put it.
    Crowded,
}

#[derive(Debug, Clone)]
pub struct Part {
    /// `variants[0]` is always the original orientation.
    pub variants: Vec<Variant>,
    pub fixed: Option<Fixed>,
    pub origin: Point,
    /// Indices into `World::nets`, deduplicated.
    pub nets: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct State {
    pub position: Point,
    pub variant: usize,
}

pub struct World<'a> {
    pub design: &'a Design,
    pub parts: Vec<Part>,
    /// Pins of every net that has at least two: `(part, pad)`.
    pub nets: Vec<Vec<(usize, usize)>>,
    /// Net ids matching `nets`.
    pub net_ids: Vec<String>,
    pub board: Rect,
    /// The outline is exactly its bounding box, so containment is a cheap rectangle test.
    rect_outline: bool,
    /// Copper that will still be there after the run (locked, or impossible to remove).
    obstacles: Vec<CopperObstacle>,
    /// Kept between footprints: the largest clearance any net demands.
    pub clearance: Nm,
    /// Least distance between courtyards.
    pub gap: Nm,
}

impl<'a> World<'a> {
    pub fn new(design: &'a Design) -> Self {
        let outline = &design.board.outline;
        let board = Rect::bounding(outline).expect("validated outline");
        let rect_outline = outline.len() == 4
            && outline
                .iter()
                .all(|p| board.to_polygon().iter().any(|c| c == p));

        let mut net_pins: HashMap<&str, Vec<(usize, usize)>> = HashMap::new();
        for (i, f) in design.footprints.iter().enumerate() {
            for (k, p) in f.pads.iter().enumerate() {
                if let Some(n) = &p.net {
                    net_pins.entry(n.as_str()).or_default().push((i, k));
                }
            }
        }
        // `design.nets` order, not hash order: the result must be reproducible.
        let mut nets = Vec::new();
        let mut net_ids = Vec::new();
        for n in &design.nets {
            if let Some(pins) = net_pins.get(n.id.as_str())
                && pins.len() >= 2
            {
                nets.push(pins.clone());
                net_ids.push(n.id.clone());
            }
        }

        let copper = copper_obstacles(design);
        let obstacles = copper
            .iter()
            .filter(|c| c.locked || c.id.is_none())
            .cloned()
            .collect();

        let mut world = World {
            design,
            parts: Vec::with_capacity(design.footprints.len()),
            nets,
            net_ids,
            board,
            rect_outline,
            obstacles,
            clearance: design.max_clearance(),
            gap: design.constraints.courtyard_gap,
        };
        for (i, f) in design.footprints.iter().enumerate() {
            let part_nets = (0..world.nets.len())
                .filter(|&n| world.nets[n].iter().any(|&(p, _)| p == i))
                .collect();
            let part = Part {
                variants: variants_of(f),
                fixed: world.why_fixed(f, &copper),
                origin: f.position,
                nets: part_nets,
            };
            world.parts.push(part);
        }
        world
    }

    fn why_fixed(&self, f: &Footprint, copper: &[CopperObstacle]) -> Option<Fixed> {
        if f.locked {
            return Some(Fixed::Locked);
        }
        if f.pads.iter().all(|p| p.net.is_none()) {
            return Some(Fixed::NoNets);
        }
        let pose = Pose::of_footprint(f);
        let held = f.pads.iter().any(|p| {
            let r = placed_pad_rect(p, &pose);
            copper
                .iter()
                .any(|c| c.locked && copper_touches_pad(p, &r, c))
        });
        if held {
            return Some(Fixed::LockedCopper);
        }
        let shape = PlacedShape::new(f, &pose);
        let outline = &self.design.board.outline;
        let inside = polygon_strictly_inside(&shape.courtyard, outline);
        // Straddling means partly on the board: the origin is on it but the courtyard is not.
        if !inside && point_in_polygon(f.position, outline) != Containment::Outside {
            return Some(Fixed::Overhang);
        }
        None
    }

    pub fn initial_state(&self, i: usize) -> State {
        State {
            position: self.parts[i].origin,
            variant: 0,
        }
    }

    pub fn shape(&self, i: usize, s: State) -> PlacedShape {
        self.parts[i].variants[s.variant]
            .shape
            .translated(s.position)
    }

    pub fn bounds(&self, i: usize, s: State) -> Rect {
        self.parts[i].variants[s.variant]
            .shape
            .bounds
            .translate(s.position)
    }

    fn inside_outline(&self, r: &Rect) -> bool {
        if self.rect_outline {
            r.min.x > self.board.min.x
                && r.min.y > self.board.min.y
                && r.max.x < self.board.max.x
                && r.max.y < self.board.max.y
        } else {
            polygon_strictly_inside(&r.to_polygon(), &self.design.board.outline)
        }
    }

    /// Every rule that does not involve another footprint.
    pub fn legal_alone(&self, i: usize, shape: &PlacedShape) -> bool {
        self.rejection(i, shape).is_none()
    }

    /// The first rule (not involving another footprint) that `shape` breaks, in words.
    pub fn rejection(&self, i: usize, shape: &PlacedShape) -> Option<&'static str> {
        let f = &self.design.footprints[i];
        let c = &self.design.constraints;
        let outline = &self.design.board.outline;
        // Fast accept: everything, grown by the edge clearance, is inside.
        if !self.inside_outline(&shape.bounds.inflate(c.edge_clearance)) {
            if !polygon_strictly_inside(&shape.courtyard, outline) {
                return Some("its courtyard is not inside the board outline");
            }
            // Room between the courtyard and the edge for silkscreen text.
            if c.courtyard_gap > 0
                && let Some(cy) = Rect::bounding(&shape.courtyard)
                && !self.inside_outline(&cy.inflate(c.courtyard_gap / 2))
            {
                return Some("its courtyard is too close to the board edge");
            }
            if !shape
                .pads
                .iter()
                .all(|p| self.inside_outline(&p.rect.inflate(c.edge_clearance)))
            {
                return Some("a pad is outside the outline or too close to the board edge");
            }
        }
        for k in &self.design.board.keepouts {
            if k.no_components && polygons_intersect(&shape.courtyard, &k.polygon) {
                return Some("its courtyard overlaps a no-components keep-out");
            }
            if k.no_copper
                && shape.pads.iter().any(|p| {
                    p.layers.iter().any(|&l| k.covers_layer(l))
                        && polygons_intersect(&p.rect.to_polygon(), &k.polygon)
                })
            {
                return Some("a pad overlaps a no-copper keep-out (rule area or copper drawing)");
            }
        }
        if !self.obstacles.is_empty() {
            for (pad, placed) in f.pads.iter().zip(&shape.pads) {
                if self
                    .obstacles
                    .iter()
                    .any(|o| pad_hits_copper(pad, &placed.rect, o, self.clearance))
                {
                    return Some("a pad is too close to locked copper");
                }
            }
        }
        None
    }

    pub fn pin(&self, state: &[State], part: usize, pad: usize) -> Point {
        let s = state[part];
        s.position + self.parts[part].variants[s.variant].pins[pad]
    }

    /// Half-perimeter wirelength of one net.
    pub fn net_hpwl(&self, state: &[State], net: usize) -> Nm {
        let mut min = Point::new(Nm::MAX, Nm::MAX);
        let mut max = Point::new(Nm::MIN, Nm::MIN);
        for &(part, pad) in &self.nets[net] {
            let p = self.pin(state, part, pad);
            min = Point::new(min.x.min(p.x), min.y.min(p.y));
            max = Point::new(max.x.max(p.x), max.y.max(p.y));
        }
        (max.x - min.x) + (max.y - min.y)
    }

    pub fn total_hpwl(&self, state: &[State]) -> Nm {
        (0..self.nets.len()).map(|n| self.net_hpwl(state, n)).sum()
    }
}

fn variants_of(f: &Footprint) -> Vec<Variant> {
    let norm = |a: i32| a.rem_euclid(360_000);
    let current = norm(f.rotation_mdeg);
    let mut angles = vec![current];
    let extra: Vec<i32> = match &f.allowed_rotations_mdeg {
        Some(list) => list.iter().map(|&a| norm(a)).collect(),
        None => [90_000, 180_000, 270_000]
            .iter()
            .map(|d| norm(current + d))
            .collect(),
    };
    for a in extra {
        if !angles.contains(&a) {
            angles.push(a);
        }
    }
    angles
        .into_iter()
        .map(|rotation_mdeg| {
            let pose = Pose {
                position: Point::default(),
                rotation_mdeg,
                side: f.side,
            };
            Variant {
                rotation_mdeg,
                shape: PlacedShape::new(f, &pose),
                pins: f.pads.iter().map(|p| pose.to_board(p.offset)).collect(),
            }
        })
        .collect()
}

/// Which parts currently occupy which area. Only parts that have been inserted are obstacles.
pub struct Occupancy {
    origin: Point,
    cell: Nm,
    nx: i64,
    ny: i64,
    cells: Vec<Vec<usize>>,
    shapes: Vec<Option<PlacedShape>>,
}

impl Occupancy {
    pub fn new(world: &World) -> Self {
        let b = world.board;
        let mut sizes: Vec<Nm> = world
            .parts
            .iter()
            .map(|p| {
                let r = p.variants[0].shape.bounds;
                r.width().max(r.height())
            })
            .collect();
        sizes.sort_unstable();
        let median = sizes.get(sizes.len() / 2).copied().unwrap_or(1_000_000);
        let cell = median
            .max(b.width().max(b.height()) / MAX_CELLS + 1)
            .max(100_000);
        let nx = b.width() / cell + 1;
        let ny = b.height() / cell + 1;
        Occupancy {
            origin: b.min,
            cell,
            nx,
            ny,
            cells: vec![Vec::new(); (nx * ny) as usize],
            shapes: vec![None; world.parts.len()],
        }
    }

    /// Cell index range covered by `r`. Anything off the board is clamped into the edge cells, so
    /// parts out there are still found.
    fn range(&self, r: &Rect) -> (i64, i64, i64, i64) {
        let cx = |x: Nm| ((x - self.origin.x).div_euclid(self.cell)).clamp(0, self.nx - 1);
        let cy = |y: Nm| ((y - self.origin.y).div_euclid(self.cell)).clamp(0, self.ny - 1);
        (cx(r.min.x), cx(r.max.x), cy(r.min.y), cy(r.max.y))
    }

    pub fn insert(&mut self, i: usize, shape: PlacedShape) {
        let (x0, x1, y0, y1) = self.range(&shape.bounds);
        for y in y0..=y1 {
            for x in x0..=x1 {
                self.cells[(y * self.nx + x) as usize].push(i);
            }
        }
        self.shapes[i] = Some(shape);
    }

    pub fn remove(&mut self, i: usize) {
        let Some(shape) = self.shapes[i].take() else {
            return;
        };
        let (x0, x1, y0, y1) = self.range(&shape.bounds);
        for y in y0..=y1 {
            for x in x0..=x1 {
                self.cells[(y * self.nx + x) as usize].retain(|&j| j != i);
            }
        }
    }

    /// Inserted parts whose cells touch `area`, each once, in index order.
    pub fn neighbours(&self, area: &Rect, out: &mut Vec<usize>) {
        out.clear();
        let (x0, x1, y0, y1) = self.range(area);
        for y in y0..=y1 {
            for x in x0..=x1 {
                out.extend_from_slice(&self.cells[(y * self.nx + x) as usize]);
            }
        }
        out.sort_unstable();
        out.dedup();
    }

    /// True when `shape` conflicts with any inserted part other than `skip`.
    pub fn conflicts(&self, shape: &PlacedShape, skip: usize, clearance: Nm, gap: Nm) -> bool {
        let (x0, x1, y0, y1) = self.range(&shape.bounds.inflate(clearance.max(gap)));
        for y in y0..=y1 {
            for x in x0..=x1 {
                for &j in &self.cells[(y * self.nx + x) as usize] {
                    if j != skip
                        && let Some(other) = &self.shapes[j]
                        && shapes_conflict(shape, other, clearance, gap)
                    {
                        return true;
                    }
                }
            }
        }
        false
    }
}
