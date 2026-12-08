//! Optimization engine.
//!
//! Phase 4 status: **placement only**. Footprints are made legal and then moved to shorten
//! wirelength (HPWL). There is no router yet, so every net that needs copper is listed as unrouted
//! and the result is never `Complete` when such nets exist. When footprints move, all unlocked
//! copper is listed for removal (it would be stale); locked copper is never touched.

mod place;
mod rng;
mod world;

use pcb_model::{
    Config, Design, DesignError, Placement, Solution, Status, Unrouted, finalize, validate_design,
};
use place::{Control, Unplaceable, anneal, default_moves, legalize_or_keep};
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
    let mut diagnostics = vec!["placement only: routing is not implemented yet".to_string()];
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

    progress("legalize", Some(0.0), "making the layout legal".into());
    let state = match legalize_or_keep(&mut world) {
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
            // Wall-clock limits would make deterministic runs irreproducible.
            let deadline = match config.budget.max_seconds {
                Some(s) if !config.deterministic => Duration::try_from_secs_f64(s.max(0.0))
                    .ok()
                    .and_then(|d| started.checked_add(d)),
                Some(_) => {
                    diagnostics.push("deterministic mode: max_seconds ignored".into());
                    None
                }
                None => None,
            };
            let mut last_report = -1.0f64;
            let outcome = anneal(&world, layout, config.seed, moves, &mut |fraction| {
                if cancelled() {
                    return Control::Abort;
                }
                if deadline.is_some_and(|d| Instant::now() >= d) {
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
    let removed_copper: Vec<String> = if moved {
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
            "footprints moved, so {} unlocked track/via item(s) will be removed and NOT re-routed",
            removed_copper.len()
        ));
    }
    diagnostics.push(format!(
        "wirelength estimate (HPWL): {:.1} mm -> {:.1} mm",
        before as f64 / 1e6,
        world.total_hpwl(&state) as f64 / 1e6
    ));

    let unrouted: Vec<Unrouted> = world
        .net_ids
        .iter()
        .map(|n| Unrouted {
            net: n.clone(),
            reason: "routing is not implemented yet".into(),
        })
        .collect();

    progress("done", Some(1.0), "placement finished".into());
    let solution = Solution {
        status: if unrouted.is_empty() {
            Status::Complete
        } else {
            Status::Incomplete
        },
        placements,
        routes: vec![],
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
