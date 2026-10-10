//! Renders every corpus example into `target/eval/renders/` (or the
//! directory given as the first argument) and prints status, mesh sanity
//! and timings. Run in release mode for meaningful timings:
//!
//! ```sh
//! cargo run --release -p makeshift-eval --example corpus
//! ```

use std::path::PathBuf;
use std::time::Instant;

use makeshift_eval::render::{self, MeshQuality};
use makeshift_eval::{Options, evaluate};
use makeshift_kernel::{Kernel, OcctKernel};

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target/eval/renders"));
    let only = std::env::args().nth(2);
    let mut files: Vec<PathBuf> = std::fs::read_dir(root.join("examples"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "shift"))
        .collect();
    files.sort();
    for f in files {
        let stem = f.file_stem().unwrap().to_string_lossy().to_string();
        if only.as_ref().is_some_and(|o| !stem.contains(o.as_str())) {
            continue;
        }
        let src = std::fs::read_to_string(&f).unwrap();
        let mut k = OcctKernel::new();
        let t = Instant::now();
        let outcome = match evaluate(&mut k, &src, &Options { overrides: vec![] }) {
            Ok(o) => o,
            Err(e) => {
                let d = e.diagnostics.iter().find(|d| d.is_error()).unwrap();
                let line = src[..usize::from(d.range.start())].lines().count().max(1);
                println!("{stem:24} FAILED line {line}: {d}");
                continue;
            }
        };
        let eval_ms = t.elapsed().as_secs_f64() * 1e3;
        let plan = render::plan(&outcome, &f, None, Some(&out.join(&stem))).unwrap();
        let t2 = Instant::now();
        let mut info = Vec::new();
        for p in &plan {
            let objs = render::meshes(&k, &outcome, p, MeshQuality::default()).unwrap();
            render::write(&p.path, &objs).unwrap();
            for (n, m) in &objs {
                let r = m.report();
                info.push(format!(
                    "{n}: {} tris, watertight={}, bbox=({:.2},{:.2},{:.2})..({:.2},{:.2},{:.2}), vol={:.1}",
                    r.triangles,
                    r.watertight(),
                    r.bbox.0[0], r.bbox.0[1], r.bbox.0[2], r.bbox.1[0], r.bbox.1[1], r.bbox.1[2],
                    r.volume
                ));
            }
        }
        for b in &outcome.bodies {
            if let Some(s) = b.shape {
                info.push(format!(
                    "  body {}: valid={} solids={} faces={} brep vol={:.2}",
                    b.name,
                    k.is_valid(s).unwrap(),
                    k.solid_count(s).unwrap(),
                    k.faces(s).unwrap().len(),
                    k.volume(s).unwrap()
                ));
            }
        }
        let mesh_ms = t2.elapsed().as_secs_f64() * 1e3;
        println!("{stem:24} ok  eval {eval_ms:7.1} ms  mesh+write {mesh_ms:6.1} ms");
        for i in info {
            println!("    {i}");
        }
        for w in &outcome.warnings {
            println!("    warning: {w}");
        }
    }
}
