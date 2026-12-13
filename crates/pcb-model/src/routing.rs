//! Independent check of routed copper, from geometry alone: it knows nothing about the router's
//! grid. Clearances, edge distance, track keep-outs, minimum width and per-net connectivity.

use crate::design::{BoardMode, Design, Net};
use crate::geometry::{PlacedShape, Pose};
use crate::solution::{Solution, Status, Violation, ViolationCode};
use pcb_geom::{
    Containment, Nm, Point, Rect, point_in_polygon, segment_distance, segment_polygon_distance,
    segments_intersect,
};
use std::collections::{HashMap, HashSet};

/// Rounding slack for distance comparisons.
const TOLERANCE: f64 = 2.0;

/// A piece of copper: a polygon (pad) or a segment with a half width (track; via when a == b).
struct Copper<'a> {
    net: Option<&'a str>,
    layers: Vec<u16>,
    polygon: Option<Vec<Point>>,
    a: Point,
    b: Point,
    half: Nm,
    /// Created by this solution (only these are judged).
    new: bool,
    bounds: Rect,
}

impl Copper<'_> {
    /// Edge-to-edge distance (0 when touching or overlapping).
    fn distance(&self, o: &Copper) -> f64 {
        let d = match (&self.polygon, &o.polygon) {
            (None, None) => segment_distance(self.a, self.b, o.a, o.b),
            (Some(p), None) => segment_polygon_distance(o.a, o.b, p),
            (None, Some(p)) => segment_polygon_distance(self.a, self.b, p),
            // Pad against pad is a placement matter, judged elsewhere.
            (Some(p), Some(q)) => (0..p.len())
                .map(|i| segment_polygon_distance(p[i], p[(i + 1) % p.len()], q))
                .fold(f64::INFINITY, f64::min),
        };
        (d - (self.half + o.half) as f64).max(0.0)
    }

    fn shares_layer(&self, o: &Copper) -> bool {
        self.layers.iter().any(|l| o.layers.contains(l))
    }
}

fn segment<'a>(
    net: &'a str,
    layers: Vec<u16>,
    a: Point,
    b: Point,
    half: Nm,
    new: bool,
) -> Copper<'a> {
    Copper {
        net: Some(net),
        layers,
        polygon: None,
        a,
        b,
        half,
        new,
        bounds: Rect::bounding(&[a, b]).expect("2 points").inflate(half),
    }
}

fn find(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

pub fn routing_violations(d: &Design, s: &Solution) -> Vec<Violation> {
    let mut out = Vec::new();
    // Nothing routed and no claim of success: there is nothing to check.
    if s.routes.is_empty() && s.status != Status::Complete {
        return out;
    }
    let c = &d.constraints;
    let all_layers: Vec<u16> = d.board.layers.iter().map(|l| l.id).collect();
    let placed: HashMap<&str, Pose> = s
        .placements
        .iter()
        .map(|p| (p.footprint.as_str(), Pose::of_placement(p)))
        .collect();
    let removed: HashSet<&str> = s.removed_copper.iter().map(String::as_str).collect();
    let kept = |id: &Option<String>| id.as_deref().is_none_or(|i| !removed.contains(i));

    let mut items: Vec<Copper> = Vec::new();
    let mut pad_count: HashMap<&str, usize> = HashMap::new();
    for f in &d.footprints {
        let pose = placed
            .get(f.id.as_str())
            .copied()
            .unwrap_or(Pose::of_footprint(f));
        let shape = PlacedShape::new(f, &pose);
        for (pad, p) in f.pads.iter().zip(shape.pads) {
            if let Some(n) = &pad.net {
                *pad_count.entry(n.as_str()).or_default() += 1;
            }
            items.push(Copper {
                net: pad.net.as_deref(),
                layers: p.layers,
                polygon: Some(p.outline),
                a: p.rect.min,
                b: p.rect.max,
                half: 0,
                new: false,
                bounds: p.rect,
            });
        }
    }
    let pads = items.len();
    for t in d.existing_copper.tracks.iter().filter(|t| kept(&t.id)) {
        items.push(segment(
            &t.net,
            vec![t.layer],
            t.start,
            t.end,
            t.width / 2,
            false,
        ));
    }
    for v in d.existing_copper.vias.iter().filter(|v| kept(&v.id)) {
        items.push(segment(
            &v.net,
            all_layers.clone(),
            v.position,
            v.position,
            v.diameter / 2,
            false,
        ));
    }
    let mut v = |code, message: String| out.push(Violation { code, message });
    let by_id: HashMap<&str, &Net> = d.nets.iter().map(|n| (n.id.as_str(), n)).collect();
    let demanded = |net: Option<&str>| {
        net.and_then(|n| by_id.get(n))
            .map_or(c.min_clearance, |n| d.net_clearance(n))
    };
    for r in &s.routes {
        let rules = by_id.get(r.net.as_str());
        let width = rules.map_or(c.min_track_width, |n| d.net_width(n));
        let via_size = rules.map_or((c.via_diameter, c.via_drill), |n| d.net_via(n));
        for t in &r.tracks {
            // A stub inside a pad of its own net may be narrower (a neck-down at the pad).
            let in_pad = t.width >= c.min_track_width
                && items[..pads].iter().any(|p| {
                    p.net == Some(r.net.as_str())
                        && p.polygon.as_ref().is_some_and(|o| {
                            segment_polygon_distance(t.start, t.start, o) <= TOLERANCE
                                && segment_polygon_distance(t.end, t.end, o) <= TOLERANCE
                        })
                });
            if t.width < width && !in_pad {
                v(
                    ViolationCode::TrackTooNarrow,
                    format!(
                        "net '{}': track {:.3} mm wide near ({}, {}) but its rules ask {:.3} mm",
                        r.net,
                        t.width as f64 / 1e6,
                        t.start.x,
                        t.start.y,
                        width as f64 / 1e6
                    ),
                );
            }
            items.push(segment(
                &r.net,
                vec![t.layer],
                t.start,
                t.end,
                t.width / 2,
                true,
            ));
        }
        for via in &r.vias {
            if via.diameter < via_size.0 || via.drill < via_size.1 {
                v(
                    ViolationCode::TrackTooNarrow,
                    format!("net '{}': via smaller than required", r.net),
                );
            }
            items.push(segment(
                &r.net,
                all_layers.clone(),
                via.position,
                via.position,
                via.diameter / 2,
                true,
            ));
        }
    }

    let outline = &d.board.outline;
    let widest = d.max_clearance();
    for (i, a) in items.iter().enumerate() {
        if !a.new {
            continue;
        }
        let net = a.net.expect("tracks and vias have a net");
        let edge = (0..outline.len())
            .map(|k| segment_distance(a.a, a.b, outline[k], outline[(k + 1) % outline.len()]))
            .fold(f64::INFINITY, f64::min);
        if point_in_polygon(a.a, outline) == Containment::Outside
            || edge - (a.half as f64) < c.edge_clearance as f64 - TOLERANCE
        {
            v(
                ViolationCode::EdgeClearance,
                format!("net '{net}': copper too close to the board edge"),
            );
        }
        for k in &d.board.keepouts {
            if k.no_tracks
                && a.layers.iter().any(|&l| k.covers_layer(l))
                && segment_polygon_distance(a.a, a.b, &k.polygon) < a.half as f64
            {
                v(
                    ViolationCode::InKeepout,
                    format!("net '{net}': copper inside a no-tracks keep-out"),
                );
            }
        }
        let area = a.bounds.inflate(widest);
        for (j, b) in items.iter().enumerate() {
            // Each new-new pair once.
            if j == i || (b.new && j < i) || b.net == Some(net) {
                continue;
            }
            let clearance = demanded(a.net).max(demanded(b.net)) as f64 - TOLERANCE;
            if area.intersects(&b.bounds) && a.shares_layer(b) && a.distance(b) < clearance {
                v(
                    ViolationCode::Clearance,
                    format!(
                        "net '{net}' is too close to {} near ({}, {})",
                        b.net.unwrap_or("an unconnected pad"),
                        a.a.x,
                        a.a.y
                    ),
                );
            }
        }
    }

    // Connectivity of every net that is not declared unrouted.
    let unrouted: HashSet<&str> = s.unrouted.iter().map(|u| u.net.as_str()).collect();
    let mut by_net: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, item) in items.iter().enumerate() {
        if let Some(n) = item.net {
            by_net.entry(n).or_default().push(i);
        }
    }
    // A single-sided board only conducts on its copper layer.
    let conducting: Vec<u16> = match d.board.mode {
        BoardMode::SingleSided { copper_layer, .. } => vec![copper_layer],
        _ => all_layers.clone(),
    };
    for n in &d.nets {
        let id = n.id.as_str();
        if unrouted.contains(id) || pad_count.get(id).copied().unwrap_or(0) < 2 {
            continue;
        }
        let members = &by_net[id];
        let mut parent: Vec<usize> = (0..members.len()).collect();
        for x in 0..members.len() {
            for y in x + 1..members.len() {
                let (a, b) = (&items[members[x]], &items[members[y]]);
                let common = a
                    .layers
                    .iter()
                    .any(|l| b.layers.contains(l) && conducting.contains(l));
                // Pads do not connect each other just by being close.
                if (members[x] < pads && members[y] < pads) || !common {
                    continue;
                }
                let touching = a.bounds.inflate(1).intersects(&b.bounds)
                    && (a.distance(b) <= TOLERANCE
                        || (a.polygon.is_none()
                            && b.polygon.is_none()
                            && segments_intersect(a.a, a.b, b.a, b.b)));
                if touching {
                    let (p, q) = (find(&mut parent, x), find(&mut parent, y));
                    parent[p] = q;
                }
            }
        }
        let roots: HashSet<usize> = (0..members.len())
            .filter(|&x| members[x] < pads)
            .map(|x| find(&mut parent, x))
            .collect();
        if roots.len() > 1 {
            v(
                ViolationCode::NetNotConnected,
                format!(
                    "net '{id}' is not listed as unrouted but is in {} pieces",
                    roots.len()
                ),
            );
        }
    }
    out
}
