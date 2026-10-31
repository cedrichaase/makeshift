//! Diagnostics of reverse engineering phase 2 (concept
//! `docs/design/reverse-engineering.md` §3.9, §3.10): failing fillet and
//! chamfer edges are named, with a point and the earlier fillets they meet
//! (T8); a tool body of several solids doesn't warn (T9, spec §7).

use makeshift_eval::{Diagnostic, Options, evaluate};
use makeshift_kernel::OcctKernel;

/// OCCT's fillet builder is not thread-safe (it keeps static state: tests
/// running fillets in parallel gave different failures and once hung), so
/// the tests of this file run one at a time.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

fn errors(src: &str) -> Vec<Diagnostic> {
    let mut k = OcctKernel::new();
    match evaluate(&mut k, src, &Options::default()) {
        Ok(_) => panic!("expected a failure"),
        Err(f) => f.diagnostics.into_iter().filter(|d| d.is_error()).collect(),
    }
}

#[test]
fn a_fillet_too_large_names_the_edges_that_fail_alone() {
    let _serial = serial();
    let src = "\
makeshift 0.1

body b
  p = box size: (40, 30, 20)
  fillet p.front.edges r: 0.5
  fillet edge(p.top, p.left + p.right + p.back) r: 2
";
    let ds = errors(src);
    assert_eq!(ds.len(), 1, "{ds:?}");
    let d = &ds[0];
    assert!(d.message.contains("too large"), "{}", d.message);
    assert_eq!(d.notes.len(), 1, "{:?}", d.notes);
    let n = &d.notes[0];
    assert!(
        n.starts_with("3 edges; filleting them one at a time, 2 of them fail:"),
        "{n}"
    );
    assert!(
        n.contains(
            "`edge(p.top, p.left)` at (-20.000, 0.250, 20.000), meets the faces of the `fillet` at line 5 (r: 0.5)"
        ),
        "{n}"
    );
    assert!(n.contains("`edge(p.top, p.right)`"), "{n}");
    assert!(!n.contains("p.back"), "{n}");
    assert!(
        d.help
            .as_deref()
            .unwrap_or("")
            .contains("before the fillet"),
        "{:?}",
        d.help
    );
    // deterministic
    assert_eq!(errors(src), ds);
}

/// A fillet the body check blames (BRepCheck), reduced from the first
/// draft of example 25 (docs/research/reverse-engineering-step.md §2.1):
/// after a 0.3mm fillet along the slot floor, rounding the top's side
/// edges leaves an invalid solid, though each edge works alone.
const INVALID: &str = "\
makeshift 0.1

sketch clamp_side on: xz
  top = line from: (1mm, 17.2mm) to: (15.25mm, 22.89mm)
  rear = line from: top.end to: (30.25mm, -3.09mm)
  foot = line from: rear.end to: (9.25mm, -12.06mm)
  base = line from: foot.end to: (1mm, -12.24mm)
  split = line from: base.end to: top.start

body channel
  sketch tee on: xy.offset(-33mm)
    rect at: (-1.7mm, 0) size: (2mm, 8.5mm) anchor: left
  t = extrude tee by: 37mm
  rotate by: (0, -30deg, 0)
  move by: (15.25mm, 0, 22.89mm)

body clamp
  c = extrude clamp_side by: 22mm symmetric: true
  subtract channel
  slot_floor = clamp.faces.where(normal: (cos(30deg), 0, sin(30deg)))
  fillet edge(c.side(top), slot_floor.except(c.side(rear))) r: 0.3mm
  sides = clamp.faces.where(normal: y) + clamp.faces.where(normal: -y)
  fillet edge(c.side(top), sides) r: 2mm
";

#[test]
fn an_invalid_fillet_result_says_how_its_edges_fail() {
    let _serial = serial();
    let ds = errors(INVALID);
    assert_eq!(ds.len(), 1, "{ds:?}");
    let d = &ds[0];
    assert!(
        d.message
            .contains("fillet r: 2mm failed: the result is not a valid solid (BRepCheck failed)"),
        "{}",
        d.message
    );
    assert_eq!(d.notes.len(), 1, "{:?}", d.notes);
    assert!(
        d.notes[0].starts_with("6 edges; each works on its own"),
        "{}",
        d.notes[0]
    );
    assert!(d.help.is_some());
    assert_eq!(errors(INVALID), ds);
}

#[test]
fn a_fillet_that_works_has_no_notes() {
    let _serial = serial();
    let src = "\
makeshift 0.1

body b
  p = box size: (40, 30, 20)
  fillet p.top.edges r: 2
";
    let mut k = OcctKernel::new();
    let o = evaluate(&mut k, src, &Options::default()).unwrap();
    assert!(o.warnings.iter().all(|w| w.notes.is_empty()));
}

/// Spec §7 (2026-10-31): no disjoint-solids warning for a tool body.
fn disjoint_warnings(src: &str) -> Vec<String> {
    let mut k = OcctKernel::new();
    let o = evaluate(&mut k, src, &Options::default()).unwrap_or_else(|f| panic!("{f}"));
    o.warnings
        .iter()
        .filter(|w| w.message.contains("disjoint solids"))
        .map(|w| w.message.clone())
        .collect()
}

const TWO_PINS: &str = "\
makeshift 0.1

body pins
  cylinder d: 3 h: 30 at: (-10, 0, -5)
  cylinder d: 3 h: 30 at: (10, 0, -5)

body plate
  box size: (40, 20, 5)
  subtract pins
";

#[test]
fn a_tool_body_of_several_solids_does_not_warn() {
    let _serial = serial();
    let src = format!("{TWO_PINS}\nexport plate\n");
    assert_eq!(disjoint_warnings(&src), Vec::<String>::new());
    // without an `export` every body is exported, the tool too
    assert_eq!(
        disjoint_warnings(TWO_PINS),
        ["body `pins` consists of 2 disjoint solids"]
    );
    // exported, it warns
    let src = format!("{TWO_PINS}\nexport plate\nexport pins file: \"pins.stl\"\n");
    assert_eq!(
        disjoint_warnings(&src),
        ["body `pins` consists of 2 disjoint solids"]
    );
    // a body that is never an operand still warns
    let src = format!(
        "{TWO_PINS}\nbody spare\n  box size: (2, 2, 2)\n  box size: (2, 2, 2) at: (10, 0, 0)\n\nexport plate\n"
    );
    assert_eq!(
        disjoint_warnings(&src),
        ["body `spare` consists of 2 disjoint solids"]
    );
}

/// OCCT's `BRepFilletAPI_MakeFillet::Build` dies of SIGSEGV on this second
/// fillet (a null 2D curve in `BRepBlend_SurfRstConstRad`, where its
/// rounds meet the r 0.5 fillet across a 2 mm wall). The facade turns the
/// fault into an error, so this is a diagnostic at the fillet, not a
/// crashed process (which would kill this test binary).
#[test]
fn a_fillet_that_crashes_occt_is_a_diagnostic() {
    let _serial = serial();
    let src = "\
makeshift 0.1

body b
  p = box size: (40, 30, 20)
  sketch s on: p.top
    rect at: (0, 0) size: (10, 26)
  ch = cut s depth: 5
  fillet ch.end.edges r: 0.5
  fillet p.top.edges r: 2
";
    let ds = errors(src);
    assert_eq!(ds.len(), 1, "{ds:?}");
    let d = &ds[0];
    let start = usize::from(d.range.start());
    assert_eq!(&src[start..start + 23], "fillet p.top.edges r: 2", "{d:?}");
    assert!(d.message.starts_with("fillet r: 2"), "{}", d.message);
    // and again: the handler stays usable after a caught fault
    assert_eq!(errors(src), ds);
}

// --- T14: remedies for evaluation failures ---------------------------------

fn failure_remedies(src: &str) -> Vec<makeshift_eval::remedy::Remedy> {
    let mut k = makeshift_kernel::MemoKernel::new(OcctKernel::new());
    let f = match evaluate(&mut k, src, &Options::default()) {
        Ok(_) => panic!("expected a failure"),
        Err(f) => f,
    };
    makeshift_eval::remedy::failure_remedies(&mut k, src, &Options::default(), &f)
}

fn evaluates(src: &str) -> bool {
    let mut k = OcctKernel::new();
    evaluate(&mut k, src, &Options::default()).is_ok()
}

/// Log 2.1: rounding the top before `subtract channel` is the fix, and it
/// is offered first.
#[test]
fn the_log_2_1_failure_gets_fillet_earlier_first() {
    let _serial = serial();
    let rs = failure_remedies(INVALID);
    let ids: Vec<&str> = rs.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(
        rs.first().map(|r| r.kind),
        Some("fillet-earlier"),
        "{ids:?}"
    );
    let r = &rs[0];
    assert_eq!(r.id, "fillet-earlier@23", "{ids:?}");
    assert_eq!(r.rule, "evaluation");
    assert!(!r.geometry);
    assert!(r.title.contains("subtract channel"), "{}", r.title);
    let fixed = makeshift_eval::remedy::apply(INVALID, r);
    // the fillet and the `sides` it uses now come before the subtract
    let fillet = fixed.find("fillet edge(c.side(top), sides)").unwrap();
    let sides = fixed.find("sides = ").unwrap();
    let subtract = fixed.find("subtract channel").unwrap();
    assert!(sides < fillet && fillet < subtract, "{fixed}");
    assert!(evaluates(&fixed), "{fixed}");
    // deterministic
    assert_eq!(failure_remedies(INVALID), rs);
}

#[test]
fn a_fillet_too_large_gets_a_smaller_radius() {
    let _serial = serial();
    let src = "\
makeshift 0.1

body b
  p = box size: (40, 30, 20)
  fillet p.front.edges r: 0.5
  fillet edge(p.top, p.left + p.right + p.back) r: 2
";
    let rs = failure_remedies(src);
    let ids: Vec<&str> = rs.iter().map(|r| r.id.as_str()).collect();
    let r = rs
        .iter()
        .find(|r| r.kind == "fillet-smaller")
        .unwrap_or_else(|| panic!("{ids:?}"));
    assert_eq!(r.id, "fillet-smaller@6");
    assert!(r.geometry);
    let fixed = makeshift_eval::remedy::apply(src, r);
    assert!(evaluates(&fixed), "{fixed}");
    let line = fixed.lines().nth(5).unwrap();
    let v: f64 = line
        .rsplit("r: ")
        .next()
        .unwrap()
        .trim_end_matches("mm")
        .parse()
        .unwrap();
    assert!(v > 0.0 && v < 2.0, "{line}");
    // the next 0.1mm step up fails
    let up = fixed.replace(
        &format!("r: {}mm", makeshift_eval::value::fmt_num(v)),
        &format!("r: {}mm", makeshift_eval::value::fmt_num(v + 0.1)),
    );
    assert!(!evaluates(&up), "{up}");
    // the split by `+` terms is tried too: every remedy is verified
    for r in &rs {
        assert!(
            evaluates(&makeshift_eval::remedy::apply(src, r)),
            "{}",
            r.id
        );
    }
}

#[test]
fn the_failure_diagnostic_points_to_remedies() {
    let _serial = serial();
    let ds = errors(INVALID);
    let help = ds[0].help.as_deref().unwrap_or("");
    assert!(help.contains("`makeshift remedies FILE`"), "{help}");
}
