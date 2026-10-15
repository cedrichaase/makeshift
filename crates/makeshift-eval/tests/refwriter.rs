//! The reference writer (`makeshift_eval::refwriter`, design doc §3.4):
//! a set of edges → the most stable reference that resolves to exactly it.

use makeshift_eval::refwriter::{
    Expansion, Stability, Writer, write_face_reference, write_reference,
};
use makeshift_eval::{Options, Outcome, Probe, ProbeValue, evaluate, evaluate_probe};
use makeshift_kernel::{CurveKind, EdgeIdx, Kernel, OcctKernel, Vec3};

/// Relative file names resolve in the corpus directory (`svg`, §6.3).
fn opts() -> Options {
    Options {
        base_dir: Some(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples")),
        ..Default::default()
    }
}

fn eval(src: &str) -> (OcctKernel, Outcome) {
    let mut k = OcctKernel::new();
    let out = evaluate(&mut k, src, &opts()).unwrap_or_else(|f| panic!("{f}"));
    (k, out)
}

/// Final edges of body 0 whose two end points satisfy `pred`.
fn edges_where(k: &OcctKernel, o: &Outcome, pred: impl Fn(Vec3, Vec3) -> bool) -> Vec<EdgeIdx> {
    let shape = o.bodies[0].shape.unwrap();
    k.edges(shape)
        .unwrap()
        .iter()
        .enumerate()
        .filter(|(_, e)| e.curve != CurveKind::Degenerate && pred(e.p0, e.p1))
        .map(|(i, _)| i as EdgeIdx)
        .collect()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

/// What `expr` resolves to at the end of `body`.
fn probe(src: &str, body: &str, expr: &str) -> Vec<EdgeIdx> {
    let mut k = OcctKernel::new();
    let (_, r) = evaluate_probe(
        &mut k,
        src,
        &opts(),
        Probe {
            body: body.into(),
            bindings: vec![],
            exprs: vec![expr.into()],
        },
    )
    .unwrap_or_else(|f| panic!("{f}"));
    match &r[0] {
        Ok(ProbeValue::Edges(e)) => e.clone(),
        other => panic!("{expr}: {other:?}"),
    }
}

const BOX: &str = "body t\n  b = box size: (40, 30, 20)\n";

#[test]
fn box_edge_is_edge_between_its_faces() {
    let (mut k, o) = eval(BOX);
    // the box is centred on x/y and sits on z = 0: the top front edge
    let e = edges_where(&k, &o, |a, b| {
        near(a[1], -15.0) && near(b[1], -15.0) && near(a[2], 20.0) && near(b[2], 20.0)
    });
    assert_eq!(e.len(), 1);
    let w = write_reference(&mut k, BOX, &o, 0, &e, None).unwrap();
    assert_eq!(w.reference, "edge(b.top, b.front)");
    assert_eq!(w.stability, Stability::Generator);
    assert_eq!(w.bindings, []);
    assert_eq!(w.edges, e);
    // the native single-edge reference agrees
    let wr = Writer::new(&k, BOX, &o, 0, false).unwrap();
    assert_eq!(
        wr.single_edge_reference(e[0]).as_deref(),
        Some("edge(b.top, b.front)")
    );
}

#[test]
fn vertical_box_edges_are_parallel_z() {
    let (mut k, o) = eval(BOX);
    let vertical = edges_where(&k, &o, |a, b| near(a[0], b[0]) && near(a[1], b[1]));
    assert_eq!(vertical.len(), 4);
    let w = write_reference(&mut k, BOX, &o, 0, &vertical, None).unwrap();
    assert_eq!(w.reference, "b.edges.parallel(z)");
    assert_eq!(w.stability, Stability::Selector);
    // and the Parallel expansion of one of them finds the same set
    let wr = Writer::new(&k, BOX, &o, 0, false).unwrap();
    assert_eq!(
        wr.expand(vertical[0], Expansion::Parallel).unwrap(),
        vertical
    );
    let w = write_reference(&mut k, BOX, &o, 0, &vertical, Some(Expansion::Parallel)).unwrap();
    assert_eq!(w.reference, "b.edges.parallel(z)");
}

#[test]
fn top_loop_is_face_edges() {
    let (mut k, o) = eval(BOX);
    let top = edges_where(&k, &o, |a, b| near(a[2], 20.0) && near(b[2], 20.0));
    assert_eq!(top.len(), 4);
    let wr = Writer::new(&k, BOX, &o, 0, false).unwrap();
    let face_top = 5; // left right front back bottom top
    let expanded = wr.expand(top[0], Expansion::Loop { face: None }).unwrap();
    // without a face, the first adjacent planar face: either top or a side
    assert_eq!(expanded.len(), 4);
    assert_eq!(
        wr.expand(
            top[0],
            Expansion::Loop {
                face: Some(face_top)
            }
        )
        .unwrap(),
        top
    );
    let w = write_reference(
        &mut k,
        BOX,
        &o,
        0,
        &top,
        Some(Expansion::Loop {
            face: Some(face_top),
        }),
    )
    .unwrap();
    assert_eq!(w.reference, "b.top.edges");
    assert_eq!(w.stability, Stability::Selector);
    // without the expansion hint, the edge-between form wins (§3.4 order)
    let w = write_reference(&mut k, BOX, &o, 0, &top, None).unwrap();
    assert_eq!(
        w.reference,
        "edge(b.top, b.back + b.front + b.left + b.right)"
    );
}

#[test]
fn extruded_rect_edge_names_the_sketch_entity() {
    let src = "sketch profile on: xy\n  r = rect at: (0, 0) size: (40, 30)\n\nbody slab\n  l = extrude profile by: 12mm\n";
    let (mut k, o) = eval(src);
    let xmin = edges_where(&k, &o, |_, _| true)
        .into_iter()
        .map(|e| k.edges(o.bodies[0].shape.unwrap()).unwrap()[e as usize].p0[0])
        .fold(f64::INFINITY, f64::min);
    let e = edges_where(&k, &o, |a, b| {
        near(a[0], xmin) && near(b[0], xmin) && near(a[2], 12.0) && near(b[2], 12.0)
    });
    assert_eq!(e.len(), 1);
    let w = write_reference(&mut k, src, &o, 0, &e, None).unwrap();
    assert_eq!(w.reference, "edge(l.end, l.side(r.left))");
    assert_eq!(w.stability, Stability::Generator);
}

#[test]
fn unbound_feature_gets_a_lazy_binding() {
    let src = "body t\n  b = box size: (40, 30, 20)\n  sketch s on: b.top\n    c = circle at: (0, 0) d: 10\n  cut s depth: 5\n";
    let (mut k, o) = eval(src);
    let shape = o.bodies[0].shape.unwrap();
    let infos = k.edges(shape).unwrap();
    let entry: Vec<EdgeIdx> = (0..infos.len() as EdgeIdx)
        .filter(|&e| {
            infos[e as usize].curve == CurveKind::Circle && near(infos[e as usize].mid[2], 20.0)
        })
        .collect();
    assert_eq!(entry.len(), 1, "one circular edge on the top");
    let w = write_reference(&mut k, src, &o, 0, &entry, None).unwrap();
    assert_eq!(w.reference, "edge(b.top, cut1.side(c))");
    let [b] = &w.bindings[..] else {
        panic!("one lazy binding: {:?}", w.bindings)
    };
    assert_eq!(b.text, "cut1 = ");
    assert_eq!(&src[usize::from(b.at)..], "cut s depth: 5\n");
    // applying the binding gives a source where the reference resolves the same
    let mut applied = src.to_string();
    applied.insert_str(b.at.into(), &b.text);
    assert_eq!(probe(&applied, "t", &w.reference), entry);
}

#[test]
fn picks_are_the_last_resort() {
    // a face no feature names cannot be written; force picks by asking for
    // an edge set no generator or selector reaches
    let (mut k, o) = eval(BOX);
    let top_front = edges_where(&k, &o, |a, b| {
        near(a[1], -15.0) && near(b[1], -15.0) && near(a[2], 20.0) && near(b[2], 20.0)
    });
    let wr = Writer::new(&k, BOX, &o, 0, true).unwrap();
    let cands = wr.candidates(&top_front, None);
    let pick = cands
        .iter()
        .find(|c| c.stability == Stability::Pick)
        .unwrap();
    assert_eq!(pick.text, "t.edge_near((0, -15, 20))");
    assert_eq!(probe(BOX, "t", &pick.text), top_front);
    let _ = write_reference(&mut k, BOX, &o, 0, &top_front, None).unwrap();
}

/// Every fillet/chamfer subject of the corpus: resolve it where the
/// feature runs (the source cut off before its line), then check the
/// writer finds a reference to exactly those edges.
#[test]
fn corpus_fillet_subjects_round_trip() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "shift"))
        .collect();
    names.sort();
    let mut checked = 0;
    for path in names {
        let src = std::fs::read_to_string(&path).unwrap();
        let mut body = None;
        let mut offset = 0;
        for line in src.split_inclusive('\n') {
            if let Some(n) = line.strip_prefix("body ") {
                body = Some(n.split_whitespace().next().unwrap().to_string());
            }
            let t = line.trim_start();
            let cmd = ["fillet ", "chamfer "].iter().find(|c| t.starts_with(**c));
            if let (Some(cmd), Some(b)) = (cmd, &body) {
                let rest = &t[cmd.len()..];
                // a long statement continues its labels on the next lines
                let subject = match rest.find(" r:").or_else(|| rest.find(" d:")) {
                    Some(i) => &rest[..i],
                    None => rest,
                }
                .trim();
                // `for:` links may name requirements after the cut; they
                // never change geometry (spec §16.2) and are formatted
                // last, so drop them
                let cut: String = src[..offset]
                    .split_inclusive('\n')
                    .map(|l| match l.find(" for: ") {
                        Some(i) => format!("{}\n", &l[..i]),
                        None => l.to_string(),
                    })
                    .collect();
                let cut = cut.as_str();
                let want = probe(cut, b, subject);
                assert!(!want.is_empty());
                let mut k = OcctKernel::new();
                let o = evaluate(&mut k, cut, &opts()).unwrap_or_else(|f| panic!("{f}"));
                let bi = o.bodies.iter().position(|x| &x.name == b).unwrap();
                let w = write_reference(&mut k, cut, &o, bi, &want, None)
                    .unwrap_or_else(|e| panic!("{}: `{subject}`: {e}", path.display()));
                assert_eq!(w.edges, want);
                assert_ne!(
                    w.stability,
                    Stability::Pick,
                    "{}: `{subject}` → {}",
                    path.display(),
                    w.reference
                );
                eprintln!(
                    "{}: `{subject}` → `{}`",
                    path.file_name().unwrap().to_string_lossy(),
                    w.reference
                );
                checked += 1;
            }
            offset += line.len();
        }
    }
    assert!(checked >= 9, "{checked}");
}

/// The `sketch on:` reference of each planar face (design doc §5.1): a
/// generator name, lazily bound when the feature is unbound, and valid when
/// a sketch on it is appended at the end of the body.
#[test]
fn sketch_plane_references() {
    let (k, o) = eval(BOX);
    let w = Writer::new(&k, BOX, &o, 0, false).unwrap();
    let shape = o.bodies[0].shape.unwrap();
    let faces = k.faces(shape).unwrap();
    let mut names: Vec<String> = (0..faces.len() as u32)
        .map(|f| {
            let (r, b) = w.sketch_plane_reference(f).expect("every box face");
            assert_eq!(b, []);
            r
        })
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "b.back", "b.bottom", "b.front", "b.left", "b.right", "b.top"
        ]
    );

    let src = "body t\n  b = box size: (40, 30, 20)\n  sketch s on: b.top\n    c = circle at: (0, 0) d: 10\n  cut s depth: 5\n  p = cylinder d: 4 h: 30 at: (15, 0, 0)\n";
    let (k, o) = eval(src);
    let w = Writer::new(&k, src, &o, 0, false).unwrap();
    let shape = o.bodies[0].shape.unwrap();
    let faces = k.faces(shape).unwrap();
    let floor = (0..faces.len())
        .find(|&f| near(faces[f].centroid[2], 15.0) && near(faces[f].normal[2], 1.0))
        .unwrap() as u32;
    let (r, b) = w.sketch_plane_reference(floor).unwrap();
    assert_eq!(r, "cut1.end");
    let [b] = &b[..] else {
        panic!("one lazy binding: {b:?}")
    };
    assert_eq!(b.text, "cut1 = ");
    // applied, a sketch on it at the end of the body evaluates
    let mut applied = src.to_string();
    applied.insert_str(b.at.into(), &b.text);
    applied.push_str("  sketch on: cut1.end\n    circle d: 2\n");
    eval(&applied);
    // curved faces have none
    let side = (0..faces.len())
        .find(|&f| faces[f].surface != makeshift_kernel::SurfaceKind::Plane)
        .unwrap();
    assert_eq!(w.sketch_plane_reference(side as u32), None);
}

/// Same feature and Shared (design doc §3.3): `F.edges`, `F.sides`,
/// `F.faces` and `edge(a, b)`, each verified by the evaluator.
#[test]
fn same_feature_and_shared_expansions() {
    let src = "sketch p on: xy\n  r = rect size: (20, 10)\n\nbody t\n  b = box size: (40, 30, 5)\n  boss = extrude p by: 10\n";
    let (mut k, o) = eval(src);
    let shape = o.bodies[0].shape.unwrap();
    let faces = k.faces(shape).unwrap();
    let w = Writer::new(&k, src, &o, 0, false).unwrap();
    // a boss side → every side of the boss
    let side = (0..faces.len())
        .find(|&f| near(faces[f].normal[0], 1.0) && near(faces[f].centroid[0], 10.0))
        .unwrap() as u32;
    let sides = w.expand_face(side).unwrap();
    assert_eq!(sides.len(), 4);
    let r = write_face_reference(&mut k, src, &o, 0, &sides).unwrap();
    assert_eq!(r.reference, "boss.sides");
    // a box face → every face of the box that is left
    let bottom = (0..faces.len())
        .find(|&f| near(faces[f].normal[2], -1.0))
        .unwrap() as u32;
    let all = w.expand_face(bottom).unwrap();
    let r = write_face_reference(&mut k, src, &o, 0, &all).unwrap();
    assert_eq!(r.reference, "b.faces");
    // the boss's sides and the box's top share the boss's foot edges
    let top = (0..faces.len())
        .find(|&f| near(faces[f].normal[2], 1.0) && near(faces[f].centroid[2], 5.0))
        .unwrap() as u32;
    let mut set = sides.clone();
    set.push(top);
    let foot = w.shared_edges(&set).unwrap();
    assert_eq!(foot.len(), 4);
    let r = write_reference(&mut k, src, &o, 0, &foot, None).unwrap();
    assert_eq!(r.reference, "edge(b.top, boss.sides)");
    // two faces: their one edge
    let e = w.shared_edges(&[side, top]).unwrap();
    assert_eq!(e.len(), 1);
    assert!(w.shared_edges(&[bottom, side]).is_err());
    // an edge of the boss's foot → all edges of its feature
    let edge = foot[0];
    let feat = w.expand(edge, Expansion::Feature).unwrap();
    let r = write_reference(&mut k, src, &o, 0, &feat, Some(Expansion::Feature)).unwrap();
    assert!(r.reference.ends_with(".edges"), "{}", r.reference);
}

/// Applies `bindings` (byte offsets into `src`) back to front.
fn apply_bindings(src: &str, bindings: &[makeshift_eval::refwriter::BindingInsert]) -> String {
    let mut out = src.to_string();
    for b in bindings.iter().rev() {
        out.insert_str(b.at.into(), &b.text);
    }
    out
}

/// The top edge at the lowest x of an extruded 40 × 30 rectangle, 12 high.
fn left_top_edge(k: &OcctKernel, o: &Outcome) -> Vec<EdgeIdx> {
    edges_where(k, o, |a, b| {
        near(a[0], -20.0) && near(b[0], -20.0) && near(a[2], 12.0) && near(b[2], 12.0)
    })
}

/// An unnamed sketch entity is named lazily (spec §13), so the side it
/// sweeps gets a name instead of a pick.
#[test]
fn unnamed_entity_gets_a_lazy_binding() {
    let src = "sketch profile on: xy\n  rect at: (0, 0) size: (40, 30)\n\nbody slab\n  l = extrude profile by: 12mm\n";
    let (mut k, o) = eval(src);
    let e = left_top_edge(&k, &o);
    assert_eq!(e.len(), 1);
    let w = write_reference(&mut k, src, &o, 0, &e, None).unwrap();
    assert_eq!(w.reference, "edge(l.end, l.side(rect1.left))");
    assert_eq!(w.stability, Stability::Generator);
    let [b] = &w.bindings[..] else {
        panic!("one lazy binding: {:?}", w.bindings)
    };
    assert_eq!(b.text, "rect1 = ");
    assert!(src[usize::from(b.at)..].starts_with("rect at:"));
    let applied = apply_bindings(src, &w.bindings);
    assert_eq!(probe(&applied, "slab", &w.reference), e);
    // the face itself, for push and `sketch on:`
    let faces = k.faces(o.bodies[0].shape.unwrap()).unwrap();
    let f = (0..faces.len())
        .find(|&f| near(faces[f].centroid[0], -20.0))
        .unwrap() as u32;
    let wr = Writer::new(&k, src, &o, 0, false).unwrap();
    let (r, b) = wr.sketch_plane_reference(f).unwrap();
    assert_eq!(r, "l.side(rect1.left)");
    assert_eq!(b, w.bindings);
    drop(wr);
    let wf = write_face_reference(&mut k, src, &o, 0, &[f]).unwrap();
    assert_eq!(wf.reference, "l.side(rect1.left)");
    assert_eq!(wf.bindings, w.bindings);
}

/// A lone unnamed circle's side is all of `F.sides`: no binding needed.
#[test]
fn lone_unnamed_circle_keeps_sides() {
    let src = "sketch s on: xy\n  circle at: (0, 0) d: 10\n\nbody rod\n  l = extrude s by: 12mm\n";
    let (mut k, o) = eval(src);
    let shape = o.bodies[0].shape.unwrap();
    let infos = k.edges(shape).unwrap();
    let top: Vec<EdgeIdx> = (0..infos.len() as EdgeIdx)
        .filter(|&e| {
            infos[e as usize].curve == CurveKind::Circle && near(infos[e as usize].mid[2], 12.0)
        })
        .collect();
    assert_eq!(top.len(), 1);
    let w = write_reference(&mut k, src, &o, 0, &top, None).unwrap();
    assert_eq!(w.reference, "edge(l.end, l.sides)");
    assert_eq!(w.bindings, []);
}

/// An unbound feature and an unnamed entity: two bindings, in source order.
#[test]
fn unbound_feature_and_unnamed_entity() {
    let src =
        "body slab\n  sketch s on: xy\n    rect at: (0, 0) size: (40, 30)\n  extrude s by: 12mm\n";
    let (mut k, o) = eval(src);
    let e = left_top_edge(&k, &o);
    assert_eq!(e.len(), 1);
    let w = write_reference(&mut k, src, &o, 0, &e, None).unwrap();
    assert_eq!(w.reference, "edge(extrude1.end, extrude1.side(rect1.left))");
    let texts: Vec<&str> = w.bindings.iter().map(|b| b.text.as_str()).collect();
    assert_eq!(texts, ["rect1 = ", "extrude1 = "]);
    let applied = apply_bindings(src, &w.bindings);
    assert_eq!(probe(&applied, "slab", &w.reference), e);
}

/// A broadcast `at:` makes several entities with one statement: binding
/// it can't name one of them.
#[test]
fn broadcast_entities_are_not_named() {
    let src = "sketch s on: xy\n  rect at: [(0, 0), (60, 0)] size: (40, 30)\n\nbody slab\n  l = extrude s by: 12mm\n";
    let (mut k, o) = eval(src);
    let e = left_top_edge(&k, &o);
    assert_eq!(e.len(), 1);
    let w = write_reference(&mut k, src, &o, 0, &e, None).unwrap();
    assert!(!w.reference.contains("rect1"), "{}", w.reference);
    assert_eq!(w.bindings, []);
}
