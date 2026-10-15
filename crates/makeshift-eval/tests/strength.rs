//! Strength estimates for `load … held:` (spec §16.9, ADR 0007) and the
//! remedies that reinforce a weak corner.

use makeshift_eval::{Diagnostic, Options, Outcome, evaluate, remedy};
use makeshift_kernel::OcctKernel;
use makeshift_make::{CheckOutcome, Status};

fn run(src: &str) -> Result<Outcome, Vec<Diagnostic>> {
    let mut k = OcctKernel::new();
    evaluate(&mut k, src, &Options::default()).map_err(|f| f.diagnostics)
}

fn status(o: &Outcome, name: &str) -> (Status, Vec<String>) {
    let s = o.intent.bodies[0]
        .statuses()
        .iter()
        .find(|s| s.name == name)
        .unwrap();
    (s.status, s.notes.clone())
}

fn strength(o: &Outcome) -> CheckOutcome {
    o.intent.bodies[0]
        .derivation
        .as_ref()
        .unwrap()
        .checks
        .iter()
        .find(|c| c.rule == "strength")
        .unwrap()
        .outcome
}

/// A shelf 60 × 20 × 4 on a wall plate, loaded on its top, held at the
/// back.
const SHELF: &str = "makeshift 0.1\n\nprinter = fdm\n\nbody shelf\n  base = box size: (60, 20, 4)\n  plate = box size: (4, 20, 50) at: (-28, 0, 0)\n  books = load 40N on: base.top dir: -z held: plate.left\n\nmake shelf with: printer\n";

#[test]
fn a_thin_shelf_breaks_at_its_inner_corner() {
    let o = run(SHELF).unwrap();
    assert_eq!(strength(&o), CheckOutcome::Fail);
    let (s, notes) = status(&o, "books");
    assert_eq!(s, Status::Violated);
    assert!(
        notes[0].starts_with("estimate: about ")
            && notes[0].contains("sharp inner corner between `base.top`"),
        "{notes:?}"
    );
    // a lighter load holds
    let o = run(&SHELF.replace("40N", "5N")).unwrap();
    assert_eq!(strength(&o), CheckOutcome::Pass);
    assert_eq!(status(&o, "books").0, Status::Estimated);
}

#[test]
fn a_gusset_or_a_thicker_shelf_fixes_it() {
    let mut k = OcctKernel::new();
    let rs = remedy::remedies(&mut k, SHELF, &Options::default()).unwrap();
    let g = rs
        .iter()
        .find(|r| r.kind == "gusset")
        .unwrap_or_else(|| panic!("{rs:#?}"));
    assert_eq!(g.rule, "strength");
    assert!(
        g.code
            .starts_with("gusset edge(base.top, plate.right) size: ")
            && g.code.ends_with("for: books"),
        "{}",
        g.code
    );
    let o = run(&remedy::apply(SHELF, g)).unwrap();
    assert_eq!(strength(&o), CheckOutcome::Pass);
    assert!(rs.iter().any(|r| r.kind == "thicken"), "{rs:#?}");
    // one of each kind, the gusset first
    assert_eq!(rs[0].kind, "gusset");
    assert_eq!(rs.iter().filter(|r| r.kind == "gusset").count(), 1);
}

#[test]
fn turning_the_part_helps_a_load_across_the_layers() {
    // an upright post, bent sideways: its root cut is a layer
    let src = "makeshift 0.1\n\nprinter = fdm\n\nbody post\n  p = box size: (10, 10, 80)\n  push = load 15N on: p.top dir: x held: p.bottom\n\nmake post with: printer\n";
    let o = run(src).unwrap();
    let (s, notes) = status(&o, "push");
    assert_eq!(s, Status::Violated, "{notes:?}");
    assert!(notes[0].contains("across the layers"), "{notes:?}");
    let mut k = OcctKernel::new();
    let rs = remedy::remedies(&mut k, src, &Options::default()).unwrap();
    let r = rs
        .iter()
        .find(|r| r.kind == "orient")
        .unwrap_or_else(|| panic!("{rs:#?}"));
    let o = run(&remedy::apply(src, r)).unwrap();
    assert_eq!(status(&o, "push").0, Status::Estimated);
}

#[test]
fn without_held_a_load_stays_unverified() {
    let src = SHELF.replace(" held: plate.left", "");
    let o = run(&src).unwrap();
    let (s, notes) = status(&o, "books");
    assert_eq!(s, Status::Unverified);
    assert!(notes[0].contains("write `held:`"), "{notes:?}");
    assert_eq!(strength(&o), CheckOutcome::NotChecked);
}

#[test]
fn held_needs_faces_and_on() {
    let e = |src: &str| -> String {
        let d = run(src).unwrap_err();
        d.into_iter().find(|d| d.is_error()).unwrap().message
    };
    assert!(e(&SHELF.replace("on: base.top ", "")).contains("`held:` needs `on:`"));
    assert!(e(&SHELF.replace("held: plate.left", "held: 4mm")).contains("`held:` takes faces"));
}

/// A beam out from a wall, a tongue above it fixed to the wall only, and a
/// post at the beam's tip 1mm from the tongue's end; pushed up at the tip.
const FORK: &str = "makeshift 0.1\n\nprinter = fdm\n\nbody fork\n  wall = box size: (5, 10, 30) at: (2.5, 0, 0)\n  beam = box size: (95, 10, 10) at: (52.5, 0, 0)\n  post = box size: (3, 10, 20) at: (98.5, 0, 10)\n  tongue = box size: (91, 10, 10) at: (50.5, 0, 20)\n  up = load 50N on: post.right dir: z held: wall.left\n\nmake fork with: printer\n";

#[test]
fn a_tongue_bearing_on_the_tip_carries_load() {
    // fixed at one end only, the tongue adds nothing: the beam bends alone
    let o = run(FORK).unwrap();
    let (s, notes) = status(&o, "up");
    assert_eq!(s, Status::Violated, "{notes:?}");
    // bearing on the post, beam and tongue bend as one deep section
    let joined = FORK.replace("  up = ", "  bear tongue.right on: post.left\n  up = ");
    let o = run(&joined).unwrap();
    let (s, notes) = status(&o, "up");
    assert_eq!(s, Status::Estimated, "{notes:?}");
}

#[test]
fn bear_takes_faces_of_its_body() {
    let e = |src: &str| -> String {
        let d = run(src).unwrap_err();
        d.into_iter().find(|d| d.is_error()).unwrap().message
    };
    let joined = |b: &str| FORK.replace("  up = ", &format!("  {b}\n  up = "));
    assert!(e(&joined("bear tongue.right")).contains("`bear` needs `on:`"));
    assert!(e(&joined("bear 4mm on: post.left")).contains("`bear` takes faces"));
    assert!(e(&format!("{FORK}bear fork.faces on: fork.faces\n")).contains("body block"));
}

#[test]
fn parts_joined_by_bear_are_no_disjoint_solids() {
    let two = "makeshift 0.1\n\nbody b\n  a = box size: (10, 10, 10)\n  c = box size: (10, 10, 10) at: (10.5, 0, 0)\n";
    let warned = |src: &str| {
        run(src)
            .unwrap()
            .warnings
            .iter()
            .any(|w| w.message.contains("disjoint solids"))
    };
    assert!(warned(two));
    assert!(!warned(&format!("{two}  bear a.right on: c.left\n")));
}
