//! Grid router: octilinear A*, multi-terminal nets grown as a tree, and PathFinder negotiated
//! congestion (nets may overlap at first; overlaps get progressively more expensive).
//!
//! Clearance is guaranteed by construction. Every obstacle is inflated by the required distance
//! plus the "sag" of a grid step: if both ends of a step are at least `sqrt(r^2 + (s/2)^2)` from
//! a point, the whole step of length `s` is at least `r` from it.

use pcb_geom::{
    Containment, Nm, Point, Rect, point_in_polygon, point_segment_distance,
    segment_polygon_distance,
};
use pcb_model::geometry::{PlacedShape, Pose};
use pcb_model::{BoardMode, Design, Route, Track, Unrouted, Via};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, VecDeque};

/// Static owner of a node: nobody has claimed it.
const FREE: u32 = u32::MAX;
/// Static owner of a node: no net may use it.
const BLOCKED: u32 = u32::MAX - 1;
const NONE: u32 = u32::MAX;
/// Above this many nodes the grid is coarsened.
const MAX_NODES: i64 = 6_000_000;
/// Added to the required clearance: KiCad hands round pads over as polygons a few microns small.
const CLEARANCE_MARGIN: Nm = 10_000;
const MAX_PASSES: u32 = 80;
/// Give up negotiating after this many passes without fewer conflicts.
const PATIENCE: u32 = 25;
const ORTHO: f32 = 10.0;
const DIAG: f32 = 14.142;
const BEND: f32 = 2.0;
/// Penalty for entering another net's space during repair.
const REPAIR_PRESENT: f32 = 60.0;
/// Repair attempts allowed per net on the board.
const REPAIR_PER_NET: usize = 40;
/// ... and the repair stops after this many per net without progress.
const REPAIR_STALE_PER_NET: usize = 5;
/// A via costs as much as this length of track.
const VIA_LENGTH: Nm = 3_000_000;
/// KiCad's default hole-to-copper clearance.
const HOLE_CLEARANCE: Nm = 250_000;
const DIRS: [(i32, i32); 8] = [
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
    (-1, -1),
    (0, -1),
    (1, -1),
];

#[derive(Debug, Clone, Copy)]
struct Grid {
    origin: Point,
    pitch: Nm,
    nx: i32,
    ny: i32,
    layers: usize,
}

impl Grid {
    fn cells(&self) -> usize {
        self.nx as usize * self.ny as usize
    }
    fn nodes(&self) -> usize {
        self.cells() * self.layers
    }
    fn node(&self, layer: usize, x: i32, y: i32) -> u32 {
        (layer * self.cells() + y as usize * self.nx as usize + x as usize) as u32
    }
    fn split(&self, node: u32) -> (usize, i32, i32) {
        let n = node as usize;
        let cell = n % self.cells();
        (
            n / self.cells(),
            (cell % self.nx as usize) as i32,
            (cell / self.nx as usize) as i32,
        )
    }
    fn cell_of(&self, node: u32) -> usize {
        node as usize % self.cells()
    }
    fn point(&self, x: i32, y: i32) -> Point {
        Point::new(
            self.origin.x + Nm::from(x) * self.pitch,
            self.origin.y + Nm::from(y) * self.pitch,
        )
    }
    fn contains(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && x < self.nx && y < self.ny
    }
    /// Call `f(x, y, point)` for every node inside `r`.
    fn each_in(&self, r: &Rect, mut f: impl FnMut(i32, i32, Point)) {
        let lo = |v: Nm, o: Nm| (v - o).div_euclid(self.pitch).max(0) as i32;
        let hi = |v: Nm, o: Nm, n: i32| (v - o).div_euclid(self.pitch).min(Nm::from(n) - 1) as i32;
        for y in lo(r.min.y, self.origin.y)..=hi(r.max.y, self.origin.y, self.ny) {
            for x in lo(r.min.x, self.origin.x)..=hi(r.max.x, self.origin.x, self.nx) {
                f(x, y, self.point(x, y));
            }
        }
    }
    /// Offsets of the nodes closer than `r` to a node.
    fn disk(&self, r: f64) -> Vec<(i32, i32)> {
        let reach = (r / self.pitch as f64).ceil() as i32;
        let mut out = Vec::new();
        for dy in -reach..=reach {
            for dx in -reach..=reach {
                if (f64::from(dx).hypot(f64::from(dy))) * (self.pitch as f64) < r {
                    out.push((dx, dy));
                }
            }
        }
        out
    }
    /// Distance a node must keep so that a whole step keeps `r` (see the module docs).
    fn with_sag(&self, r: Nm) -> f64 {
        let half_step = self.pitch as f64 * std::f64::consts::SQRT_2 / 2.0;
        (r as f64).hypot(half_step)
    }
}

/// Everything on the board that routing must respect, independent of the routes themselves.
struct Static {
    /// Per node: [`FREE`], [`BLOCKED`], or the only net allowed.
    track: Vec<u32>,
    /// Per cell: a via may not be centred here.
    no_via: Vec<bool>,
}

fn claim(owner: &mut u32, net: u32) {
    if *owner == FREE {
        *owner = net;
    } else if *owner != net {
        *owner = BLOCKED;
    }
}

/// A set of pads (and locked copper) of one net that is already connected.
struct Terminal {
    nodes: Vec<u32>,
}

struct NetJob {
    /// Index into `design.nets`.
    net: usize,
    terminals: Vec<Terminal>,
    /// Terminal indices that the static geometry allows to connect, set by [`Router::partition`].
    groups: Vec<Vec<usize>>,
    /// Terminals that no grid node can reach.
    unreachable: usize,
    size: i64,
}

#[derive(Debug, Default, Clone)]
struct Routed {
    /// Each path is a chain of neighbouring nodes (a layer change is a via).
    paths: Vec<Vec<u32>>,
    /// Terminals left unconnected.
    missing: usize,
    claim_track: Vec<u32>,
    claim_via: Vec<u32>,
}

struct Disks {
    track_track: Vec<(i32, i32)>,
    track_via: Vec<(i32, i32)>,
    via_track: Vec<(i32, i32)>,
    via_via: Vec<(i32, i32)>,
}

#[derive(Clone, Copy, PartialEq)]
struct Open {
    f: f32,
    g: f32,
    node: u32,
}
impl Eq for Open {}
impl Ord for Open {
    /// Reversed, so that `BinaryHeap` pops the cheapest; ties broken by node for determinism.
    fn cmp(&self, o: &Self) -> Ordering {
        o.f.total_cmp(&self.f)
            .then_with(|| self.g.total_cmp(&o.g))
            .then_with(|| o.node.cmp(&self.node))
    }
}
impl PartialOrd for Open {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

/// Per-search scratch arrays, reset in O(1) by bumping `stamp`.
struct Scratch {
    g: Vec<f32>,
    parent: Vec<u32>,
    seen: Vec<u32>,
    target: Vec<u32>,
    target_terminal: Vec<u32>,
    stamp: u32,
    heap: BinaryHeap<Open>,
    mark: Vec<u32>,
    mark_stamp: u32,
}

struct Router {
    grid: Grid,
    fixed: Static,
    disks: Disks,
    via_cost: f32,
    vias_allowed: bool,
    /// Nets whose copper forbids a track (per node) or a via (per cell) here.
    use_track: Vec<u16>,
    use_via: Vec<u16>,
    history: Vec<f32>,
    scratch: Scratch,
}

impl Router {
    /// A* from `sources` to the nearest node of any pending terminal. Returns the path and the
    /// terminal reached. `present` is the congestion penalty; `None` forbids any overlap.
    fn search(
        &mut self,
        net: u32,
        sources: &[u32],
        pending: &[(usize, &Terminal)],
        present: Option<f32>,
    ) -> Option<(Vec<u32>, usize)> {
        let g = self.grid;
        let s = &mut self.scratch;
        s.stamp += 1;
        s.heap.clear();
        let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for &(k, t) in pending {
            for &n in &t.nodes {
                s.target[n as usize] = s.stamp;
                s.target_terminal[n as usize] = k as u32;
                let (_, x, y) = g.split(n);
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            }
        }
        // Octile distance to the box around all targets: never overestimates.
        let heuristic = move |x: i32, y: i32| {
            let dx = (x0 - x).max(x - x1).max(0) as f32;
            let dy = (y0 - y).max(y - y1).max(0) as f32;
            ORTHO * (dx.max(dy) - dx.min(dy)) + DIAG * dx.min(dy)
        };
        for &n in sources {
            // Starting here puts copper here, so congestion counts as much as anywhere else.
            let uses = self.use_track[n as usize];
            let start = match present {
                _ if uses == 0 => 0.0,
                Some(p) => ORTHO * (p * f32::from(uses) + self.history[n as usize]),
                None => continue,
            };
            let (_, x, y) = g.split(n);
            s.seen[n as usize] = s.stamp;
            s.g[n as usize] = start;
            s.parent[n as usize] = NONE;
            s.heap.push(Open {
                f: start + heuristic(x, y),
                g: start,
                node: n,
            });
        }
        while let Some(Open { g: cost, node, .. }) = s.heap.pop() {
            if cost > s.g[node as usize] {
                continue;
            }
            if s.target[node as usize] == s.stamp {
                let reached = s.target_terminal[node as usize] as usize;
                let mut path = vec![node];
                let mut at = node;
                while s.parent[at as usize] != NONE {
                    at = s.parent[at as usize];
                    path.push(at);
                }
                path.reverse();
                return Some((path, reached));
            }
            let (layer, x, y) = g.split(node);
            let parent = s.parent[node as usize];
            let came = (parent != NONE).then(|| {
                let (_, px, py) = g.split(parent);
                (x - px, y - py)
            });
            let relax = |s: &mut Scratch, to: u32, tx: i32, ty: i32, step: f32| {
                let next = cost + step;
                let i = to as usize;
                if s.seen[i] != s.stamp || next < s.g[i] {
                    s.seen[i] = s.stamp;
                    s.g[i] = next;
                    s.parent[i] = node;
                    s.heap.push(Open {
                        f: next + heuristic(tx, ty),
                        g: next,
                        node: to,
                    });
                }
            };
            let penalty = |uses: u16, history: f32| -> Option<f32> {
                match present {
                    Some(p) => Some((1.0 + history) * (1.0 + p * f32::from(uses))),
                    None => (uses == 0).then_some(1.0),
                }
            };
            for (dx, dy) in DIRS {
                let (tx, ty) = (x + dx, y + dy);
                if !g.contains(tx, ty) {
                    continue;
                }
                let to = g.node(layer, tx, ty);
                let owner = self.fixed.track[to as usize];
                if owner != FREE && owner != net {
                    continue;
                }
                let base = if dx != 0 && dy != 0 { DIAG } else { ORTHO };
                let Some(factor) = penalty(self.use_track[to as usize], self.history[to as usize])
                else {
                    continue;
                };
                let bend = match came {
                    Some(d) if d != (dx, dy) && d != (0, 0) => BEND,
                    _ => 0.0,
                };
                relax(s, to, tx, ty, base * factor + bend);
            }
            let cell = g.cell_of(node);
            if self.vias_allowed && !self.fixed.no_via[cell] {
                // A through via occupies every layer.
                let mut factor = 0.0;
                let mut ok = true;
                for l in 0..g.layers {
                    let n = g.node(l, x, y) as usize;
                    let owner = self.fixed.track[n];
                    ok &= owner == FREE || owner == net;
                }
                match penalty(self.use_via[cell], 0.0) {
                    Some(f) => factor += f,
                    None => ok = false,
                }
                if ok {
                    for l in (0..g.layers).filter(|&l| l != layer) {
                        relax(s, g.node(l, x, y), x, y, self.via_cost * factor);
                    }
                }
            }
        }
        None
    }

    /// Grow a tree from the first of `members` until nothing else can be reached. Returns the
    /// paths and the members left over.
    fn grow(
        &mut self,
        net: u32,
        job: &NetJob,
        members: &[usize],
        present: Option<f32>,
        paths: &mut Vec<Vec<u32>>,
    ) -> Vec<usize> {
        let mut tree = job.terminals[members[0]].nodes.clone();
        let mut pending: Vec<(usize, &Terminal)> = members[1..]
            .iter()
            .map(|&k| (k, &job.terminals[k]))
            .collect();
        while !pending.is_empty() {
            let Some((path, reached)) = self.search(net, &tree, &pending, present) else {
                break;
            };
            tree.extend_from_slice(&path);
            tree.extend_from_slice(&job.terminals[reached].nodes);
            pending.retain(|&(k, _)| k != reached);
            paths.push(path);
        }
        pending.into_iter().map(|(k, _)| k).collect()
    }

    /// Split a net's terminals into the sets the fixed geometry lets connect. Run once, before any
    /// route exists, so that hopeless searches are not repeated in every pass.
    fn partition(&mut self, job: &mut NetJob) {
        let mut rest: Vec<usize> = (0..job.terminals.len()).collect();
        let mut groups = Vec::new();
        while !rest.is_empty() {
            let left = self.grow(job.net as u32, job, &rest, Some(0.0), &mut Vec::new());
            groups.push(rest.iter().copied().filter(|k| !left.contains(k)).collect());
            rest = left;
        }
        job.groups = groups;
    }

    /// Connect the terminals of one net. Each group gets its own tree, and a part that other
    /// nets' copper walls off gets one too, so one stuck pad does not cost the whole net.
    fn route_net(&mut self, net: u32, job: &NetJob, present: Option<f32>) -> Routed {
        let mut out = Routed::default();
        let mut trees = 0;
        for group in &job.groups {
            let mut rest = group.clone();
            while !rest.is_empty() {
                rest = self.grow(net, job, &rest, present, &mut out.paths);
                trees += 1;
            }
        }
        out.missing = trees.max(1) - 1;
        out
    }

    /// Record (or with `add = false`, erase) the space a routed net takes from other nets.
    fn occupy(&mut self, routed: &mut Routed, add: bool) {
        let g = self.grid;
        if add {
            let (mut tracks, mut vias) = (Vec::new(), Vec::new());
            let s = &mut self.scratch;
            s.mark_stamp += 2;
            let (track_mark, via_mark) = (s.mark_stamp, s.mark_stamp + 1);
            let mut stamp_disk = |offsets: &[(i32, i32)], layer: Option<usize>, x: i32, y: i32| {
                for &(dx, dy) in offsets {
                    let (tx, ty) = (x + dx, y + dy);
                    if !g.contains(tx, ty) {
                        continue;
                    }
                    match layer {
                        Some(l) => {
                            let n = g.node(l, tx, ty);
                            if s.mark[n as usize] != track_mark {
                                s.mark[n as usize] = track_mark;
                                tracks.push(n);
                            }
                        }
                        None => {
                            let c = g.cell_of(g.node(0, tx, ty));
                            let slot = g.nodes() + c;
                            if s.mark[slot] != via_mark {
                                s.mark[slot] = via_mark;
                                vias.push(c as u32);
                            }
                        }
                    }
                }
            };
            for path in &routed.paths {
                for (i, &n) in path.iter().enumerate() {
                    let (l, x, y) = g.split(n);
                    stamp_disk(&self.disks.track_track, Some(l), x, y);
                    stamp_disk(&self.disks.track_via, None, x, y);
                    if i > 0 && g.cell_of(path[i - 1]) == g.cell_of(n) {
                        for layer in 0..g.layers {
                            stamp_disk(&self.disks.via_track, Some(layer), x, y);
                        }
                        stamp_disk(&self.disks.via_via, None, x, y);
                    }
                }
            }
            routed.claim_track = tracks;
            routed.claim_via = vias;
            for &n in &routed.claim_track {
                self.use_track[n as usize] += 1;
            }
            for &c in &routed.claim_via {
                self.use_via[c as usize] += 1;
            }
        } else {
            for &n in &routed.claim_track {
                self.use_track[n as usize] -= 1;
            }
            for &c in &routed.claim_via {
                self.use_via[c as usize] -= 1;
            }
            routed.claim_track.clear();
            routed.claim_via.clear();
        }
    }

    /// Nodes where this (occupying) net runs into somebody else's space.
    fn conflicts(&self, routed: &Routed) -> Vec<u32> {
        let g = self.grid;
        let mut out = Vec::new();
        for path in &routed.paths {
            for (i, &n) in path.iter().enumerate() {
                // A count of 1 is the net's own claim.
                let via = i > 0 && g.cell_of(path[i - 1]) == g.cell_of(n);
                if self.use_track[n as usize] > 1 || (via && self.use_via[g.cell_of(n)] > 1) {
                    out.push(n);
                }
            }
        }
        out
    }
}

/// Connections still missing over all nets (a net that is not routed misses all of them).
fn missing_total(jobs: &[NetJob], routed: &[Routed]) -> usize {
    jobs.iter()
        .zip(routed)
        .map(|(j, r)| {
            let wanted = j.terminals.len().saturating_sub(1);
            if r.paths.is_empty() {
                wanted
            } else {
                r.missing
            }
        })
        .sum()
}

impl Router {
    /// Rip-up and reroute: a net with missing connections is routed through its neighbours, and
    /// whatever it ran over is ripped up and queued. Space stays overlap-free after every step;
    /// the best state seen is the one kept.
    fn repair(
        &mut self,
        jobs: &[NetJob],
        order: &[usize],
        routed: &mut Vec<Routed>,
        control: &mut dyn FnMut(f64) -> Control,
    ) -> Result<usize, Aborted> {
        let mut queue: VecDeque<usize> = order
            .iter()
            .copied()
            .filter(|&i| {
                let wanted = jobs[i].terminals.len().saturating_sub(1);
                let fixed = jobs[i].groups.len().saturating_sub(1);
                wanted > fixed && (routed[i].paths.is_empty() || routed[i].missing > fixed)
            })
            .collect();
        let mut best = (missing_total(jobs, routed), routed.clone());
        let limit = REPAIR_PER_NET * jobs.len();
        let stale_limit = REPAIR_STALE_PER_NET * jobs.len() + 40;
        let mut steps = 0;
        let mut improved_at = 0;
        // Connections the geometry rules out can never be repaired.
        let floor: usize = jobs.iter().map(|j| j.groups.len().saturating_sub(1)).sum();
        while steps < limit && best.0 > floor && steps - improved_at < stale_limit {
            let Some(i) = queue.pop_front() else { break };
            match control(1.0) {
                Control::Continue => {}
                Control::Finish => break,
                Control::Abort => return Err(Aborted),
            }
            steps += 1;
            let mut old = std::mem::take(&mut routed[i]);
            self.occupy(&mut old, false);
            let mut new = self.route_net(jobs[i].net as u32, &jobs[i], Some(REPAIR_PRESENT));
            self.occupy(&mut new, true);
            let contested = self.conflicts(&new);
            routed[i] = new;
            if !contested.is_empty() {
                for n in contested {
                    self.history[n as usize] += 1.0;
                }
                let victims: Vec<usize> = (0..jobs.len())
                    .filter(|&j| j != i && !self.conflicts(&routed[j]).is_empty())
                    .collect();
                for j in victims {
                    let mut old = std::mem::take(&mut routed[j]);
                    self.occupy(&mut old, false);
                    queue.push_back(j);
                }
            }
            let missing = missing_total(jobs, routed);
            // A net can conflict with itself only through rounding; never keep such a state.
            if missing < best.0 && self.conflicts(&routed[i]).is_empty() {
                best = (missing, routed.clone());
                improved_at = steps;
            }
        }
        // Restore the best state and its occupancy.
        for r in routed.iter_mut() {
            self.occupy(r, false);
        }
        *routed = best.1;
        for r in routed.iter_mut() {
            r.claim_track.clear();
            r.claim_via.clear();
            self.occupy(r, true);
        }
        Ok(steps)
    }
}

pub struct RoutingResult {
    pub routes: Vec<Route>,
    pub unrouted: Vec<Unrouted>,
    /// Connections left open, over all nets.
    pub missing: usize,
    /// Total length of new tracks.
    pub length: Nm,
    pub vias: usize,
    /// Per footprint, how much routing struggled around it (0 = not at all).
    pub heat: Vec<f32>,
    pub diagnostics: Vec<String>,
}

/// Progress/cancellation hook, same meaning as in placement.
pub use crate::place::Control;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Aborted;

fn routable_layers(d: &Design) -> Vec<u16> {
    match d.board.mode {
        BoardMode::SingleSided { copper_layer, .. } => vec![copper_layer],
        _ => d.board.layers.iter().map(|l| l.id).collect(),
    }
}

/// Route every net of `design` with the footprints at `poses`. Locked copper is kept and used;
/// all other existing copper is ignored (the caller removes it).
pub fn route(
    design: &Design,
    poses: &[Pose],
    control: &mut dyn FnMut(f64) -> Control,
) -> Result<RoutingResult, Aborted> {
    let c = &design.constraints;
    let layers = routable_layers(design);
    let width = c.track_width.unwrap_or(0).max(c.min_track_width);
    let clearance = c.min_clearance + CLEARANCE_MARGIN;
    let mut diagnostics = Vec::new();

    let board = Rect::bounding(&design.board.outline).expect("validated outline");
    let mut pitch = (((width + clearance) / 2) / 25_000 * 25_000).clamp(100_000, 500_000);
    let size = |p: Nm| (board.width() / p + 1, board.height() / p + 1);
    while size(pitch).0 * size(pitch).1 * layers.len() as i64 > MAX_NODES {
        pitch += 50_000;
    }
    let (nx, ny) = size(pitch);
    let grid = Grid {
        origin: board.min,
        pitch,
        nx: nx as i32,
        ny: ny as i32,
        layers: layers.len(),
    };
    diagnostics.push(format!(
        "routing grid {:.3} mm, {} layer(s), track {:.3} mm, clearance {:.3} mm",
        pitch as f64 / 1e6,
        layers.len(),
        width as f64 / 1e6,
        clearance as f64 / 1e6
    ));
    let vias_allowed = c.allow_vias && layers.len() > 1 && c.via_diameter > 0 && c.via_drill > 0;
    let via_d = if vias_allowed { c.via_diameter } else { 0 };

    let shapes: Vec<PlacedShape> = design
        .footprints
        .iter()
        .zip(poses)
        .map(|(f, p)| PlacedShape::new(f, p))
        .collect();
    let fixed = static_map(
        design, &grid, &layers, &shapes, poses, width, via_d, clearance,
    );
    let jobs = net_jobs(design, &grid, &layers, &shapes, &fixed);

    let n = grid.nodes();
    let mut router = Router {
        grid,
        disks: Disks {
            track_track: grid.disk(grid.with_sag(width + clearance)),
            track_via: grid.disk(grid.with_sag(clearance + (via_d + width) / 2)),
            via_track: grid.disk(grid.with_sag(clearance + (via_d + width) / 2)),
            via_via: grid.disk((via_d + clearance) as f64),
        },
        fixed,
        via_cost: ORTHO * (VIA_LENGTH as f32 / pitch as f32),
        vias_allowed,
        use_track: vec![0; n],
        use_via: vec![0; grid.cells()],
        history: vec![0.0; n],
        scratch: Scratch {
            g: vec![0.0; n],
            parent: vec![NONE; n],
            seen: vec![0; n],
            target: vec![0; n],
            target_terminal: vec![0; n],
            stamp: 0,
            heap: BinaryHeap::new(),
            mark: vec![0; n + grid.cells()],
            mark_stamp: 0,
        },
    };

    let mut jobs = jobs;
    for job in &mut jobs {
        if matches!(control(0.0), Control::Abort) {
            return Err(Aborted);
        }
        router.partition(job);
    }

    // Short nets first: they have the fewest alternatives.
    let mut order: Vec<usize> = (0..jobs.len()).collect();
    order.sort_by_key(|&i| (jobs[i].size, i));
    let mut routed: Vec<Routed> = vec![Routed::default(); jobs.len()];
    let mut todo = order.clone();
    let mut present = 0.5f32;
    let mut best = usize::MAX;
    let mut stale = 0;
    let mut passes = 0;
    'negotiate: while passes < MAX_PASSES && !todo.is_empty() {
        for (k, &i) in todo.iter().enumerate() {
            let fraction =
                (f64::from(passes) + k as f64 / todo.len() as f64) / f64::from(MAX_PASSES);
            match control(fraction) {
                Control::Continue => {}
                Control::Finish => break 'negotiate,
                Control::Abort => return Err(Aborted),
            }
            let mut old = std::mem::take(&mut routed[i]);
            router.occupy(&mut old, false);
            let mut new = router.route_net(jobs[i].net as u32, &jobs[i], Some(present));
            router.occupy(&mut new, true);
            routed[i] = new;
        }
        passes += 1;
        todo.clear();
        let mut total = 0;
        for &i in &order {
            let bad = router.conflicts(&routed[i]);
            if !bad.is_empty() {
                total += bad.len();
                todo.push(i);
                for n in bad {
                    router.history[n as usize] += 0.4;
                }
            }
        }
        present = (present * 1.6).min(1_000.0);
        if total < best {
            (best, stale) = (total, 0);
        } else {
            stale += 1;
            if stale >= PATIENCE {
                break;
            }
        }
    }

    // Whatever still overlaps is ripped up, worst first, then retried without any overlap.
    let mut dropped = Vec::new();
    loop {
        let worst = order
            .iter()
            .map(|&i| (router.conflicts(&routed[i]).len(), i))
            .max_by_key(|&(n, i)| (n, i));
        let Some((count, i)) = worst else { break };
        if count == 0 {
            break;
        }
        let mut old = std::mem::take(&mut routed[i]);
        router.occupy(&mut old, false);
        dropped.push(i);
    }
    dropped.sort_by_key(|&i| (jobs[i].size, i));
    for &i in &dropped {
        if matches!(control(1.0), Control::Abort) {
            return Err(Aborted);
        }
        let mut new = router.route_net(jobs[i].net as u32, &jobs[i], None);
        router.occupy(&mut new, true);
        routed[i] = new;
    }
    let repairs = router.repair(&jobs, &order, &mut routed, control)?;
    diagnostics.push(format!(
        "routing passes: {passes}, nets ripped up at the end: {}, repair steps: {repairs}",
        dropped.len()
    ));

    let mut routes = Vec::new();
    let mut unrouted = Vec::new();
    let mut open = 0;
    // Pads of unfinished nets mark their footprints as trouble spots.
    let mut heat = vec![0.0f32; design.footprints.len()];
    for (job, r) in jobs.iter().zip(&routed) {
        let net = &design.nets[job.net].id;
        let connections = job.terminals.len() + job.unreachable;
        let missing = job.unreachable
            + if r.paths.is_empty() {
                job.terminals.len().saturating_sub(1)
            } else {
                r.missing
            };
        if missing > 0 {
            open += missing;
            for (f, h) in design.footprints.iter().zip(&mut heat) {
                *h += f
                    .pads
                    .iter()
                    .filter(|p| p.net.as_deref() == Some(net.as_str()))
                    .count() as f32;
            }
            let reason = if job.unreachable > 0 {
                format!(
                    "{missing} of {} connections missing; {} pad(s) cannot be reached with this \
                     width, clearance and grid",
                    connections - 1,
                    job.unreachable
                )
            } else {
                format!(
                    "{missing} of {} connections missing: no free path (blocked or congested)",
                    connections - 1
                )
            };
            unrouted.push(Unrouted {
                net: net.clone(),
                reason,
            });
        }
        if !r.paths.is_empty() {
            routes.push(to_route(
                &grid,
                &layers,
                net,
                &r.paths,
                width,
                c.via_diameter,
                c.via_drill,
            ));
        }
    }
    // Plus the congestion negotiated around each footprint.
    for (shape, h) in shapes.iter().zip(&mut heat) {
        let area = shape.bounds.inflate(1_500_000);
        let (mut sum, mut count) = (0.0, 0u32);
        grid.each_in(&area, |x, y, _| {
            for l in 0..grid.layers {
                sum += router.history[grid.node(l, x, y) as usize];
                count += 1;
            }
        });
        if count > 0 {
            *h += sum / count as f32;
        }
    }
    let length = routes
        .iter()
        .flat_map(|r| &r.tracks)
        .map(|t| ((t.end.x - t.start.x) as f64).hypot((t.end.y - t.start.y) as f64) as Nm)
        .sum();
    Ok(RoutingResult {
        missing: open,
        length,
        vias: routes.iter().map(|r| r.vias.len()).sum(),
        heat,
        routes,
        unrouted,
        diagnostics,
    })
}

#[allow(clippy::too_many_arguments)]
fn static_map(
    design: &Design,
    grid: &Grid,
    layers: &[u16],
    shapes: &[PlacedShape],
    poses: &[Pose],
    width: Nm,
    via_d: Nm,
    clearance: Nm,
) -> Static {
    let c = &design.constraints;
    let net_index = |id: &str| {
        design
            .nets
            .iter()
            .position(|n| n.id == id)
            .map(|i| i as u32)
    };
    let mut track = vec![FREE; grid.nodes()];
    let mut no_via = vec![false; grid.cells()];
    let half = width / 2;

    // Outline: outside, or too close to its edge.
    let outline = &design.board.outline;
    let edge_track = grid.with_sag(c.edge_clearance + half);
    let edge_via = (c.edge_clearance + via_d / 2) as f64;
    let board = Rect::bounding(outline).expect("validated outline");
    grid.each_in(&board, |x, y, p| {
        if point_in_polygon(p, outline) != Containment::Inside {
            for l in 0..grid.layers {
                track[grid.node(l, x, y) as usize] = BLOCKED;
            }
            no_via[grid.cell_of(grid.node(0, x, y))] = true;
        }
    });
    for i in 0..outline.len() {
        let (a, b) = (outline[i], outline[(i + 1) % outline.len()]);
        let reach = edge_track.max(edge_via).ceil() as Nm;
        let area = Rect::bounding(&[a, b]).expect("2 points").inflate(reach);
        grid.each_in(&area, |x, y, p| {
            let d = point_segment_distance(p, a, b);
            if d < edge_track {
                for l in 0..grid.layers {
                    track[grid.node(l, x, y) as usize] = BLOCKED;
                }
            }
            if d < edge_via {
                no_via[grid.cell_of(grid.node(0, x, y))] = true;
            }
        });
    }

    // Inflate a polygon obstacle on the given layers.
    let mut polygon = |poly: &[Point], owner: u32, on: &[usize], r_track: f64, r_via: f64| {
        let reach = r_track.max(r_via).ceil() as Nm;
        let area = Rect::bounding(poly).expect("polygon").inflate(reach);
        grid.each_in(&area, |x, y, p| {
            let d = segment_polygon_distance(p, p, poly);
            if d < r_track {
                for &l in on {
                    claim(&mut track[grid.node(l, x, y) as usize], owner);
                }
            }
            if d < r_via {
                no_via[grid.cell_of(grid.node(0, x, y))] = true;
            }
        });
    };

    let all: Vec<usize> = (0..grid.layers).collect();
    for k in &design.board.keepouts {
        if k.no_tracks && k.polygon.len() >= 3 {
            let on: Vec<usize> = (0..grid.layers)
                .filter(|&l| k.covers_layer(layers[l]))
                .collect();
            if on.is_empty() {
                continue;
            }
            polygon(
                &k.polygon,
                BLOCKED,
                &on,
                grid.with_sag(half),
                (via_d / 2) as f64,
            );
        }
    }
    for ((f, shape), pose) in design.footprints.iter().zip(shapes).zip(poses) {
        for (pad, placed) in f.pads.iter().zip(&shape.pads) {
            let owner = pad.net.as_deref().and_then(net_index).unwrap_or(BLOCKED);
            let on: Vec<usize> = (0..grid.layers)
                .filter(|&l| pad.layers.contains(&layers[l]))
                .collect();
            // Vias keep away from every pad, own net included (no via-in-pad).
            polygon(
                &placed.outline,
                owner,
                &on,
                grid.with_sag(clearance + half),
                (clearance + via_d / 2) as f64,
            );
            if let Some(drill) = pad.drill {
                let centre = pose.to_board(pad.offset);
                let hole = [centre, centre, centre];
                // A hole with no copper (NPTH) blocks every layer.
                let (holder, on) = if on.is_empty() && pad.layers.is_empty() {
                    (BLOCKED, all.clone())
                } else {
                    (owner, Vec::new())
                };
                let r = drill / 2 + HOLE_CLEARANCE;
                polygon(
                    &hole,
                    holder,
                    &on,
                    grid.with_sag(r + half),
                    (r + via_d / 2) as f64,
                );
            }
        }
    }
    let copper = &design.existing_copper;
    for t in copper.tracks.iter().filter(|t| t.locked || t.id.is_none()) {
        let owner = net_index(&t.net).unwrap_or(BLOCKED);
        let Some(l) = layers.iter().position(|&x| x == t.layer) else {
            continue;
        };
        polygon(
            &[t.start, t.end, t.start],
            owner,
            &[l],
            grid.with_sag(clearance + t.width / 2 + half),
            (clearance + t.width / 2 + via_d / 2) as f64,
        );
    }
    for v in copper.vias.iter().filter(|v| v.locked || v.id.is_none()) {
        let owner = net_index(&v.net).unwrap_or(BLOCKED);
        polygon(
            &[v.position, v.position, v.position],
            owner,
            &all,
            grid.with_sag(clearance + v.diameter / 2 + half),
            (clearance + v.diameter / 2 + via_d / 2) as f64,
        );
    }
    Static { track, no_via }
}

fn find(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

/// The terminals of every net with at least two pads.
fn net_jobs(
    design: &Design,
    grid: &Grid,
    layers: &[u16],
    shapes: &[PlacedShape],
    fixed: &Static,
) -> Vec<NetJob> {
    let mut jobs = Vec::new();
    for (ni, net) in design.nets.iter().enumerate() {
        let usable = |n: u32| {
            let o = fixed.track[n as usize];
            o == FREE || o == ni as u32
        };
        // Items: pads first, then locked tracks (as thin polygons).
        struct Item {
            outline: Vec<Point>,
            half: Nm,
            layers: Vec<u16>,
        }
        let mut items: Vec<Item> = Vec::new();
        for (f, shape) in design.footprints.iter().zip(shapes) {
            for (pad, placed) in f.pads.iter().zip(&shape.pads) {
                if pad.net.as_deref() == Some(net.id.as_str()) {
                    items.push(Item {
                        outline: placed.outline.clone(),
                        half: 0,
                        layers: pad.layers.clone(),
                    });
                }
            }
        }
        let pads = items.len();
        if pads < 2 {
            continue;
        }
        for t in &design.existing_copper.tracks {
            if (t.locked || t.id.is_none()) && t.net == net.id {
                items.push(Item {
                    outline: vec![t.start, t.end, t.start],
                    half: t.width / 2,
                    layers: vec![t.layer],
                });
            }
        }
        // Join what locked copper already connects.
        let mut parent: Vec<usize> = (0..items.len()).collect();
        for t in pads..items.len() {
            for other in 0..items.len() {
                let (a, b) = (&items[t], &items[other]);
                if other == t || !a.layers.iter().any(|l| b.layers.contains(l)) {
                    continue;
                }
                let (s, e) = (a.outline[0], a.outline[1]);
                let reach = (a.half + b.half) as f64;
                if segment_polygon_distance(s, e, &b.outline) <= reach {
                    let (x, y) = (find(&mut parent, t), find(&mut parent, other));
                    parent[x] = y;
                }
            }
        }

        let mut groups: Vec<(usize, Vec<u32>)> = Vec::new();
        let mut size_box: Vec<Point> = Vec::new();
        for (i, item) in items.iter().enumerate() {
            let root = find(&mut parent, i);
            let mut nodes = Vec::new();
            let area = Rect::bounding(&item.outline)
                .expect("outline")
                .inflate(item.half);
            grid.each_in(&area, |x, y, p| {
                if segment_polygon_distance(p, p, &item.outline) <= item.half as f64 {
                    for (l, id) in layers.iter().enumerate() {
                        let n = grid.node(l, x, y);
                        if item.layers.contains(id) && usable(n) {
                            nodes.push(n);
                        }
                    }
                }
            });
            if i < pads {
                size_box.push(area.center());
            }
            match groups.iter_mut().find(|(r, _)| *r == root) {
                Some((_, g)) => g.append(&mut nodes),
                None => groups.push((root, nodes)),
            }
        }
        // Groups made only of copper need no connection of their own.
        let has_pad: Vec<usize> = (0..pads).map(|i| find(&mut parent, i)).collect();
        groups.retain(|(r, _)| has_pad.contains(r));
        let unreachable = groups.iter().filter(|(_, n)| n.is_empty()).count();
        let terminals: Vec<Terminal> = groups
            .into_iter()
            .filter(|(_, n)| !n.is_empty())
            .map(|(_, nodes)| Terminal { nodes })
            .collect();
        let r = Rect::bounding(&size_box).expect("at least two pads");
        jobs.push(NetJob {
            net: ni,
            groups: vec![(0..terminals.len()).collect()],
            terminals,
            unreachable,
            size: r.width() + r.height(),
        });
    }
    jobs
}

/// Turn node chains into straight tracks and vias. Segments are split wherever another path of
/// the net starts or ends, so every junction is a shared endpoint.
fn to_route(
    grid: &Grid,
    layers: &[u16],
    net: &str,
    paths: &[Vec<u32>],
    width: Nm,
    via_diameter: Nm,
    via_drill: Nm,
) -> Route {
    let junctions: Vec<u32> = paths.iter().flat_map(|p| [p[0], p[p.len() - 1]]).collect();
    let mut tracks = Vec::new();
    let mut via_cells: Vec<usize> = Vec::new();
    let mut vias = Vec::new();
    for path in paths {
        let mut start = 0;
        for i in 1..path.len() {
            let (l0, x0, y0) = grid.split(path[i - 1]);
            let (l1, x1, y1) = grid.split(path[i]);
            if l0 != l1 {
                let cell = grid.cell_of(path[i]);
                if !via_cells.contains(&cell) {
                    via_cells.push(cell);
                    vias.push(Via {
                        id: None,
                        net: net.into(),
                        position: grid.point(x1, y1),
                        diameter: via_diameter,
                        drill: via_drill,
                        locked: false,
                    });
                }
                start = i;
                continue;
            }
            let ends_here = i + 1 == path.len() || junctions.contains(&path[i]) || {
                let (l2, x2, y2) = grid.split(path[i + 1]);
                l2 != l1 || (x2 - x1, y2 - y1) != (x1 - x0, y1 - y0)
            };
            if ends_here {
                let (_, sx, sy) = grid.split(path[start]);
                tracks.push(Track {
                    id: None,
                    net: net.into(),
                    layer: layers[l1],
                    start: grid.point(sx, sy),
                    end: grid.point(x1, y1),
                    width,
                    locked: false,
                });
                start = i;
            }
        }
    }
    Route {
        net: net.into(),
        tracks,
        vias,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A free 20 x 5 single-layer grid with no routes yet.
    fn open_router() -> Router {
        let grid = Grid {
            origin: Point::new(0, 0),
            pitch: 100_000,
            nx: 20,
            ny: 5,
            layers: 1,
        };
        let n = grid.nodes();
        Router {
            grid,
            fixed: Static {
                track: vec![FREE; n],
                no_via: vec![false; n],
            },
            disks: Disks {
                track_track: grid.disk(150_000.0),
                track_via: Vec::new(),
                via_track: Vec::new(),
                via_via: Vec::new(),
            },
            via_cost: 100.0,
            vias_allowed: false,
            use_track: vec![0; n],
            use_via: vec![0; n],
            history: vec![0.0; n],
            scratch: Scratch {
                g: vec![0.0; n],
                parent: vec![NONE; n],
                seen: vec![0; n],
                target: vec![0; n],
                target_terminal: vec![0; n],
                stamp: 0,
                heap: BinaryHeap::new(),
                mark: vec![0; 2 * n],
                mark_stamp: 0,
            },
        }
    }

    /// Regression: a path may not even *start* in space another net has taken.
    #[test]
    fn starting_nodes_obey_congestion() {
        let mut r = open_router();
        let near = r.grid.node(0, 5, 2);
        let far = r.grid.node(0, 0, 2);
        let target = Terminal {
            nodes: vec![r.grid.node(0, 15, 2)],
        };
        let pending = [(1, &target)];
        r.use_track[near as usize] = 1;
        let (path, _) = r.search(0, &[far, near], &pending, None).unwrap();
        assert_eq!(path[0], far, "overlap is forbidden here");
        assert!(!path.contains(&near));
        assert!(r.search(0, &[near], &pending, None).is_none());
        // With negotiation the taken node is allowed, but it has a price.
        let (path, _) = r.search(0, &[far, near], &pending, Some(1_000.0)).unwrap();
        assert_eq!(path[0], far);
    }
}
