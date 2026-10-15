//! The features remedies want (spec §6.3, §7.1, phase 5 of ADR 0006):
//! `teardrop`, `pocket`, `dogbone` and `gusset`, and the remedies that
//! write them.

use makeshift_eval::{Diagnostic, Options, Outcome, evaluate, remedy};
use makeshift_kernel::{Kernel, OcctKernel};
use makeshift_make::CheckOutcome;

fn run(src: &str) -> Result<(OcctKernel, Outcome), Vec<Diagnostic>> {
    let mut k = OcctKernel::new();
    let o = evaluate(&mut k, src, &Options::default()).map_err(|f| f.diagnostics)?;
    Ok((k, o))
}

/// The volume of each body, mm³.
fn volumes(src: &str) -> Vec<f64> {
    let (k, o) = run(src).unwrap_or_else(|d| panic!("{d:#?}"));
    o.bodies
        .iter()
        .map(|b| k.volume(b.shape.unwrap()).unwrap())
        .collect()
}

fn error(src: &str) -> String {
    match run(src) {
        Ok(_) => panic!("expected an error"),
        Err(d) => {
            let e: Vec<_> = d.into_iter().filter(|d| d.is_error()).collect();
            assert_eq!(e.len(), 1, "{e:#?}");
            e[0].message.clone()
        }
    }
}

fn near(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol, "{a} vs {b}");
}

fn rule(o: &Outcome, rule: &str) -> CheckOutcome {
    o.intent.bodies[0]
        .derivation
        .as_ref()
        .unwrap()
        .checks
        .iter()
        .find(|c| c.rule == rule)
        .unwrap()
        .outcome
}

const HOLE: &str = "makeshift 0.1\n\nprinter = fdm\n\nbody b\n  blk = box size: (30, 20, 30)\n  sketch hole on: blk.front\n    circle at: (0, 15) d: 20\n  cut hole depth: through\n\nmake b with: printer\n";

#[test]
fn a_teardrop_is_a_circle_with_a_point() {
    // a 45deg point adds (sqrt(2) - 1) r² - (pi/4 - 1/2) r²... measured
    // against its plain parts: the circle, plus the square's corner
    let r: f64 = 10.0;
    let src = |e: &str| {
        format!(
            "makeshift 0.1\n\nsketch s on: xy\n  t = {e}\n\nbody b\n  extrude s by: 1\n  assert t.d == 20mm\n"
        )
    };
    let v = volumes(&src("teardrop at: (0, 0) d: 20"))[0];
    // circle + the kite between the tangent points and the tip, minus the
    // circle's quarter it covers: r² (1 + pi * 3 / 4)
    near(v, r * r * (1.0 + 0.75 * std::f64::consts::PI), 0.5);
    let capped = volumes(&src("teardrop at: (0, 0) d: 20 cap: 10"))[0];
    assert!(capped < v, "{capped} < {v}");
    assert!(error(&src("teardrop d: 20 angle: 90deg")).contains("between 0 and 90deg"));
    assert!(error(&src("teardrop d: 20 cap: 5")).contains("inside the circle"));
}

#[test]
fn teardrops_print_without_support_and_remedies_write_them() {
    let (_, o) = run(HOLE).unwrap();
    assert_eq!(rule(&o, "fdm/overhang"), CheckOutcome::Fail);
    let mut k = OcctKernel::new();
    let rs = remedy::remedies(&mut k, HOLE, &Options::default()).unwrap();
    assert_eq!(rs[0].kind, "teardrop", "{rs:#?}");
    let fixed = remedy::apply(HOLE, &rs[0]);
    assert!(
        fixed.contains("teardrop at: (0, 15) d: 20 for: printer"),
        "{fixed}"
    );
    let (_, o) = run(&fixed).unwrap();
    assert_eq!(rule(&o, "fdm/overhang"), CheckOutcome::Pass);
    // turned on its back, the point goes the other way in the sketch
    let turned = HOLE.replace(
        "make b with: printer",
        "make b with: printer rotate: (0, 180deg, 0)",
    );
    let rs = remedy::remedies(&mut k, &turned, &Options::default()).unwrap();
    let t = rs.iter().find(|r| r.kind == "teardrop").unwrap();
    assert!(t.code.contains("tip: -90deg"), "{}", t.code);
}

#[test]
fn pockets_cut_whole_cells() {
    let plate = "makeshift 0.1\n\nbody b\n  p = box size: (100, 50, 6)\n";
    let v0 = volumes(plate)[0];
    // 20mm squares, 5mm ribs and margin: three fit
    let v = volumes(&format!(
        "{plate}  pocket p.top pattern: grid cell: 20 rib: 5 depth: 4\n"
    ))[0];
    near(v0 - v, 3.0 * 20.0 * 20.0 * 4.0, 1e-3);
    // through, with rounded cells, references the walls
    let v = volumes(&format!(
        "{plate}  h = pocket p.top pattern: hex cell: 12 rib: 3 depth: through round: 1\n  fillet h.walls.edges.max(z) r: 0.5\n"
    ))[0];
    assert!(v < v0);
    assert!(
        error(&format!(
            "{plate}  pocket p.top pattern: grid cell: 60 rib: 5 depth: 4\n"
        ))
        .contains("no whole grid cell of 60 fits")
    );
    assert!(
        error(&format!(
            "{plate}  pocket p.top pattern: star cell: 6 rib: 1 depth: 1\n"
        ))
        .contains("`star`")
    );
}

#[test]
fn dogbones_relieve_inner_corners() {
    let tray = "makeshift 0.1\n\nbody t\n  b = box size: (60, 40, 12)\n  sketch s on: b.top\n    rect size: (30, 20)\n  c = cut s depth: 6\n";
    let v0 = volumes(tray)[0];
    let v = volumes(&format!("{tray}  dogbone c.edges.parallel(z) d: 6\n"))[0];
    // per corner, the two circle segments beyond the walls: r² (pi/2 - 1)
    let r: f64 = 3.0;
    near(
        v0 - v,
        4.0 * 6.0 * r * r * (std::f64::consts::FRAC_PI_2 - 1.0),
        0.5,
    );
    assert!(error(&format!("{tray}  dogbone b.edges.parallel(z) d: 6\n")).contains("outer one"));
}

#[test]
fn gussets_fill_inner_corners() {
    let l = "makeshift 0.1\n\nbody b\n  base = box size: (40, 30, 4)\n  wall = box size: (4, 30, 40) at: (-18, 0, 0)\n";
    let v0 = volumes(l)[0];
    let v = volumes(&format!(
        "{l}  g = gusset edge(base.top, wall.right) size: 15 thickness: 3 count: 2\n"
    ))[0];
    near(v - v0, 2.0 * 15.0 * 15.0 / 2.0 * 3.0, 1e-3);
    let v = volumes(&format!(
        "{l}  gusset edge(base.top, wall.right) size: (20, 10) thickness: 3\n"
    ))[0];
    near(v - v0, 20.0 * 10.0 / 2.0 * 3.0, 1e-3);
    assert!(
        error(&format!(
            "{l}  gusset edge(base.top, base.front) size: 5 thickness: 2\n"
        ))
        .contains("outer one")
    );
    assert!(
        error(&format!(
            "{l}  gusset edge(base.top, wall.right) size: 5 thickness: 20 count: 2\n"
        ))
        .contains("don't fit")
    );
}

#[test]
fn a_shell_without_an_opening_is_a_closed_hollow() {
    let v = volumes(
        "makeshift 0.1\n\nbody b\n  box size: (30, 20, 20)\n  s = shell thickness: 2\n  assert s.inner.count == 6\n",
    )[0];
    near(v, 30.0 * 20.0 * 20.0 - 26.0 * 16.0 * 16.0, 1e-3);
}

#[test]
fn closed_voids_get_drain_holes() {
    let src = "makeshift 0.1\n\nprinter = resin\n\nbody b\n  blk = box size: (30, 20, 20)\n  shell thickness: 2\n\nmake b with: printer\n";
    let (_, o) = run(src).unwrap();
    assert_eq!(rule(&o, "resin/drain"), CheckOutcome::Fail);
    let mut k = OcctKernel::new();
    let rs = remedy::remedies(&mut k, src, &Options::default()).unwrap();
    let r = rs
        .iter()
        .find(|r| r.kind == "drain")
        .unwrap_or_else(|| panic!("{rs:#?}"));
    assert!(
        r.code.contains("hole printer.drain_d at: [") && r.code.contains("on: blk.bottom"),
        "{}",
        r.code
    );
    let (_, o) = run(&remedy::apply(src, r)).unwrap();
    assert_eq!(rule(&o, "resin/drain"), CheckOutcome::Pass);
    // the same for powder: escape holes
    let sls = src.replace("printer = resin", "printer = sls");
    let rs = remedy::remedies(&mut k, &sls, &Options::default()).unwrap();
    let r = rs.iter().find(|r| r.kind == "drain").unwrap();
    assert!(r.code.contains("printer.escape_d"), "{}", r.code);
}

#[test]
fn a_violated_weight_gets_pockets() {
    let src = "makeshift 0.1\n\ncutter = laser stock: plywood_6mm\n\nbody plate\n  light = weight max: 50g\n  p = box size: (200, 120, 6)\n\nmake plate with: cutter\n";
    let mut k = OcctKernel::new();
    let rs = remedy::remedies(&mut k, src, &Options::default()).unwrap();
    let r = rs
        .iter()
        .find(|r| r.kind == "lighten")
        .unwrap_or_else(|| panic!("{rs:#?}"));
    assert_eq!(r.rule, "weight");
    assert!(
        r.code.contains("pocket p.top pattern: hex") && r.code.contains("for: light"),
        "{}",
        r.code
    );
    let (_, o) = run(&remedy::apply(src, r)).unwrap();
    let d = o.intent.bodies[0].derivation.as_ref().unwrap();
    let light = d.statuses.iter().find(|s| s.name == "light").unwrap();
    assert_eq!(light.status, makeshift_make::Status::Met);
}

#[test]
fn holes_with_a_tip_are_teardrops() {
    let src = "makeshift 0.1\n\nprinter = fdm\n\nbody b\n  blk = box size: (30, 20, 30)\n  hole 20mm at: (0, 15) on: blk.front\n\nmake b with: printer\n";
    let v0 = volumes(src)[0];
    let tipped = src.replace("on: blk.front", "on: blk.front tip: 90deg");
    let v = volumes(&tipped)[0];
    // the point adds a square's corner minus a quarter circle: r² (1 - pi/4)
    near(
        v0 - v,
        20.0 * 100.0 * (1.0 - std::f64::consts::FRAC_PI_4),
        0.5,
    );
    let (_, o) = run(&tipped).unwrap();
    assert_eq!(rule(&o, "fdm/overhang"), CheckOutcome::Pass);
    let mut k = OcctKernel::new();
    let rs = remedy::remedies(&mut k, src, &Options::default()).unwrap();
    assert_eq!(rs[0].kind, "teardrop", "{rs:#?}");
    assert_eq!(rs.iter().filter(|r| r.kind == "teardrop").count(), 1);
    assert!(
        rs[0].code.contains("tip: 90deg for: printer"),
        "{}",
        rs[0].code
    );
    assert!(
        error(
            &src.replace("hole 20mm", "hole m3")
                .replace("on: blk.front", "on: blk.front style: nut tip: 90deg")
        )
        .contains("unsupported: `tip:` with `style: nut`")
    );
}

#[test]
fn resin_cups_open_towards_the_film() {
    let tray = "makeshift 0.1\n\nprinter = resin\n\nbody b\n  t = box size: (40, 30, 10)\n  sketch s on: t.top\n    rect size: (30, 20)\n  cut s depth: 6\n\nmake b with: printer\n";
    let (_, o) = run(tray).unwrap();
    assert_eq!(rule(&o, "resin/cup"), CheckOutcome::Fail);
    // printed upside down, the well opens towards the plate
    let flipped = tray.replace(
        "make b with: printer",
        "make b with: printer rotate: (180deg, 0, 0)",
    );
    let (_, o) = run(&flipped).unwrap();
    assert_eq!(rule(&o, "resin/cup"), CheckOutcome::Pass);
}
