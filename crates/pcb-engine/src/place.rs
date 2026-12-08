//! Placement: make the starting layout legal, then shorten wirelength by simulated annealing.
//!
//! Legality is a hard constraint throughout: an illegal move is never accepted, so there is no
//! penalty weight to tune and every intermediate state is valid. The cost is total HPWL only.
//! (Spike 3 found RUDY ranks placements worse than plain HPWL, so it is not used here.)

use crate::rng::Rng;
use crate::world::{Fixed, Occupancy, State, World};
use pcb_geom::{Containment, Nm, Point, Rect, point_in_polygon};

/// Moved footprints land on this grid.
const GRID: Nm = 100_000;
/// Default annealing moves per movable part when no iteration budget is given.
const MOVES_PER_PART: u64 = 4_000;
const MIN_MOVES: u64 = 20_000;
const MAX_DEFAULT_MOVES: u64 = 4_000_000;
/// Control and progress are checked this often.
const CHECK_EVERY: u64 = 1_024;

fn snap(v: Nm) -> Nm {
    (v + GRID / 2).div_euclid(GRID) * GRID
}

fn snap_point(p: Point) -> Point {
    Point::new(snap(p.x), snap(p.y))
}

pub struct Layout {
    pub state: Vec<State>,
    pub occupancy: Occupancy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unplaceable(pub usize);

/// [`legalize`], but a part that was on the board and fits nowhere else stays exactly where the
/// designer put it (and is marked fixed) instead of failing the whole layout.
pub fn legalize_or_keep(world: &mut World) -> Result<(Layout, Vec<usize>), Unplaceable> {
    loop {
        match legalize(world) {
            Err(Unplaceable(i))
                if point_in_polygon(world.parts[i].origin, &world.design.board.outline)
                    != Containment::Outside =>
            {
                // Each retry fixes one more part, so this terminates.
                world.parts[i].fixed = Some(Fixed::Crowded);
            }
            other => return other,
        }
    }
}

/// Keep every part that is already legal where it is; move the others to the legal spot closest
/// to what they connect to. Fails with the first part that fits nowhere.
fn legalize(world: &World) -> Result<(Layout, Vec<usize>), Unplaceable> {
    let n = world.parts.len();
    let clearance = world.design.constraints.min_clearance;
    let mut state: Vec<State> = (0..n).map(|i| world.initial_state(i)).collect();
    let mut occupancy = Occupancy::new(world);
    let mut placed = vec![false; n];

    // Fixed parts are facts of life, conflicting or not.
    for i in 0..n {
        if world.parts[i].fixed.is_some() {
            occupancy.insert(i, world.shape(i, state[i]));
            placed[i] = true;
        }
    }
    // Then movable parts that are fine as they are, big ones first so that when two overlap it
    // is the smaller one that has to move.
    let mut order: Vec<usize> = (0..n).filter(|&i| !placed[i]).collect();
    order.sort_by_key(|&i| {
        let r = world.parts[i].variants[0].shape.bounds;
        (
            std::cmp::Reverse(i128::from(r.width()) * i128::from(r.height())),
            i,
        )
    });
    let mut pending = Vec::new();
    for i in order {
        let shape = world.shape(i, state[i]);
        if world.legal_alone(i, &shape) && !occupancy.conflicts(&shape, i, clearance) {
            occupancy.insert(i, shape);
            placed[i] = true;
        } else {
            pending.push(i);
        }
    }

    let relocated = pending.clone();
    while !pending.is_empty() {
        // Most-connected to what is already down goes next.
        let (k, _) = pending
            .iter()
            .enumerate()
            .max_by_key(|&(k, &i)| {
                let links = world.parts[i]
                    .nets
                    .iter()
                    .filter(|&&net| world.nets[net].iter().any(|&(p, _)| placed[p]))
                    .count();
                (links, std::cmp::Reverse(k))
            })
            .expect("pending is not empty");
        let i = pending.remove(k);
        let target = target_of(world, &state, &placed, i);
        let best = nearest_legal(world, &occupancy, i, target).ok_or(Unplaceable(i))?;
        state[i] = best;
        occupancy.insert(i, world.shape(i, best));
        placed[i] = true;
    }
    Ok((Layout { state, occupancy }, relocated))
}

/// Average position of the already-placed pins this part connects to.
fn target_of(world: &World, state: &[State], placed: &[bool], i: usize) -> Point {
    let (mut x, mut y, mut count) = (0i128, 0i128, 0i128);
    for &net in &world.parts[i].nets {
        for &(part, pad) in &world.nets[net] {
            if part != i && placed[part] {
                let p = world.pin(state, part, pad);
                x += i128::from(p.x);
                y += i128::from(p.y);
                count += 1;
            }
        }
    }
    if count == 0 {
        return world.board.center();
    }
    Point::new((x / count) as Nm, (y / count) as Nm)
}

/// Search square rings of increasing radius around `target`. Within the first ring that has any
/// legal spot, pick the one (over all orientations) with the shortest wirelength.
fn nearest_legal(world: &World, occ: &Occupancy, i: usize, target: Point) -> Option<State> {
    let clearance = world.design.constraints.min_clearance;
    let b = world.board;
    let step = (b.width().max(b.height()) / 400).max(5 * GRID) / GRID * GRID;
    let centre = snap_point(target);
    let reach = (b.width().max(b.height()) / step) + 2;
    for ring in 0..=reach {
        let mut best: Option<(i128, State)> = None;
        for (dx, dy) in ring_offsets(ring) {
            let anchor = Point::new(centre.x + dx * step, centre.y + dy * step);
            if !b.contains_point(anchor) {
                continue;
            }
            for (v, variant) in world.parts[i].variants.iter().enumerate() {
                // The anchor is where the part's middle goes, whatever its origin is.
                let position = snap_point(anchor - variant.shape.bounds.center());
                let s = State {
                    position,
                    variant: v,
                };
                let shape = world.shape(i, s);
                if !world.legal_alone(i, &shape) || occ.conflicts(&shape, i, clearance) {
                    continue;
                }
                let pins = &variant.pins;
                let score: i128 = world.parts[i]
                    .nets
                    .iter()
                    .flat_map(|&net| &world.nets[net])
                    .filter(|&&(part, _)| part == i)
                    .map(|&(_, pad)| {
                        let p = position + pins[pad];
                        i128::from((p.x - target.x).abs() + (p.y - target.y).abs())
                    })
                    .sum();
                if best.is_none_or(|(b, _)| score < b) {
                    best = Some((score, s));
                }
            }
        }
        if let Some((_, s)) = best {
            return Some(s);
        }
    }
    None
}

fn ring_offsets(r: i64) -> Vec<(i64, i64)> {
    if r == 0 {
        return vec![(0, 0)];
    }
    let mut out = Vec::with_capacity(8 * r as usize);
    for k in -r..r {
        out.extend([(k, -r), (r, k), (-k, r), (-r, -k)]);
    }
    out
}

/// What the caller wants to know about a running anneal.
pub enum Control {
    Continue,
    /// Stop early and keep the best layout found (deadline).
    Finish,
    Abort,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Aborted;

struct Move {
    /// `(part, new state)`; the second entry is the other half of a swap.
    changes: [(usize, State); 2],
    len: usize,
}

struct Annealer<'w, 'd> {
    world: &'w World<'d>,
    layout: Layout,
    movable: Vec<usize>,
    net_cost: Vec<Nm>,
    cost: Nm,
    rng: Rng,
    /// Largest translation per axis, in nm.
    range: Nm,
    touched: Vec<usize>,
}

impl Annealer<'_, '_> {
    fn propose(&mut self) -> Option<Move> {
        let i = self.movable[self.rng.below(self.movable.len())];
        let s = self.layout.state[i];
        let part = &self.world.parts[i];
        let single = |s: State| Move {
            changes: [(i, s), (i, s)],
            len: 1,
        };
        match self.rng.below(10) {
            // Local shift.
            0..=4 => {
                let d = Point::new(
                    self.rng.symmetric(self.range / GRID) * GRID,
                    self.rng.symmetric(self.range / GRID) * GRID,
                );
                (d != Point::default()).then(|| {
                    single(State {
                        position: s.position + d,
                        ..s
                    })
                })
            }
            // Rotate about the part's middle, so asymmetric origins do not fling it away.
            5 | 6 => {
                let count = part.variants.len();
                if count < 2 {
                    return None;
                }
                let v = (s.variant + 1 + self.rng.below(count - 1)) % count;
                let middle = s.position + part.variants[s.variant].shape.bounds.center();
                let position = snap_point(middle - part.variants[v].shape.bounds.center());
                Some(single(State {
                    position,
                    variant: v,
                }))
            }
            // Jump next to a pin this part is connected to.
            7 => {
                if part.nets.is_empty() {
                    return None;
                }
                let net = part.nets[self.rng.below(part.nets.len())];
                let pins = &self.world.nets[net];
                let (other, pad) = pins[self.rng.below(pins.len())];
                if other == i {
                    return None;
                }
                let to = self.world.pin(&self.layout.state, other, pad);
                let r = self.world.parts[i].variants[s.variant].shape.bounds;
                let spread = r.width().max(r.height()) / GRID + 1;
                let jitter = Point::new(
                    self.rng.symmetric(spread) * GRID,
                    self.rng.symmetric(spread) * GRID,
                );
                let position = snap_point(to - r.center() + jitter);
                Some(single(State { position, ..s }))
            }
            // Swap the middles of two parts.
            _ => {
                let j = self.movable[self.rng.below(self.movable.len())];
                if i == j {
                    return None;
                }
                let t = self.layout.state[j];
                let mid = |k: usize, s: State| self.world.bounds(k, s).center();
                let (mi, mj) = (mid(i, s), mid(j, t));
                let new_i = State {
                    position: snap_point(s.position + (mj - mi)),
                    ..s
                };
                let new_j = State {
                    position: snap_point(t.position + (mi - mj)),
                    ..t
                };
                Some(Move {
                    changes: [(i, new_i), (j, new_j)],
                    len: 2,
                })
            }
        }
    }

    /// Apply `m` if it is legal and `accept(delta)` agrees. Returns the delta when applied.
    fn attempt(&mut self, m: &Move, accept: impl FnOnce(&mut Rng, Nm) -> bool) -> Option<Nm> {
        let world = self.world;
        let clearance = world.design.constraints.min_clearance;
        let changes = &m.changes[..m.len];
        let shapes: Vec<_> = changes.iter().map(|&(i, s)| world.shape(i, s)).collect();
        for (&(i, _), shape) in changes.iter().zip(&shapes) {
            if !world.legal_alone(i, shape) {
                return None;
            }
        }

        let old: Vec<(usize, State)> = changes
            .iter()
            .map(|&(i, _)| (i, self.layout.state[i]))
            .collect();
        // Cost first: it is much cheaper than the collision query and rejects most moves.
        self.touched.clear();
        for &(i, _) in changes {
            self.touched.extend_from_slice(&world.parts[i].nets);
        }
        self.touched.sort_unstable();
        self.touched.dedup();
        for &(i, s) in changes {
            self.layout.state[i] = s;
        }
        let new_costs: Vec<Nm> = self
            .touched
            .iter()
            .map(|&n| world.net_hpwl(&self.layout.state, n))
            .collect();
        let delta: Nm = self
            .touched
            .iter()
            .zip(&new_costs)
            .map(|(&n, &c)| c - self.net_cost[n])
            .sum();

        let mut ok = accept(&mut self.rng, delta);
        if ok {
            for &(i, _) in changes {
                self.layout.occupancy.remove(i);
            }
            let mut inserted = 0;
            for (&(i, _), shape) in changes.iter().zip(shapes) {
                if self.layout.occupancy.conflicts(&shape, i, clearance) {
                    ok = false;
                    break;
                }
                self.layout.occupancy.insert(i, shape);
                inserted += 1;
            }
            if !ok {
                for &(i, _) in &changes[..inserted] {
                    self.layout.occupancy.remove(i);
                }
                for &(i, s) in &old {
                    self.layout.occupancy.insert(i, world.shape(i, s));
                }
            }
        }
        if !ok {
            for &(i, s) in &old {
                self.layout.state[i] = s;
            }
            return None;
        }
        for (&n, &c) in self.touched.iter().zip(&new_costs) {
            self.net_cost[n] = c;
        }
        self.cost += delta;
        Some(delta)
    }

    /// Typical size of a cost change, from a short random walk that is allowed to go uphill.
    fn starting_temperature(&mut self) -> f64 {
        let samples = (20 * self.movable.len()).clamp(100, 2_000);
        let mut sum = 0.0;
        let mut count = 0u32;
        let saved = self.layout.state.clone();
        for _ in 0..samples {
            let Some(m) = self.propose() else { continue };
            // Probe only: record the delta and refuse the move.
            let mut seen = None;
            self.attempt(&m, |_, d| {
                seen = Some(d);
                false
            });
            if let Some(d) = seen {
                sum += (d as f64).abs();
                count += 1;
            }
        }
        debug_assert_eq!(saved, self.layout.state);
        if count == 0 {
            1.0
        } else {
            (sum / f64::from(count)).max(1.0)
        }
    }
}

pub struct Outcome {
    pub state: Vec<State>,
    pub moves_tried: u64,
}

pub fn default_moves(movable: usize) -> u64 {
    (movable as u64 * MOVES_PER_PART).clamp(MIN_MOVES, MAX_DEFAULT_MOVES)
}

/// Anneal from a legal layout and return the best state seen (never worse than the start).
/// `control` receives the fraction of the move budget used.
pub fn anneal(
    world: &World,
    layout: Layout,
    seed: u64,
    moves: u64,
    control: &mut dyn FnMut(f64) -> Control,
) -> Result<Outcome, Aborted> {
    let movable: Vec<usize> = (0..world.parts.len())
        .filter(|&i| world.parts[i].fixed.is_none())
        .collect();
    let net_cost: Vec<Nm> = (0..world.nets.len())
        .map(|n| world.net_hpwl(&layout.state, n))
        .collect();
    let cost = net_cost.iter().sum();
    let mut best_state = layout.state.clone();
    let mut best_cost = cost;
    if movable.is_empty() || world.nets.is_empty() || moves == 0 {
        return Ok(Outcome {
            state: best_state,
            moves_tried: 0,
        });
    }
    let Rect { min, max } = world.board;
    let full_range = (max.x - min.x).max(max.y - min.y);
    let mut a = Annealer {
        world,
        layout,
        movable,
        net_cost,
        cost,
        rng: Rng::new(seed),
        range: full_range / 2,
        touched: Vec::new(),
    };

    let t0 = a.starting_temperature();
    let t_end = (t0 * 1e-3).max(1.0);
    // The last tenth is pure descent.
    let hot = moves - moves / 10;
    let mut temperature = t0;
    let (mut tried, mut accepted) = (0u32, 0u32);
    let mut done = 0;
    while done < moves {
        if done % CHECK_EVERY == 0 {
            match control(done as f64 / moves as f64) {
                Control::Continue => {}
                Control::Finish => break,
                Control::Abort => return Err(Aborted),
            }
            temperature = if done < hot {
                t0 * (t_end / t0).powf(done as f64 / hot as f64)
            } else {
                0.0
            };
            // Keep the acceptance rate near 44% by widening or narrowing the shifts.
            if tried > 0 {
                let rate = f64::from(accepted) / f64::from(tried);
                let scaled = (a.range as f64 * (1.0 - 0.44 + rate)) as Nm;
                a.range = scaled.clamp(5 * GRID, full_range);
                (tried, accepted) = (0, 0);
            }
        }
        done += 1;
        let Some(m) = a.propose() else { continue };
        tried += 1;
        let t = temperature;
        let applied = a.attempt(&m, |rng, delta| {
            delta <= 0 || (t > 0.0 && rng.unit() < (-(delta as f64) / t).exp())
        });
        if applied.is_some() {
            accepted += 1;
            if a.cost < best_cost {
                best_cost = a.cost;
                best_state.clone_from(&a.layout.state);
            }
        }
    }
    Ok(Outcome {
        state: best_state,
        moves_tried: done,
    })
}
