//! Debug helper: evaluate one file and print body stats.
//! `cargo run -p makeshift-eval --example one -- FILE [name=value]...`
//! Set `FACES=1` to list every face.

use makeshift_eval::{Options, evaluate};
use makeshift_kernel::{Kernel, OcctKernel};

fn main() {
    let path = std::env::args().nth(1).expect("file");
    let defs: Vec<(String, String)> = std::env::args()
        .skip(2)
        .filter_map(|a| a.split_once('=').map(|(a, b)| (a.into(), b.into())))
        .collect();
    let src = std::fs::read_to_string(&path).unwrap();
    let mut k = OcctKernel::new();
    k.validate = std::env::var_os("NOVALIDATE").is_none();
    match evaluate(
        &mut k,
        &src,
        &Options {
            overrides: defs,
            ..Default::default()
        },
    ) {
        Err(e) => {
            for d in e.diagnostics {
                let line = src[..usize::from(d.range.start())].lines().count().max(1);
                println!(
                    "{:?} line {line}: {} [{:?}] help={:?}",
                    d.level, d.message, d.label, d.help
                );
            }
        }
        Ok(o) => {
            for w in &o.warnings {
                println!("warning: {w}");
            }
            for b in &o.bodies {
                let Some(s) = b.shape else { continue };
                let (lo, hi) = k.bbox(s).unwrap();
                println!(
                    "{}: valid={} solids={} faces={} vol={:.3} bbox={:.3?}..{:.3?} ({:.1} ms)",
                    b.name,
                    k.is_valid(s).unwrap(),
                    k.solid_count(s).unwrap(),
                    k.faces(s).unwrap().len(),
                    k.volume(s).unwrap(),
                    lo,
                    hi,
                    o.elapsed.as_secs_f64() * 1e3
                );
                let mesh = k.mesh_with(s, 0.02, 0.15).unwrap();
                if std::env::var("NM").is_ok() {
                    // faces touching open (boundary) mesh edges
                    let mut count = std::collections::BTreeMap::new();
                    for (t, tri) in mesh.triangles.iter().enumerate() {
                        for (a, b) in [(tri[0], tri[1]), (tri[1], tri[2]), (tri[2], tri[0])] {
                            count
                                .entry((a.min(b), a.max(b)))
                                .or_insert_with(Vec::new)
                                .push(mesh.face_of_tri[t]);
                        }
                    }
                    let mut bad = std::collections::BTreeMap::new();
                    for ((a, b), fs) in &count {
                        if fs.len() != 2 {
                            *bad.entry(fs.clone()).or_insert(0) += 1;
                            if bad.len() < 3 {
                                println!(
                                    "  open edge {:?} - {:?}",
                                    mesh.positions[*a as usize], mesh.positions[*b as usize]
                                );
                            }
                        }
                    }
                    println!("  open edges by faces: {bad:?}");
                }
                let m = mesh.report();
                println!(
                    "  mesh: {} tris, non-manifold {}, misoriented {}, vol {:.3}",
                    m.triangles, m.non_manifold_edges, m.misoriented_edges, m.volume
                );
                if std::env::var("FACES").is_ok() {
                    for (i, f) in k.faces(s).unwrap().iter().enumerate() {
                        println!(
                            "  f{i} {:?} n={:.3?} c={:.3?} a={:.3}",
                            f.surface, f.normal, f.centroid, f.area
                        );
                    }
                }
            }
        }
    }
}
