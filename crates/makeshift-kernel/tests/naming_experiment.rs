//! The kernel spike's core experiment (docs/research/kernel-spike.md):
//! can generator names (spec §8) be resolved through OCCT's per-op history?
//!
//! The chain, as it would be written in makeshift:
//!
//! ```text
//! 1  plate = extrude r by: 20          # r = rect W x 30 on xy, edges left/right/top/bottom
//! 2  hole1 = cut cylinder d: 6 …       # blind hole in the middle of plate.side(r.left)
//! 3  slot  = cut box …                 # slot that splits plate.side(r.left) in two
//! 4  round = fillet edge(plate.sides, plate.sides) r: 2   # the 4 vertical corners
//! 5  trim  = cut box …                 # removes the whole left side
//! ```
//!
//! Run with `--nocapture` to see the per-step history summaries.

use makeshift_kernel::naming::{FaceRef, NameError, Resolved, Timeline, shared_edges};
use makeshift_kernel::*;
use std::f64::consts::PI;

const H: f64 = 30.0; // rect height (y)
const T: f64 = 20.0; // extrude distance (z)

fn approx(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn assert_v(a: Vec3, b: Vec3, tol: f64, what: &str) {
    assert!(
        (0..3).all(|i| approx(a[i], b[i], tol)),
        "{what}: {a:?} != {b:?}"
    );
}

fn summarize(label: &str, r: &OpResult) {
    for (k, op) in r.history.operands.iter().enumerate() {
        let count = |v: &[SubShapeHistory]| {
            let mut c = [0usize; 5]; // kept, modified(1), split(>1), deleted, vanished
            for h in v {
                match &h.fate {
                    Fate::Kept(_) => c[0] += 1,
                    Fate::Modified(m) if m.len() == 1 => c[1] += 1,
                    Fate::Modified(_) => c[2] += 1,
                    Fate::Deleted => c[3] += 1,
                    Fate::Vanished => c[4] += 1,
                }
            }
            c
        };
        let f = count(&op.faces);
        let e = count(&op.edges);
        let gen_f: usize = op
            .edges
            .iter()
            .map(|h| h.generated_faces.len())
            .sum::<usize>()
            + op.faces
                .iter()
                .map(|h| h.generated_faces.len())
                .sum::<usize>();
        println!(
            "  [{label}] operand {k}: faces kept/mod/split/del/vanished = {f:?}; edges = {e:?}; generated faces = {gen_f}"
        );
    }
    for d in &r.history.diagnostics {
        println!("  [{label}] diag: {d}");
    }
}

fn face(k: &OcctKernel, s: ShapeId, f: FaceIdx) -> FaceInfo {
    k.faces(s).unwrap()[f as usize].clone()
}

fn res(k: &OcctKernel, tl: &Timeline, r: &FaceRef) -> Resolved {
    let out = tl.resolve(k, r).unwrap_or_else(|e| panic!("{r}: {e}"));
    assert!(
        out.suspicious.is_empty(),
        "{r}: geometric guard flagged {:?}",
        out.suspicious
    );
    out
}

/// Every face's outward normal is `n`, and all are planar.
fn all_planar_with_normal(k: &OcctKernel, s: ShapeId, faces: &[FaceIdx], n: Vec3) {
    for &f in faces {
        let fi = face(k, s, f);
        assert_eq!(fi.surface, SurfaceKind::Plane, "face {f}");
        assert_v(fi.normal, n, 1e-9, &format!("normal of face {f}"));
    }
}

fn sorted_areas(k: &OcctKernel, s: ShapeId, faces: &[FaceIdx]) -> Vec<f64> {
    let mut a: Vec<f64> = faces.iter().map(|&f| face(k, s, f).area).collect();
    a.sort_by(f64::total_cmp);
    a
}

/// Geometric record of where the references landed, for experiment (f).
#[derive(Debug)]
struct Snapshot {
    left_centroids: Vec<Vec3>,
    right_centroid: Vec3,
    end_centroid: Vec3,
    #[allow(dead_code)]
    left_indices: Vec<FaceIdx>,
}

/// Runs steps 1–5 for rect width `w`, asserting experiments a–e and g.
fn run_chain(w: f64, verbose: bool) -> Snapshot {
    let mut k = OcctKernel::new();
    let mut tl = Timeline::new();
    let left = FaceRef::side("plate", "r.left");
    let right = FaceRef::side("plate", "r.right");
    let end = FaceRef::role("plate", "end");
    let p = |s: &str| {
        if verbose {
            println!("{s}")
        }
    };

    // (a) extrude
    let plate = k
        .extrude(&Plane::XY, &Profile::rect(0.0, 0.0, w, H, "r."), T)
        .unwrap();
    if verbose {
        println!("step 1 extrude W={w}: named = {:?}", plate.named);
        summarize("extrude", &plate);
    }
    tl.start(&k, Some("plate"), "extrude", 1, plate).unwrap();
    let s = tl.current().unwrap();
    let l = res(&k, &tl, &left);
    assert_eq!(l.faces.len(), 1, "(a) side(left) is one face");
    all_planar_with_normal(&k, s, &l.faces, [-1.0, 0.0, 0.0]);
    assert_v(
        face(&k, s, l.faces[0]).centroid,
        [0.0, H / 2.0, T / 2.0],
        1e-9,
        "(a) centroid",
    );
    let e = res(&k, &tl, &end);
    all_planar_with_normal(&k, s, &e.faces, [0.0, 0.0, 1.0]);
    let st = res(&k, &tl, &FaceRef::role("plate", "start"));
    all_planar_with_normal(&k, s, &st.faces, [0.0, 0.0, -1.0]);
    p("  (a) ok");

    // (b) blind hole in the middle of the left face
    let tool = k
        .cylinder([-1.0, H / 2.0, T / 2.0], [1.0, 0.0, 0.0], 3.0, 11.0)
        .unwrap();
    let cut = k.boolean(BoolOp::Cut, s, tool.shape).unwrap();
    if verbose {
        summarize("cut hole", &cut);
    }
    let fate = cut.history.operands[0].faces[l.faces[0] as usize]
        .fate
        .clone();
    p(&format!(
        "  (b) fate of side(left) under hole cut: {fate:?}"
    ));
    tl.apply_with_tool(&k, Some("hole1"), "cut", 2, &tool, cut)
        .unwrap();
    let s = tl.current().unwrap();
    let l = res(&k, &tl, &left);
    assert_eq!(l.faces.len(), 1, "(b) still one face");
    all_planar_with_normal(&k, s, &l.faces, [-1.0, 0.0, 0.0]);
    assert!(
        approx(face(&k, s, l.faces[0]).area, H * T - PI * 9.0, 1e-6),
        "(b) area has the hole"
    );
    assert_eq!(
        k.face_edges(s, l.faces[0]).unwrap().len(),
        5,
        "(b) 4 outer edges + 1 circle"
    );
    let walls = res(&k, &tl, &FaceRef::role("hole1", "side"));
    assert_eq!(walls.faces.len(), 1);
    assert_eq!(face(&k, s, walls.faces[0]).surface, SurfaceKind::Cylinder);
    let floor = res(&k, &tl, &FaceRef::role("hole1", "top"));
    all_planar_with_normal(&k, s, &floor.faces, [-1.0, 0.0, 0.0]); // floor of the blind hole faces −X
    // the tool's bottom face lies outside the plate: it must not resolve
    assert!(matches!(
        tl.resolve(&k, &FaceRef::role("hole1", "bottom")),
        Err(NameError::NothingGenerated(_))
    ));
    assert_eq!(res(&k, &tl, &end).faces.len(), 1);
    p("  (b) ok");

    // (c) slot through the full height that splits the left face
    let slot = k.make_box([-1.0, 5.0, -1.0], [6.0, 3.0, T + 2.0]).unwrap();
    let cut = k.boolean(BoolOp::Cut, s, slot.shape).unwrap();
    if verbose {
        summarize("cut slot", &cut);
    }
    let fate = cut.history.operands[0].faces[l.faces[0] as usize]
        .fate
        .clone();
    p(&format!(
        "  (c) fate of side(left) under slot cut: {fate:?}"
    ));
    tl.apply_with_tool(&k, Some("slot"), "cut", 3, &slot, cut)
        .unwrap();
    let s = tl.current().unwrap();
    let l = res(&k, &tl, &left);
    assert_eq!(l.faces.len(), 2, "(c) split into two");
    all_planar_with_normal(&k, s, &l.faces, [-1.0, 0.0, 0.0]);
    let a = sorted_areas(&k, s, &l.faces);
    assert!(
        approx(a[0], 5.0 * T, 1e-6) && approx(a[1], 22.0 * T - PI * 9.0, 1e-6),
        "(c) areas {a:?}"
    );
    let e = res(&k, &tl, &end);
    assert_eq!(e.faces.len(), 1, "(c) end is notched, still one face");
    assert!(approx(face(&k, s, e.faces[0]).area, w * H - 15.0, 1e-6));
    // slot walls: the slot box's back/front/right faces inside the plate
    assert_eq!(res(&k, &tl, &FaceRef::role("slot", "right")).faces.len(), 1);

    // (g, before fillet) edge(side(left), end)
    let ge = shared_edges(&k, s, &l.faces, &e.faces).unwrap();
    let edges = k.edges(s).unwrap();
    let mut lens: Vec<f64> = ge.iter().map(|&i| edges[i as usize].length).collect();
    lens.sort_by(f64::total_cmp);
    assert_eq!(lens.len(), 2, "(g) two top edges of the split left face");
    assert!(
        approx(lens[0], 5.0, 1e-9) && approx(lens[1], 22.0, 1e-9),
        "(g) {lens:?}"
    );
    for &i in &ge {
        let ei = &edges[i as usize];
        assert!(
            approx(ei.p0[0], 0.0, 1e-9) && approx(ei.p0[2], T, 1e-9) && approx(ei.p1[2], T, 1e-9)
        );
    }
    p("  (c) ok, (g-before) ok");

    // (d) fillet the four vertical outer corners, selected by reference
    let sides = |a: &str, b: &str| {
        let fa = res(&k, &tl, &FaceRef::side("plate", a)).faces;
        let fb = res(&k, &tl, &FaceRef::side("plate", b)).faces;
        shared_edges(&k, s, &fa, &fb).unwrap()
    };
    let mut corners = Vec::new();
    for (a, b) in [
        ("r.left", "r.bottom"),
        ("r.left", "r.top"),
        ("r.right", "r.bottom"),
        ("r.right", "r.top"),
    ] {
        let e = sides(a, b);
        assert_eq!(e.len(), 1, "corner {a}/{b}");
        corners.extend(e);
    }
    let fil = k.fillet(s, &corners, 2.0).unwrap();
    if verbose {
        summarize("fillet", &fil);
        println!("  (d) fillet.faces = {:?}", fil.named("faces"));
    }
    tl.apply(&k, Some("round"), "fillet", 4, fil).unwrap();
    let s = tl.current().unwrap();
    let l = res(&k, &tl, &left);
    assert_eq!(l.faces.len(), 2, "(d) still two faces after fillet");
    all_planar_with_normal(&k, s, &l.faces, [-1.0, 0.0, 0.0]);
    let a = sorted_areas(&k, s, &l.faces);
    assert!(
        approx(a[0], 3.0 * T, 1e-6) && approx(a[1], 20.0 * T - PI * 9.0, 1e-6),
        "(d) trimmed areas {a:?}"
    );
    let e = res(&k, &tl, &end);
    assert_eq!(e.faces.len(), 1);
    all_planar_with_normal(&k, s, &e.faces, [0.0, 0.0, 1.0]);
    let round = res(&k, &tl, &FaceRef::role("round", "faces"));
    assert_eq!(round.faces.len(), 4);
    assert!(
        round
            .faces
            .iter()
            .all(|&f| face(&k, s, f).surface == SurfaceKind::Cylinder)
    );
    // (g, after fillet)
    let ge = shared_edges(&k, s, &l.faces, &e.faces).unwrap();
    let edges = k.edges(s).unwrap();
    let mut lens: Vec<f64> = ge.iter().map(|&i| edges[i as usize].length).collect();
    lens.sort_by(f64::total_cmp);
    assert!(
        lens.len() == 2 && approx(lens[0], 3.0, 1e-9) && approx(lens[1], 20.0, 1e-9),
        "(g-after) {lens:?}"
    );
    p("  (d) ok, (g-after) ok");

    let snap = Snapshot {
        left_centroids: {
            let mut c: Vec<Vec3> = l.faces.iter().map(|&f| face(&k, s, f).centroid).collect();
            c.sort_by(|a, b| a[1].total_cmp(&b[1]));
            c
        },
        right_centroid: {
            let r = res(&k, &tl, &right);
            assert_eq!(r.faces.len(), 1);
            face(&k, s, r.faces[0]).centroid
        },
        end_centroid: face(&k, s, e.faces[0]).centroid,
        left_indices: l.faces.clone(),
    };

    // (e) cut away the entire left side
    let trim = k
        .make_box([-1.0, -1.0, -1.0], [7.0, H + 2.0, T + 2.0])
        .unwrap();
    let cut = k.boolean(BoolOp::Cut, s, trim.shape).unwrap();
    if verbose {
        summarize("cut trim", &cut);
    }
    tl.apply_with_tool(&k, Some("trim"), "cut", 5, &trim, cut)
        .unwrap();
    let err = tl.resolve(&k, &left).unwrap_err();
    p(&format!("  (e) {err}"));
    match &err {
        NameError::Consumed {
            by_op,
            by_feature,
            line,
            ..
        } => {
            assert_eq!(
                (by_op.as_str(), by_feature.as_deref(), *line),
                ("cut", Some("trim"), 5)
            );
        }
        e => panic!("(e) expected Consumed, got {e:?}"),
    }
    assert_eq!(
        err.to_string(),
        "plate.side(r.left) no longer exists: removed by 'cut' at line 5"
    );
    // the hole is gone too (its walls were inside x < 6 except 4 mm of them)
    let s = tl.current().unwrap();
    let e = res(&k, &tl, &end);
    assert_eq!(e.faces.len(), 1);
    all_planar_with_normal(&k, s, &e.faces, [0.0, 0.0, 1.0]);
    assert_eq!(res(&k, &tl, &right).faces.len(), 1);
    // ...but resolving at the point of use *before* the trim still works
    assert_eq!(tl.resolve_at(&k, &left, 3).unwrap().faces.len(), 2);
    assert!(k.is_valid(s).unwrap());
    p("  (e) ok");
    snap
}

#[test]
fn experiments_a_to_e_and_g() {
    run_chain(40.0, true);
}

/// (f) edit an upstream parameter (rect width) and re-run the chain: the same
/// references land on the geometrically corresponding faces.
#[test]
fn experiment_f_parameter_change() {
    let a = run_chain(40.0, false);
    let b = run_chain(60.0, false);
    println!("W=40: {a:?}\nW=60: {b:?}");
    assert_eq!(a.left_centroids.len(), b.left_centroids.len());
    for (ca, cb) in a.left_centroids.iter().zip(&b.left_centroids) {
        assert_v(*ca, *cb, 1e-9, "left side does not move when W grows");
    }
    assert_v(
        b.right_centroid,
        [
            a.right_centroid[0] + 20.0,
            a.right_centroid[1],
            a.right_centroid[2],
        ],
        1e-9,
        "right side moves by +20",
    );
    assert!(
        b.end_centroid[0] > a.end_centroid[0],
        "end grows to the right"
    );
    assert!(approx(a.end_centroid[2], T, 1e-9) && approx(b.end_centroid[2], T, 1e-9));
}

/// Profile with a circular hole: `side(c)` is the cylindrical bore.
#[test]
fn extrude_with_circle_tag() {
    let mut k = OcctKernel::new();
    let mut prof = Profile::rect(-10.0, -10.0, 20.0, 20.0, "r.");
    prof.loops.push(ProfileLoop::Circle {
        center: [0.0, 0.0],
        radius: 1.6,
        tag: "c".into(),
    });
    let r = k.extrude(&Plane::XY, &prof, 5.0).unwrap();
    println!("named: {:?}\ndiag: {:?}", r.named, r.history.diagnostics);
    let c = r.named("c").unwrap();
    assert_eq!(c.len(), 1);
    let fi = face(&k, r.shape, c[0]);
    assert_eq!(fi.surface, SurfaceKind::Cylinder);
    assert!(approx(fi.area, 2.0 * PI * 1.6 * 5.0, 1e-6));
    assert!(approx(
        k.volume(r.shape).unwrap(),
        20.0 * 20.0 * 5.0 - PI * 1.6 * 1.6 * 5.0,
        1e-6
    ));
    assert!(k.is_valid(r.shape).unwrap());
    // a profile on a tilted plane: normal and u-axis honoured
    let pl = Plane {
        origin: [0.0, 0.0, 10.0],
        normal: [0.0, -1.0, 0.0],
        u_axis: [1.0, 0.0, 0.0],
    };
    let r = k
        .extrude(&pl, &Profile::rect(0.0, 0.0, 4.0, 2.0, ""), 3.0)
        .unwrap();
    let end = r.named("end").unwrap();
    assert_v(
        face(&k, r.shape, end[0]).normal,
        [0.0, -1.0, 0.0],
        1e-9,
        "end normal on xz plane",
    );
    let left = r.named("left").unwrap();
    assert_v(
        face(&k, r.shape, left[0]).normal,
        [-1.0, 0.0, 0.0],
        1e-9,
        "left normal",
    );
}

/// Coplanar fuse: a block abutting the plate's right side, flush with its top
/// and bottom. Records how BOP treats touching and coplanar faces.
#[test]
fn coplanar_fuse() {
    let mut k = OcctKernel::new();
    let mut tl = Timeline::new();
    let plate = k
        .extrude(&Plane::XY, &Profile::rect(0.0, 0.0, 40.0, H, "r."), T)
        .unwrap();
    tl.start(&k, Some("plate"), "extrude", 1, plate).unwrap();
    let s = tl.current().unwrap();
    let block = k.make_box([40.0, 0.0, 0.0], [10.0, H, T]).unwrap();
    let fuse = k.boolean(BoolOp::Fuse, s, block.shape).unwrap();
    summarize("coplanar fuse", &fuse);
    println!("faces after fuse: {}", k.faces(fuse.shape).unwrap().len());
    tl.apply_with_tool(&k, Some("ext"), "join", 2, &block, fuse)
        .unwrap();
    let right = tl.resolve(&k, &FaceRef::side("plate", "r.right"));
    println!("plate.side(r.right) after flush fuse: {right:?}");
    assert!(
        matches!(right, Err(NameError::Consumed { .. })),
        "internal contact face is deleted"
    );
    let end = tl.resolve(&k, &FaceRef::role("plate", "end")).unwrap();
    let ext_top = tl.resolve(&k, &FaceRef::role("ext", "top")).unwrap();
    println!(
        "plate.end -> {:?}, ext.top -> {:?}",
        end.faces, ext_top.faces
    );
    // Without UnifySameDomain the coplanar tops stay separate faces.
    assert_eq!(end.faces.len(), 1);
    assert_eq!(ext_top.faces.len(), 1);
    assert_ne!(end.faces, ext_top.faces);
}

/// Shell (MakeThickSolid): history of the outer faces and the generated inner faces.
#[test]
fn shell_history() {
    let mut k = OcctKernel::new();
    let mut tl = Timeline::new();
    let b = k.make_box([0.0; 3], [70.0, 50.0, 30.0]).unwrap();
    let top = b.named("top").unwrap().to_vec();
    tl.start(&k, Some("outer"), "box", 1, b).unwrap();
    let s = tl.current().unwrap();
    let sh = k.shell(s, &top, 2.0).unwrap();
    summarize("shell", &sh);
    println!("shell.inner = {:?}", sh.named("inner"));
    let inner = sh.named("inner").unwrap().to_vec();
    tl.apply(&k, Some("sh"), "shell", 2, sh).unwrap();
    let s = tl.current().unwrap();
    assert!(k.is_valid(s).unwrap());
    assert!(approx(
        k.volume(s).unwrap(),
        70.0 * 50.0 * 30.0 - 66.0 * 46.0 * 28.0,
        1e-3
    ));
    for role in ["left", "right", "front", "back", "bottom"] {
        let r = tl
            .resolve(&k, &FaceRef::role("outer", role))
            .unwrap_or_else(|e| panic!("{role}: {e}"));
        assert_eq!(r.faces.len(), 1, "{role}");
        assert!(r.suspicious.is_empty(), "{role}");
    }
    // Surprise: the removed ("open") face is reported Modified, into the rim.
    let top = tl.resolve(&k, &FaceRef::role("outer", "top"));
    println!("outer.top after shell: {top:?}");
    let top = top.unwrap();
    assert_eq!(top.faces.len(), 1);
    let rim = face(&k, s, top.faces[0]);
    println!("rim: {rim:?}");
    assert!(approx(rim.area, 70.0 * 50.0 - 66.0 * 46.0, 1e-6));
    assert_v(rim.normal, [0.0, 0.0, 1.0], 1e-9, "rim normal");
    // inner faces: 5 walls generated from the 5 kept outer faces
    println!("inner faces: {inner:?}");
    assert_eq!(inner.len(), 5);
    let fs = k.faces(s).unwrap();
    for &f in &inner {
        let fi = &fs[f as usize];
        let c = fi.centroid;
        assert!(
            c[0] > 1.0 && c[0] < 69.0 && c[1] > 1.0 && c[1] < 49.0 && c[2] > 1.0,
            "inner face {f} at {c:?}"
        );
    }
}

/// (f, adversarial) an upstream edit that changes the *topology* the names
/// resolve to: move the slot so it starts at the plate's edge (y -1..3). The
/// left face is now trimmed, not split, so `side(left)` resolves to one face,
/// and anything downstream that relied on two faces sees a different set.
#[test]
fn experiment_f_topology_change() {
    for (y0, expect) in [(5.0, 2usize), (-1.0, 1usize)] {
        let mut k = OcctKernel::new();
        let mut tl = Timeline::new();
        let plate = k
            .extrude(&Plane::XY, &Profile::rect(0.0, 0.0, 40.0, H, "r."), T)
            .unwrap();
        tl.start(&k, Some("plate"), "extrude", 1, plate).unwrap();
        let s = tl.current().unwrap();
        let slot = k.make_box([-1.0, y0, -1.0], [6.0, 4.0, T + 2.0]).unwrap();
        let cut = k.boolean(BoolOp::Cut, s, slot.shape).unwrap();
        tl.apply_with_tool(&k, Some("slot"), "cut", 2, &slot, cut)
            .unwrap();
        let l = res(&k, &tl, &FaceRef::side("plate", "r.left"));
        println!("slot at y0={y0}: side(left) -> {} face(s)", l.faces.len());
        assert_eq!(l.faces.len(), expect);
        all_planar_with_normal(&k, tl.current().unwrap(), &l.faces, [-1.0, 0.0, 0.0]);
        // with the slot at the edge, edge(left, bottom) no longer exists
        let lb = shared_edges(
            &k,
            tl.current().unwrap(),
            &l.faces,
            &res(&k, &tl, &FaceRef::side("plate", "r.bottom")).faces,
        )
        .unwrap();
        println!("  edge(side(left), side(bottom)) -> {} edge(s)", lb.len());
        assert_eq!(lb.len(), if y0 < 0.0 { 0 } else { 1 });
    }
}

/// A disjoint tool: nothing changes, everything is Kept.
#[test]
fn disjoint_cut_keeps_everything() {
    let mut k = OcctKernel::new();
    let a = k.make_box([0.0; 3], [10.0; 3]).unwrap();
    let b = k.make_box([20.0; 3], [5.0; 3]).unwrap();
    let r = k.boolean(BoolOp::Cut, a.shape, b.shape).unwrap();
    summarize("disjoint cut", &r);
    assert!(
        r.history.operands[0]
            .faces
            .iter()
            .all(|h| matches!(h.fate, Fate::Kept(_)))
    );
    assert!(
        r.history.operands[1]
            .faces
            .iter()
            .all(|h| h.descendants().is_empty())
    );
}

/// Errors surface as KernelError, not crashes.
#[test]
fn kernel_errors() {
    let mut k = OcctKernel::new();
    let b = k.make_box([0.0; 3], [10.0; 3]).unwrap();
    let e = k.make_box([0.0; 3], [0.0, 1.0, 1.0]).unwrap_err();
    println!("{e}");
    let edges: Vec<u32> = (0..12).collect();
    // radius > half the box: OCCT reports IsDone() with an invalid solid.
    // With validation on (default) that becomes an error...
    let e = k.fillet(b.shape, &edges, 6.0).unwrap_err();
    println!("fillet r=6 (validated): {e}");
    assert_eq!(e.op, "fillet");
    // ...without it, record what OCCT hands back.
    k.validate = false;
    match k.fillet(b.shape, &edges, 6.0) {
        Ok(r) => println!(
            "fillet r=6 on 10mm cube: Ok, valid={} solids={} volume={:.3} faces={}",
            k.is_valid(r.shape).unwrap(),
            k.solid_count(r.shape).unwrap(),
            k.volume(r.shape).unwrap(),
            k.faces(r.shape).unwrap().len()
        ),
        Err(e) => {
            println!("fillet r=6: {e}");
            assert_eq!(e.op, "fillet");
        }
    }
    k.validate = true;
    let e = k.fillet(b.shape, &edges, 20.0).unwrap_err();
    println!("fillet r=20: {e}");
    let open = Profile {
        loops: vec![ProfileLoop::Polyline {
            points: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]],
            tags: vec!["a".into(), "b".into()],
        }],
    };
    assert!(k.extrude(&Plane::XY, &open, 1.0).is_err());
    assert!(k.fillet(b.shape, &[99], 1.0).is_err());
}

/// A sketch-profile `cut` composed from kernel ops: extrude the profile
/// *against* the sketch normal (negative distance) into a tool, then a
/// boolean cut. The feature's names (`.end` = floor, `.side(c)` = bore wall)
/// are the tool's names mapped through the cut's operand-1 history.
#[test]
fn pocket_cut_composition() {
    let mut k = OcctKernel::new();
    let mut tl = Timeline::new();
    let plate = k
        .extrude(&Plane::XY, &Profile::rect(0.0, 0.0, 40.0, H, "r."), T)
        .unwrap();
    tl.start(&k, Some("plate"), "extrude", 1, plate).unwrap();
    let s = tl.current().unwrap();
    // sketch on plate.end (z = T), profile: circle c + a square pocket q
    let on_top = Plane {
        origin: [0.0, 0.0, T],
        normal: [0.0, 0.0, 1.0],
        u_axis: [1.0, 0.0, 0.0],
    };
    let circle = Profile {
        loops: vec![ProfileLoop::Circle {
            center: [10.0, 15.0],
            radius: 4.0,
            tag: "c".into(),
        }],
    };
    let tool = k.extrude(&on_top, &circle, -5.0).unwrap();
    assert!(
        k.is_valid(tool.shape).unwrap(),
        "negative extrude is a valid solid"
    );
    assert!(
        approx(k.volume(tool.shape).unwrap(), PI * 16.0 * 5.0, 1e-6),
        "negative extrude volume is positive"
    );
    let cut = k.boolean(BoolOp::Cut, s, tool.shape).unwrap();
    tl.apply_with_tool(&k, Some("pocket"), "cut", 2, &tool, cut)
        .unwrap();
    let s = tl.current().unwrap();
    let floor = res(&k, &tl, &FaceRef::role("pocket", "end"));
    assert_eq!(floor.faces.len(), 1);
    let fi = face(&k, s, floor.faces[0]);
    assert_v(fi.normal, [0.0, 0.0, 1.0], 1e-9, "floor faces up");
    assert!(approx(fi.centroid[2], T - 5.0, 1e-9));
    let wall = res(&k, &tl, &FaceRef::side("pocket", "c"));
    assert_eq!(face(&k, s, wall.faces[0]).surface, SurfaceKind::Cylinder);
    // the tool's start cap is coplanar with plate.end: it generates nothing
    assert!(matches!(
        tl.resolve(&k, &FaceRef::role("pocket", "start")),
        Err(NameError::NothingGenerated(_))
    ));
    // plate.end now has a hole in it
    let end = res(&k, &tl, &FaceRef::role("plate", "end"));
    assert!(approx(
        face(&k, s, end.faces[0]).area,
        40.0 * H - PI * 16.0,
        1e-6
    ));
    // edge(plate.end, pocket.side(c)) = the pocket's entry edge (one circle)
    let rim = shared_edges(&k, s, &end.faces, &wall.faces).unwrap();
    assert_eq!(rim.len(), 1);
    assert_eq!(
        k.edges(s).unwrap()[rim[0] as usize].curve,
        CurveKind::Circle
    );
}
