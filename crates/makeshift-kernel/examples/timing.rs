//! Per-op timing for a moderately complex enclosure (kernel spike, step 6).
//!
//! `cargo run --release -p makeshift-kernel --example timing`
//!
//! 70x50x30 box -> fillet 4 vertical edges r5 -> shell 2 mm open top ->
//! fuse 4 standoffs (d6) -> cut 4 holes (d2.5) -> tessellate. Each op is run
//! `RUNS` times on fresh inputs; the median (and max) is reported.

use makeshift_kernel::naming::{FaceRef, Timeline};
use makeshift_kernel::*;
use std::time::{Duration, Instant};

const RUNS: usize = 7;

struct Timings {
    rows: Vec<(String, Vec<Duration>)>,
}

impl Timings {
    fn add(&mut self, name: &str, d: Duration) {
        match self.rows.iter_mut().find(|(n, _)| n == name) {
            Some((_, v)) => v.push(d),
            None => self.rows.push((name.into(), vec![d])),
        }
    }
}

fn time<T>(t: &mut Timings, name: &str, f: impl FnOnce() -> T) -> T {
    let s = Instant::now();
    let out = f();
    t.add(name, s.elapsed());
    out
}

const STANDOFFS: [[f64; 2]; 4] = [[8.0, 8.0], [62.0, 8.0], [8.0, 42.0], [62.0, 42.0]];

fn build(k: &mut OcctKernel, t: &mut Timings, verbose: bool) -> (ShapeId, Timeline) {
    let mut tl = Timeline::new();
    let b = time(t, "box", || {
        k.make_box([0.0; 3], [70.0, 50.0, 30.0]).unwrap()
    });
    let top = b.named("top").unwrap().to_vec();
    tl.start(k, Some("outer"), "box", 1, b).unwrap();
    let s = tl.current().unwrap();
    let vertical: Vec<EdgeIdx> = k
        .edges(s)
        .unwrap()
        .iter()
        .enumerate()
        .filter(|(_, e)| (e.p0[0] - e.p1[0]).abs() < 1e-9 && (e.p0[1] - e.p1[1]).abs() < 1e-9)
        .map(|(i, _)| i as EdgeIdx)
        .collect();
    let f = time(t, "fillet (4 edges)", || {
        k.fillet(s, &vertical, 5.0).unwrap()
    });
    tl.apply(k, Some("round"), "fillet", 2, f).unwrap();
    let s = tl.current().unwrap();
    let open = tl.resolve(k, &FaceRef::role("outer", "top")).unwrap().faces;
    assert_eq!(open.len(), 1, "{top:?}");
    let sh = time(t, "shell (open top)", || k.shell(s, &open, 2.0).unwrap());
    tl.apply(k, Some("hollow"), "shell", 3, sh).unwrap();
    for (i, [x, y]) in STANDOFFS.iter().enumerate() {
        let s = tl.current().unwrap();
        let post = time(t, "cylinder", || {
            k.cylinder([*x, *y, 1.0], [0.0, 0.0, 1.0], 3.0, 9.0)
                .unwrap()
        });
        let r = time(t, "fuse standoff", || {
            k.boolean(BoolOp::Fuse, s, post.shape).unwrap()
        });
        tl.apply_with_tool(k, Some(&format!("post{i}")), "join", 4 + i as u32, &post, r)
            .unwrap();
    }
    for (i, [x, y]) in STANDOFFS.iter().enumerate() {
        let s = tl.current().unwrap();
        let drill = k
            .cylinder([*x, *y, -1.0], [0.0, 0.0, 1.0], 1.25, 12.0)
            .unwrap();
        let r = time(t, "cut hole", || {
            k.boolean(BoolOp::Cut, s, drill.shape).unwrap()
        });
        tl.apply_with_tool(k, Some(&format!("hole{i}")), "cut", 8 + i as u32, &drill, r)
            .unwrap();
    }
    let s = tl.current().unwrap();
    if verbose {
        println!(
            "final: {} faces, {} edges, valid={}, volume={:.1} mm3",
            k.faces(s).unwrap().len(),
            k.edges(s).unwrap().len(),
            k.is_valid(s).unwrap(),
            k.volume(s).unwrap()
        );
    }
    (s, tl)
}

fn main() {
    let mut t = Timings { rows: vec![] };
    for run in 0..RUNS {
        let mut k = OcctKernel::new();
        let (s, tl) = build(&mut k, &mut t, run == 0);
        time(&mut t, "BRepCheck (final part)", || k.is_valid(s).unwrap());
        time(&mut t, "face+edge queries", || {
            (k.faces(s).unwrap().len(), k.edges(s).unwrap().len())
        });
        time(&mut t, "resolve outer.left (11 steps)", || {
            tl.resolve(&k, &FaceRef::role("outer", "left")).unwrap()
        });
        for tol in [0.1, 0.02] {
            // fresh kernel per tessellation: BRepMesh caches on the shape
            let mut k2 = OcctKernel::new();
            let (s2, _) = build(&mut k2, &mut Timings { rows: vec![] }, false);
            let m = time(&mut t, &format!("tessellate tol {tol}"), || {
                k2.mesh(s2, tol).unwrap()
            });
            if run == 0 {
                let r = m.report();
                println!(
                    "tol {tol}: {} triangles, watertight={}, mesh volume {:.1}",
                    r.triangles,
                    r.watertight(),
                    r.volume
                );
            }
        }
        if run == 0 {
            let m = k.mesh(s, 0.02).unwrap();
            let d = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/kernel/spike");
            std::fs::create_dir_all(&d).unwrap();
            let mut f = Vec::new();
            export::write_3mf(&m, "enclosure", &mut f).unwrap();
            std::fs::write(d.join("enclosure.3mf"), f).unwrap();
            let mut f = Vec::new();
            export::write_stl(&m, "enclosure", &mut f).unwrap();
            std::fs::write(d.join("enclosure.stl"), f).unwrap();
        }
        // same build without per-op BRepCheck
        let mut k3 = OcctKernel::new();
        k3.validate = false;
        let mut t3 = Timings { rows: vec![] };
        let s = Instant::now();
        build(&mut k3, &mut t3, false);
        t.add("whole build, validate=false", s.elapsed());
        let mut k4 = OcctKernel::new();
        let s = Instant::now();
        build(&mut k4, &mut Timings { rows: vec![] }, false);
        t.add("whole build, validate=true", s.elapsed());
    }
    println!("\n| op | median ms | max ms | samples |\n|---|---:|---:|---:|");
    for (name, mut v) in t.rows {
        v.sort();
        let ms = |d: Duration| d.as_secs_f64() * 1e3;
        println!(
            "| {name} | {:.2} | {:.2} | {} |",
            ms(v[v.len() / 2]),
            ms(*v.last().unwrap()),
            v.len()
        );
    }
}
