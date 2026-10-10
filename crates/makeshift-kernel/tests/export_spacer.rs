//! Export sanity check: a spacer-like part (box with filleted vertical
//! edges and an M3 clearance hole) -> STL + 3MF under target/kernel/spike/.

use makeshift_kernel::export::{write_3mf, write_stl};
use makeshift_kernel::*;
use std::f64::consts::PI;
use std::path::PathBuf;

fn out_dir() -> PathBuf {
    let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/kernel/spike");
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn spacer_export() {
    let mut k = OcctKernel::new();
    let b = k.make_box([-10.0, -10.0, 0.0], [20.0, 20.0, 5.0]).unwrap();
    let vertical: Vec<EdgeIdx> = k
        .edges(b.shape)
        .unwrap()
        .iter()
        .enumerate()
        .filter(|(_, e)| (e.p0[0] - e.p1[0]).abs() < 1e-9 && (e.p0[1] - e.p1[1]).abs() < 1e-9)
        .map(|(i, _)| i as EdgeIdx)
        .collect();
    assert_eq!(vertical.len(), 4);
    let f = k.fillet(b.shape, &vertical, 3.0).unwrap();
    let hole = k
        .cylinder([0.0, 0.0, -1.0], [0.0, 0.0, 1.0], 1.7, 7.0)
        .unwrap();
    let part = k.boolean(BoolOp::Cut, f.shape, hole.shape).unwrap();
    let s = part.shape;
    assert!(k.is_valid(s).unwrap());
    assert_eq!(k.solid_count(s).unwrap(), 1);
    let brep_vol = k.volume(s).unwrap();
    let expect = (400.0 - 4.0 * (9.0 - PI * 9.0 / 4.0)) * 5.0 - PI * 1.7 * 1.7 * 5.0;
    assert!((brep_vol - expect).abs() < 1e-6, "{brep_vol} vs {expect}");

    for tol in [0.1, 0.01] {
        let mesh = k.mesh(s, tol).unwrap();
        let r = mesh.report();
        println!("tol {tol}: {r:?}");
        assert!(r.watertight(), "mesh not watertight: {r:?}");
        assert_eq!(r.degenerate, 0);
        let (lo, hi) = r.bbox;
        for (a, b) in lo.iter().zip([-10.0, -10.0, 0.0]) {
            assert!((a - b).abs() < 1e-6, "bbox lo {lo:?}");
        }
        for (a, b) in hi.iter().zip([10.0, 10.0, 5.0]) {
            assert!((a - b).abs() < 1e-6, "bbox hi {hi:?}");
        }
        // chordal error makes the mesh slightly smaller than the B-rep
        assert!(
            r.volume > 0.0 && (r.volume - brep_vol).abs() / brep_vol < 0.01,
            "{} vs {brep_vol}",
            r.volume
        );
        // Euler characteristic of a closed genus-1 surface (one through hole): V - E + F = 0
        let e = r.triangles * 3 / 2;
        assert_eq!(
            r.vertices as i64 - e as i64 + r.triangles as i64,
            0,
            "genus 1"
        );

        if tol == 0.01 {
            let d = out_dir();
            let mut stl = Vec::new();
            write_stl(&mesh, "spacer", &mut stl).unwrap();
            assert_eq!(stl.len(), 84 + 50 * r.triangles);
            std::fs::write(d.join("spacer.stl"), &stl).unwrap();
            let mut m3f = Vec::new();
            write_3mf(&mesh, "spacer", &mut m3f).unwrap();
            std::fs::write(d.join("spacer.3mf"), &m3f).unwrap();
            println!(
                "wrote {} ({} bytes) and spacer.3mf ({} bytes)",
                d.join("spacer.stl").display(),
                stl.len(),
                m3f.len()
            );
        }
    }
}
