//! Structural validation of a [`Design`]: reject inconsistent input before any work starts.

use crate::SCHEMA_VERSION;
use crate::design::{BoardMode, Design};
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DesignError {
    #[error("unsupported schema_version {found} (this engine speaks {expected})")]
    SchemaVersion { found: u32, expected: u32 },
    #[error("board outline needs at least 3 points")]
    OutlineTooSmall,
    #[error("duplicate {kind} id '{id}'")]
    Duplicate { kind: &'static str, id: String },
    #[error("pad '{footprint}/{pad}' references unknown net '{net}'")]
    UnknownNetOnPad {
        footprint: String,
        pad: String,
        net: String,
    },
    #[error("{what} references unknown layer {layer}")]
    UnknownLayer { what: String, layer: u16 },
    #[error("existing copper references unknown net '{0}'")]
    UnknownNetOnCopper(String),
    #[error("single-sided board: {0}")]
    SingleSided(String),
    #[error("constraint '{0}' must be positive")]
    NonPositiveConstraint(&'static str),
}

/// Returns every problem found, not just the first.
pub fn validate_design(d: &Design) -> Result<(), Vec<DesignError>> {
    let mut errs = Vec::new();

    if d.schema_version != SCHEMA_VERSION {
        errs.push(DesignError::SchemaVersion {
            found: d.schema_version,
            expected: SCHEMA_VERSION,
        });
    }
    if d.board.outline.len() < 3 {
        errs.push(DesignError::OutlineTooSmall);
    }

    let c = &d.constraints;
    for (name, v) in [
        ("min_track_width", c.min_track_width),
        ("min_clearance", c.min_clearance),
    ] {
        if v <= 0 {
            errs.push(DesignError::NonPositiveConstraint(name));
        }
    }

    for n in &d.nets {
        if n.track_width.is_some_and(|v| v <= 0) || n.clearance.is_some_and(|v| v < 0) {
            errs.push(DesignError::NonPositiveConstraint(
                "net track_width / clearance",
            ));
        }
    }

    let layers: HashSet<u16> = d.board.layers.iter().map(|l| l.id).collect();
    check_unique(
        &mut errs,
        "layer",
        d.board.layers.iter().map(|l| l.id.to_string()),
    );
    let net_ids: HashSet<&str> = d.nets.iter().map(|n| n.id.as_str()).collect();
    check_unique(&mut errs, "net", d.nets.iter().map(|n| n.id.clone()));
    check_unique(
        &mut errs,
        "footprint",
        d.footprints.iter().map(|f| f.id.clone()),
    );

    for f in &d.footprints {
        check_unique(
            &mut errs,
            "pad",
            f.pads.iter().map(|p| format!("{}/{}", f.id, p.id)),
        );
        for p in &f.pads {
            if let Some(n) = &p.net
                && !net_ids.contains(n.as_str())
            {
                errs.push(DesignError::UnknownNetOnPad {
                    footprint: f.id.clone(),
                    pad: p.id.clone(),
                    net: n.clone(),
                });
            }
            for l in &p.layers {
                if !layers.contains(l) {
                    errs.push(DesignError::UnknownLayer {
                        what: format!("pad {}/{}", f.id, p.id),
                        layer: *l,
                    });
                }
            }
        }
    }
    for t in &d.existing_copper.tracks {
        if !net_ids.contains(t.net.as_str()) {
            errs.push(DesignError::UnknownNetOnCopper(t.net.clone()));
        }
        if !layers.contains(&t.layer) {
            errs.push(DesignError::UnknownLayer {
                what: "existing track".into(),
                layer: t.layer,
            });
        }
    }
    for v in &d.existing_copper.vias {
        if !net_ids.contains(v.net.as_str()) {
            errs.push(DesignError::UnknownNetOnCopper(v.net.clone()));
        }
    }

    if let BoardMode::SingleSided { copper_layer, .. } = &d.board.mode {
        if !layers.contains(copper_layer) {
            errs.push(DesignError::SingleSided(format!(
                "copper_layer {copper_layer} is not a board layer"
            )));
        }
        if c.allow_vias {
            errs.push(DesignError::SingleSided("allow_vias must be false".into()));
        }
        if c.allow_jumpers {
            errs.push(DesignError::SingleSided(
                "allow_jumpers must be false".into(),
            ));
        }
        if !d.existing_copper.vias.is_empty() {
            errs.push(DesignError::SingleSided(
                "existing vias are not allowed".into(),
            ));
        }
        if d.existing_copper
            .tracks
            .iter()
            .any(|t| t.layer != *copper_layer)
        {
            errs.push(DesignError::SingleSided(
                "existing track on a layer other than copper_layer".into(),
            ));
        }
    }

    if errs.is_empty() { Ok(()) } else { Err(errs) }
}

fn check_unique(
    errs: &mut Vec<DesignError>,
    kind: &'static str,
    ids: impl Iterator<Item = String>,
) {
    let mut seen = HashSet::new();
    for id in ids {
        if !seen.insert(id.clone()) {
            errs.push(DesignError::Duplicate { kind, id });
        }
    }
}
