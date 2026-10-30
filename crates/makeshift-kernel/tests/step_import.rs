//! STEP import and the analysis queries (reverse engineering, ADR 0008).
//! Every STEP file here is one the kernel wrote itself (D5).

use makeshift_kernel::*;
use std::f64::consts::{PI, TAU};

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn close3(a: Vec3, b: Vec3, tol: f64) -> bool {
    (0..3).all(|i| close(a[i], b[i], tol))
}

fn step_of(k: &mut OcctKernel, parts: &[(&str, ShapeId)]) -> Vec<u8> {
    let parts: Vec<(String, ShapeId)> = parts.iter().map(|(n, s)| (n.to_string(), *s)).collect();
    k.write_step(&parts).unwrap()
}

/// A 20 × 20 × 10 box with a Ø6 bore through its middle along z.
fn box_with_hole(k: &mut OcctKernel) -> ShapeId {
    let b = k.make_box([0.0; 3], [20.0, 20.0, 10.0]).unwrap().shape;
    let c = k
        .cylinder([10.0, 10.0, -1.0], [0.0, 0.0, 1.0], 3.0, 12.0)
        .unwrap()
        .shape;
    k.boolean(BoolOp::Cut, b, c).unwrap().shape
}

fn round_trip(k: &mut OcctKernel, s: ShapeId) -> ShapeId {
    let bytes = step_of(k, &[("part", s)]);
    let imp = k.read_step(&bytes).unwrap();
    assert_eq!(imp.solids.len(), 1);
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    let r = &imp.solids[0];
    assert!(r.result.history.operands.is_empty() && r.result.named.is_empty());
    let t = r.result.shape;
    let (v0, v1) = (k.volume(s).unwrap(), k.volume(t).unwrap());
    assert!((v0 - v1).abs() <= 1e-6 * v0, "volume {v0} vs {v1}");
    assert_eq!(k.faces(s).unwrap().len(), k.faces(t).unwrap().len());
    let (b0, b1) = (k.bbox(s).unwrap(), k.bbox(t).unwrap());
    assert!(close3(b0.0, b1.0, 1e-6) && close3(b0.1, b1.1, 1e-6), "{b0:?} vs {b1:?}");
    t
}

#[test]
fn round_trip_box_cylinder_fillet() {
    let mut k = OcctKernel::new();
    let b = k.make_box([1.0, 2.0, 3.0], [10.0, 20.0, 30.0]).unwrap().shape;
    let t = round_trip(&mut k, b);
    let surfaces = k.surfaces(t).unwrap();
    let faces = k.faces(t).unwrap();
    assert_eq!(surfaces.len(), 6);
    let mut normals = Vec::new();
    for (s, f) in surfaces.iter().zip(&faces) {
        let Surface::Plane { origin, normal } = *s else {
            panic!("{s:?}")
        };
        // outward, and the plane's point nearest the world origin
        assert!(close3(normal, f.normal, 1e-9), "{normal:?} vs {:?}", f.normal);
        let d: f64 = (0..3).map(|i| origin[i] * normal[i]).sum();
        let on: f64 = (0..3).map(|i| f.centroid[i] * normal[i]).sum();
        assert!(close(d, on, 1e-9));
        assert!(close3(origin, normal.map(|c| c * d), 1e-9));
        normals.push(normal.map(|c| c.round() as i32));
    }
    normals.sort();
    assert_eq!(
        normals,
        vec![
            [-1, 0, 0],
            [0, -1, 0],
            [0, 0, -1],
            [0, 0, 1],
            [0, 1, 0],
            [1, 0, 0]
        ]
    );
    // every box edge is a line of length 10, 20 or 30
    for c in k.curves(t).unwrap() {
        let Curve::Line { p0, p1 } = c else {
            panic!("{c:?}")
        };
        let len = (0..3).map(|i| (p1[i] - p0[i]).powi(2)).sum::<f64>().sqrt();
        assert!([10.0, 20.0, 30.0].iter().any(|&l| close(len, l, 1e-9)));
    }
    // each face touches the four faces that are not opposite it
    let adj = k.face_adjacency(t).unwrap();
    assert_eq!(adj.len(), 6);
    for (i, l) in adj.iter().enumerate() {
        assert_eq!(l.len(), 4, "face {i}: {l:?}");
        assert!(l.windows(2).all(|w| w[0] < w[1]) && !l.contains(&(i as u32)));
    }

    let c = k
        .cylinder([5.0, -3.0, 0.0], [0.0, 0.0, -1.0], 4.0, 8.0)
        .unwrap()
        .shape;
    let t = round_trip(&mut k, c);
    let cyls: Vec<Surface> = k
        .surfaces(t)
        .unwrap()
        .into_iter()
        .filter(|s| matches!(s, Surface::Cylinder { .. }))
        .collect();
    assert_eq!(cyls.len(), 1);
    let Surface::Cylinder {
        origin,
        axis,
        radius,
        sweep,
        concave,
    } = cyls[0]
    else {
        unreachable!()
    };
    assert!(close3(axis, [0.0, 0.0, 1.0], 1e-12), "canonical sign: {axis:?}");
    assert!(close3(origin, [5.0, -3.0, 0.0], 1e-9), "{origin:?}");
    assert!(close(radius, 4.0, 1e-9) && close(sweep, TAU, 1e-9) && !concave);
    let circles: Vec<Curve> = k
        .curves(t)
        .unwrap()
        .into_iter()
        .filter(|c| matches!(c, Curve::Circle { .. }))
        .collect();
    assert_eq!(circles.len(), 2);
    for c in circles {
        let Curve::Circle { radius, sweep, .. } = c else {
            unreachable!()
        };
        assert!(close(radius, 4.0, 1e-9) && close(sweep, TAU, 1e-9));
    }

    // a filleted body keeps its volume and its round faces are convex
    let b = k.make_box([0.0; 3], [10.0, 10.0, 10.0]).unwrap().shape;
    let f = k.fillet(b, &[0, 1, 2, 3], 2.0).unwrap().shape;
    let t = round_trip(&mut k, f);
    let rounds: Vec<Surface> = k
        .surfaces(t)
        .unwrap()
        .into_iter()
        .filter(|s| matches!(s, Surface::Cylinder { .. }))
        .collect();
    assert!(!rounds.is_empty());
    for r in rounds {
        let Surface::Cylinder {
            radius,
            sweep,
            concave,
            ..
        } = r
        else {
            unreachable!()
        };
        assert!(close(radius, 2.0, 1e-9) && close(sweep, PI / 2.0, 1e-9) && !concave);
    }
}

#[test]
fn a_bore_is_concave() {
    let mut k = OcctKernel::new();
    let s = box_with_hole(&mut k);
    let t = round_trip(&mut k, s);
    let bores: Vec<Surface> = k
        .surfaces(t)
        .unwrap()
        .into_iter()
        .filter(|s| matches!(s, Surface::Cylinder { .. }))
        .collect();
    assert!(!bores.is_empty());
    let mut sweep_sum = 0.0;
    for b in bores {
        let Surface::Cylinder {
            origin,
            axis,
            radius,
            sweep,
            concave,
        } = b
        else {
            unreachable!()
        };
        assert!(concave && close(radius, 3.0, 1e-9));
        assert!(close3(origin, [10.0, 10.0, 0.0], 1e-9) && close3(axis, [0.0, 0.0, 1.0], 1e-12));
        sweep_sum += sweep;
    }
    assert!(close(sweep_sum, TAU, 1e-9), "{sweep_sum}");
}

#[test]
fn two_solids_names_header_and_gap() {
    let mut k = OcctKernel::new();
    let a = k.make_box([0.0; 3], [10.0, 20.0, 5.0]).unwrap().shape;
    let b = k.make_box([13.0, 0.0, 0.0], [4.0, 4.0, 4.0]).unwrap().shape;
    let bytes = step_of(&mut k, &[("plate", a), ("post", b)]);
    let imp = k.read_step(&bytes).unwrap();
    assert_eq!(imp.solids.len(), 2);
    assert_eq!(imp.solids[0].product.as_deref(), Some("plate"));
    assert_eq!(imp.solids[1].product.as_deref(), Some("post"));
    assert!(imp.solids.iter().all(|s| !s.placed));
    assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
    assert_eq!(
        imp.header,
        StepHeader {
            schema: "AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }".into(),
            originating_system: "makeshift".into(),
            units: "mm".into(),
            file_name: "makeshift".into(),
            file_date: "1970-01-01T00:00:00".into(),
        }
    );
    let (p, q) = (imp.solids[0].result.shape, imp.solids[1].result.shape);
    assert!(close(k.volume(p).unwrap(), 1000.0, 1e-6));
    assert!(close(k.volume(q).unwrap(), 64.0, 1e-6));
    assert_eq!(k.shell_count(p).unwrap(), 1);
    let both = k.compound(&[p, q]).unwrap().shape;
    assert_eq!(k.shell_count(both).unwrap(), 2);
    let d = k.min_distance(p, q, 3).unwrap();
    assert!(!d.is_empty() && d.len() <= 3, "{d:?}");
    for (dist, pa, pb) in &d {
        assert!(close(*dist, 3.0, 1e-9));
        assert!(close(pa[0], 10.0, 1e-9) && close(pb[0], 13.0, 1e-9));
    }
    assert!(d.windows(2).all(|w| w[0].1 <= w[1].1));
    assert_eq!(k.min_distance(p, q, 1).unwrap().len(), 1);
}

#[test]
fn other_units_are_converted_to_millimetres() {
    let mut k = OcctKernel::new();
    let b = k.make_box([0.0; 3], [1.0, 2.0, 3.0]).unwrap().shape;
    let text = String::from_utf8(step_of(&mut k, &[("b", b)])).unwrap();
    assert!(text.contains("SI_UNIT(.MILLI.,.METRE.)"));
    // the same numbers, in metres
    let metres = text.replace("SI_UNIT(.MILLI.,.METRE.)", "SI_UNIT($,.METRE.)");
    let imp = k.read_step(metres.as_bytes()).unwrap();
    assert_eq!(imp.header.units, "m");
    let t = imp.solids[0].result.shape;
    let v = k.volume(t).unwrap();
    assert!(close(v, 6e9, 1e-6 * 6e9), "{v}");
    let (lo, hi) = k.bbox(t).unwrap();
    assert!(close3(lo, [0.0; 3], 1e-6) && close3(hi, [1000.0, 2000.0, 3000.0], 1e-6));
}

/// Signed area of a loop, arcs counted by their a-m-b polygon (enough for
/// the sign and for comparing sizes).
fn rough_area(l: &[Seg]) -> f64 {
    let mut pts = Vec::new();
    for s in l {
        match s {
            Seg::Line { a, .. } => pts.push(*a),
            Seg::Arc { a, m, .. } => {
                pts.push(*a);
                pts.push(*m);
            }
            Seg::Bezier { a, .. } => pts.push(*a),
        }
    }
    let n = pts.len();
    (0..n)
        .map(|i| {
            let (p, q) = (pts[i], pts[(i + 1) % n]);
            0.5 * (p[0] * q[1] - p[1] * q[0])
        })
        .sum()
}

fn ends(s: &Seg) -> (Vec2, Vec2, &str) {
    match s {
        Seg::Line { a, b, tag } | Seg::Arc { a, b, tag, .. } | Seg::Bezier { a, b, tag, .. } => {
            (*a, *b, tag)
        }
    }
}

fn assert_closed(l: &[Seg]) {
    for i in 0..l.len() {
        assert_eq!(ends(&l[i]).1, ends(&l[(i + 1) % l.len()]).0, "loop not chained at {i}");
    }
}

#[test]
fn section_of_a_box_with_a_hole() {
    let mut k = OcctKernel::new();
    let s = box_with_hole(&mut k);
    let plane = Plane {
        origin: [0.0, 0.0, 5.0],
        normal: [0.0, 0.0, 1.0],
        u_axis: [1.0, 0.0, 0.0],
    };
    let loops = k.section(s, &plane).unwrap();
    assert_eq!(loops.len(), 2, "{loops:?}");
    let (outer, hole) = (&loops[0], &loops[1]);
    assert_closed(outer);
    assert_closed(hole);
    assert_eq!(outer.len(), 4);
    assert!(outer.iter().all(|s| matches!(s, Seg::Line { tag, .. } if tag.is_empty())));
    assert_eq!(ends(&outer[0]).0, [0.0, 0.0], "starts at the smallest point");
    assert!(close(rough_area(outer), 400.0, 1e-9), "outer is CCW");
    assert!(hole.iter().all(|s| matches!(s, Seg::Arc { tag, .. } if tag.is_empty())));
    assert!(rough_area(hole) < 0.0, "hole is CW");
    for s in hole {
        let Seg::Arc { a, m, b, .. } = s else {
            unreachable!()
        };
        for p in [a, m, b] {
            assert!(close(((p[0] - 10.0).powi(2) + (p[1] - 10.0).powi(2)).sqrt(), 3.0, 1e-9));
        }
    }
    // the start of the hole is its lexicographically smallest point
    let start = ends(&hole[0]).0;
    assert!(hole.iter().all(|s| {
        let a = ends(s).0;
        (start[0], start[1]) <= (a[0], a[1])
    }));

    // a slanted plane cuts the bore in an ellipse: sampled lines
    let c = k
        .cylinder([0.0, 0.0, -20.0], [0.0, 0.0, 1.0], 5.0, 40.0)
        .unwrap()
        .shape;
    let n = [0.0, 0.6, 0.8];
    let loops = k
        .section(
            c,
            &Plane {
                origin: [0.0; 3],
                normal: n,
                u_axis: [1.0, 0.0, 0.0],
            },
        )
        .unwrap();
    assert_eq!(loops.len(), 1, "{loops:?}");
    assert_closed(&loops[0]);
    assert!(loops[0].len() > 8);
    assert!(loops[0].iter().all(|s| ends(s).2 == "sampled"));
    // an ellipse with semi-axes 5 and 5 / 0.8
    let want = PI * 5.0 * 5.0 / 0.8;
    let got = rough_area(&loops[0]);
    assert!(got > 0.0 && close(got, want, 0.02 * want), "{got} vs {want}");
}

#[test]
fn nearest_on_a_box() {
    let mut k = OcctKernel::new();
    let b = k.make_box([0.0; 3], [10.0, 20.0, 30.0]).unwrap().shape;
    let faces = k.faces(b).unwrap();
    let face_with = |n: Vec3| {
        faces
            .iter()
            .position(|f| close3(f.normal, n, 1e-9))
            .unwrap() as u32
    };
    let pts = [
        [5.0, 10.0, -2.0],
        [5.0, 10.0, 31.5],
        [5.0, 19.0, 15.0],
        [12.0, 25.0, 15.0],
        [-3.0, -4.0, -12.0],
        [5.0, 10.0, 0.0],
    ];
    let r = k.nearest(b, &pts).unwrap();
    assert_eq!(r.len(), pts.len());
    assert!(close(r[0].0, 2.0, 1e-9) && r[0].1 == face_with([0.0, 0.0, -1.0]));
    assert!(close(r[1].0, 1.5, 1e-9) && r[1].1 == face_with([0.0, 0.0, 1.0]));
    assert!(close(r[2].0, 1.0, 1e-9) && r[2].1 == face_with([0.0, 1.0, 0.0]));
    // nearest an edge: either face, the lower index
    assert!(close(r[3].0, 29f64.sqrt(), 1e-9));
    let (fx, fy) = (face_with([1.0, 0.0, 0.0]), face_with([0.0, 1.0, 0.0]));
    assert_eq!(r[3].1, fx.min(fy));
    // nearest a corner
    assert!(close(r[4].0, (9.0f64 + 16.0 + 144.0).sqrt(), 1e-9));
    assert!(close(r[5].0, 0.0, 1e-12));
    assert!(k.nearest(b, &[]).unwrap().is_empty());
    // agrees with face_distances
    let all: Vec<u32> = (0..faces.len() as u32).collect();
    for (p, (d, f)) in pts.iter().zip(&r) {
        let ds = k.face_distances(b, &all, *p).unwrap();
        let m = ds.iter().cloned().fold(f64::INFINITY, f64::min);
        assert!(close(*d, m, 1e-9) && close(ds[*f as usize], m, 1e-9));
    }
}

#[test]
fn inertia_of_a_box() {
    let mut k = OcctKernel::new();
    let b = k.make_box([1.0, 2.0, 3.0], [10.0, 20.0, 30.0]).unwrap().shape;
    let i = k.inertia(b).unwrap();
    assert!(close(i.mass, 6000.0, 1e-6));
    assert!(close3(i.center, [6.0, 12.0, 18.0], 1e-9));
    // about z: m (10² + 20²) / 12 is the smallest, about x the largest
    let m = 6000.0;
    let want = [
        m * (100.0 + 400.0) / 12.0,
        m * (100.0 + 900.0) / 12.0,
        m * (400.0 + 900.0) / 12.0,
    ];
    for k in 0..3 {
        assert!(close(i.moments[k], want[k], 1e-6 * want[k]), "{:?}", i.moments);
    }
    assert!(close3(i.axes[0], [0.0, 0.0, 1.0], 1e-9), "{:?}", i.axes);
    assert!(close3(i.axes[1], [0.0, 1.0, 0.0], 1e-9));
    assert!(close3(i.axes[2], [1.0, 0.0, 0.0], 1e-9));
}

#[test]
fn reading_is_deterministic() {
    let mut k = OcctKernel::new();
    let s = box_with_hole(&mut k);
    let f = k.fillet(s, &[0, 1], 1.5).unwrap().shape;
    let bytes = step_of(&mut k, &[("a", f)]);
    let plane = Plane {
        origin: [0.0, 0.0, 4.0],
        normal: [0.0, 0.3, 1.0],
        u_axis: [1.0, 0.0, 0.0],
    };
    let run = |k: &mut OcctKernel| {
        let imp = k.read_step(&bytes).unwrap();
        let t = imp.solids[0].result.shape;
        (
            k.surfaces(t).unwrap(),
            k.curves(t).unwrap(),
            k.section(t, &plane).unwrap(),
            k.face_adjacency(t).unwrap(),
            format!("{:?}", k.inertia(t).unwrap()),
        )
    };
    let one = run(&mut k);
    let two = run(&mut k);
    let three = run(&mut OcctKernel::new());
    assert_eq!(one, two);
    assert_eq!(one, three);
}

/// Deterministic pseudo-random bytes (an LCG).
fn noise(n: usize, seed: u64) -> Vec<u8> {
    let mut x = seed;
    (0..n)
        .map(|_| {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (x >> 56) as u8
        })
        .collect()
}

#[test]
fn untrusted_input_never_panics() {
    let mut k = OcctKernel::new();
    let s = box_with_hole(&mut k);
    let good = step_of(&mut k, &[("part", s)]);
    let text = String::from_utf8(good.clone()).unwrap();

    let mut inputs: Vec<(String, Vec<u8>)> = vec![
        ("empty".into(), vec![]),
        ("text".into(), b"hello, world".to_vec()),
        ("noise".into(), noise(10_000, 1)),
        ("noisy header".into(), {
            let mut v = b"ISO-10303-21;\nHEADER;\n".to_vec();
            v.extend(noise(5_000, 2));
            v
        }),
        (
            "no data".into(),
            text.split("DATA;").next().unwrap().as_bytes().to_vec(),
        ),
    ];
    for pct in [10, 50, 90] {
        inputs.push((format!("truncated {pct}%"), good[..good.len() * pct / 100].to_vec()));
    }
    // a reference to an entity that doesn't exist
    let broken = text.replacen(",#", ",#9999999", 40);
    assert_ne!(broken, text);
    inputs.push(("broken refs".into(), broken.into_bytes()));
    // a wrong entity type where a point is expected
    inputs.push((
        "wrong types".into(),
        text.replace("CARTESIAN_POINT", "DIRECTION").into_bytes(),
    ));

    for (what, bytes) in &inputs {
        match k.read_step(bytes) {
            Ok(imp) => {
                // whatever came through is usable
                for s in &imp.solids {
                    let _ = k.volume(s.result.shape).unwrap();
                    let _ = k.surfaces(s.result.shape).unwrap();
                }
                eprintln!(
                    "{what}: ok, {} solids, warnings {:?}",
                    imp.solids.len(),
                    imp.warnings
                );
            }
            Err(e) => eprintln!("{what}: {e}"),
        }
    }
    assert!(k.read_step(&[]).is_err());
    assert!(k.read_step(&noise(10_000, 1)).is_err());

    let big = vec![b' '; STEP_SIZE_LIMIT + 1];
    let e = k.read_step(&big).unwrap_err();
    assert_eq!(
        e.message,
        format!("STEP file too large: {} bytes (limit 50 MB)", STEP_SIZE_LIMIT + 1)
    );

    // the kernel still works afterwards
    let again = k.read_step(&good).unwrap();
    assert_eq!(again.solids.len(), 1);
}

#[test]
fn a_cancelled_import_stops() {
    let mut k = OcctKernel::new();
    let b = k.make_box([0.0; 3], [1.0, 2.0, 3.0]).unwrap().shape;
    let bytes = step_of(&mut k, &[("b", b)]);
    let cancel = Cancel::new();
    k.set_cancel(cancel.clone());
    cancel.cancel();
    let e = k.read_step(&bytes).unwrap_err();
    assert!(e.message.contains("cancelled"), "{e}");
}

#[test]
fn memo_kernel_reads_a_file_once_per_content() {
    let mut k = MemoKernel::new(OcctKernel::new());
    k.begin_evaluation();
    let b = k.make_box([0.0; 3], [5.0, 6.0, 7.0]).unwrap().shape;
    let bytes = k.write_step(&[("b".into(), b)]).unwrap();
    let one = k.read_step(&bytes).unwrap();
    k.finish();
    k.take_stats();

    // the next evaluation reads the same bytes: a hit, the same shape
    k.begin_evaluation();
    let two = k.read_step(&bytes).unwrap();
    assert_eq!(k.take_stats().hits, 1);
    assert_eq!(one.solids[0].result.shape, two.solids[0].result.shape);
    assert!(close(k.volume(two.solids[0].result.shape).unwrap(), 210.0, 1e-9));
    // an op on the imported solid is cached like any other
    let moved = k
        .transform(two.solids[0].result.shape, Transform::Translate([1.0, 0.0, 0.0]))
        .unwrap();
    k.finish();
    k.begin_evaluation();
    let three = k.read_step(&bytes).unwrap();
    let moved2 = k
        .transform(three.solids[0].result.shape, Transform::Translate([1.0, 0.0, 0.0]))
        .unwrap();
    assert_eq!(moved.shape, moved2.shape);
    // read twice in one evaluation: two shapes, as on a fresh kernel
    let four = k.read_step(&bytes).unwrap();
    assert_ne!(three.solids[0].result.shape, four.solids[0].result.shape);
    k.finish();
    k.take_stats();

    // an evaluation that doesn't read it evicts it
    k.begin_evaluation();
    k.finish();
    k.begin_evaluation();
    let five = k.read_step(&bytes).unwrap();
    let st = k.take_stats();
    assert_eq!((st.hits, st.misses), (0, 1));
    assert!(close(k.volume(five.solids[0].result.shape).unwrap(), 210.0, 1e-9));
    // other bytes, another import
    let other = k.write_step(&[("c".into(), five.solids[0].result.shape)]).unwrap();
    assert_ne!(other, bytes);
    k.read_step(&other).unwrap();
    assert_eq!(k.take_stats().misses, 1);
}
