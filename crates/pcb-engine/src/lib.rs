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

/// Crate version plus the packaging build number ("0.1.0 build 7", or "build dev").
pub const ENGINE_VERSION: &str = env!("KSR_ENGINE_VERSION");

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

    // The wanted gap between components may not fit: use the largest one that does.
    let relaxed: Design;
    let mut gap_note = None;
    let design = match config
        .placement
        .then(|| usable_gap(design))
        .flatten()
        .filter(|&g| g != design.constraints.courtyard_gap)
    {
        Some(g) => {
            gap_note = Some(format!(
                "not everything fits with a {:.1} mm gap between components: using {:.1} mm",
                design.constraints.courtyard_gap as f64 / 1e6,
                g as f64 / 1e6
            ));
            let mut d = design.clone();
            d.constraints.courtyard_gap = g;
            relaxed = d;
            &relaxed
        }
        None => design,
    };
    let mut world = World::new(design);
    let mut diagnostics: Vec<String> = gap_note.into_iter().collect();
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
                let crowded: Vec<usize> = (0..world.parts.len())
                    .filter(|&i| world.parts[i].fixed == Some(Fixed::Crowded))
                    .collect();
                if !crowded.is_empty() {
                    diagnostics.push(format!(
                        "kept in place although it conflicts, no legal spot found: {}",
                        crowded
                            .iter()
                            .map(|&i| design.footprints[i].reference.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                    for &i in crowded.iter().take(10) {
                        let shape = world.shape(i, world.initial_state(i));
                        let why = world
                            .rejection(i, &shape)
                            .unwrap_or("it overlaps another footprint");
                        diagnostics.push(format!(
                            "  {}: where it is now, {why}",
                            design.footprints[i].reference
                        ));
                    }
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
    let (routes, unrouted, dropped, why) =
        drop_rule_breaking_routes(design, &placements, &removed_copper, routes, unrouted);
    if !dropped.is_empty() {
        diagnostics.push(format!(
            "removed the routes of {} net(s) that would have broken a design rule: {}",
            dropped.len(),
            dropped.join(", ")
        ));
        diagnostics.extend(
            why.into_iter()
                .take(12)
                .map(|w| format!("  rule broken: {w}")),
        );
    }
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

/// How many parts cannot be legally placed with `gap` (all of them when legalizing fails outright).
fn unplaced_with_gap(design: &Design, gap: pcb_geom::Nm) -> usize {
    let mut d = design.clone();
    d.constraints.courtyard_gap = gap;
    let mut world = World::new(&d);
    match legalize_or_keep(&mut world) {
        Err(_) => usize::MAX,
        Ok(_) => world
            .parts
            .iter()
            .filter(|p| p.fixed == Some(Fixed::Crowded))
            .count(),
    }
}

/// The wanted courtyard gap, halved until no more parts are left without a spot than with no gap
/// at all. `None` when the wanted gap already works (or none was asked for).
fn usable_gap(design: &Design) -> Option<pcb_geom::Nm> {
    let wanted = design.constraints.courtyard_gap;
    if wanted <= 0 {
        return None;
    }
    let floor = unplaced_with_gap(design, 0);
    let mut gap = wanted;
    while gap > 0 && unplaced_with_gap(design, gap) > floor {
        gap = if gap < 100_000 { 0 } else { gap / 2 };
    }
    Some(gap)
}

/// Safety net: the router should never hand over copper that breaks a rule, but if the independent
/// check finds some, the nets involved are declared unrouted instead of invalidating the whole
/// result. Returns the routes kept, the unrouted list and the nets dropped.
fn drop_rule_breaking_routes(
    design: &Design,
    placements: &[pcb_model::Placement],
    removed_copper: &[String],
    mut routes: Vec<pcb_model::Route>,
    mut unrouted: Vec<Unrouted>,
) -> (
    Vec<pcb_model::Route>,
    Vec<Unrouted>,
    Vec<String>,
    Vec<String>,
) {
    use pcb_model::{ViolationCode, routing::routing_violations};
    let mut dropped: Vec<String> = Vec::new();
    let mut why: Vec<String> = Vec::new();
    for _ in 0..10 {
        let probe = Solution {
            status: Status::Incomplete,
            placements: placements.to_vec(),
            routes: routes.clone(),
            unrouted: unrouted.clone(),
            removed_copper: removed_copper.to_vec(),
            diagnostics: Vec::new(),
            engine_version: ENGINE_VERSION.into(),
            seed: 0,
        };
        let found = routing_violations(design, &probe);
        // A track narrower than its net's rules (normally a short stub into a pad) is widened; if
        // that breaks a clearance, the next round drops the net.
        let narrow: Vec<(String, pcb_geom::Nm, pcb_geom::Nm)> = found
            .iter()
            .filter(|v| v.code == ViolationCode::TrackTooNarrow)
            .filter_map(|v| {
                let rest = v.message.strip_prefix("net '")?;
                let net = rest[..rest.find('\'')?].to_string();
                let at = rest[rest.find("near (")? + 6..].split(')').next()?;
                let (x, y) = at.split_once(", ")?;
                Some((net, x.parse().ok()?, y.parse().ok()?))
            })
            .collect();
        if !narrow.is_empty() {
            for (net, x, y) in &narrow {
                let Some(n) = design.nets.iter().find(|n| &n.id == net) else {
                    continue;
                };
                let width = design.net_width(n);
                for t in routes
                    .iter_mut()
                    .filter(|r| &r.net == net)
                    .flat_map(|r| &mut r.tracks)
                {
                    if t.start.x == *x && t.start.y == *y && t.width < width {
                        t.width = width;
                    }
                }
            }
            continue;
        }
        let mut bad: Vec<String> = found
            .iter()
            .filter(|v| {
                matches!(
                    v.code,
                    ViolationCode::Clearance
                        | ViolationCode::EdgeClearance
                        | ViolationCode::InKeepout
                )
            })
            .filter_map(|v| {
                let rest = v.message.strip_prefix("net '")?;
                Some(rest[..rest.find('\'')?].to_string())
            })
            .collect();
        bad.sort();
        bad.dedup();
        if bad.is_empty() {
            break;
        }
        why.extend(
            found
                .iter()
                .filter(|v| {
                    matches!(
                        v.code,
                        ViolationCode::Clearance
                            | ViolationCode::EdgeClearance
                            | ViolationCode::InKeepout
                    )
                })
                .map(|v| format!("{:?}: {}", v.code, v.message)),
        );
        routes.retain(|r| !bad.contains(&r.net));
        for net in bad {
            let reason =
                "its tracks would have broken a clearance rule; route it by hand".to_string();
            match unrouted.iter_mut().find(|u| u.net == net) {
                Some(u) => u.reason = format!("{}; {reason}", u.reason),
                None => unrouted.push(Unrouted {
                    net: net.clone(),
                    reason,
                }),
            }
            dropped.push(net);
        }
    }
    (routes, unrouted, dropped, why)
}

#[cfg(test)]
mod tests;
