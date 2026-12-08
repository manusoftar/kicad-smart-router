//! Optimization engine: placement (legalize + anneal), grid routing, and a joint loop in which
//! routing trouble feeds back into placement (see [`joint`]).
//!
//! Routing replaces all unlocked copper; locked copper is never touched.

mod joint;
mod place;
mod rng;
mod route;
mod world;

use joint::{Context, optimize_jointly, placements, thread_count};
use pcb_model::{
    Config, Design, DesignError, Solution, Status, Unrouted, finalize, validate_design,
};
use place::{Unplaceable, default_moves, legalize_or_keep};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use world::{Fixed, State, World};

pub const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    pub stage: String,
    pub fraction: Option<f64>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum EngineError {
    #[error("invalid design: {}", .0.iter().map(ToString::to_string).collect::<Vec<_>>().join("; "))]
    InvalidDesign(Vec<DesignError>),
    #[error("cancelled")]
    Cancelled,
}

/// Run the optimizer. `cancel` is polled between work units; `on_progress` is called from the
/// calling thread only.
pub fn optimize(
    design: &Design,
    config: &Config,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(Progress),
) -> Result<Solution, EngineError> {
    let started = Instant::now();
    let mut progress = |stage: &str, fraction: Option<f64>, message: String| {
        on_progress(Progress {
            stage: stage.into(),
            fraction,
            message,
        });
    };
    let cancelled = || cancel.load(Ordering::Relaxed);

    progress("validate", Some(0.0), "validating design".into());
    validate_design(design).map_err(EngineError::InvalidDesign)?;
    if cancelled() {
        return Err(EngineError::Cancelled);
    }

    let mut world = World::new(design);
    let mut diagnostics = Vec::new();
    for (why, text) in [
        (Fixed::Locked, "locked"),
        (Fixed::NoNets, "without any net (holes, fiducials)"),
        (Fixed::LockedCopper, "held by locked copper"),
        (Fixed::Overhang, "overhanging the board edge"),
    ] {
        let refs: Vec<&str> = world
            .parts
            .iter()
            .zip(&design.footprints)
            .filter(|(p, _)| p.fixed == Some(why))
            .map(|(_, f)| f.reference.as_str())
            .collect();
        if !refs.is_empty() {
            diagnostics.push(format!(
                "kept in place, {text}: {} ({})",
                refs.len(),
                refs.join(", ")
            ));
        }
    }

    let original: Vec<State> = (0..world.parts.len())
        .map(|i| world.initial_state(i))
        .collect();
    let before = world.total_hpwl(&original);

    // Wall-clock limits would make deterministic runs irreproducible.
    let limit = match config.budget.max_seconds {
        Some(s) if !config.deterministic => Duration::try_from_secs_f64(s.max(0.0)).ok(),
        Some(_) => {
            diagnostics.push("deterministic mode: max_seconds ignored".into());
            None
        }
        None => None,
    };
    let deadline = limit.and_then(|d| started.checked_add(d));
    // Placement gets half of the time when routing follows.
    let place_deadline = match limit {
        Some(d) if config.routing => started.checked_add(d / 2),
        _ => deadline,
    };

    // The legal layout to start from, and how many annealing moves each candidate gets.
    let (start, moves) = if !config.placement {
        (original.clone(), 0)
    } else {
        progress("legalize", Some(0.0), "making the layout legal".into());
        match legalize_or_keep(&mut world) {
            Err(Unplaceable(i)) => {
                diagnostics.push(format!(
                    "no legal position found for {}: layout left unchanged",
                    design.footprints[i].reference
                ));
                (original.clone(), 0)
            }
            Ok((layout, relocated)) => {
                let crowded: Vec<&str> = world
                    .parts
                    .iter()
                    .zip(&design.footprints)
                    .filter(|(p, _)| p.fixed == Some(Fixed::Crowded))
                    .map(|(_, f)| f.reference.as_str())
                    .collect();
                if !crowded.is_empty() {
                    diagnostics.push(format!(
                        "kept in place although it conflicts, no legal spot found: {}",
                        crowded.join(", ")
                    ));
                }
                if !relocated.is_empty() {
                    diagnostics.push(format!(
                        "{} footprint(s) were in an illegal position and had to move",
                        relocated.len()
                    ));
                }
                let movable = world.parts.iter().filter(|p| p.fixed.is_none()).count();
                let moves = config
                    .budget
                    .max_iterations
                    .unwrap_or_else(|| default_moves(movable));
                (layout.state, moves)
            }
        }
    };
    if cancelled() {
        return Err(EngineError::Cancelled);
    }

    let context = Context {
        design,
        world: &world,
        routing: config.routing,
        threads: thread_count(config.threads),
        cancel,
        place_deadline,
        deadline,
    };
    let outcome = optimize_jointly(&context, &original, &start, config.seed, moves, on_progress)?;
    if outcome.candidates > 1 {
        diagnostics.push(format!(
            "joint optimization: {} candidate(s) in {} round(s)",
            outcome.candidates, outcome.rounds
        ));
    }
    let state = outcome.best.state;
    if config.placement && config.routing && state == original {
        diagnostics.push("footprints were not moved: the current layout routed best".into());
    }

    let placements = placements(&world, design, &state);

    let moved = state != original;
    let has_nets = !world.nets.is_empty();
    let rip_up = moved || (config.routing && has_nets);
    let removed_copper: Vec<String> = if rip_up {
        let c = &design.existing_copper;
        c.tracks
            .iter()
            .filter(|t| !t.locked)
            .filter_map(|t| t.id.clone())
            .chain(
                c.vias
                    .iter()
                    .filter(|v| !v.locked)
                    .filter_map(|v| v.id.clone()),
            )
            .collect()
    } else {
        vec![]
    };
    if !removed_copper.is_empty() {
        diagnostics.push(format!(
            "{} unlocked track/via item(s) will be removed{}",
            removed_copper.len(),
            if config.routing {
                " and replaced by the new routing"
            } else {
                " and NOT re-routed"
            }
        ));
    }
    diagnostics.push(format!(
        "wirelength estimate (HPWL): {:.1} mm -> {:.1} mm",
        before as f64 / 1e6,
        world.total_hpwl(&state) as f64 / 1e6
    ));

    let (routes, unrouted) = if let Some(result) = outcome.best.routing {
        diagnostics.extend(result.diagnostics);
        (result.routes, result.unrouted)
    } else {
        let unrouted = world
            .net_ids
            .iter()
            .map(|n| Unrouted {
                net: n.clone(),
                reason: "routing was not requested".into(),
            })
            .collect();
        (Vec::new(), unrouted)
    };

    on_progress(Progress {
        stage: "done".into(),
        fraction: Some(1.0),
        message: "finished".into(),
    });
    let solution = Solution {
        status: if unrouted.is_empty() {
            Status::Complete
        } else {
            Status::Incomplete
        },
        placements,
        routes,
        unrouted,
        removed_copper,
        diagnostics,
        engine_version: ENGINE_VERSION.into(),
        seed: config.seed,
    };
    Ok(finalize(design, solution))
}

#[cfg(test)]
mod tests;
