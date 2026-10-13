//! Sketch entities, profiles and constraints evaluated end to end (spec
//! §6.3–§6.5): `arc through:`, `polyline round:`, `offset`, `s.only(...)`,
//! `s.region_near(p)` and `symmetric(...)`.

use std::f64::consts::PI;

use makeshift_eval::{Diagnostic, Options, Outcome, evaluate};
use makeshift_kernel::{Kernel, OcctKernel};

fn eval(src: &str) -> (OcctKernel, Outcome) {
    let mut k = OcctKernel::new();
    let out = evaluate(&mut k, src, &Options::default()).unwrap_or_else(|f| panic!("{f}\n{src}"));
    (k, out)
}

/// Volume of body `name`, which must be a valid solid.
fn volume(src: &str, name: &str) -> f64 {
    let (k, o) = eval(src);
    let b = o.bodies.iter().find(|b| b.name == name).expect("body");
    let s = b.shape.expect("material");
    assert!(k.is_valid(s).unwrap(), "{name}: invalid solid");
    k.volume(s).unwrap()
}

fn fail(src: &str) -> Diagnostic {
    let mut k = OcctKernel::new();
    match evaluate(&mut k, src, &Options::default()) {
        Ok(_) => panic!("expected an error\n{src}"),
        Err(f) => f.diagnostics.into_iter().find(|d| d.is_error()).unwrap(),
    }
}

/// The source text a diagnostic points at.
fn at<'a>(src: &'a str, d: &Diagnostic) -> &'a str {
    &src[d.range]
}

#[track_caller]
fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol, "{a} vs expected {b} (±{tol})");
}

// ------------------------------------------------------------ arc through --

#[test]
fn three_point_arc_makes_a_half_disc() {
    let src = "\
makeshift 0.1

sketch s on: xy
  base = line from: (-10, 0) to: (10, 0)
  top = arc from: base.end through: (0, 10) to: base.start

body b
  e = extrude s by: 2
  fillet edge(e.end, e.side(top)) r: 0.5
";
    let src_plain = src.replace("  fillet edge(e.end, e.side(top)) r: 0.5\n", "");
    close(volume(&src_plain, "b"), PI * 100.0 / 2.0 * 2.0, 1e-6);
    // the arc's faces are named after it
    assert!(volume(src, "b") < PI * 100.0);
    // a continuation line can start with `through:`
    let cont = src_plain.replace(
        "top = arc from: base.end through: (0, 10) to: base.start",
        "top = arc from: base.end\n      through: (0, 10)\n      to: base.start",
    );
    close(volume(&cont, "b"), PI * 100.0, 1e-6);
}

// ---------------------------------------------------------- polyline round --

#[test]
fn closed_polyline_rounds_every_corner() {
    let src = "\
sketch s
  p = polyline points: [(0, 0), (20, 0), (20, 20), (0, 20)] closed: true round: 3
body b
  extrude s by: 1
";
    close(volume(src, "b"), 400.0 - (4.0 - PI) * 9.0, 1e-6);
}

#[test]
fn open_polyline_rounds_interior_corners_only() {
    // an L-shaped open polyline closed by a line: only its middle corner
    // is rounded, the ends meet the line sharply
    let src = "\
sketch s
  p = polyline points: [(0, 10), (0, 0), (10, 0)] round: 2
  l = line from: (10, 0) to: (0, 10)
body b
  extrude s by: 1
";
    close(volume(src, "b"), 50.0 - (1.0 - PI / 4.0) * 4.0, 1e-6);
}

#[test]
fn polyline_round_too_large_points_at_round() {
    let src = "\
sketch s
  p = polyline points: [(0, 0), (20, 0), (20, 4), (0, 4)] closed: true round: 3
body b
  extrude s by: 1
";
    let d = fail(src);
    assert_eq!(at(src, &d), "3");
    assert!(
        d.message.contains("too large") && d.message.contains("at most 2mm"),
        "{}",
        d.message
    );
}

// ---------------------------------------------------------------- offset --

#[test]
fn offset_outward_rounds_corners() {
    let src = "\
sketch s
  r = rect size: (20, 10) construction: true
  o = offset r by: 2
body b
  extrude s by: 1
";
    close(volume(src, "b"), 24.0 * 14.0 - (4.0 - PI) * 4.0, 1e-6);
}

#[test]
fn offset_inward_is_a_hole_and_keeps_its_subject() {
    // the subject stays in the profile; the inward offset sits inside it
    // and so is a hole (§6.4): a 2 mm wall
    let src = "\
sketch s
  r = rect size: (20, 10) round: 3
  o = offset r by: -2
body b
  e = extrude s by: 1
  fillet edge(e.end, e.side(o)) r: 0.3
";
    let wall = |src: &str| volume(src, "b");
    let plain = src.replace("  fillet edge(e.end, e.side(o)) r: 0.3\n", "");
    let outer = 200.0 - (4.0 - PI) * 9.0;
    let inner = 16.0 * 6.0 - (4.0 - PI) * 1.0;
    close(wall(&plain), outer - inner, 1e-6);
    // the offset's faces are named after it
    assert!(wall(src) < outer - inner);
}

#[test]
fn offset_of_a_circle_and_of_broadcast_entities() {
    let src = "\
sketch s
  holes = circle at: [(0, 0), (20, 0)] d: 4 construction: true
  rings = offset holes by: 1
body b
  extrude s by: 1
";
    close(volume(src, "b"), 2.0 * PI * 9.0, 1e-6);
}

#[test]
fn offset_in_region_arithmetic() {
    let src = "\
sketch s
  c = circle d: 10
  o = offset c by: 3
  ring = o - c
body b
  extrude ring by: 1
";
    close(volume(src, "b"), PI * (64.0 - 25.0), 1e-6);
}

#[test]
fn offset_errors() {
    let open = "\
sketch s
  l = line from: (0, 0) to: (10, 0)
  o = offset l by: 1
";
    let d = fail(open);
    assert_eq!(at(open, &d), "l");
    assert!(d.message.contains("closed entity"), "{}", d.message);

    let empty = "\
sketch s
  r = rect size: (10, 4)
  o = offset r by: -2.5
";
    let d = fail(empty);
    assert_eq!(at(empty, &d), "-2.5");
    assert!(d.message.contains("leaves nothing"), "{}", d.message);

    let missing = "sketch s\n  r = rect size: (10, 4)\n  o = offset r\n";
    assert!(fail(missing).message.contains("needs `by:`"));
}

// ------------------------------------------------ only and region_near --

const PLATE: &str = "\
sketch s
  r = rect size: (40, 20)
  hole = circle d: 6
  island = circle d: 2
  tab = rect at: (40, 0) size: (10, 10)
";

#[test]
fn only_restricts_the_profile() {
    let full = 800.0 - PI * 9.0 + PI + 100.0;
    close(
        volume(&format!("{PLATE}body b\n  extrude s by: 1\n"), "b"),
        full,
        1e-6,
    );
    // the rect alone: no hole
    let only_r = format!("{PLATE}body b\n  extrude s.only(r) by: 1\n");
    close(volume(&only_r, "b"), 800.0, 1e-6);
    // the rect and the circle, classified among themselves
    let r_hole = format!("{PLATE}body b\n  extrude s.only(r, hole) by: 1\n");
    close(volume(&r_hole, "b"), 800.0 - PI * 9.0, 1e-6);
    // lists work, and the result is a region operand
    let ops = format!("{PLATE}body b\n  extrude s.only([r, tab]) - island by: 1\n");
    close(volume(&ops, "b"), 900.0 - PI, 1e-6);
}

#[test]
fn region_near_picks_one_region() {
    let pick = |p: &str| {
        volume(
            &format!("{PLATE}body b\n  extrude s.region_near({p}) by: 1\n"),
            "b",
        )
    };
    // inside the plate: the plate with its hole, without the island
    close(pick("(10, 5)"), 800.0 - PI * 9.0, 1e-6);
    // the island
    close(pick("(0.2, 0)"), PI, 1e-6);
    // the tab
    close(pick("(42, 0)"), 100.0, 1e-6);
    // in the hole, nearer the island than the hole's edge
    close(pick("(0, 1.2)"), PI, 1e-6);
    // outside everything: the nearest region
    close(pick("(60, 0)"), 100.0, 1e-6);
    // two picks combined
    let both =
        format!("{PLATE}body b\n  extrude s.region_near((42, 0)) + s.region_near((0, 0)) by: 1\n");
    close(volume(&both, "b"), 100.0 + PI, 1e-6);
}

#[test]
fn only_errors() {
    let other = format!("{PLATE}sketch t\n  c = circle d: 1\nbody b\n  extrude s.only(c) by: 1\n");
    let d = fail(&other);
    assert!(
        d.message.contains("not an entity of sketch `s`"),
        "{}",
        d.message
    );
    assert_eq!(at(&other, &d), "c");
    let none = format!("{PLATE}body b\n  extrude s.only() by: 1\n");
    assert!(fail(&none).message.contains("at least one"));
}

// -------------------------------------------------------------- symmetric --

#[test]
fn symmetric_lines_mirror_their_end_points() {
    let src = "\
sketch s
  axis = line from: (0, 0) to: (0, 10) construction: true
  a = line from: (0, 10) to: ~(-5, 1)
  b = line from: (0, 10) to: ~(7, -1)
  base = line from: a.end to: b.end
  constrain symmetric(a, b, about: axis)
  constrain a.end == (-6, 0)
body t
  extrude s by: 1
";
    close(volume(src, "t"), 60.0, 1e-4);
}

#[test]
fn symmetric_points_and_labelled_predicate_arguments() {
    // a rectangle-ish quad whose right side mirrors its left about x = 5
    let src = "\
sketch s
  axis = line from: (5, 0) to: (5, 1) construction: true
  l = line from: (0, 0) to: (0, 4)
  r = line from: ~(9, 1) to: ~(11, 3)
  top = line from: l.end to: r.end
  bottom = line from: r.start to: l.start
  constrain symmetric(l.start, r.start, about: axis)
  constrain symmetric(about: axis, a: l.end, b: r.end)
  constrain parallel(b: r, a: l)
body t
  extrude s by: 1
";
    close(volume(src, "t"), 40.0, 1e-4);

    let bad = src.replace("about: axis, a:", "around: axis, a:");
    let d = fail(&bad);
    assert!(
        d.message.contains("has no argument `around:`"),
        "{}",
        d.message
    );
    let twice = src.replace("parallel(b: r, a: l)", "parallel(l, a: l)");
    assert!(fail(&twice).message.contains("given twice"));
    let missing = src.replace("parallel(b: r, a: l)", "parallel(a: l)");
    assert!(fail(&missing).message.contains("needs `b`"));
}

// ------------------------------------------------------ entity edge members --

const STAND: &str = "\
makeshift 0.1

sketch footprint on: xy
  base = rect at: (0, -2.5) size: (50, 115)

body stand
  plate = extrude footprint by: 25
  sketch back on: plate.end
    rect at: base.bottom.mid size: (base.w, 35) anchor: bottom
  extrude back by: 75
";

#[test]
fn rect_edge_mid_places_like_the_corner() {
    let corner = STAND.replace(
        "rect at: base.bottom.mid size: (base.w, 35) anchor: bottom",
        "rect at: base.corners[0] size: (base.w, 35) anchor: bottom_left",
    );
    let shape = |src: &str| {
        let (k, o) = eval(src);
        let b = o.bodies.iter().find(|b| b.name == "stand").expect("body");
        let s = b.shape.expect("material");
        assert!(k.is_valid(s).unwrap());
        let m = k.mesh(s, 0.1).unwrap();
        (k.volume(s).unwrap(), k.bbox(s).unwrap(), m)
    };
    let (v1, bb1, m1) = shape(STAND);
    let (v2, bb2, m2) = shape(&corner);
    close(v1, 50.0 * 115.0 * 25.0 + 50.0 * 35.0 * 75.0, 1e-6);
    close(v1, v2, 1e-9);
    assert_eq!(bb1, bb2);
    assert!(
        m1.positions == m2.positions && m1.triangles == m2.triangles,
        "meshes differ"
    );
}

#[test]
fn edge_members_read_like_a_line() {
    let src = "\
sketch s
  r = rect at: (0, -2.5) size: (50, 115)
  assert r.bottom.mid == (0, -60)
  assert r.bottom.start == r.corners[0] and r.bottom.end == r.corners[1]
  assert r.top.mid == (0, 55) and r.left.mid == (-25, -2.5) and r.right.mid == (25, -2.5)
  assert r.left.length == 115 and r.bottom.length == 50
  assert r.right.angle == 90deg and r.top.angle == 180deg
  q = rect at: (0, 0) size: (20, 10) round: 2
  assert q.bottom.start == (-10, -5) and q.bottom.mid == (0, -5)
  p = polygon sides: 4 at: (0, 0) d: 20
  assert p.edges[0].start == p.corners[0] and p.edges[0].end == p.corners[1]
  assert p.edges.mid[2] == p.edges[2].mid
  l = polyline points: [(30, 0), (50, 0), (50, 10)] closed: true round: 2
  assert l.segments[1].mid == (50, 5) and l.segments[0].length == 20
  assert l.segments[2].end == (30, 0)
  point at: r.bottom.mid
body b
  extrude s by: 1
";
    eval(src);
    // a failing assert proves the asserts are checked
    let wrong = src.replace("r.bottom.mid == (0, -60)", "r.bottom.mid == (0, -59)");
    assert!(fail(&wrong).is_error());
}

#[test]
fn edge_member_errors_are_diagnostics() {
    let src = "\
sketch s
  r = rect at: (0, 0) size: (50, 10)
  point at: r.bottom.middle
";
    let d = fail(src);
    assert!(
        d.message
            .contains("edge `.bottom` of a rect has no member `.middle`"),
        "{}",
        d.message
    );
    assert_eq!(at(src, &d), "middle");
    assert!(d.help.as_deref().unwrap_or("").contains(".mid"), "{d:?}");
}

#[test]
fn edges_with_members_still_name_side_faces() {
    let src = "\
sketch footprint on: xy
  base = rect at: (0, 0) size: (50, 20)

body stand
  plate = extrude footprint by: 10
  assert plate.side(base.bottom).normal == -y
  assert abs(plate.side(base.bottom).center.y + 10) < 0.001
  sketch tab on: plate.side(base.right)
    circle at: (0, 0) d: 4
  cut tab depth: 2
";
    let (k, o) = eval(src);
    let s = o.bodies[0].shape.expect("material");
    // the cut lands on the side face named by `base.right`
    let v = k.volume(s).unwrap();
    assert!(v < 50.0 * 20.0 * 10.0 - 1.0, "{v}");
}
