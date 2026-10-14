//! Manufacturing intent (spec §16): requirements, `require`, targets,
//! `make`, `for:` links, the new units, and that a plain geometry file is
//! unaffected (P0).

use makeshift_eval::{Diagnostic, Options, Outcome, evaluate};
use makeshift_kernel::OcctKernel;
use makeshift_make::Status;

fn run(src: &str, defs: &[(&str, &str)]) -> Result<Outcome, Vec<Diagnostic>> {
    let mut k = OcctKernel::new();
    let o = Options {
        overrides: defs
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect(),
        ..Default::default()
    };
    evaluate(&mut k, src, &o).map_err(|f| f.diagnostics)
}

fn ok(src: &str) -> Outcome {
    run(src, &[]).unwrap_or_else(|d| panic!("{d:#?}"))
}

fn error(src: &str) -> String {
    match run(src, &[]) {
        Ok(_) => panic!("expected an error"),
        Err(d) => {
            let e: Vec<_> = d.into_iter().filter(|d| d.is_error()).collect();
            assert_eq!(e.len(), 1, "{e:#?}");
            e[0].message.clone()
        }
    }
}

fn status(o: &Outcome, body: &str, req: &str) -> (Status, Vec<String>) {
    let b = o.intent.bodies.iter().find(|b| b.body == body).unwrap();
    let s = b.statuses().iter().find(|s| s.name == req).unwrap();
    (s.status, s.notes.clone())
}

/// The research note's §7.1 example, in phase-1 syntax.
const BLOCK: &str = r#"makeshift 0.1

printer = fdm

shop = environment indoor
warm = temperature min: 5degC max: 45degC

param shaft_h = 20mm
param wall = 5mm min: printer.min_wall max: 10mm for: block.radial
param screw = m4

bearing_d = 22mm
bearing_w = 7mm

body block
  require shop
  require warm
  cost low

  base = box size: (56, 14, 6)
  tower = box size: (bearing_d + 2 * wall, 14, shaft_h + bearing_d / 2 + wall)
  fillet edge(base.top, tower.left) + edge(base.top, tower.right) r: 3 for: radial

  sketch bore on: tower.front
    seat = circle at: (0, shaft_h) d: bearing_d + printer.press_fit for: fit
  b = cut bore depth: bearing_w
  hole 12mm at: b.end.center on: b.end

  fit = accuracy on: b.side(seat) tol: 0.05mm
  radial = load 80N on: b.side(seat) dir: -z duty: cyclic

  hole screw at: [(-21, 0), (21, 0)] on: base.top fit: printer.hole_fit

make block with: printer
"#;

#[test]
fn bearing_block() {
    let o = ok(BLOCK);
    assert_eq!(o.intent.bodies.len(), 1);
    let b = &o.intent.bodies[0];
    let d = b.derivation.as_ref().unwrap();
    assert_eq!(d.material.as_ref().unwrap().value, "PLA");
    assert_eq!(d.settings[1].value, "4", "{:?}", d.settings);
    // written order: shop, warm, cost, fit, radial
    let names: Vec<&str> = b.statuses().iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["shop", "warm", "cost low", "fit", "radial"]);
    assert_eq!(status(&o, "block", "warm").0, Status::Met);
    let (s, notes) = status(&o, "block", "fit");
    assert_eq!(s, Status::Violated);
    assert!(
        notes.iter().any(|n| n == "addressed by: seat (line 25)"),
        "{notes:?}"
    );
    // links written before the requirement, and from top level, resolve
    let (s, notes) = status(&o, "block", "radial");
    assert_eq!(s, Status::Unverified);
    assert!(
        notes
            .iter()
            .any(|n| n == "addressed by: wall (line 9), fillet (line 22)"),
        "{notes:?}"
    );
    // the violation is a warning at the requirement
    let w: Vec<&str> = o.warnings.iter().map(|w| w.message.as_str()).collect();
    assert_eq!(
        w,
        [
            // upright, the top of the seat overhangs (spec §16.5)
            "fdm/overhang: `b.side(seat)` (line 26) overhangs up to 88deg over 115mm² as printed; as a bridge it would span 15mm, more than 10mm",
            "requirement `fit` of body `block` is violated: this target holds ±0.1mm in xy; required ±0.05mm",
        ]
    );
}

#[test]
fn intent_doesnt_change_geometry() {
    // P1: the same geometry with and without the intent lines
    let plain = r#"makeshift 0.1

body b
  box size: (20, 10, 4)
  fillet b.faces.edges r: 1
"#;
    let intent = r#"makeshift 0.1

printer = fdm
outside = environment outdoor

body b
  require outside
  box size: (20, 10, 4)
  fillet b.faces.edges r: 1 for: printer

make b with: printer
"#;
    let volume = |src: &str| {
        let mut k = OcctKernel::new();
        let o = evaluate(&mut k, src, &Options::default()).unwrap();
        let v = makeshift_kernel::Kernel::volume(&k, o.bodies[0].shape.unwrap()).unwrap();
        (o, v)
    };
    let (a, va) = volume(plain);
    let (b, vb) = volume(intent);
    assert!(a.intent.bodies.is_empty());
    assert!(a.warnings.is_empty());
    assert_eq!(va, vb);
    let d = b.intent.bodies[0].derivation.as_ref().unwrap();
    assert_eq!(d.material.as_ref().unwrap().value, "PETG");
}

#[test]
fn requirements_without_a_target_are_not_checked() {
    let o = ok("body b\n  box size: (1, 1, 1)\n  cost low\n");
    let b = &o.intent.bodies[0];
    assert!(b.derivation.is_none());
    assert_eq!(status(&o, "b", "cost low").0, Status::NotChecked);
    assert!(o.warnings.is_empty());
}

#[test]
fn a_target_without_requirements_derives_defaults() {
    let o = ok("printer = fdm\nbody b\n  box size: (1, 1, 1)\nmake b with: printer\n");
    let d = o.intent.bodies[0].derivation.as_ref().unwrap();
    assert_eq!(d.material.as_ref().unwrap().value, "PLA");
    assert!(o.intent.bodies[0].statuses().is_empty());
}

#[test]
fn overrides_win_and_are_checked() {
    let src = "printer = fdm\nbody b\n  box size: (10, 10, 10)\n  environment outdoor\nmake b with: printer material: pla perimeters: 5\n";
    let o = ok(src);
    let d = o.intent.bodies[0].derivation.as_ref().unwrap();
    let m = d.material.as_ref().unwrap();
    assert!(m.overridden);
    assert_eq!(m.value, "PLA");
    assert_eq!(status(&o, "b", "environment outdoor").0, Status::Violated);
    assert_eq!(o.warnings.len(), 1, "{:?}", o.warnings);
    assert!(
        error(
            "printer = fdm\nbody b\n  box size: (1, 1, 1)\nmake b with: printer material: wood\n"
        )
        .contains("`wood` is not an FDM material")
    );
    assert!(
        error("printer = fdm materials: [pla]\nbody b\n  box size: (1, 1, 1)\nmake b with: printer material: petg\n")
            .contains("doesn't have `petg`")
    );
}

#[test]
fn weight_uses_the_body_volume() {
    // 10 cm³ of PLA is 12.4 g
    let src = "printer = fdm\nbody b\n  box size: (10, 10, 100)\n  light = weight max: 20g\n  heavy = weight max: 0.005kg\nmake b with: printer\n";
    let o = ok(src);
    assert_eq!(status(&o, "b", "light").0, Status::Met);
    assert_eq!(status(&o, "b", "heavy").0, Status::Unverified);
}

#[test]
fn targets_are_values_and_param_options() {
    let src = r#"small = fdm nozzle: 0.25
big = fdm nozzle: 0.6
param target = small options: [small, big]
body b
  box size: (10, 10, target.min_wall)
assert target.process == fdm
make b with: target
"#;
    let o = ok(src);
    // the layer height follows the nozzle
    let t = |o: &Outcome| {
        o.intent.bodies[0].derivation.as_ref().unwrap().settings[0]
            .value
            .clone()
    };
    assert_eq!(t(&o), "0.13mm");
    let o = run(src, &[("target", "big")]).unwrap();
    assert_eq!(t(&o), "0.3mm");
    assert!(error("printer = fdm\nx = printer.nozzel\n").contains("no value `nozzel`"));
}

#[test]
fn units() {
    ok("assert 2kN == 2000N\nassert 1Nm == 1N * 1m\nassert 1kg == 1000g\nassert -20degC < 5degC\n");
    assert!(error("x = 5degC + 2\n").contains("unit error"));
    assert!(error("x = 5mm + 1N\n").contains("unit error"));
    let e = error("body b\n  box size: (1, 1, 1)\n  load 80\n");
    assert!(e.contains("expected force, found number"), "{e}");
}

#[test]
fn link_errors() {
    let e = error("body b\n  box size: (1, 1, 1) for: nope\n");
    assert!(e.contains("`for:` names `nope`"), "{e}");
    let e = error("w = 2\nbody b\n  box size: (1, 1, 1) for: w\n");
    assert!(e.contains("`w` is number"), "{e}");
    let e = error("param w = 2 for: b.shelf\nbody b\n  box size: (1, 1, 1)\n  shelve = load 10N\n");
    assert!(e.contains("has no requirement `shelf`"), "{e}");
    // a link to a later top-level requirement
    ok(
        "dry = environment indoor\nbody b\n  box size: (1, 1, 1) for: wet\n  require dry\nwet = environment wet\n",
    );
}

#[test]
fn placement_errors() {
    assert!(error("require x\n").contains("only allowed in a body"));
    assert!(error("body b\n  printer = fdm\n").contains("top-level value"));
    assert!(
        error("printer = fdm via: \"makerspace/prusa\"\n")
            .contains("no profile `makerspace/prusa`")
    );
    assert!(
        error("printer = fdm\nbody b\n  box size: (1, 1, 1)\nmake b with: printer\nmake b with: printer\n")
            .contains("already made")
    );
    assert!(error("x = load 10N on: xy\n").contains("must be written in their body"));
    assert!(error("environment inside\n").contains("neither bound nor a word"));
}

#[test]
fn loose_requirement_warns() {
    let o = ok("cost low\nbody b\n  box size: (1, 1, 1)\n");
    assert_eq!(o.warnings.len(), 1);
    assert!(o.warnings[0].message.contains("applies to no body"));
    assert!(o.intent.bodies.is_empty());
}

#[test]
fn syntax_vocabulary_matches_the_make_crate() {
    use makeshift_make::{Cost, Duty, Environment, Finish, FlexKind};
    use makeshift_syntax::signatures::{Words, signature, words};
    let fixed = |c, l| match words(c, l) {
        Some(Words::Fixed(w)) => w.to_vec(),
        other => panic!("{c}: {other:?}"),
    };
    assert_eq!(fixed("environment", None), Environment::WORDS);
    assert_eq!(fixed("load", Some("duty")), Duty::WORDS);
    assert_eq!(fixed("flex", Some("kind")), FlexKind::WORDS);
    assert_eq!(fixed("finish", None), Finish::WORDS);
    assert_eq!(fixed("cost", None), Cost::WORDS);
    assert_eq!(fixed("chemical", None), makeshift_make::CHEMICALS);
    assert_eq!(fixed("contact", None), makeshift_make::CONTACTS);
    assert_eq!(
        signature("fdm").unwrap().labels[1..],
        *makeshift_make::fdm::LABELS
    );
    assert_eq!(
        signature("laser").unwrap().labels[1..],
        *makeshift_make::laser::LABELS
    );
    // the processes that read their own labels (§16.8)
    use makeshift_make::Configure;
    fn names<T: Configure>() -> Vec<&'static str> {
        T::labels().iter().map(|(n, _)| *n).collect()
    }
    for (cmd, labels) in [
        ("resin", names::<makeshift_make::Resin>()),
        ("cnc_router", names::<makeshift_make::Router>()),
        ("sls", names::<makeshift_make::Powder>()),
        ("mjf", names::<makeshift_make::Powder>()),
    ] {
        assert_eq!(signature(cmd).unwrap().labels[1..], labels[..], "{cmd}");
    }
    // every process's `make` labels are in the signature
    let make = signature("make").unwrap().labels;
    for p in [
        &makeshift_make::Fdm::default() as &dyn makeshift_make::Process,
        &makeshift_make::Laser::default(),
        &makeshift_make::Resin::generic(),
        &makeshift_make::Router::generic(),
        &makeshift_make::Powder::generic(),
    ] {
        for l in p.make_labels() {
            assert!(make.contains(l), "{l}");
        }
    }
    assert!(make.contains(&"finish"), "a service's");
    assert_eq!(
        makeshift_syntax::signatures::PROCESSES,
        ["fdm", "laser", "resin", "cnc_router", "sls", "mjf"]
    );
}

#[test]
fn shared_requirement_sets_from_a_def() {
    let src = r#"def outdoor_set
  environment outdoor
  temperature min: -20degC max: 60degC
printer = fdm
body b
  box size: (1, 1, 1)
  outdoor_set
make b with: printer
"#;
    let o = ok(src);
    let d = o.intent.bodies[0].derivation.as_ref().unwrap();
    assert_eq!(d.material.as_ref().unwrap().value, "PETG");
    assert_eq!(o.intent.bodies[0].statuses().len(), 2);
}
