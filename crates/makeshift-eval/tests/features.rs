//! Features from spec §7.1 on small programs: `push`, `draft:` on `cut`,
//! face profiles, nut traps, mirrored references, cylinder anchors, the
//! revolve/hole face names, and STEP export (§11).

use std::f64::consts::PI;

use makeshift_eval::render;
use makeshift_eval::{Options, Outcome, evaluate};
use makeshift_kernel::{FaceInfo, Kernel, OcctKernel};

fn eval(src: &str) -> (OcctKernel, Outcome) {
    let mut k = OcctKernel::new();
    let out = evaluate(&mut k, src, &Options::default()).unwrap_or_else(|f| panic!("{f}"));
    (k, out)
}

fn eval_err(src: &str) -> String {
    let mut k = OcctKernel::new();
    match evaluate(&mut k, src, &Options::default()) {
        Ok(_) => panic!("expected an error"),
        Err(f) => f.to_string(),
    }
}

fn volume(k: &OcctKernel, o: &Outcome, body: usize) -> f64 {
    k.volume(o.bodies[body].shape.unwrap()).unwrap()
}

fn bbox(k: &OcctKernel, o: &Outcome, body: usize) -> ([f64; 3], [f64; 3]) {
    k.bbox(o.bodies[body].shape.unwrap()).unwrap()
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

/// The final faces the last occurrence of reference text `r` resolves to.
fn ref_faces(k: &OcctKernel, o: &Outcome, src: &str, r: &str) -> Vec<FaceInfo> {
    let u = o
        .refs
        .iter()
        .rev()
        .find(|u| &src[u.range] == r)
        .unwrap_or_else(|| panic!("no reference `{r}`"));
    let all = k.faces(o.bodies[u.body].shape.unwrap()).unwrap();
    u.faces.iter().map(|&f| all[f as usize].clone()).collect()
}

fn frustum(h: f64, a: f64, b: f64) -> f64 {
    h / 3.0 * (a * a + b * b + a * b)
}

// ------------------------------------------------------------ revolve --

#[test]
fn revolve_names_planar_sides() {
    let src = "sketch prof on: xz\n  r = rect at: (5, 0) size: (10, 4) anchor: bottom_left\nbody w\n  rv = revolve prof axis: v\n  sketch s on: rv.side(r.top)\n    circle at: (10, 0) d: 2\n  cut s depth: 1\n";
    let (k, o) = eval(src);
    let want = PI * (225.0 - 25.0) * 4.0 - PI * 1.0;
    assert!(
        close(volume(&k, &o, 0), want, 1e-6),
        "{}",
        volume(&k, &o, 0)
    );
    let top = ref_faces(&k, &o, src, "rv.side(r.top)");
    assert_eq!(top.len(), 1);
    assert!(close(top[0].normal[2], 1.0, 1e-9));
}

#[test]
fn hole_floors_of_blind_holes() {
    for (style, z) in [("insert", 10.0 - 6.7), ("counterbore", 7.0)] {
        let src = format!(
            "body b\n  blk = box size: (20, 20, 10)\n  h = hole m3 at: (0, 0) on: blk.top style: {style}\n  sketch s on: h.floors\n    circle d: 1\n"
        );
        let (k, o) = eval(&src);
        let f = ref_faces(&k, &o, &src, "h.floors");
        assert_eq!(f.len(), 1, "{style}");
        assert!(
            close(f[0].centroid[2], z, 1e-6),
            "{style}: {:?}",
            f[0].centroid
        );
        assert!(close(f[0].normal[2], 1.0, 1e-9), "{style}");
    }
}

// --------------------------------------------------------------- push --

#[test]
fn push_out_and_in_moves_the_face() {
    let src = "body part\n  b = box size: (20, 20, 10)\n  push b.top by: 5\n  sketch s on: b.top\n    circle d: 4\n  e = edge(b.left, b.top)\n";
    let (k, o) = eval(src);
    assert!(close(volume(&k, &o, 0), 6000.0, 1e-6));
    assert_eq!(o.sketches[0].frame.origin[2], 15.0);
    // the sides grew instead of gaining a second face
    let left = ref_faces(&k, &o, src, "b.left");
    assert_eq!(left.len(), 1);
    assert!(close(left[0].area, 300.0, 1e-6));
    assert!(o.warnings.is_empty(), "{:?}", o.warnings);

    let src = "body b\n  b = box size: (20, 20, 10)\n  push b.top by: -4\n  sketch s on: b.top\n    circle d: 4\n";
    let (k, o) = eval(src);
    assert!(close(volume(&k, &o, 0), 2400.0, 1e-6));
    assert_eq!(o.sketches[0].frame.origin[2], 6.0);
}

#[test]
fn push_several_faces_each_along_its_normal() {
    let src = "body b\n  b = box size: (20, 20, 10)\n  push b.top + b.right by: 2\n";
    let (k, o) = eval(src);
    assert!(close(volume(&k, &o, 0), 4800.0 + 400.0, 1e-6));
    let (lo, hi) = bbox(&k, &o, 0);
    assert!(
        close(hi[0], 12.0, 1e-6) && close(hi[2], 12.0, 1e-6),
        "{lo:?} {hi:?}"
    );
}

#[test]
fn push_a_pocket_floor_and_errors() {
    // a pocket floor pushed up fills the pocket partly
    let src = "body b\n  b = box size: (20, 20, 10)\n  sketch s on: b.top\n    rect size: (6, 6)\n  p = cut s depth: 4\n  push p.end by: 1\n";
    let (k, o) = eval(src);
    assert!(close(volume(&k, &o, 0), 4000.0 - 36.0 * 3.0, 1e-6));

    let e = eval_err("body b\n  c = cylinder d: 10 h: 5\n  push c.side by: 1\n");
    assert!(e.contains("unsupported: push on a non-planar face"), "{e}");
    let e = eval_err("body b\n  c = box size: (5, 5, 5)\n  push c.top by: 0\n");
    assert!(e.contains("must not be zero"), "{e}");
}

// ---------------------------------------------------------- cut draft --

#[test]
fn drafted_cuts_taper_inwards() {
    let t = |deg: f64| deg.to_radians().tan();
    // blind, on a face
    let src = "body b\n  b = box size: (40, 40, 20)\n  sketch s on: b.top\n    rect size: (10, 10)\n  c = cut s depth: 5 draft: 10deg\n";
    let (k, o) = eval(src);
    let want = 32000.0 - frustum(5.0, 10.0, 10.0 - 10.0 * t(10.0));
    assert!(
        close(volume(&k, &o, 0), want, 1e-6),
        "{} vs {want}",
        volume(&k, &o, 0)
    );

    // through, on a face: the taper runs to the far side
    let src = "body b\n  b = box size: (40, 40, 20)\n  sketch s on: b.top\n    rect size: (10, 10)\n  cut s depth: through draft: 5deg\n";
    let (k, o) = eval(src);
    let want = 32000.0 - frustum(20.0, 10.0, 10.0 - 40.0 * t(5.0));
    assert!(
        close(volume(&k, &o, 0), want, 1e-6),
        "{} vs {want}",
        volume(&k, &o, 0)
    );

    // through, on a datum plane: each direction tapers from the plane
    let src = "body b\n  b = box size: (40, 40, 20)\n  sketch s on: xy.offset(10)\n    rect size: (10, 10)\n  cut s depth: through draft: 5deg\n";
    let (k, o) = eval(src);
    let want = 32000.0 - 2.0 * frustum(10.0, 10.0, 10.0 - 20.0 * t(5.0));
    assert!(
        close(volume(&k, &o, 0), want, 1e-6),
        "{} vs {want}",
        volume(&k, &o, 0)
    );

    // a face as the profile tapers the same way
    let src = "body b\n  b = box size: (40, 40, 20)\n  cut b.top depth: 5 draft: 10deg\n";
    let (k, o) = eval(src);
    let want = 32000.0 - frustum(5.0, 40.0, 40.0 - 10.0 * t(10.0));
    assert!(
        close(volume(&k, &o, 0), want, 1e-6),
        "{} vs {want}",
        volume(&k, &o, 0)
    );

    // and so does an extrude with a negative `by:` (it used to flare)
    let src = "sketch s on: xy\n  rect size: (10, 10)\nbody b\n  extrude s by: -5 draft: 10deg\n";
    let (k, o) = eval(src);
    let want = frustum(5.0, 10.0, 10.0 - 10.0 * t(10.0));
    assert!(
        close(volume(&k, &o, 0), want, 1e-6),
        "{} vs {want}",
        volume(&k, &o, 0)
    );
    assert!(close(bbox(&k, &o, 0).0[2], -5.0, 1e-6));

    // negative draft flares outwards
    let src = "body b\n  b = box size: (40, 40, 20)\n  sketch s on: b.top\n    circle d: 10\n  cut s depth: 5 draft: -10deg\n";
    let (k, o) = eval(src);
    assert!(volume(&k, &o, 0) < 32000.0 - PI * 25.0 * 5.0);
}

// ------------------------------------------------------ face profiles --

#[test]
fn face_profiles_for_extrude_cut_and_revolve() {
    let src = "body b\n  b = box size: (20, 20, 10)\n  e = extrude b.top by: 4 symmetric: true\n";
    let (k, o) = eval(src);
    assert!(close(volume(&k, &o, 0), 4800.0, 1e-6));
    assert!(close(bbox(&k, &o, 0).1[2], 12.0, 1e-6));

    let src = "body b\n  b = box size: (20, 20, 10)\n  c = cut b.top depth: 3\n  sketch s on: c.end\n    circle d: 2\n";
    let (k, o) = eval(src);
    assert!(close(volume(&k, &o, 0), 2800.0, 1e-6));
    assert_eq!(o.sketches[0].frame.origin[2], 7.0);

    let src = "body b\n  b = box size: (20, 20, 10)\n  cut b.top depth: through\n  box size: (1, 1, 1) at: (50, 0, 0)\n";
    let (k, o) = eval(src);
    assert!(
        close(volume(&k, &o, 0), 1.0, 1e-6),
        "the face cut went through"
    );

    // the front face of a block at x 12..16, about the z axis (v of the
    // front face's frame), a quarter turn: the block's front face sweeps
    // the quarter ring -y of it
    let src = "body b\n  b = box size: (4, 2, 6) at: (12, 0, 0) anchor: bottom_left_front\n  r = revolve b.front axis: v angle: 90deg\n  sketch s on: r.end\n    circle at: (-1, 3) d: 1\n";
    let (k, o) = eval(src);
    let ring = PI * (256.0 - 144.0) * 6.0 / 4.0;
    let v = volume(&k, &o, 0);
    assert!(v > ring && v < ring + 48.0, "{v}");
    // right-handed about +z: from +x towards +y
    let (lo, hi) = bbox(&k, &o, 0);
    assert!(
        close(lo[1], 0.0, 1e-6) && close(hi[1], 16.0, 1e-6),
        "{lo:?} {hi:?}"
    );
}

// ---------------------------------------------------------------- nut --

#[test]
fn nut_trap_on_the_far_side() {
    let src = "body b\n  blk = box size: (20, 20, 10)\n  h = hole m3 at: (0, 0) on: blk.top style: nut fit: 0.2\n  sketch s on: h.floors\n    circle d: 1\n  w = h.walls\n";
    let (k, o) = eval(src);
    let s: f64 = 5.5 + 0.2;
    let hex = 3f64.sqrt() / 2.0 * s * s;
    let r = (3.4 + 0.2) / 2.0;
    let want = 4000.0 - PI * r * r * (10.0 - 2.4) - hex * 2.4;
    assert!(
        close(volume(&k, &o, 0), want, 1e-6),
        "{} vs {want}",
        volume(&k, &o, 0)
    );
    // the ledge the nut sits against faces the far side
    let floor = ref_faces(&k, &o, src, "h.floors");
    assert_eq!(floor.len(), 1);
    assert!(close(floor[0].centroid[2], 2.4, 1e-6) && close(floor[0].normal[2], -1.0, 1e-9));
    // one cylinder wall and six flats, two of them parallel to x (u)
    let walls = ref_faces(&k, &o, src, "h.walls");
    assert_eq!(walls.len(), 7);
    assert_eq!(
        walls
            .iter()
            .filter(|f| close(f.normal[1].abs(), 1.0, 1e-9))
            .count(),
        2
    );

    // a blind nut hole puts the trap at `depth:`
    let src = "body b\n  blk = box size: (20, 20, 10)\n  hole m3 at: (0, 0) on: blk.top style: nut depth: 6\n";
    let (k, o) = eval(src);
    let r = 3.4 / 2.0;
    let want = 4000.0 - PI * r * r * (6.0 - 2.4) - 3f64.sqrt() / 2.0 * 30.25 * 2.4;
    assert!(close(volume(&k, &o, 0), want, 1e-6));

    let e = eval_err(
        "body b\n  blk = box size: (20, 20, 10)\n  hole 3mm at: (0, 0) on: blk.top style: nut\n",
    );
    assert!(e.contains("needs a fastener preset"), "{e}");
    let e = eval_err(
        "body b\n  blk = box size: (20, 20, 2)\n  hole m3 at: (0, 0) on: blk.top style: nut\n",
    );
    assert!(e.contains("not deeper than its nut trap"), "{e}");
}

// ------------------------------------------------------------- mirror --

#[test]
fn references_after_mirror_cover_both_halves() {
    let src = "body m\n  b = box size: (10, 10, 10) at: (5, 0, 0)\n  mirror plane: yz\n  sketch s on: b.top\n    circle at: (5, 0) d: 2\n  r = b.right\n";
    let (k, o) = eval(src);
    assert!(close(volume(&k, &o, 0), 2000.0, 1e-6));
    let top = ref_faces(&k, &o, src, "b.top");
    assert_eq!(top.len(), 2);
    let mut xs: Vec<f64> = top.iter().map(|f| f.centroid[0]).collect();
    xs.sort_by(f64::total_cmp);
    assert!(
        close(xs[0], -5.0, 1e-6) && close(xs[1], 5.0, 1e-6),
        "{xs:?}"
    );
    // the image of the right face faces -x
    let right = ref_faces(&k, &o, src, "b.right");
    let mut nx: Vec<f64> = right.iter().map(|f| f.normal[0]).collect();
    nx.sort_by(f64::total_cmp);
    assert_eq!(nx, [-1.0, 1.0]);
    assert!(o.warnings.is_empty(), "{:?}", o.warnings);
}

// -------------------------------------------------------------- scale --

#[test]
fn scale_flattens_a_sphere_into_an_ellipsoid() {
    let src = "body d\n  s = sphere d: 20\n  scale by: (1, 1, 0.5)\n  f = s.surface\n";
    let (k, o) = eval(src);
    let want = 4.0 / 3.0 * PI * 10.0 * 10.0 * 5.0;
    assert!(
        close(volume(&k, &o, 0), want, want * 1e-3),
        "{}",
        volume(&k, &o, 0)
    );
    let (lo, hi) = bbox(&k, &o, 0);
    assert!(
        close(lo[2], -5.0, 1e-3) && close(hi[2], 5.0, 1e-3),
        "{lo:?} {hi:?}"
    );
    assert!(close(hi[0], 10.0, 1e-3), "{hi:?}");
    // the sphere became a B-spline: not a suspicious history
    assert_eq!(ref_faces(&k, &o, src, "s.surface").len(), 1);
    assert!(o.warnings.is_empty(), "{:?}", o.warnings);
}

#[test]
fn scale_uniformly_and_tilted_faces_keep_their_names() {
    let src = "body part\n  b = box size: (10, 10, 10)\n  c = chamfer edge(b.top, b.right) d: 2\n  scale by: 2\n  f = c.faces\n  sketch s on: b.top\n    circle d: 2\n";
    let (k, o) = eval(src);
    assert!(close(volume(&k, &o, 0), 8.0 * (1000.0 - 20.0), 1e-6));
    assert_eq!(o.sketches[0].frame.origin[2], 20.0);
    assert!(o.warnings.is_empty(), "{:?}", o.warnings);

    // unequal factors tilt the chamfer's normal; its name still follows it
    let src = "body part\n  b = box size: (10, 10, 10)\n  c = chamfer edge(b.top, b.right) d: 2\n  scale by: (2, 1, 1)\n  f = c.faces\n";
    let (k, o) = eval(src);
    assert!(close(volume(&k, &o, 0), 2.0 * 980.0, 1e-6));
    let ch = ref_faces(&k, &o, src, "c.faces");
    assert_eq!(ch.len(), 1);
    assert!(
        close(ch[0].normal[0], 1.0 / 5f64.sqrt(), 1e-9),
        "{:?}",
        ch[0].normal
    );
    assert!(o.warnings.is_empty(), "{:?}", o.warnings);
}

#[test]
fn scale_errors() {
    let e = eval_err("body b\n  box size: (5, 5, 5)\n  scale by: (1, 0, 1)\n");
    assert!(e.contains("scale factors must be positive"), "{e}");
    let e = eval_err("body b\n  box size: (5, 5, 5)\n  scale by: -1\n");
    assert!(e.contains("use `mirror`"), "{e}");
    let e = eval_err("body b\n  scale by: 2\n");
    assert!(e.contains("`scale` before any material"), "{e}");
}

// ---------------------------------------------------------- cylinder --

#[test]
fn cylinder_corner_anchors() {
    let (k, o) = eval("body c\n  cylinder d: 10 h: 5 anchor: bottom_left_front\n");
    let (lo, hi) = bbox(&k, &o, 0);
    for i in 0..3 {
        assert!(close(lo[i], 0.0, 1e-6), "{lo:?}");
    }
    assert!(close(hi[0], 10.0, 1e-6) && close(hi[1], 10.0, 1e-6) && close(hi[2], 5.0, 1e-6));
    let (k, o) = eval("body c\n  cylinder d: 10 h: 5 at: (1, 2, 3) anchor: top_right\n");
    let (lo, hi) = bbox(&k, &o, 0);
    assert!(close(hi[0], 1.0, 1e-6) && close(lo[1], -3.0, 1e-6) && close(hi[2], 3.0, 1e-6));
    // across the axis: u and v of the frame with the axis as normal
    // (axis x: u = +y, v = +z)
    let (k, o) = eval("body c\n  cylinder d: 10 h: 5 axis: x anchor: bottom_left\n");
    let (lo, hi) = bbox(&k, &o, 0);
    assert!(
        close(lo[0], 0.0, 1e-6) && close(hi[0], 5.0, 1e-6),
        "{lo:?} {hi:?}"
    );
    assert!(
        close(lo[1], 0.0, 1e-6) && close(lo[2], -5.0, 1e-6),
        "{lo:?} {hi:?}"
    );
}

// --------------------------------------------------------------- STEP --

#[test]
fn step_export_is_oriented_on_the_bed_and_deterministic() {
    let src = "body a\n  box size: (10, 20, 30) at: (0, 0, 5)\nexport a file: \"a.step\" rotate: (90, 0, 0)\n";
    let write = || {
        let (mut k, o) = eval(src);
        let plan = render::plan(&o, std::path::Path::new("x.shift"), None, None).unwrap();
        assert_eq!(plan.len(), 1);
        assert!(render::is_step(&plan[0].path));
        render::step(&mut k, &o, &plan[0]).unwrap()
    };
    let one = write();
    assert_eq!(one, write());
    let text = String::from_utf8(one).unwrap();
    assert!(text.contains("PRODUCT('a','a'"));
    // rotated 90° about x: 20 deep in y becomes 20 tall in z, on the bed
    let zs: Vec<f64> = text
        .lines()
        .filter(|l| l.contains("CARTESIAN_POINT"))
        .filter_map(|l| {
            let inner = l.split("CARTESIAN_POINT('',(").nth(1)?.split(')').next()?;
            let z: f64 = inner.split(',').nth(2)?.trim().parse().ok()?;
            Some(z)
        })
        .collect();
    assert!(!zs.is_empty());
    let (lo, hi) = zs
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &z| {
            (a.min(z), b.max(z))
        });
    assert!(close(lo, 0.0, 1e-6) && close(hi, 20.0, 1e-6), "{lo} {hi}");
}
