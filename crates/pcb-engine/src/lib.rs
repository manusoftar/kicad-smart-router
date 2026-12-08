//! Optimization engine: placement (legalize + anneal), then grid routing of the result.
//!
//! The two stages are sequential: routing failures do not yet feed back into placement.
//! Routing replaces all unlocked copper; locked copper is never touched.

mod place;
mod rng;
mod route;
mod world;

use pcb_model::geometry::Pose;
use pcb_model::{
    Config, Design, DesignError, Placement, Solution, Status, Unrouted, finalize, validate_design,
};
use place::{Control, Unplaceable, anneal, default_moves, legalize_or_keep};
use route::route;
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

    let state = if !config.placement {
        original.clone()
    } else {
        progress("legalize", Some(0.0), "making the layout legal".into());
        match legalize_or_keep(&mut world) {
            Err(Unplaceable(i)) => {
                diagnostics.push(format!(
                    "no legal position found for {}: layout left unchanged",
                    design.footprints[i].reference
                ));
                original.clone()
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
                if cancelled() {
                    return Err(EngineError::Cancelled);
                }
                let movable = world.parts.iter().filter(|p| p.fixed.is_none()).count();
                let moves = config
                    .budget
                    .max_iterations
                    .unwrap_or_else(|| default_moves(movable));
                let mut last_report = -1.0f64;
                let outcome = anneal(&world, layout, config.seed, moves, &mut |fraction| {
                    if cancelled() {
                        return Control::Abort;
                    }
                    if place_deadline.is_some_and(|d| Instant::now() >= d) {
                        return Control::Finish;
                    }
                    if fraction - last_report >= 0.05 {
                        last_report = fraction;
                        progress("place", Some(fraction), "optimizing placement".into());
                    }
                    Control::Continue
                })
                .map_err(|_| EngineError::Cancelled)?;
                diagnostics.push(format!("annealing moves tried: {}", outcome.moves_tried));
                outcome.state
            }
        }
    };

    let placements: Vec<Placement> = design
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
        .collect();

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

    let (routes, unrouted) = if config.routing {
        let poses: Vec<Pose> = placements.iter().map(Pose::of_placement).collect();
        let mut last_report = -1.0f64;
        let result = route(design, &poses, &mut |fraction| {
            if cancelled() {
                return Control::Abort;
            }
            if deadline.is_some_and(|d| Instant::now() >= d) {
                return Control::Finish;
            }
            if fraction - last_report >= 0.05 {
                last_report = fraction;
                progress("route", Some(fraction), "routing".into());
            }
            Control::Continue
        })
        .map_err(|_| EngineError::Cancelled)?;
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

    progress("done", Some(1.0), "finished".into());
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
