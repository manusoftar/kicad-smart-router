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
        assert_eq!(s.status, Status::Incomplete, "no router: never complete");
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
