//! `Kernel::edge_polylines`: one polyline per edge, indexed like `edges()`.

use makeshift_kernel::*;

fn dist(a: Vec3, b: Vec3) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

#[test]
fn box_edges_are_two_point_segments() {
    let mut k = OcctKernel::new();
    let b = k.make_box([0.0, 0.0, 0.0], [10.0, 20.0, 30.0]).unwrap();
    let polys = k.edge_polylines(b.shape, 0.05, 0.25).unwrap();
    let infos = k.edges(b.shape).unwrap();
    assert_eq!(polys.len(), 12);
    assert_eq!(infos.len(), 12);
    for (p, e) in polys.iter().zip(&infos) {
        assert_eq!(p.len(), 2);
        assert!(dist(p[0], e.p0) < 1e-9 && dist(p[1], e.p1) < 1e-9);
    }
}

#[test]
fn cylinder_circles_are_sampled_and_deterministic() {
    let mut k = OcctKernel::new();
    let c = k
        .cylinder([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 5.0, 10.0)
        .unwrap();
    let polys = k.edge_polylines(c.shape, 0.05, 0.25).unwrap();
    let infos = k.edges(c.shape).unwrap();
    assert_eq!(polys.len(), infos.len());
    let mut circles = 0;
    for (p, e) in polys.iter().zip(&infos) {
        match e.curve {
            CurveKind::Circle => {
                circles += 1;
                assert!(p.len() > 16, "{}", p.len());
                for q in p {
                    let r = (q[0] * q[0] + q[1] * q[1]).sqrt();
                    assert!((r - 5.0).abs() < 1e-9);
                }
                // closed: ends where it starts
                assert!(dist(p[0], *p.last().unwrap()) < 1e-9);
            }
            CurveKind::Degenerate => assert!(p.is_empty()),
            _ => assert!(p.len() >= 2),
        }
    }
    assert_eq!(circles, 2);
    assert_eq!(polys, k.edge_polylines(c.shape, 0.05, 0.25).unwrap());
}
