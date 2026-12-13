//! The joint loop: try several placements, route each, and let routing trouble widen the space
//! around the parts involved. The best candidate is chosen lexicographically: fewest open
//! connections first, then copper length (a via counts as some length). Wirelength estimates
//! never outrank a routing result.
//!
//! Candidates run in parallel, each with its own seed, and are compared in a fixed order, so the
//! result does not depend on the number of threads.

use crate::place::{Control, Layout, Plan, anneal};
use crate::route::{RoutingResult, route};
use crate::world::{State, World};
use crate::{EngineError, Progress};
use pcb_geom::Nm;
use pcb_model::geometry::Pose;
use pcb_model::{Design, Placement};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Instant;

/// Improvement rounds after the first.
const MAX_FEEDBACK_ROUNDS: u32 = 5;
/// Stop after this many rounds without a better candidate.
const PATIENCE: u32 = 2;
/// Copper length one via is worth when comparing complete results.
const VIA_LENGTH: Nm = 3_000_000;
/// Routing space levels of the first round, in units of (track + clearance).
const LEVELS: [i64; 4] = [0, 1, 2, 4];
const MAX_THREADS: usize = 8;

pub struct Candidate {
    pub state: Vec<State>,
    pub halo: Vec<Nm>,
    pub moves: u64,
    pub seed: u64,
    pub heat: f64,
}

pub struct Evaluated {
    pub state: Vec<State>,
    pub halo: Vec<Nm>,
    pub routing: Option<RoutingResult>,
}

impl Evaluated {
    fn score(&self) -> (usize, Nm) {
        self.routing.as_ref().map_or((0, 0), |r| {
            (r.missing, r.length + r.vias as Nm * VIA_LENGTH)
        })
    }
}

pub struct Context<'a, 'd> {
    pub design: &'d Design,
    pub world: &'a World<'d>,
    pub routing: bool,
    pub threads: usize,
    pub cancel: &'a AtomicBool,
    /// Annealing stops here (keeping its best)...
    pub place_deadline: Option<Instant>,
    /// ... and routing and further rounds here.
    pub deadline: Option<Instant>,
}

pub fn placements(world: &World, design: &Design, state: &[State]) -> Vec<Placement> {
    design
        .footprints
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let s = state[i];
            Placement {
                footprint: f.id.clone(),
                position: s.position,
                rotation_mdeg: if s.variant == 0 {
                    f.rotation_mdeg
                } else {
                    world.parts[i].variants[s.variant].rotation_mdeg
                },
                side: f.side,
            }
        })
        .collect()
}

impl Context<'_, '_> {
    fn evaluate(&self, c: &Candidate, report: &dyn Fn(&str, f64)) -> Option<Evaluated> {
        let cancelled = || self.cancel.load(Ordering::Relaxed);
        let past = |d: Option<Instant>| d.is_some_and(|d| Instant::now() >= d);
        let mut last = -1.0f64;
        let mut hook = |stage: &str, deadline: Option<Instant>, fraction: f64| {
            if cancelled() {
                return Control::Abort;
            }
            if past(deadline) {
                return Control::Finish;
            }
            if (fraction - last).abs() >= 0.1 {
                last = fraction;
                report(stage, fraction);
            }
            Control::Continue
        };
        let state = if c.moves == 0 {
            c.state.clone()
        } else {
            let plan = Plan {
                seed: c.seed,
                moves: c.moves,
                halo: &c.halo,
                heat: c.heat,
            };
            let layout = Layout::at(self.world, c.state.clone());
            anneal(self.world, layout, &plan, &mut |f| {
                hook("place", self.place_deadline, f)
            })
            .ok()?
            .state
        };
        let routing = if self.routing {
            let poses: Vec<Pose> = placements(self.world, self.design, &state)
                .iter()
                .map(Pose::of_placement)
                .collect();
            Some(
                route(self.design, &poses, &mut |f| {
                    hook("route", self.deadline, f)
                })
                .ok()?,
            )
        } else {
            None
        };
        Some(Evaluated {
            state,
            halo: c.halo.clone(),
            routing,
        })
    }

    /// Evaluate all candidates; progress is delivered on the calling thread.
    fn evaluate_all(
        &self,
        candidates: &[Candidate],
        on_progress: &mut dyn FnMut(Progress),
    ) -> Result<Vec<Evaluated>, EngineError> {
        let next = AtomicUsize::new(0);
        let results: Vec<Mutex<Option<Evaluated>>> =
            candidates.iter().map(|_| Mutex::new(None)).collect();
        let (tx, rx) = mpsc::channel::<Progress>();
        std::thread::scope(|scope| {
            for _ in 0..self.threads.min(candidates.len()) {
                let tx = tx.clone();
                let (next, results) = (&next, &results);
                scope.spawn(move || {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(c) = candidates.get(i) else { break };
                        let report = |stage: &str, fraction: f64| {
                            let _ = tx.send(Progress {
                                stage: stage.into(),
                                fraction: Some(fraction),
                                message: format!("candidate {} of {}", i + 1, candidates.len()),
                            });
                        };
                        let done = self.evaluate(c, &report);
                        *results[i].lock().expect("no panics while held") = done;
                    }
                });
            }
            drop(tx);
            for p in rx {
                on_progress(p);
            }
        });
        if self.cancel.load(Ordering::Relaxed) {
            return Err(EngineError::Cancelled);
        }
        Ok(results
            .into_iter()
            .filter_map(|r| r.into_inner().expect("workers have finished"))
            .collect())
    }
}

/// Extra space to ask for around parts, bigger for parts with more connections.
fn halo(world: &World, design: &Design, level: i64) -> Vec<Nm> {
    let default = design
        .constraints
        .track_width
        .unwrap_or(0)
        .max(design.constraints.min_track_width);
    let widths: std::collections::HashMap<&str, Nm> = design
        .nets
        .iter()
        .map(|n| (n.id.as_str(), design.net_width(n)))
        .collect();
    design
        .footprints
        .iter()
        .zip(&world.parts)
        .map(|(f, part)| {
            if part.fixed.is_some() && f.pads.iter().all(|p| p.net.is_none()) {
                return 0;
            }
            let pins = f.pads.iter().filter(|p| p.net.is_some()).count();
            // Wide nets need wide channels.
            let widest = f
                .pads
                .iter()
                .filter_map(|p| widths.get(p.net.as_deref()?).copied())
                .fold(default, Nm::max);
            let unit = widest + world.clearance;
            let size = (pins as f64).sqrt() / 2.0;
            (level as f64 * unit as f64 * size) as Nm
        })
        .collect()
}

pub struct Outcome {
    pub best: Evaluated,
    pub rounds: u32,
    pub candidates: usize,
}

/// Place (from the legal layout `start`) and route, iterating while connections are missing.
/// `original` is the layout as the user has it; `moves == 0` keeps `start` as it is.
pub fn optimize_jointly(
    ctx: &Context,
    original: &[State],
    start: &[State],
    seed: u64,
    moves: u64,
    on_progress: &mut dyn FnMut(Progress),
) -> Result<Outcome, EngineError> {
    let (world, design) = (ctx.world, ctx.design);
    let candidate = |level: i64, moves: u64, k: u64| Candidate {
        state: start.to_vec(),
        halo: halo(world, design, level),
        moves,
        seed: seed.wrapping_add(k.wrapping_mul(0x9E37_79B9)),
        heat: 1.0,
    };
    let mut first: Vec<Candidate> = if moves == 0 || !ctx.routing {
        vec![candidate(0, moves, 0)]
    } else {
        std::iter::once(candidate(0, 0, 0))
            .chain(
                LEVELS
                    .iter()
                    .enumerate()
                    .map(|(k, &level)| candidate(level, moves, k as u64)),
            )
            .collect()
    };
    // The user's own layout competes too, even where our placement rules would object to it:
    // optimizing must not route worse than leaving the parts alone.
    if ctx.routing && original != start {
        first.insert(
            0,
            Candidate {
                state: original.to_vec(),
                ..candidate(0, 0, 0)
            },
        );
    }

    let started = Instant::now();
    let mut count = first.len();
    let mut best: Option<Evaluated> = None;
    let keep = |best: &mut Option<Evaluated>, round: Vec<Evaluated>| {
        let mut improved = false;
        for e in round {
            if best.as_ref().is_none_or(|b| e.score() < b.score()) {
                // Only fewer open connections count as progress worth another round.
                improved |= best.as_ref().is_none_or(|b| e.score().0 < b.score().0);
                *best = Some(e);
            }
        }
        improved
    };
    keep(&mut best, ctx.evaluate_all(&first, on_progress)?);
    let round_time = started.elapsed();

    let mut rounds = 1;
    let mut stale = 0;
    while ctx.routing && moves > 0 && rounds <= MAX_FEEDBACK_ROUNDS && stale < PATIENCE {
        let current = best.as_ref().ok_or(EngineError::Cancelled)?;
        let Some(routing) = &current.routing else {
            break;
        };
        if routing.missing == 0
            || ctx
                .deadline
                .is_some_and(|d| Instant::now() + round_time >= d)
        {
            break;
        }
        let hottest = routing.heat.iter().copied().fold(0.0f32, f32::max);
        if hottest <= 0.0 {
            break;
        }
        let unit = halo(world, design, 1);
        let next: Vec<Candidate> = (0..4u64)
            .map(|k| {
                // Widen around the trouble spots, by different amounts.
                let strength = [0.5, 1.0, 2.0, 1.0][k as usize];
                let widened: Vec<Nm> = current
                    .halo
                    .iter()
                    .zip(&unit)
                    .zip(&routing.heat)
                    .map(|((&h, &u), &hot)| {
                        h + (strength * f64::from(hot / hottest) * 2.0 * u as f64) as Nm
                    })
                    .collect();
                // Three touch up the best layout, one starts over with the new spacing.
                let fresh = k == 3;
                Candidate {
                    // The annealer needs a legal layout; the user's own may not be one.
                    state: if fresh || current.state == original {
                        start.to_vec()
                    } else {
                        current.state.clone()
                    },
                    halo: widened,
                    moves,
                    seed: seed
                        .wrapping_add(u64::from(rounds) * 1_000_003)
                        .wrapping_add(k),
                    heat: if fresh { 1.0 } else { 0.1 },
                }
            })
            .collect();
        count += next.len();
        rounds += 1;
        if keep(&mut best, ctx.evaluate_all(&next, on_progress)?) {
            stale = 0;
        } else {
            stale += 1;
        }
    }

    Ok(Outcome {
        best: best.ok_or(EngineError::Cancelled)?,
        rounds,
        candidates: count,
    })
}

pub fn thread_count(requested: Option<usize>) -> usize {
    requested
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()))
        .clamp(1, MAX_THREADS)
}
