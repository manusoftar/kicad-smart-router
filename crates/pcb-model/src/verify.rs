//! Independent re-check of an engine [`Solution`] against the [`Design`]'s hard constraints.
//!
//! The engine must never be trusted to grade its own work: every solution passes through
//! [`finalize`], which downgrades a claimed `Complete` to `Invalid` if any check fails.
//! These checks are necessary, not sufficient: geometry-level DRC is still done by KiCad's own
//! checker after the result is applied to a saved copy of the board.

use crate::design::{BoardMode, Design};
use crate::geometry::placement_violations;
use crate::routing::routing_violations;
use crate::solution::{Solution, Status, Violation, ViolationCode};
use std::collections::{HashMap, HashSet};

pub fn verify_solution(d: &Design, s: &Solution) -> Vec<Violation> {
    let mut out = Vec::new();
    let mut v = |code, message: String| out.push(Violation { code, message });

    let nets: HashSet<&str> = d.nets.iter().map(|n| n.id.as_str()).collect();
    let layers: HashSet<u16> = d.board.layers.iter().map(|l| l.id).collect();
    let fps: HashMap<&str, _> = d.footprints.iter().map(|f| (f.id.as_str(), f)).collect();

    for p in &s.placements {
        let Some(f) = fps.get(p.footprint.as_str()) else {
            v(
                ViolationCode::UnknownFootprint,
                format!("placement for unknown footprint '{}'", p.footprint),
            );
            continue;
        };
        let moved = p.position != f.position
            || p.rotation_mdeg.rem_euclid(360_000) != f.rotation_mdeg.rem_euclid(360_000)
            || p.side != f.side;
        if f.locked && moved {
            v(
                ViolationCode::LockedFootprintMoved,
                format!("locked footprint '{}' was changed", f.id),
            );
        }
        if let Some(allowed) = &f.allowed_rotations_mdeg {
            let r = p.rotation_mdeg.rem_euclid(360_000);
            let unchanged = r == f.rotation_mdeg.rem_euclid(360_000);
            if !unchanged && !allowed.iter().any(|a| a.rem_euclid(360_000) == r) {
                v(
                    ViolationCode::RotationNotAllowed,
                    format!("footprint '{}' rotated to a disallowed angle", f.id),
                );
            }
        }
        if p.side != f.side {
            let ok = f
                .allowed_sides
                .as_ref()
                .is_some_and(|a| a.contains(&p.side));
            if !ok {
                v(
                    ViolationCode::SideNotAllowed,
                    format!("footprint '{}' moved to a disallowed side", f.id),
                );
            }
        }
    }

    for r in &s.routes {
        if !nets.contains(r.net.as_str()) {
            v(
                ViolationCode::UnknownNet,
                format!("route for unknown net '{}'", r.net),
            );
        }
        for t in &r.tracks {
            if !layers.contains(&t.layer) {
                v(
                    ViolationCode::UnknownLayer,
                    format!("track on unknown layer {}", t.layer),
                );
            }
            if let BoardMode::SingleSided { copper_layer, .. } = &d.board.mode
                && t.layer != *copper_layer
            {
                v(
                    ViolationCode::WrongLayerInSingleSided,
                    format!(
                        "net '{}' has a track on layer {} but the only copper layer is {}",
                        r.net, t.layer, copper_layer
                    ),
                );
            }
        }
        if !r.vias.is_empty() && matches!(d.board.mode, BoardMode::SingleSided { .. }) {
            v(
                ViolationCode::ViaInSingleSided,
                format!(
                    "net '{}' uses {} via(s) on a single-sided board",
                    r.net,
                    r.vias.len()
                ),
            );
        }
    }

    for u in &s.unrouted {
        if !nets.contains(u.net.as_str()) {
            v(
                ViolationCode::UnknownNet,
                format!("unrouted entry for unknown net '{}'", u.net),
            );
        }
    }
    let copper: HashMap<&str, bool> = d
        .existing_copper
        .tracks
        .iter()
        .filter_map(|t| t.id.as_deref().map(|id| (id, t.locked)))
        .chain(
            d.existing_copper
                .vias
                .iter()
                .filter_map(|x| x.id.as_deref().map(|id| (id, x.locked))),
        )
        .collect();
    for id in &s.removed_copper {
        match copper.get(id.as_str()) {
            None => v(
                ViolationCode::UnknownRemoval,
                format!("removal of unknown copper item '{id}'"),
            ),
            Some(true) => v(
                ViolationCode::RemovedLockedCopper,
                format!("locked copper item '{id}' was removed"),
            ),
            Some(false) => {}
        }
    }
    if s.status == Status::Complete && !s.unrouted.is_empty() {
        v(
            ViolationCode::CompleteWithUnrouted,
            "status is Complete but unrouted nets are listed".into(),
        );
    }
    out.extend(placement_violations(d, s));
    out.extend(routing_violations(d, s));
    out
}

/// Verify and correct the status: a solution is `Complete` only if it claims so *and* passes.
/// Violations are appended to `diagnostics`.
pub fn finalize(d: &Design, mut s: Solution) -> Solution {
    let violations = verify_solution(d, &s);
    if !violations.is_empty() {
        for x in &violations {
            s.diagnostics.push(format!("{:?}: {}", x.code, x.message));
        }
        if s.status != Status::NotImplemented {
            s.status = Status::Invalid;
        }
    }
    s
}
