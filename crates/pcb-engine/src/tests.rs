use super::*;
use pcb_geom::Point;
use pcb_model::testutil::{pt, single_sided_design, track};
use pcb_model::{Footprint, Net, Pad, PadShape, Side, ViolationCode, verify_solution};

fn cfg(seed: u64) -> Config {
    Config {
        seed,
        deterministic: true,
        budget: pcb_model::Budget {
            max_iterations: Some(30_000),
            max_seconds: None,
        },
        threads: None,
        placement: true,
        // The placement tests below switch routing off; routing has its own tests.
        routing: false,
    }
}

fn run(d: &Design, c: &Config) -> Solution {
    optimize(d, c, &AtomicBool::new(false), &mut |_| {}).unwrap()
}

/// `n` two-pin parts wired in a chain: R0-R1-...-R(n-1). `at(i)` is part i's starting position.
fn chain(n: usize, at: impl Fn(usize) -> Point) -> Design {
    let mut d = single_sided_design();
    d.board.outline = vec![pt(0, 0), pt(60, 0), pt(60, 60), pt(0, 60)];
    let pad = |id: &str, x: i64, net: Option<String>| Pad {
        id: id.into(),
        offset: pt(x, 0),
        shape: PadShape::Circle {
            diameter: 1_000_000,
        },
        layers: vec![1],
        drill: Some(600_000),
        net,
    };
    d.nets = (0..n.saturating_sub(1))
        .map(|i| Net {
            id: format!("n{i}"),
            name: format!("N{i}"),
            netclass: None,
            track_width: None,
            clearance: None,
            via_diameter: None,
            via_drill: None,
        })
        .collect();
    d.footprints = (0..n)
        .map(|i| Footprint {
            id: format!("r{i}"),
            reference: format!("R{i}"),
            position: at(i),
            rotation_mdeg: 0,
            side: Side::Front,
            locked: false,
            allowed_rotations_mdeg: None,
            allowed_sides: None,
            courtyard: vec![pt(-2, -1), pt(2, -1), pt(2, 1), pt(-2, 1)],
            pads: vec![
                pad("1", -1, (i > 0).then(|| format!("n{}", i - 1))),
                pad("2", 1, (i + 1 < n).then(|| format!("n{i}"))),
            ],
        })
        .collect();
    d
}

/// Neighbours in the chain start far apart.
fn scattered(i: usize) -> Point {
    let k = (i * 7) % 12;
    pt(8 + 14 * (k as i64 % 4), 10 + 18 * (k as i64 / 4))
}

fn hpwl(d: &Design, s: &Solution) -> i64 {
    let w = World::new(d);
    let state: Vec<State> = s
        .placements
        .iter()
        .zip(&w.parts)
        .map(|(p, part)| State {
            position: p.position,
            variant: part
                .variants
                .iter()
                .position(|v| v.rotation_mdeg == p.rotation_mdeg.rem_euclid(360_000))
                .unwrap(),
        })
        .collect();
    w.total_hpwl(&state)
}

fn assert_all_legal(d: &Design, s: &Solution) {
    assert_eq!(verify_solution(d, s), vec![], "{:?}", s.diagnostics);
}

#[test]
fn shortens_wirelength_legally_for_many_seeds() {
    let d = chain(12, scattered);
    let original = hpwl(
        &d,
        &pcb_model::testutil::empty_solution(&d, Status::Incomplete),
    );
    for seed in 0..5 {
        let s = run(&d, &cfg(seed));
        assert_eq!(s.status, Status::Incomplete, "not routed: never complete");
        assert!(s.routes.is_empty());
        assert_eq!(s.unrouted.len(), 11);
        assert_all_legal(&d, &s);
        let now = hpwl(&d, &s);
        assert!(now * 2 < original, "seed {seed}: {original} -> {now}");
    }
}

#[test]
fn same_seed_same_result_and_seed_matters() {
    let d = chain(12, scattered);
    assert_eq!(run(&d, &cfg(3)), run(&d, &cfg(3)));
    assert_ne!(run(&d, &cfg(3)).placements, run(&d, &cfg(4)).placements);
}

#[test]
fn piled_up_parts_are_spread_out() {
    // Typical state after importing a netlist: everything on one spot, outside the board.
    let d = chain(20, |_| pt(-30, -30));
    let s = run(&d, &cfg(1));
    assert_all_legal(&d, &s);
    assert!(
        s.placements
            .iter()
            .all(|p| p.position.x > 0 && p.position.y > 0)
    );
    assert!(
        s.diagnostics
            .iter()
            .any(|m| m.starts_with("20 footprint(s) were in an illegal"))
    );
}

#[test]
fn locked_netless_and_overhanging_parts_never_move() {
    let mut d = chain(12, scattered);
    d.footprints[0].locked = true;
    d.footprints[1].pads.iter_mut().for_each(|p| p.net = None); // mounting hole
    d.footprints[2].position = pt(1, 30); // courtyard crosses the left edge
    let s = run(&d, &cfg(2));
    for i in 0..3 {
        assert_eq!(s.placements[i].position, d.footprints[i].position, "R{i}");
        assert_eq!(s.placements[i].rotation_mdeg, 0);
    }
    assert_all_legal(&d, &s);
}

#[test]
fn allowed_rotations_are_respected() {
    let mut d = chain(12, scattered);
    for f in &mut d.footprints {
        f.allowed_rotations_mdeg = Some(vec![0, 180_000]);
    }
    let s = run(&d, &cfg(2));
    assert!(s.placements.iter().all(|p| p.rotation_mdeg % 180_000 == 0));
    assert_all_legal(&d, &s);
}

#[test]
fn non_rectangular_board_with_keepout() {
    let mut d = chain(12, |_| pt(-30, -30));
    // L-shaped outline with a no-components area.
    d.board.outline = vec![
        pt(0, 0),
        pt(60, 0),
        pt(60, 25),
        pt(25, 25),
        pt(25, 60),
        pt(0, 60),
    ];
    d.board.keepouts.push(pcb_model::Keepout {
        polygon: vec![pt(5, 5), pt(20, 5), pt(20, 20), pt(5, 20)],
        no_components: true,
        no_copper: true,
        no_tracks: false,
        layers: None,
    });
    let s = run(&d, &cfg(5));
    assert_all_legal(&d, &s);
    assert_ne!(s.placements[0].position, pt(-30, -30));
}

#[test]
fn impossible_board_leaves_everything_unchanged() {
    let mut d = chain(12, scattered);
    d.board.outline = vec![pt(0, 0), pt(6, 0), pt(6, 4), pt(0, 4)];
    let s = run(&d, &cfg(0));
    assert_eq!(s.status, Status::Incomplete);
    for (p, f) in s.placements.iter().zip(&d.footprints) {
        assert_eq!((p.position, p.rotation_mdeg), (f.position, f.rotation_mdeg));
    }
    assert!(s.removed_copper.is_empty());
    assert!(
        s.diagnostics
            .iter()
            .any(|m| m.contains("no legal position"))
    );
}

#[test]
fn a_part_with_nowhere_to_go_stays_and_the_rest_is_optimized() {
    let mut d = chain(12, scattered);
    // R0 sits on a locked part in the middle and is too big to avoid it anywhere on the board.
    d.footprints[0].courtyard = vec![pt(-25, -25), pt(25, -25), pt(25, 25), pt(-25, 25)];
    d.footprints[0].position = pt(30, 30);
    d.footprints[1].locked = true;
    d.footprints[1].position = pt(30, 30);
    let s = run(&d, &cfg(1));
    assert_eq!(s.placements[0].position, pt(30, 30));
    assert!(
        s.diagnostics.iter().any(|m| m.ends_with(": R0")),
        "{:?}",
        s.diagnostics
    );
    assert_all_legal(&d, &s);
}

#[test]
fn unlocked_copper_removed_only_when_something_moves() {
    let mut d = chain(12, scattered);
    let mut loose = track("n0", 1);
    loose.id = Some("loose".into());
    let mut kept = track("n0", 1);
    kept.id = Some("kept".into());
    kept.locked = true;
    (kept.start, kept.end) = (pt(5, 55), pt(55, 55));
    d.existing_copper.tracks = vec![loose, kept];
    let s = run(&d, &cfg(1));
    assert_eq!(s.removed_copper, vec!["loose".to_string()]);
    assert!(
        !verify_solution(&d, &s)
            .iter()
            .any(|v| v.code == ViolationCode::CopperConflict)
    );
    assert_all_legal(&d, &s);

    for f in &mut d.footprints {
        f.locked = true;
    }
    assert!(run(&d, &cfg(1)).removed_copper.is_empty());
}

#[test]
fn design_without_connections_is_complete_and_untouched() {
    let mut d = chain(1, scattered);
    d.nets.clear();
    let s = run(&d, &cfg(0));
    assert_eq!(s.status, Status::Complete);
    assert_eq!(s.placements[0].position, d.footprints[0].position);
}

#[test]
fn invalid_design_is_an_error_not_a_solution() {
    let mut d = single_sided_design();
    d.constraints.allow_vias = true; // forbidden in single-sided mode
    let err = optimize(&d, &cfg(0), &AtomicBool::new(false), &mut |_| {}).unwrap_err();
    assert!(matches!(err, EngineError::InvalidDesign(_)));
}

#[test]
fn cancellation_is_honoured_before_and_during_annealing() {
    let d = chain(12, scattered);
    let err = optimize(&d, &cfg(0), &AtomicBool::new(true), &mut |_| {}).unwrap_err();
    assert_eq!(err, EngineError::Cancelled);

    let cancel = AtomicBool::new(false);
    let mut c = cfg(0);
    c.budget.max_iterations = Some(u64::MAX / 2); // would never end by itself
    let err = optimize(&d, &c, &cancel, &mut |p| {
        if p.stage == "place" {
            cancel.store(true, Ordering::Relaxed);
        }
    })
    .unwrap_err();
    assert_eq!(err, EngineError::Cancelled);
}

#[test]
fn time_budget_stops_the_run() {
    let d = chain(12, scattered);
    let mut c = cfg(0);
    c.deterministic = false;
    c.budget = pcb_model::Budget {
        max_iterations: Some(u64::MAX / 2),
        max_seconds: Some(0.2),
    };
    let t = Instant::now();
    let s = run(&d, &c);
    assert!(t.elapsed() < Duration::from_secs(5));
    assert_all_legal(&d, &s);
}

mod routing {
    use super::*;

    fn full(seed: u64) -> Config {
        Config {
            routing: true,
            ..cfg(seed)
        }
    }

    fn assert_complete(d: &Design, s: &Solution) {
        assert_all_legal(d, s);
        assert!(
            s.unrouted.is_empty(),
            "{:?} {:?}",
            s.unrouted,
            s.diagnostics
        );
        assert_eq!(s.status, Status::Complete);
    }

    #[test]
    fn placed_and_routed_on_one_layer_for_many_seeds() {
        let d = chain(12, scattered);
        for seed in 0..5 {
            let s = run(&d, &full(seed));
            assert_complete(&d, &s);
            assert!(s.routes.iter().all(|r| r.vias.is_empty()));
            assert!(
                s.routes
                    .iter()
                    .flat_map(|r| &r.tracks)
                    .all(|t| t.layer == 1)
            );
        }
    }

    /// For cases that are hard on one layer: whatever was produced must be legal, and whatever
    /// is missing must be declared (the verifier rejects an undeclared open net).
    fn assert_honest_and_mostly_routed(d: &Design, s: &Solution) {
        assert_all_legal(d, s);
        assert!(s.unrouted.len() <= 2, "{:?}", s.unrouted);
        let expected = if s.unrouted.is_empty() {
            Status::Complete
        } else {
            Status::Incomplete
        };
        assert_eq!(s.status, expected);
    }

    #[test]
    fn route_only_keeps_the_layout_and_uses_the_netclass_width() {
        let mut d = chain(12, scattered);
        d.constraints.track_width = Some(350_000);
        let c = Config {
            placement: false,
            ..full(0)
        };
        let s = run(&d, &c);
        for (p, f) in s.placements.iter().zip(&d.footprints) {
            assert_eq!(p.position, f.position);
        }
        assert_honest_and_mostly_routed(&d, &s);
        assert!(
            s.routes
                .iter()
                .flat_map(|r| &r.tracks)
                .all(|t| t.width == 350_000)
        );
        assert_eq!(s, run(&d, &c), "routing is deterministic");
    }

    /// KiCad drags a track with its footprint only if the track ends on the pad's anchor.
    #[test]
    fn every_routed_pad_has_a_track_ending_on_its_anchor() {
        let d = chain(12, scattered);
        let c = Config {
            placement: false,
            ..full(0)
        };
        let s = run(&d, &c);
        assert_honest_and_mostly_routed(&d, &s);
        let open: Vec<&str> = s.unrouted.iter().map(|u| u.net.as_str()).collect();
        for f in &d.footprints {
            let pose = pcb_model::geometry::Pose::of_footprint(f);
            for pad in &f.pads {
                let Some(net) = pad.net.as_deref() else {
                    continue;
                };
                if open.contains(&net) {
                    continue;
                }
                let anchor = pose.to_board(pad.offset);
                let on = s.routes.iter().filter(|r| r.net == net).any(|r| {
                    r.tracks
                        .iter()
                        .any(|t| t.start == anchor || t.end == anchor)
                        || r.vias.iter().any(|v| v.position == anchor)
                });
                assert!(
                    on,
                    "{}: nothing ends on the anchor of a pad of {net}",
                    f.reference
                );
            }
        }
    }

    #[test]
    fn an_impossible_gap_between_components_is_relaxed_not_fatal() {
        let mut d = chain(12, scattered);
        d.constraints.courtyard_gap = 60_000_000;
        let s = run(&d, &full(0));
        assert_ne!(s.status, Status::Invalid, "{:?}", s.diagnostics);
        assert!(
            s.diagnostics
                .iter()
                .any(|x| x.contains("gap between components")),
            "{:?}",
            s.diagnostics
        );
    }

    #[test]
    fn routes_that_break_a_rule_are_dropped_and_declared() {
        let d = chain(12, scattered);
        let c = Config {
            placement: false,
            ..full(0)
        };
        let s = run(&d, &c);
        assert!(s.routes.len() >= 2);
        // A second net laid exactly over the first one's copper.
        let mut routes = s.routes.clone();
        let (a, b) = (routes[0].clone(), routes[1].net.clone());
        routes[1].tracks = a
            .tracks
            .iter()
            .map(|t| pcb_model::Track {
                net: b.clone(),
                ..t.clone()
            })
            .collect();
        let (kept, unrouted, dropped, why) =
            crate::drop_rule_breaking_routes(&d, &s.placements, &[], routes, s.unrouted.clone());
        assert!(!dropped.is_empty() && !why.is_empty());
        assert!(kept.len() < s.routes.len() || unrouted.len() > s.unrouted.len());
        for net in &dropped {
            assert!(unrouted.iter().any(|u| &u.net == net));
        }
    }

    #[test]
    fn a_too_narrow_track_is_widened_instead_of_invalidating_the_result() {
        let mut d = chain(12, scattered);
        d.constraints.track_width = Some(400_000);
        let c = Config {
            placement: false,
            ..full(0)
        };
        let s = run(&d, &c);
        let mut routes = s.routes.clone();
        let len = |t: &pcb_model::Track| {
            ((t.end.x - t.start.x) as f64).hypot((t.end.y - t.start.y) as f64)
        };
        let longest = routes[0]
            .tracks
            .iter_mut()
            .max_by(|a, b| len(a).total_cmp(&len(b)))
            .unwrap();
        longest.width = d.constraints.min_track_width;
        assert!(longest.width < 400_000);
        let at = longest.start;
        let net = routes[0].net.clone();
        let (kept, _, dropped, _) =
            crate::drop_rule_breaking_routes(&d, &s.placements, &[], routes, s.unrouted.clone());
        assert!(dropped.is_empty(), "{dropped:?}");
        let fixed = kept
            .iter()
            .filter(|r| r.net == net)
            .flat_map(|r| &r.tracks)
            .find(|t| t.start == at)
            .unwrap();
        assert_eq!(fixed.width, 400_000);
    }

    /// Two nets that must cross: A runs left-right, B top-bottom, across the whole board.
    fn crossing(two_sided: bool) -> Design {
        let mut d = chain(4, |i| [pt(6, 30), pt(54, 30), pt(30, 6), pt(30, 54)][i]);
        d.nets = ["a", "b"]
            .map(|id| Net {
                id: id.into(),
                name: id.into(),
                netclass: None,
                track_width: None,
                clearance: None,
                via_diameter: None,
                via_drill: None,
            })
            .to_vec();
        for (i, f) in d.footprints.iter_mut().enumerate() {
            f.locked = true;
            f.pads.truncate(1);
            f.pads[0].net = Some(if i < 2 { "a" } else { "b" }.into());
            // SMD pads on the bottom layer only.
            f.pads[0].drill = None;
            f.pads[0].layers = vec![1];
        }
        // A wall each net must span: pads sit in the middle of each edge.
        d.footprints[0].position = pt(3, 30);
        d.footprints[1].position = pt(57, 30);
        d.footprints[2].position = pt(30, 3);
        d.footprints[3].position = pt(30, 57);
        for f in &mut d.footprints {
            // Big pads reaching the edge so nothing can go around them.
            f.pads[0].offset = pt(0, 0);
            f.pads[0].shape = PadShape::Circle {
                diameter: 5_600_000,
            };
        }
        if two_sided {
            d.board.mode = pcb_model::BoardMode::DoubleSided;
            d.constraints.allow_vias = true;
        }
        d
    }

    #[test]
    fn crossing_nets_need_a_via_and_single_sided_reports_it_honestly() {
        let d = crossing(true);
        let s = run(&d, &full(0));
        assert_complete(&d, &s);
        let vias: usize = s.routes.iter().map(|r| r.vias.len()).sum();
        assert_eq!(vias, 2, "{:?}", s.routes);

        let d = crossing(false);
        let s = run(&d, &full(0));
        assert_all_legal(&d, &s);
        assert_eq!(s.status, Status::Incomplete);
        assert_eq!(s.unrouted.len(), 1);
        assert!(s.unrouted[0].reason.contains("no free path"));
        assert!(s.routes.iter().all(|r| r.vias.is_empty()));
    }

    /// Dense random boards that cannot be fully routed: congestion handling is exercised hard, and
    /// whatever comes out must still respect every clearance.
    #[test]
    fn congested_random_boards_are_never_invalid() {
        for seed in 0..12u64 {
            let mut rng = crate::rng::Rng::new(seed);
            let mut d = chain(30, |i| pt(4 + 5 * (i as i64 % 6), 3 + 5 * (i as i64 / 6)));
            d.board.outline = vec![pt(0, 0), pt(33, 0), pt(33, 27), pt(0, 27)];
            d.constraints.track_width = Some([250_000, 400_000, 600_000][seed as usize % 3]);
            // Big pads hold many grid nodes, some of them right next to passing tracks.
            let diameter = [1_000_000, 1_400_000, 1_700_000][(seed as usize / 3) % 3];
            if seed % 2 == 0 {
                d.board.mode = pcb_model::BoardMode::DoubleSided;
                d.constraints.allow_vias = true;
            }
            d.nets = (0..20)
                .map(|n| Net {
                    id: format!("x{n}"),
                    name: format!("x{n}"),
                    netclass: None,
                    track_width: None,
                    clearance: None,
                    via_diameter: None,
                    via_drill: None,
                })
                .collect();
            for f in &mut d.footprints {
                for p in &mut f.pads {
                    p.net = Some(format!("x{}", rng.below(20)));
                    p.layers = vec![1, 0];
                    p.shape = PadShape::Circle { diameter };
                }
            }
            let c = Config {
                placement: false,
                ..full(seed)
            };
            let s = run(&d, &c);
            assert_ne!(
                s.status,
                Status::Invalid,
                "seed {seed}: {:?}",
                s.diagnostics
            );
            assert_eq!(verify_solution(&d, &s), vec![], "seed {seed}");
        }
    }

    fn open_connections(s: &Solution) -> usize {
        s.unrouted
            .iter()
            .map(|u| {
                let first = u.reason.split(' ').next().unwrap_or("");
                first
                    .parse::<usize>()
                    .expect("reason starts with the count")
            })
            .sum()
    }

    #[test]
    fn result_does_not_depend_on_the_thread_count() {
        let d = chain(12, scattered);
        let with = |threads| {
            run(
                &d,
                &Config {
                    threads: Some(threads),
                    ..full(7)
                },
            )
        };
        assert_eq!(with(1), with(8));
    }

    #[test]
    fn optimizing_never_routes_worse_than_leaving_the_layout_alone() {
        for seed in 0..4u64 {
            let mut rng = crate::rng::Rng::new(seed);
            // A legal but cramped grid of parts with random connections, on one layer.
            let mut d = chain(20, |i| pt(4 + 6 * (i as i64 % 5), 3 + 5 * (i as i64 / 5)));
            d.board.outline = vec![pt(0, 0), pt(34, 0), pt(34, 22), pt(0, 22)];
            d.constraints.track_width = Some(400_000);
            for f in &mut d.footprints {
                for p in &mut f.pads {
                    p.net = Some(format!("n{}", rng.below(14)));
                }
            }
            let alone = run(
                &d,
                &Config {
                    placement: false,
                    ..full(seed)
                },
            );
            let joint = run(&d, &full(seed));
            assert_all_legal(&d, &joint);
            assert!(
                open_connections(&joint) <= open_connections(&alone),
                "seed {seed}: {} open after optimizing, {} before",
                open_connections(&joint),
                open_connections(&alone)
            );
        }
    }

    #[test]
    fn pads_outside_the_board_are_named_and_counted_sensibly() {
        let mut d = chain(4, |i| pt(-40, 5 + 8 * i as i64));
        for f in &mut d.footprints {
            f.locked = true;
        }
        let s = run(&d, &full(0));
        assert_eq!(s.unrouted.len(), 3);
        for u in &s.unrouted {
            assert!(u.reason.starts_with("1 of 1 connections"), "{}", u.reason);
            assert!(u.reason.contains("outside the board"), "{}", u.reason);
        }
    }

    #[test]
    fn every_net_is_routed_with_its_own_width_and_clearance() {
        let mut d = chain(12, scattered);
        // Power nets: wide tracks and more room. The rest keeps the board defaults.
        for n in d.nets.iter_mut().step_by(3) {
            n.track_width = Some(1_500_000);
            n.clearance = Some(600_000);
        }
        for seed in 0..3 {
            let s = run(&d, &full(seed));
            // The verifier checks widths and the larger clearance of every pair.
            assert_complete(&d, &s);
            for r in &s.routes {
                let net = d.nets.iter().find(|n| n.id == r.net).unwrap();
                // Stubs into a pad may be narrower; every other track has the net's width.
                let w = d.net_width(net);
                assert!(r.tracks.iter().all(|t| t.width <= w), "{}", r.net);
                assert!(r.tracks.iter().any(|t| t.width == w), "{}", r.net);
            }
        }
    }

    #[test]
    fn a_track_too_wide_for_its_pads_is_reported_with_its_width() {
        let mut d = chain(3, |i| pt(10 + 15 * i as i64, 30));
        d.nets[0].track_width = Some(4_000_000);
        let s = run(
            &d,
            &Config {
                placement: false,
                ..full(0)
            },
        );
        assert_all_legal(&d, &s);
        assert_eq!(s.unrouted.len(), 1);
        assert!(
            s.unrouted[0].reason.contains("4.000 mm"),
            "{}",
            s.unrouted[0].reason
        );
    }

    #[test]
    fn locked_tracks_are_kept_and_respected() {
        let mut d = chain(12, scattered);
        let mut wall = track("n0", 1);
        wall.id = Some("wall".into());
        wall.locked = true;
        (wall.start, wall.end) = (pt(15, 19), pt(45, 19));
        let mut old = track("n1", 1);
        old.id = Some("old".into());
        d.existing_copper.tracks = vec![wall, old];
        let c = Config {
            placement: false,
            ..full(0)
        };
        let s = run(&d, &c);
        assert_eq!(s.removed_copper, vec!["old".to_string()]);
        assert_honest_and_mostly_routed(&d, &s);
    }
}
