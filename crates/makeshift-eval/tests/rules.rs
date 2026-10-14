//! Design rules and remedies (spec §16.5, §16.6): the FDM rules (minimum
//! wall, overhang, bed), the laser process (plate, stock, kerf, outline),
//! and verified rewrites that fix what the rules find.

use makeshift_eval::remedy::{self, Remedy};
use makeshift_eval::{Diagnostic, Options, Outcome, evaluate};
use makeshift_kernel::OcctKernel;
use makeshift_make::{CheckOutcome, Derivation};

fn run(src: &str) -> Result<Outcome, Vec<Diagnostic>> {
    let mut k = OcctKernel::new();
    evaluate(&mut k, src, &Options::default()).map_err(|f| f.diagnostics)
}

fn ok(src: &str) -> Outcome {
    run(src).unwrap_or_else(|d| panic!("{d:#?}"))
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

fn derivation<'o>(o: &'o Outcome, body: &str) -> &'o Derivation {
    o.intent
        .bodies
        .iter()
        .find(|b| b.body == body)
        .and_then(|b| b.derivation.as_ref())
        .unwrap()
}

fn outcome(d: &Derivation, rule: &str) -> CheckOutcome {
    d.checks.iter().find(|c| c.rule == rule).unwrap().outcome
}

fn remedies(src: &str) -> Vec<Remedy> {
    let mut k = OcctKernel::new();
    remedy::remedies(&mut k, src, &Options::default()).unwrap_or_else(|f| panic!("{f:#?}"))
}

#[test]
fn a_thin_wall_is_found_and_thickened() {
    let src = "makeshift 0.1\n\nprinter = fdm\n\nparam wall = 0.8mm\n\nbody plate\n  box size: (30, 20, wall)\n\nmake plate with: printer\n";
    let o = ok(src);
    let d = derivation(&o, "plate");
    assert_eq!(outcome(d, "fdm/min_wall"), CheckOutcome::Fail);
    let w = &o.warnings[0];
    assert!(w.message.starts_with("fdm/min_wall: the wall between `box@8.top` (line 8) and `box@8.bottom` (line 8) is 0.8mm thick"), "{}", w.message);
    // blamed at the box, the statement that made the faces
    assert_eq!(&src[w.range], "box size: (30, 20, wall)");
    let r = remedies(src);
    assert!(!r.is_empty());
    assert_eq!(r[0].kind, "thicken");
    assert_eq!(r[0].title, "raise `wall` from 0.8mm to 1.2mm");
    assert!(r[0].geometry);
    let fixed = remedy::apply(src, &r[0]);
    assert!(
        fixed.contains("param wall = 1.2mm for: printer\n"),
        "{fixed}"
    );
    let o = ok(&fixed);
    assert_eq!(
        outcome(derivation(&o, "plate"), "fdm/min_wall"),
        CheckOutcome::Pass
    );
    assert!(o.warnings.is_empty(), "{:?}", o.warnings);
}

#[test]
fn a_ceiling_overhangs_and_turning_fixes_it() {
    // a T upside down: the bar's underside hangs in the air
    let src = "makeshift 0.1\n\nprinter = fdm\n\nbody t\n  box size: (10, 10, 30) anchor: bottom\n  box at: (0, 0, 30) size: (40, 10, 5) anchor: bottom\n\nmake t with: printer\n";
    let o = ok(src);
    let d = derivation(&o, "t");
    assert_eq!(outcome(d, "fdm/overhang"), CheckOutcome::Fail);
    assert_eq!(outcome(d, "fdm/min_wall"), CheckOutcome::Pass);
    let r = remedies(src);
    let orient: Vec<&Remedy> = r.iter().filter(|r| r.kind == "orient").collect();
    assert!(!orient.is_empty(), "{r:#?}");
    assert!(!orient[0].geometry);
    // the lowest turn that fixes it: lying on its side
    assert!(orient[0].code.contains("rotate: ("), "{}", orient[0].code);
    let o = ok(&remedy::apply(src, orient[0]));
    assert_eq!(
        outcome(derivation(&o, "t"), "fdm/overhang"),
        CheckOutcome::Pass
    );
}

#[test]
fn small_holes_are_bridged() {
    let src = "printer = fdm\nbody b\n  p = box size: (30, 10, 20)\n  hole 6mm at: (0, 10) on: p.front depth: through\nmake b with: printer\n";
    let o = ok(src);
    let d = derivation(&o, "b");
    assert_eq!(
        outcome(d, "fdm/overhang"),
        CheckOutcome::Pass,
        "{:?}",
        d.checks
    );
    let c = d.checks.iter().find(|c| c.rule == "fdm/overhang").unwrap();
    assert!(c.note.as_deref().unwrap_or("").contains("bridged"), "{c:?}");
}

#[test]
fn the_bed_is_checked_when_given() {
    let src = "printer = fdm bed: (100, 100, 100)\nbody b\n  box size: (150, 20, 20)\nmake b with: printer\n";
    let d = ok(src);
    assert_eq!(outcome(derivation(&d, "b"), "fdm/bed"), CheckOutcome::Fail);
    // without `bed:` there is no bed rule
    let d = ok("printer = fdm\nbody b\n  box size: (150, 20, 20)\nmake b with: printer\n");
    assert!(
        derivation(&d, "b")
            .checks
            .iter()
            .all(|c| c.rule != "fdm/bed")
    );
}

const PANEL: &str = "makeshift 0.1

cutter = laser stock: [plywood_3mm, plywood_6mm]

body panel
  p = box size: (80, 50, 6)
  sketch holes on: p.top
    c = circle at: (0, 0) d: 20
  cut holes depth: through

make panel with: cutter
";

#[test]
fn a_laser_picks_stock_by_thickness() {
    let o = ok(PANEL);
    let d = derivation(&o, "panel");
    assert_eq!(d.process, "laser");
    assert_eq!(d.material.as_ref().unwrap().value, "birch plywood 6mm");
    assert_eq!(d.material.as_ref().unwrap().name, "stock");
    assert!(
        d.reasons
            .iter()
            .any(|r| r == "the plate is 6mm thick: excludes birch plywood 3mm"),
        "{:?}",
        d.reasons
    );
    for rule in ["laser/plate", "laser/thickness", "laser/min_web"] {
        assert_eq!(outcome(d, rule), CheckOutcome::Pass, "{rule}");
    }
    assert!(o.warnings.is_empty(), "{:?}", o.warnings);
    // an override must be stock this target has, and a thinner one fails
    let thin = PANEL.replace("with: cutter", "with: cutter stock: plywood_3mm");
    let o = ok(&thin);
    assert_eq!(
        outcome(derivation(&o, "panel"), "laser/thickness"),
        CheckOutcome::Fail
    );
    assert!(
        error(&PANEL.replace("with: cutter", "with: cutter stock: acrylic_3mm"))
            .contains("doesn't have `acrylic_3mm`")
    );
}

#[test]
fn a_laser_cuts_only_plates() {
    let src = "cutter = laser\nbody l\n  box size: (40, 6, 6) anchor: bottom_left\n  box size: (6, 6, 40) anchor: bottom_left\nmake l with: cutter\n";
    let o = ok(src);
    let d = derivation(&o, "l");
    assert_eq!(outcome(d, "laser/plate"), CheckOutcome::Fail);
    assert!(
        o.warnings[0]
            .message
            .starts_with("laser/plate: a laser cuts flat plates of one thickness"),
        "{:?}",
        o.warnings
    );
    // no automatic fix for that
    assert!(remedies(src).is_empty());
}

#[test]
fn a_plate_is_matched_to_the_stock() {
    let src = "makeshift 0.1\n\ncutter = laser stock: plywood_4mm\n\nt = 6mm\n\nbody panel\n  box size: (80, 50, t)\n\nmake panel with: cutter\n";
    let o = ok(src);
    assert_eq!(
        outcome(derivation(&o, "panel"), "laser/thickness"),
        CheckOutcome::Fail
    );
    let r = remedies(src);
    assert_eq!(r.len(), 1, "{r:#?}");
    assert_eq!(r[0].kind, "thickness");
    let fixed = remedy::apply(src, &r[0]);
    assert!(
        fixed.contains("t = cutter.thickness for: cutter\n"),
        "{fixed}"
    );
    assert!(ok(&fixed).warnings.is_empty());
}

#[test]
fn laser_values_and_labels() {
    let one = "cutter = laser stock: acrylic_3mm kerf: 0.1mm\nx = cutter.thickness + cutter.kerf\nassert x == 3.1mm\n";
    ok(one);
    assert!(error("cutter = laser\nx = cutter.thickness\n").contains("has 7 stocks"),);
    assert!(
        error(
            "cutter = laser\nbody b\n  box size: (10, 10, 3)\nmake b with: cutter perimeters: 3\n"
        )
        .contains("`perimeters:` doesn't apply to a laser target")
    );
    assert!(
        error("printer = fdm\nbody b\n  box size: (10, 10, 3)\nmake b with: printer stock: plywood_3mm\n")
            .contains("`stock:` doesn't apply to a fdm target")
    );
    assert!(error("cutter = laser via: \"x\"\n").contains("unsupported: machine profiles"));
}

#[test]
fn make_writes_the_process_files() {
    use makeshift_eval::render;
    let dir = std::env::temp_dir().join(format!("makeshift-rules-{}", std::process::id()));
    let o = ok(PANEL);
    let plan = render::plan(&o, &dir.join("panel.shift"), None, Some(&dir)).unwrap();
    let names: Vec<String> = plan
        .iter()
        .map(|f| f.path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    // the body has a `make`, so it isn't exported by default too
    assert_eq!(names, ["panel.svg", "panel.dxf"]);
    let mut k = OcctKernel::new();
    let o = evaluate(&mut k, PANEL, &Options::default()).unwrap();
    for f in &plan {
        render::write_file(&mut k, &o, f, render::MeshQuality::default()).unwrap();
    }
    let svg = std::fs::read_to_string(dir.join("panel.svg")).unwrap();
    assert!(svg.contains("width=\"80mm\" height=\"50mm\""), "{svg}");
    assert_eq!(svg.matches("<path").count(), 2, "{svg}");
    // deterministic
    let again = {
        let mut k = OcctKernel::new();
        let o = evaluate(&mut k, PANEL, &Options::default()).unwrap();
        render::write_file(&mut k, &o, &plan[0], render::MeshQuality::default()).unwrap();
        std::fs::read_to_string(dir.join("panel.svg")).unwrap()
    };
    assert_eq!(svg, again);
    // fdm writes the turned body as 3MF
    let src = "printer = fdm\nbody b\n  box size: (10, 20, 30)\nmake b with: printer rotate: (90, 0, 0)\n";
    let o = ok(src);
    let plan = render::plan(&o, &dir.join("b.shift"), None, Some(&dir)).unwrap();
    assert_eq!(plan.len(), 1);
    assert!(plan[0].path.ends_with("b.3mf"));
    assert_eq!(plan[0].groups[0].rotate[0], 90f64.to_radians());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn plain_files_have_no_rules() {
    // P0: no `make`, no checks and no new warnings
    let o = ok("body b\n  box size: (1, 1, 1)\n");
    assert!(o.intent.bodies.is_empty());
    assert!(o.makes.is_empty());
    assert!(o.warnings.is_empty());
}
