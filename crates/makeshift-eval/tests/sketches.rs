//! Evaluated sketches for the GUI (`Outcome::sketches`,
//! `sketch::outlines`): every sketch block with its frame and the material
//! regions of its profile as polygons (spec §6.4, §13).

use makeshift_eval::geom::Frame;
use makeshift_eval::sketch::{outlines, signed_area};
use makeshift_eval::{Options, Outcome, evaluate};
use makeshift_kernel::OcctKernel;

fn eval(src: &str) -> (OcctKernel, Outcome) {
    let mut k = OcctKernel::new();
    let out =
        evaluate(&mut k, src, &Options { overrides: vec![] }).unwrap_or_else(|f| panic!("{f}"));
    (k, out)
}

#[test]
fn rect_with_a_circle_is_one_region_with_one_hole() {
    let src = "sketch plate on: xy\n  r = rect at: (0, 0) size: (40, 30)\n  c = circle at: (5, 0) d: 10\n";
    let (mut k, o) = eval(src);
    assert_eq!(o.sketches.len(), 1);
    let s = &o.sketches[0];
    assert_eq!(s.name.as_deref(), Some("plate"));
    assert_eq!(s.body, None);
    assert_eq!(s.evaluations, 1);
    assert_eq!(&src[s.range], src.trim_end());
    assert_eq!(s.frame, Frame::XY);
    let regions = outlines(&mut k, &s.frame, s.profile.as_ref().unwrap()).unwrap();
    assert_eq!(regions.len(), 1);
    let r = &regions[0];
    assert_eq!(r.holes.len(), 1);
    let (outer, hole) = (signed_area(&r.outer), signed_area(&r.holes[0]));
    assert!((outer - 1200.0).abs() < 1e-6, "{outer}");
    // the circle is sampled finely enough to be within 1 % of its area
    let circle = std::f64::consts::PI * 25.0;
    assert!(
        hole < 0.0 && (hole.abs() - circle).abs() < circle * 0.01,
        "{hole}"
    );
    assert!(
        r.holes[0]
            .iter()
            .all(|p| ((p[0] - 5.0).hypot(p[1]) - 5.0).abs() < 0.1)
    );
    // no repeated closing point
    assert_ne!(r.outer.first(), r.outer.last());
    assert_eq!(r.outer.len(), 4);
    // deterministic
    assert_eq!(
        regions,
        outlines(&mut k, &s.frame, s.profile.as_ref().unwrap()).unwrap()
    );
}

#[test]
fn face_sketches_loops_and_open_outlines() {
    let src = "body t\n  b = box size: (40, 30, 20)\n  sketch on: b.front\n    rect at: (0, 10) size: (4, 4)\n    rect at: (10, 10) size: (4, 4)\n  for i in 0..2\n    sketch s on: b.top\n      line from: (0, 0) to: (5, 0)\n";
    let (mut k, o) = eval(src);
    assert_eq!(o.sketches.len(), 2);
    let front = &o.sketches[0];
    assert_eq!((front.name.as_deref(), front.body), (None, Some(0)));
    assert_eq!(
        front.frame,
        Frame::on_face([0.0, -1.0, 0.0], [0.0, -15.0, 10.0])
    );
    assert_eq!(front.evaluations, 1);
    let regions = outlines(&mut k, &front.frame, front.profile.as_ref().unwrap()).unwrap();
    assert_eq!(regions.len(), 2, "two disjoint squares");
    assert!(
        regions
            .iter()
            .all(|r| r.holes.is_empty() && (signed_area(&r.outer) - 16.0).abs() < 1e-6)
    );
    let looped = &o.sketches[1];
    assert_eq!(looped.evaluations, 2);
    assert!(looped.profile.is_err(), "an open line has no profile");
}
