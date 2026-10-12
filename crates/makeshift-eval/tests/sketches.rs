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

#[test]
fn entities_carry_their_point_labels_and_names() {
    let src = "sketch s on: xz\n  l1 = line from: (0, 0) to: (30, 0)\n  l2 = line from: l1.end to: (30, 2cm)\n  l3 = line from: l2.end to: l1.start\n  r = rect at: (50, 0) size: (10, 4) angle: 30deg\n  rect at: (80, 0) size: (4, 4)\n";
    let (_, o) = eval(src);
    let s = &o.sketches[0];
    let names: Vec<_> = s
        .entities
        .iter()
        .map(|e| (e.name.as_deref(), e.kind))
        .collect();
    assert_eq!(
        names,
        [
            (Some("l1"), "line"),
            (Some("l2"), "line"),
            (Some("l3"), "line"),
            (Some("r"), "rect"),
            (None, "rect")
        ]
    );
    let l2 = &s.entities[1];
    assert_eq!(l2.path, vec![[30.0, 0.0], [30.0, 20.0]]);
    assert!(!l2.closed);
    assert_eq!(l2.points.len(), 2);
    assert_eq!(
        (l2.points[0].label.as_str(), &src[l2.points[0].range]),
        ("from", "l1.end")
    );
    assert!(l2.points[0].lit.is_none());
    let (x, y) = l2.points[1].lit.unwrap();
    assert_eq!(
        (&src[x.0], x.1, &src[y.0], y.1, y.2),
        ("30", 30.0, "2", 20.0, 10.0)
    );
    assert!(!l2.points[1].hint);
    // a closed chain is a profile
    assert!(s.profile.is_ok());
    let rot = s.entities[3].rot.clone().unwrap().unwrap();
    let (r, deg, per) = rot.angle.unwrap();
    assert_eq!((&src[r], deg.round(), per), ("30", 30.0, 1.0));
    assert_eq!(rot.pivot, [50.0, 0.0]);
    let none = s.entities[4].rot.clone().unwrap().unwrap();
    assert!(none.angle.is_none());
    assert!(src[..usize::from(none.insert_at)].ends_with("rect at: (80, 0) size: (4, 4)"));
    assert!(s.solution.is_none() && s.constraints.is_empty());
}

#[test]
fn constrained_sketches_report_hints_solved_values_and_freedom() {
    // a triangle with one fixed corner and a horizontal 30 mm base: the apex is free (2 DOF)
    let src = "sketch s on: xy\n  l1 = line from: (0, 0) to: ~(29, 1)\n  l2 = line from: l1.end to: ~(15, 20)\n  l3 = line from: l2.end to: l1.start\n  constrain l1.length == 30\n  constrain horizontal(l1)\n";
    let (_, o) = eval(src);
    let s = &o.sketches[0];
    let sol = s.solution.as_ref().unwrap();
    assert_eq!(sol.unknowns.len(), 4);
    assert_eq!(sol.dof, 2);
    let u: Vec<_> = sol
        .unknowns
        .iter()
        .map(|u| {
            (
                &src[u.lit.unwrap().0],
                u.hint,
                (u.value * 1e6).round() / 1e6,
                u.free,
            )
        })
        .collect();
    assert_eq!(
        u,
        [
            ("29", 29.0, 30.0, false),
            ("1", 1.0, 0.0, false),
            ("15", 15.0, 15.0, true),
            ("20", 20.0, 20.0, true)
        ]
    );
    assert_eq!(s.constraints.len(), 2);
    assert!(s.entities[0].points[1].hint);
    // the entities carry the solved geometry
    assert!((s.entities[0].path[1][0] - 30.0).abs() < 1e-6);
    // fully constrained: no freedom left
    let full = src.replace(
        "horizontal(l1)\n",
        "horizontal(l1)\n  constrain l2.length == 25\n  constrain l3.length == 25\n",
    );
    let (_, o) = eval(&full);
    let sol = o.sketches[0].solution.as_ref().unwrap();
    assert_eq!(sol.dof, 0);
    assert!(sol.unknowns.iter().all(|u| !u.free));
}
