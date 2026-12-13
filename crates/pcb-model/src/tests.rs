use crate::testutil::*;
use crate::*;

#[test]
fn valid_design_passes() {
    assert_eq!(validate_design(&single_sided_design()), Ok(()));
}

#[test]
fn json_roundtrip_is_lossless() {
    let d = single_sided_design();
    let json = serde_json::to_string(&d).unwrap();
    let back: Design = serde_json::from_str(&json).unwrap();
    assert_eq!(d, back);
}

#[test]
fn schema_mismatch_is_rejected() {
    let mut d = single_sided_design();
    d.schema_version = 99;
    let errs = validate_design(&d).unwrap_err();
    assert!(
        errs.iter()
            .any(|e| matches!(e, DesignError::SchemaVersion { found: 99, .. }))
    );
}

#[test]
fn all_problems_are_reported_not_just_first() {
    let mut d = single_sided_design();
    d.board.outline.truncate(2);
    d.footprints[0].pads[0].net = Some("ghost".into());
    d.footprints[1].id = "u1".into();
    let errs = validate_design(&d).unwrap_err();
    assert!(errs.len() >= 3, "{errs:?}");
}

#[test]
fn single_sided_rejects_vias_jumpers_and_second_layer_copper() {
    let mut d = single_sided_design();
    d.constraints.allow_vias = true;
    d.constraints.allow_jumpers = true;
    d.existing_copper.tracks.push(track("n1", 0));
    d.existing_copper.vias.push(Via {
        id: None,
        net: "n1".into(),
        position: pt(2, 2),
        diameter: 800_000,
        drill: 400_000,
        locked: false,
    });
    let errs = validate_design(&d).unwrap_err();
    let single: Vec<_> = errs
        .iter()
        .filter(|e| matches!(e, DesignError::SingleSided(_)))
        .collect();
    assert_eq!(single.len(), 4, "{errs:?}");
}

#[test]
fn double_sided_allows_vias() {
    let mut d = single_sided_design();
    d.board.mode = BoardMode::DoubleSided;
    d.constraints.allow_vias = true;
    assert_eq!(validate_design(&d), Ok(()));
}

#[test]
fn via_in_single_sided_solution_is_a_violation_and_never_complete() {
    let d = single_sided_design();
    let mut s = empty_solution(&d, Status::Complete);
    s.routes.push(Route {
        net: "n1".into(),
        tracks: vec![track("n1", 1)],
        vias: vec![Via {
            id: None,
            net: "n1".into(),
            position: pt(3, 3),
            diameter: 800_000,
            drill: 400_000,
            locked: false,
        }],
    });
    let v = verify_solution(&d, &s);
    assert!(v.iter().any(|x| x.code == ViolationCode::ViaInSingleSided));
    assert_eq!(finalize(&d, s).status, Status::Invalid);
}

#[test]
fn track_on_other_layer_in_single_sided_is_a_violation() {
    let d = single_sided_design();
    let mut s = empty_solution(&d, Status::Complete);
    s.routes.push(Route {
        net: "n1".into(),
        tracks: vec![track("n1", 0)],
        vias: vec![],
    });
    let v = verify_solution(&d, &s);
    assert!(
        v.iter()
            .any(|x| x.code == ViolationCode::WrongLayerInSingleSided)
    );
}

/// A path of track segments through the given points (mm), on layer 1.
fn path(net: &str, points: &[(i64, i64)]) -> Route {
    let tracks = points
        .windows(2)
        .map(|w| {
            let mut t = track(net, 1);
            (t.start, t.end) = (pt(w[0].0, w[0].1), pt(w[1].0, w[1].1));
            t
        })
        .collect();
    Route {
        net: net.into(),
        tracks,
        vias: vec![],
    }
}

fn routed_solution(d: &Design) -> Solution {
    let mut s = empty_solution(d, Status::Complete);
    s.routes = vec![
        path("n1", &[(8, 10), (8, 15), (28, 15), (28, 10)]),
        path("n2", &[(12, 10), (12, 6), (32, 6), (32, 10)]),
    ];
    s
}

#[test]
fn clean_complete_solution_stays_complete() {
    let d = single_sided_design();
    let s = routed_solution(&d);
    assert_eq!(verify_solution(&d, &s), vec![]);
    assert_eq!(finalize(&d, s).status, Status::Complete);
}

#[test]
fn routed_copper_is_judged_from_geometry() {
    let d = single_sided_design();
    let codes = |s: &Solution| {
        let mut c: Vec<ViolationCode> = verify_solution(&d, s).iter().map(|v| v.code).collect();
        c.dedup();
        c
    };
    // Claimed complete with a gap in the net.
    let mut s = routed_solution(&d);
    s.routes[0].tracks.remove(1);
    assert_eq!(codes(&s), vec![ViolationCode::NetNotConnected]);
    // Crossing another net's track.
    let mut s = routed_solution(&d);
    s.routes[1] = path("n2", &[(12, 10), (12, 20), (32, 20), (32, 10)]);
    assert!(codes(&s).contains(&ViolationCode::Clearance));
    // Running over another net's pad.
    let mut s = routed_solution(&d);
    s.routes[0] = path("n1", &[(8, 10), (28, 10)]);
    assert!(codes(&s).contains(&ViolationCode::Clearance));
    // Too close to the edge.
    let mut s = routed_solution(&d);
    s.routes[0] = path("n1", &[(8, 10), (8, 30), (28, 30), (28, 10)]);
    assert!(codes(&s).contains(&ViolationCode::EdgeClearance));
    // Too thin.
    let mut s = routed_solution(&d);
    s.routes[0].tracks[0].width = 10_000;
    assert!(codes(&s).contains(&ViolationCode::TrackTooNarrow));
}

#[test]
fn per_net_rules_are_checked() {
    let mut d = single_sided_design();
    let codes = |d: &Design, s: &Solution| -> Vec<ViolationCode> {
        verify_solution(d, s).iter().map(|v| v.code).collect()
    };
    let s = routed_solution(&d);
    d.nets[0].track_width = Some(1_000_000);
    assert!(codes(&d, &s).contains(&ViolationCode::TrackTooNarrow));
    // The two routes run 9 mm apart; a net demanding 10 mm of room is now too close.
    d.nets[0].track_width = None;
    assert_eq!(codes(&d, &s), vec![]);
    d.nets[1].clearance = Some(10_000_000);
    assert!(codes(&d, &s).contains(&ViolationCode::Clearance));
}

#[test]
fn complete_with_unrouted_nets_is_downgraded() {
    let d = single_sided_design();
    let mut s = empty_solution(&d, Status::Complete);
    s.unrouted.push(Unrouted {
        net: "n2".into(),
        reason: "blocked".into(),
    });
    let out = finalize(&d, s);
    assert_eq!(out.status, Status::Invalid);
    assert!(
        out.diagnostics
            .iter()
            .any(|m| m.contains("CompleteWithUnrouted"))
    );
}

#[test]
fn moving_a_locked_footprint_is_a_violation() {
    let d = single_sided_design();
    let mut s = empty_solution(&d, Status::Incomplete);
    let locked = s
        .placements
        .iter_mut()
        .find(|p| p.footprint == "u2")
        .unwrap();
    locked.position = pt(31, 10);
    let v = verify_solution(&d, &s);
    assert!(
        v.iter()
            .any(|x| x.code == ViolationCode::LockedFootprintMoved)
    );
}

#[test]
fn unchanged_locked_footprint_is_fine_even_with_equivalent_angle() {
    let d = single_sided_design();
    let mut s = empty_solution(&d, Status::Incomplete);
    s.placements
        .iter_mut()
        .find(|p| p.footprint == "u2")
        .unwrap()
        .rotation_mdeg = 360_000;
    assert_eq!(verify_solution(&d, &s), vec![]);
}

#[test]
fn disallowed_rotation_and_side_are_violations() {
    let d = single_sided_design();
    let mut s = empty_solution(&d, Status::Incomplete);
    let p = s
        .placements
        .iter_mut()
        .find(|p| p.footprint == "u1")
        .unwrap();
    p.rotation_mdeg = 45_000;
    p.side = Side::Back;
    let codes: Vec<_> = verify_solution(&d, &s)
        .into_iter()
        .map(|v| v.code)
        .collect();
    assert!(codes.contains(&ViolationCode::RotationNotAllowed));
    assert!(codes.contains(&ViolationCode::SideNotAllowed));
}

#[test]
fn not_implemented_status_is_preserved_by_finalize() {
    let d = single_sided_design();
    let mut s = empty_solution(&d, Status::NotImplemented);
    s.routes.push(Route {
        net: "ghost".into(),
        tracks: vec![],
        vias: vec![],
    });
    assert_eq!(finalize(&d, s).status, Status::NotImplemented);
}

#[test]
fn status_serialises_as_snake_case() {
    assert_eq!(
        serde_json::to_string(&Status::NotImplemented).unwrap(),
        "\"not_implemented\""
    );
}

fn design_with_copper() -> Design {
    let mut d = single_sided_design();
    let mut t_free = track("n1", 1);
    t_free.id = Some("t-free".into());
    let mut t_locked = track("n2", 1);
    t_locked.id = Some("t-locked".into());
    t_locked.locked = true;
    d.existing_copper.tracks = vec![t_free, t_locked];
    d
}

#[test]
fn removing_unlocked_existing_copper_is_allowed() {
    let d = design_with_copper();
    let mut s = empty_solution(&d, Status::Incomplete);
    s.removed_copper = vec!["t-free".into()];
    assert_eq!(verify_solution(&d, &s), vec![]);
}

#[test]
fn removing_locked_or_unknown_copper_is_a_violation() {
    let d = design_with_copper();
    let mut s = empty_solution(&d, Status::Incomplete);
    s.removed_copper = vec!["t-locked".into(), "ghost".into()];
    let codes: Vec<_> = verify_solution(&d, &s)
        .into_iter()
        .map(|v| v.code)
        .collect();
    assert!(codes.contains(&ViolationCode::RemovedLockedCopper));
    assert!(codes.contains(&ViolationCode::UnknownRemoval));
    assert_eq!(finalize(&d, s).status, Status::Invalid);
}

mod placement {
    use super::*;
    use crate::geometry::*;

    fn moved(d: &Design, fp: &str, x_mm: i64, y_mm: i64, rot: i32) -> Solution {
        let mut s = empty_solution(d, Status::Incomplete);
        let p = s.placements.iter_mut().find(|p| p.footprint == fp).unwrap();
        p.position = pt(x_mm, y_mm);
        p.rotation_mdeg = rot;
        s
    }

    fn codes(d: &Design, s: &Solution) -> Vec<ViolationCode> {
        verify_solution(d, s).into_iter().map(|v| v.code).collect()
    }

    #[test]
    fn legal_move_has_no_violations() {
        let d = single_sided_design();
        assert_eq!(codes(&d, &moved(&d, "u1", 10, 20, 90_000)), vec![]);
    }

    #[test]
    fn placed_pad_follows_kicad_transform() {
        let d = single_sided_design();
        let f = &d.footprints[0];
        let pose = Pose {
            position: pt(10, 20),
            rotation_mdeg: 90_000,
            side: Side::Front,
        };
        // Pad "1" at local (-2 mm, 0) rotated +90 (KiCad) lands at (0, +2 mm) from the origin.
        assert_eq!(placed_pad_rect(&f.pads[0], &pose).center(), pt(10, 22));
        let back = Pose {
            side: Side::Back,
            ..pose
        };
        assert_eq!(back.to_board(pt(1, 1)), pt(9, 19));
    }

    #[test]
    fn overlap_outline_and_edge_are_violations() {
        let d = single_sided_design();
        assert!(codes(&d, &moved(&d, "u1", 28, 10, 0)).contains(&ViolationCode::CourtyardOverlap));
        let c = codes(&d, &moved(&d, "u1", 49, 10, 0));
        assert!(c.contains(&ViolationCode::OutsideBoard), "{c:?}");
        assert!(c.contains(&ViolationCode::EdgeClearance), "{c:?}");
        // Courtyard inside (edge at 3 mm) but pad copper within edge_clearance (0.3 mm) of it.
        let c = codes(&d, &moved(&d, "u1", 10, 2, 90_000));
        assert!(c.contains(&ViolationCode::OutsideBoard), "{c:?}");
    }

    #[test]
    fn unmoved_footprints_are_not_judged() {
        let mut d = single_sided_design();
        d.footprints[0].position = pt(28, 10); // the user's own overlapping layout
        assert_eq!(codes(&d, &empty_solution(&d, Status::Incomplete)), vec![]);
    }

    #[test]
    fn keepouts_are_respected() {
        let mut d = single_sided_design();
        d.board.keepouts.push(Keepout {
            polygon: vec![pt(5, 18), pt(15, 18), pt(15, 25), pt(5, 25)],
            no_components: true,
            no_copper: false,
            no_tracks: false,
            layers: None,
        });
        assert!(codes(&d, &moved(&d, "u1", 10, 20, 0)).contains(&ViolationCode::InKeepout));
    }

    #[test]
    fn copper_rules() {
        let mut d = single_sided_design();
        // A locked track ending on u1's pad 1 (at x=8 mm, y=10 mm).
        let mut t = track("n1", 1);
        t.id = Some("t1".into());
        t.locked = true;
        t.start = pt(8, 10);
        t.end = pt(8, 25);
        d.existing_copper.tracks.push(t);
        let c = codes(&d, &moved(&d, "u1", 20, 20, 0));
        assert!(c.contains(&ViolationCode::LockedCopperDetached), "{c:?}");
        assert!(!c.contains(&ViolationCode::CopperConflict), "{c:?}");

        // An unlocked track crossing the new pad position conflicts unless it is removed.
        let t = &mut d.existing_copper.tracks[0];
        t.locked = false;
        t.start = pt(18, 15);
        t.end = pt(18, 25);
        let mut s = moved(&d, "u1", 20, 20, 0);
        assert_eq!(codes(&d, &s), vec![ViolationCode::CopperConflict]);
        s.removed_copper.push("t1".into());
        assert_eq!(codes(&d, &s), vec![]);
    }

    #[test]
    fn footprint_without_courtyard_or_pads_occupies_no_space() {
        let mut d = single_sided_design();
        d.footprints[1].courtyard.clear();
        d.footprints[1].pads.clear();
        assert_eq!(codes(&d, &moved(&d, "u1", 30, 10, 0)), vec![]);
    }

    #[test]
    fn opposite_sides_conflict_only_through_holes() {
        let d = single_sided_design();
        let shape = |side, x_mm, drilled: bool| {
            let mut f = d.footprints[0].clone();
            if !drilled {
                f.pads.iter_mut().for_each(|p| {
                    p.drill = None;
                    p.layers = vec![if side == Side::Front { 0 } else { 1 }];
                });
            }
            let pose = Pose {
                position: pt(x_mm, 10),
                rotation_mdeg: 0,
                side,
            };
            PlacedShape::new(&f, &pose)
        };
        let smd_back = shape(Side::Back, 10, false);
        // SMD under SMD on the other side: fine, even fully overlapped.
        assert!(!shapes_conflict(
            &shape(Side::Front, 10, false),
            &smd_back,
            0,
            0
        ));
        // A through-hole part whose holes land in the other courtyard: conflict.
        assert!(shapes_conflict(
            &shape(Side::Front, 10, true),
            &smd_back,
            0,
            0
        ));
        // Courtyards overlap (2 mm) but every hole is outside the other courtyard: fine.
        assert!(!shapes_conflict(
            &shape(Side::Front, 14, false),
            &smd_back,
            0,
            0
        ));
        assert!(shapes_conflict(
            &shape(Side::Back, 14, false),
            &smd_back,
            0,
            0
        ));
    }

    #[test]
    fn placement_violation_downgrades_complete() {
        let d = single_sided_design();
        let mut s = moved(&d, "u1", 28, 10, 0);
        s.status = Status::Complete;
        assert_eq!(finalize(&d, s).status, Status::Invalid);
    }
}
