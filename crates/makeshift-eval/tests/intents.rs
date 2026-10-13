//! `makeshift intents` end to end (ADR 0003): sources as the viewport
//! writes them, and the rewrites the detectors propose for them.

use makeshift_eval::intent::{self, Class, Intent, IntentOptions};
use makeshift_eval::{Options, evaluate};
use makeshift_kernel::OcctKernel;

fn intents(src: &str) -> Vec<Intent> {
    let mut k = OcctKernel::new();
    intent::intents(&mut k, src, &Options::default(), &IntentOptions::default())
        .unwrap_or_else(|f| panic!("{f}\n{src}"))
}

/// Applying an intent gives formatted source that evaluates.
#[track_caller]
fn applies(src: &str, i: &Intent) -> String {
    let out = intent::apply(src, i);
    assert_eq!(
        makeshift_fmt::format(&out).unwrap(),
        out,
        "not formatted:\n{out}"
    );
    let mut k = OcctKernel::new();
    evaluate(&mut k, &out, &Options::default()).unwrap_or_else(|f| panic!("{f}\n{out}"));
    out
}

/// A part drawn in the viewport: a plate, an octagon drawn on the grid and
/// cut through, and a block drawn flush with the plate's end.
const STAND: &str = "\
makeshift 0.1

sketch sketch1 on: xy
  rect at: (0, -2.5) size: (50, 115)

body body1
  extrude1 = extrude sketch1 by: 25
  sketch sketch2 on: extrude1.end
    l1 = line from: (-4, 33) to: (5, 33)
    l2 = line from: l1.end to: (11, 27)
    l3 = line from: l2.end to: (11, 18)
    l4 = line from: l3.end to: (5, 13)
    l5 = line from: l4.end to: (-3, 13)
    l6 = line from: l5.end to: (-10, 18)
    l7 = line from: l6.end to: (-10, 27)
    l8 = line from: l7.end to: l1.start
  cut sketch2 depth: through
  sketch sketch3 on: extrude1.end
    rect at: (0, -42.5) size: (50, 35)
  extrude sketch3 by: 75
";

#[test]
fn the_stand() {
    let found = intents(STAND);
    let ids: Vec<&str> = found.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        ids,
        ["flush-rect@19", "regular-polygon@9", "closed-polyline@9"]
    );

    let flush = &found[0];
    assert_eq!(flush.class, Class::Exact);
    assert_eq!(
        flush.code,
        "rect at: rect1.bottom.mid size: (rect1.w, 35) anchor: bottom"
    );
    let out = applies(STAND, flush);
    assert!(
        out.contains("  rect1 = rect at: (0, -2.5) size: (50, 115)\n"),
        "{out}"
    );

    let octagon = &found[1];
    assert_eq!(octagon.class, Class::NearMiss);
    assert_eq!(
        octagon.code,
        "polygon sides: 8 at: (0.5, 23) d: 20 across: flats angle: 22.5deg"
    );
    assert!(octagon.moved.unwrap() < 1.0);
    let dv = octagon.volume_change.unwrap();
    assert!((dv - 503.2).abs() < 1.0, "{dv}");
    applies(STAND, octagon);

    let polyline = &found[2];
    assert_eq!(polyline.class, Class::Exact);
    assert_eq!(octagon.group, polyline.group);
    applies(STAND, polyline);
}

#[test]
fn accepted_intents_are_not_offered_again() {
    let first = intents(STAND);
    let out = intent::apply(STAND, &first[0]);
    let ids: Vec<String> = intents(&out).into_iter().map(|i| i.id).collect();
    assert_eq!(ids, ["regular-polygon@9", "closed-polyline@9"]);
}

#[test]
fn exact_only() {
    let mut k = OcctKernel::new();
    let io = IntentOptions {
        near_misses: false,
        ..Default::default()
    };
    let found = intent::intents(&mut k, STAND, &Options::default(), &io).unwrap();
    assert!(found.iter().all(|i| i.class == Class::Exact));
    assert_eq!(found.len(), 2);
}

#[test]
fn a_hexagon_drawn_by_eye() {
    let src = "\
makeshift 0.1

sketch nut on: xy
  a = line from: (12, 0) to: (6, 10)
  b = line from: a.end to: (-6, 10)
  c = line from: b.end to: (-12, 0)
  d = line from: c.end to: (-6, -10)
  e = line from: d.end to: (6, -10)
  f = line from: e.end to: a.start

body b1
  extrude nut by: 5
";
    let found = intents(src);
    let hex = found
        .iter()
        .find(|i| i.kind == "regular-polygon")
        .expect("a hexagon");
    assert_eq!(hex.code, "polygon sides: 6 at: (0, 0) d: 20 across: flats");
    assert!(hex.title.contains("regular hexagon"), "{}", hex.title);
    assert_eq!(hex.class, Class::NearMiss);
}

#[test]
fn a_rect_on_a_corner() {
    let src = "\
makeshift 0.1

sketch base on: xy
  plate = rect at: (0, 0) size: (40, 30)

body b1
  p = extrude base by: 4
  sketch boss on: p.end
    rect at: (-15, -10) size: (10, 10)
  extrude boss by: 6
";
    let found = intents(src);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].kind, "corner-rect");
    assert_eq!(
        found[0].code,
        "rect at: plate.corners[0] size: (10, 10) anchor: bottom_left"
    );
    applies(src, &found[0]);
}

#[test]
fn chains_that_are_already_relationships_are_left_alone() {
    // a name of the chain is used elsewhere
    let used = "\
makeshift 0.1

sketch s on: xy
  a = line from: (0, 0) to: (10, 0)
  b = line from: a.end to: (5, 8)
  c = line from: b.end to: a.start
  circle at: a.mid d: 1 construction: true

body b1
  extrude s by: 2
";
    assert!(intents(used).is_empty());
    // a point is written with a param
    let param = "\
makeshift 0.1

param w = 10mm

sketch s on: xy
  a = line from: (0, 0) to: (w, 0)
  b = line from: a.end to: (5, 8)
  c = line from: b.end to: a.start

body b1
  extrude s by: 2
";
    assert!(intents(param).is_empty());
}

#[test]
fn rects_on_faces_that_are_not_parallel_are_not_compared() {
    let src = "\
makeshift 0.1

sketch base on: xy
  rect at: (0, 0) size: (40, 30)

body b1
  p = extrude base by: 20
  sketch side on: xz
    rect at: (0, 10) size: (40, 20)
  cut side depth: 1
";
    assert!(intents(src).iter().all(|i| i.kind != "flush-rect"));
}

/// An octagon drawn on a 0.5 mm grid: its centre is on a quarter
/// millimetre, which a fit snapped to 0.5 mm missed by more than the
/// tolerance of such a small shape.
const SMALL_OCTAGON: &str = "\
makeshift 0.1

sketch sketch1 on: xy
  rect at: (12.5, 12.5) size: (25, 25)

body body1
  extrude1 = extrude sketch1 by: 25
  sketch sketch2 on: extrude1.end
    l1 = line from: (5.5, 20.5) to: (9, 20.5)
    l2 = line from: l1.end to: (11, 18.5)
    l3 = line from: l2.end to: (11, 15)
    l4 = line from: l3.end to: (9, 13)
    l5 = line from: l4.end to: (5.5, 13)
    l6 = line from: l5.end to: (3.5, 15)
    l7 = line from: l6.end to: (3.5, 18.5)
    l8 = line from: l7.end to: l1.start
";

#[test]
fn an_octagon_drawn_on_a_half_millimetre_grid() {
    let octagon = |src: &str| {
        intents(src)
            .into_iter()
            .find(|i| i.kind == "regular-polygon")
            .unwrap_or_else(|| panic!("no regular octagon offered:\n{src}"))
    };
    // not used by a feature yet: the model doesn't change, the drawing does
    let i = octagon(SMALL_OCTAGON);
    assert_eq!(
        i.code,
        "polygon sides: 8 at: (7.25, 16.75) d: 7.5 across: flats angle: 22.5deg"
    );
    assert_eq!(i.class, Class::NearMiss);
    assert!(i.moved.unwrap() < 0.25, "{i:?}");
    assert_eq!(i.volume_change, None);
    applies(SMALL_OCTAGON, &i);
    // cut through the block: now the volume changes too
    let cut = format!("{SMALL_OCTAGON}  cut sketch2 depth: through\n");
    let i = octagon(&cut);
    assert_eq!(i.class, Class::NearMiss);
    assert!(i.volume_change.unwrap().abs() > 1.0, "{i:?}");
}

/// A triangle drawn by eye at a tilt that is no round angle (about 53°):
/// regular to 0.4 mm, but 1 mm off at 45° or 60°.
#[test]
fn a_tilted_triangle() {
    let src = "\
makeshift 0.1

sketch base on: xy
  rect at: (-15, 0) size: (30, 30)

body plate
  p = extrude base by: 3
  sketch sketch1 on: p.end
    l1 = line from: (-22, 3) to: (-12, 7)
    l2 = line from: l1.end to: (-13, -4)
    l3 = line from: l2.end to: l1.start
  cut sketch1 depth: through
";
    let found = intents(src);
    let ids: Vec<&str> = found.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(
        ids,
        ["regular-polygon@9", "closed-polyline@9"],
        "{found:#?}"
    );
    let t = &found[0];
    assert!(t.title.contains("regular triangle"), "{}", t.title);
    assert!(t.detail.contains("turned 53°"), "{}", t.detail);
    assert_eq!(t.code, "polygon sides: 3 at: (-15.5, 2) d: 13 angle: 53deg");
    assert!(t.moved.unwrap() < 0.5, "{t:?}");
    // less evidence than an octagon on a round angle
    assert!(t.score < 0.6, "{}", t.score);
    applies(src, t);
}
