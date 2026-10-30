//! A bounding volume hierarchy over a mesh's triangles: exact closest points
//! (Ericson, *Real-Time Collision Detection* 5.1.5) and an inside test, for
//! signed distances (positive outside the solid the mesh bounds).
//!
//! **Inside test.** Ray parity with majority vote: a point is inside when a
//! ray from it crosses the surface an odd number of times. Three rays in
//! fixed, deliberately skewed directions are cast, and the majority wins (the
//! third only when the first two disagree). A ray that grazes an edge or a
//! vertex can be counted twice or not at all; three unrelated directions
//! make two such accidents at one point very unlikely. Unlike pseudo-normals
//! this needs neither consistent winding nor welded vertices (kernel meshes
//! duplicate the nodes on face boundaries), only a geometrically closed
//! surface. Points closer to the surface than [`Bvh::near`] are given a
//! distance of `+d` without a sign test: their sign is noise.
//!
//! Build: median split along the longest axis of the centroids' box (ties by
//! triangle index), at most four triangles per leaf; fully deterministic.

use crate::mesh::Mesh;
use crate::types::Vec3;
use crate::vec::{add, cross, dot, norm, scale, sub, unit};

const LEAF: usize = 4;

#[derive(Debug, Clone)]
struct Node {
    lo: Vec3,
    hi: Vec3,
    /// Leaf: first entry in `order`; inner: index of the left child (the
    /// right child is `left + 1`).
    start: u32,
    /// Triangles in a leaf; zero for an inner node.
    count: u32,
}

#[derive(Debug, Clone)]
pub struct Bvh {
    nodes: Vec<Node>,
    /// Triangle indices in leaf order.
    order: Vec<u32>,
    corners: Vec<[Vec3; 3]>,
    faces: Vec<u32>,
    degenerate: Vec<bool>,
    /// Distances below this are not signed.
    near: f64,
}

/// The closest point of a mesh to a query point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Nearest {
    /// Distance; for [`Bvh::signed_nearest`], negative inside.
    pub distance: f64,
    pub point: Vec3,
    pub triangle: u32,
    pub face: u32,
    /// Unit normal of the closest triangle (winding order).
    pub normal: Vec3,
}

const DIRS: [Vec3; 3] = [
    [0.331_662_479, 0.577_350_269, 0.745_355_992],
    [-0.640_312_424, 0.282_842_712, 0.714_142_843],
    [0.412_310_563, -0.866_025_404, -0.282_842_712],
];

impl Bvh {
    pub fn new(mesh: &Mesh) -> Result<Bvh, String> {
        mesh.validate()?;
        let n = mesh.triangles.len();
        let mut corners = Vec::with_capacity(n);
        let mut degenerate = Vec::with_capacity(n);
        let mut diag: f64 = 0.0;
        if let Some((lo, hi)) = mesh.bbox() {
            diag = norm(sub(hi, lo));
        }
        for t in 0..n {
            let c = mesh.triangle(t).ok_or("mesh triangle out of range")?;
            let a2 = norm(cross(sub(c[1], c[0]), sub(c[2], c[0])));
            degenerate.push(!(a2 > 1e-24 * (1.0 + diag * diag)));
            corners.push(c);
        }
        let mut bvh = Bvh {
            nodes: Vec::new(),
            order: (0..n as u32).collect(),
            corners,
            faces: mesh.face_of_triangle.clone(),
            degenerate,
            near: 1e-10 * diag.max(1.0),
        };
        if n > 0 {
            bvh.nodes.push(Node {
                lo: [0.0; 3],
                hi: [0.0; 3],
                start: 0,
                count: 0,
            });
            // Explicit stack: (node, first, last-exclusive).
            let mut stack = vec![(0usize, 0usize, n)];
            while let Some((node, first, last)) = stack.pop() {
                let (lo, hi) = bvh.bounds(first, last);
                bvh.nodes[node].lo = lo;
                bvh.nodes[node].hi = hi;
                if last - first <= LEAF {
                    bvh.nodes[node].start = first as u32;
                    bvh.nodes[node].count = (last - first) as u32;
                    continue;
                }
                let axis = bvh.split_axis(first, last);
                let corners = &bvh.corners;
                bvh.order[first..last].sort_by(|&a, &b| {
                    let ca = centroid(&corners[a as usize])[axis];
                    let cb = centroid(&corners[b as usize])[axis];
                    ca.total_cmp(&cb).then(a.cmp(&b))
                });
                let mid = first + (last - first) / 2;
                let left = bvh.nodes.len();
                for _ in 0..2 {
                    bvh.nodes.push(Node {
                        lo: [0.0; 3],
                        hi: [0.0; 3],
                        start: 0,
                        count: 0,
                    });
                }
                bvh.nodes[node].start = left as u32;
                stack.push((left + 1, mid, last));
                stack.push((left, first, mid));
            }
        }
        Ok(bvh)
    }

    /// Number of triangles.
    pub fn len(&self) -> usize {
        self.corners.len()
    }

    pub fn is_empty(&self) -> bool {
        self.corners.is_empty()
    }

    /// Distances below this are reported unsigned by [`Bvh::signed_nearest`].
    pub fn near(&self) -> f64 {
        self.near
    }

    fn bounds(&self, first: usize, last: usize) -> (Vec3, Vec3) {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for &t in &self.order[first..last] {
            for p in &self.corners[t as usize] {
                for k in 0..3 {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
        }
        (lo, hi)
    }

    fn split_axis(&self, first: usize, last: usize) -> usize {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for &t in &self.order[first..last] {
            let c = centroid(&self.corners[t as usize]);
            for k in 0..3 {
                lo[k] = lo[k].min(c[k]);
                hi[k] = hi[k].max(c[k]);
            }
        }
        let ext = sub(hi, lo);
        if ext[0] >= ext[1] && ext[0] >= ext[2] {
            0
        } else if ext[1] >= ext[2] {
            1
        } else {
            2
        }
    }

    /// The closest point on the mesh (unsigned), `None` for an empty mesh or
    /// a non-finite query. Ties go to the lower triangle index.
    pub fn nearest(&self, p: Vec3) -> Option<Nearest> {
        if self.nodes.is_empty() || !p.iter().all(|c| c.is_finite()) {
            return None;
        }
        let mut best_d2 = f64::INFINITY;
        let mut best: Option<(u32, Vec3)> = None;
        let mut stack: Vec<u32> = Vec::with_capacity(64);
        stack.push(0);
        while let Some(i) = stack.pop() {
            let node = &self.nodes[i as usize];
            if box_dist2(p, node.lo, node.hi) > best_d2 {
                continue;
            }
            if node.count > 0 {
                let s = node.start as usize;
                for &t in &self.order[s..s + node.count as usize] {
                    let q = self.closest_on(t as usize, p);
                    let d = sub(q, p);
                    let d2 = dot(d, d);
                    let better = match best {
                        None => true,
                        Some((bt, _)) => d2 < best_d2 || (d2 == best_d2 && t < bt),
                    };
                    if better {
                        best_d2 = d2;
                        best = Some((t, q));
                    }
                }
            } else {
                let l = node.start;
                let r = l + 1;
                let dl = {
                    let n = &self.nodes[l as usize];
                    box_dist2(p, n.lo, n.hi)
                };
                let dr = {
                    let n = &self.nodes[r as usize];
                    box_dist2(p, n.lo, n.hi)
                };
                // Visit the nearer child first (pushed last).
                if dl <= dr {
                    stack.push(r);
                    stack.push(l);
                } else {
                    stack.push(l);
                    stack.push(r);
                }
            }
        }
        let (t, q) = best?;
        let c = &self.corners[t as usize];
        Some(Nearest {
            distance: best_d2.sqrt(),
            point: q,
            triangle: t,
            face: self.faces.get(t as usize).copied().unwrap_or(0),
            normal: unit(cross(sub(c[1], c[0]), sub(c[2], c[0]))),
        })
    }

    /// As [`Bvh::nearest`], with the distance negative when `p` is inside
    /// the closed surface (see the module comment).
    pub fn signed_nearest(&self, p: Vec3) -> Option<Nearest> {
        let mut n = self.nearest(p)?;
        if n.distance > self.near && self.inside(p) {
            n.distance = -n.distance;
        }
        Some(n)
    }

    /// Is `p` inside the closed surface? Ray parity, majority of three.
    pub fn inside(&self, p: Vec3) -> bool {
        let a = self.ray_crossings(p, DIRS[0]) % 2 == 1;
        let b = self.ray_crossings(p, DIRS[1]) % 2 == 1;
        if a == b {
            return a;
        }
        self.ray_crossings(p, DIRS[2]) % 2 == 1
    }

    /// Number of triangles a ray from `o` along `d` crosses (`t > 0`).
    pub fn ray_crossings(&self, o: Vec3, d: Vec3) -> usize {
        if self.nodes.is_empty() {
            return 0;
        }
        let inv = [1.0 / d[0], 1.0 / d[1], 1.0 / d[2]];
        let mut count = 0;
        let mut stack: Vec<u32> = Vec::with_capacity(64);
        stack.push(0);
        while let Some(i) = stack.pop() {
            let node = &self.nodes[i as usize];
            if !ray_box(o, inv, node.lo, node.hi) {
                continue;
            }
            if node.count > 0 {
                let s = node.start as usize;
                for &t in &self.order[s..s + node.count as usize] {
                    if !self.degenerate[t as usize] && ray_tri(o, d, &self.corners[t as usize]) {
                        count += 1;
                    }
                }
            } else {
                stack.push(node.start + 1);
                stack.push(node.start);
            }
        }
        count
    }

    fn closest_on(&self, t: usize, p: Vec3) -> Vec3 {
        let c = &self.corners[t];
        if self.degenerate[t] {
            // Closest of the three edges.
            let mut best = c[0];
            let mut bd = f64::INFINITY;
            for (a, b) in [(c[0], c[1]), (c[1], c[2]), (c[2], c[0])] {
                let q = closest_on_segment(p, a, b);
                let d = sub(q, p);
                let d2 = dot(d, d);
                if d2 < bd {
                    bd = d2;
                    best = q;
                }
            }
            best
        } else {
            closest_on_triangle(p, c[0], c[1], c[2])
        }
    }
}

fn centroid(c: &[Vec3; 3]) -> Vec3 {
    scale(add(add(c[0], c[1]), c[2]), 1.0 / 3.0)
}

fn box_dist2(p: Vec3, lo: Vec3, hi: Vec3) -> f64 {
    let mut d2 = 0.0;
    for k in 0..3 {
        let v = if p[k] < lo[k] {
            lo[k] - p[k]
        } else if p[k] > hi[k] {
            p[k] - hi[k]
        } else {
            0.0
        };
        d2 += v * v;
    }
    d2
}

fn ray_box(o: Vec3, inv: Vec3, lo: Vec3, hi: Vec3) -> bool {
    let mut tmin: f64 = 0.0;
    let mut tmax = f64::INFINITY;
    for k in 0..3 {
        let t1 = (lo[k] - o[k]) * inv[k];
        let t2 = (hi[k] - o[k]) * inv[k];
        tmin = tmin.max(t1.min(t2));
        tmax = tmax.min(t1.max(t2));
    }
    tmin <= tmax
}

/// Möller–Trumbore, counting hits with `t > 0` (edges inclusive).
fn ray_tri(o: Vec3, d: Vec3, c: &[Vec3; 3]) -> bool {
    let e1 = sub(c[1], c[0]);
    let e2 = sub(c[2], c[0]);
    let pv = cross(d, e2);
    let det = dot(e1, pv);
    if det == 0.0 || !det.is_finite() {
        return false;
    }
    let inv = 1.0 / det;
    let tv = sub(o, c[0]);
    let u = dot(tv, pv) * inv;
    if !(0.0..=1.0).contains(&u) {
        return false;
    }
    let qv = cross(tv, e1);
    let v = dot(d, qv) * inv;
    if v < 0.0 || u + v > 1.0 {
        return false;
    }
    dot(e2, qv) * inv > 0.0
}

fn closest_on_segment(p: Vec3, a: Vec3, b: Vec3) -> Vec3 {
    let ab = sub(b, a);
    let l2 = dot(ab, ab);
    if !(l2 > 0.0) {
        return a;
    }
    let t = (dot(sub(p, a), ab) / l2).clamp(0.0, 1.0);
    add(a, scale(ab, t))
}

/// Ericson's closest point on a non-degenerate triangle.
pub fn closest_on_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    let ab = sub(b, a);
    let ac = sub(c, a);
    let ap = sub(p, a);
    let d1 = dot(ab, ap);
    let d2 = dot(ac, ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = sub(p, b);
    let d3 = dot(ab, bp);
    let d4 = dot(ac, bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return add(a, scale(ab, v));
    }
    let cp = sub(p, c);
    let d5 = dot(ab, cp);
    let d6 = dot(ac, cp);
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return add(a, scale(ac, w));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return add(b, scale(sub(c, b), w));
    }
    let denom = 1.0 / (va + vb + vc);
    let v = vb * denom;
    let w = vc * denom;
    add(a, add(scale(ab, v), scale(ac, w)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meshutil::{box_mesh, holed_cube, uv_sphere};

    fn sd(b: &Bvh, p: Vec3) -> f64 {
        b.signed_nearest(p).unwrap().distance
    }

    #[test]
    fn cube_signed_distance() {
        let b = Bvh::new(&box_mesh([0.0; 3], [10.0; 3])).unwrap();
        assert!((sd(&b, [5.0, 5.0, 5.0]) + 5.0).abs() < 1e-12);
        assert!((sd(&b, [1.0, 5.0, 5.0]) + 1.0).abs() < 1e-12);
        assert!((sd(&b, [-1.0, 5.0, 5.0]) - 1.0).abs() < 1e-12);
        // Outside a corner: distance to the corner.
        assert!((sd(&b, [11.0, 11.0, 11.0]) - 3f64.sqrt()).abs() < 1e-12);
        // Outside an edge.
        assert!((sd(&b, [11.0, 11.0, 5.0]) - 2f64.sqrt()).abs() < 1e-12);
        let n = b.nearest([12.0, 5.0, 5.0]).unwrap();
        assert_eq!(n.face, 1);
        assert_eq!(n.point, [10.0, 5.0, 5.0]);
        // Points level with edges and vertices (rays grazing edges).
        for p in [
            [5.0, 5.0, 10.0 - 1e-3],
            [10.0 - 1e-3, 10.0 - 1e-3, 5.0],
            [0.001; 3],
        ] {
            assert!(sd(&b, p) < 0.0, "{p:?}");
        }
        assert!(b.nearest([f64::NAN, 0.0, 0.0]).is_none());
    }

    #[test]
    fn holed_cube_signed_distance() {
        let b = Bvh::new(&holed_cube()).unwrap();
        // In the hole, on its axis: outside, 1 mm from the walls.
        assert!((sd(&b, [5.0, 5.0, 5.0]) - 1.0).abs() < 1e-12);
        // In the material between hole and outer wall.
        assert!((sd(&b, [2.0, 5.0, 5.0]) + 2.0).abs() < 1e-12);
        assert!((sd(&b, [3.5, 5.0, 5.0]) + 0.5).abs() < 1e-12);
        // Above the hole: nearest is the top ring's inner edge.
        assert!((sd(&b, [5.0, 5.0, 12.0]) - 5f64.sqrt()).abs() < 1e-12);
        let n = b.nearest([5.0, 4.5, 5.0]).unwrap();
        assert_eq!(n.face, 6);
        // Brute force against the triangles for a grid of points.
        let m = holed_cube();
        for i in 0..7 {
            for j in 0..7 {
                let p = [i as f64 * 2.0 - 1.0, j as f64 * 1.7 - 0.5, 3.3];
                let d = (0..m.triangles.len())
                    .map(|t| {
                        let c = m.triangle(t).unwrap();
                        crate::vec::dist(p, closest_on_triangle(p, c[0], c[1], c[2]))
                    })
                    .fold(f64::INFINITY, f64::min);
                let got = b.nearest(p).unwrap().distance;
                assert!((got - d).abs() < 1e-12, "{p:?}: {got} vs {d}");
            }
        }
    }

    #[test]
    fn sphere_inside_and_empty_mesh() {
        let b = Bvh::new(&uv_sphere([1.0, 2.0, 3.0], 5.0, 24, 32)).unwrap();
        assert!(sd(&b, [1.0, 2.0, 3.0]) < -4.9);
        assert!(sd(&b, [1.0, 2.0, 9.0]) > 0.9);
        let e = Bvh::new(&Mesh::new(vec![], vec![], vec![]).unwrap()).unwrap();
        assert!(e.nearest([0.0; 3]).is_none());
        assert!(!e.inside([0.0; 3]));
    }

    #[test]
    fn degenerate_triangles_do_not_poison() {
        let m = Mesh::new(
            vec![[0.0; 3], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0; 3]],
            vec![[0, 1, 2], [0, 3, 0]],
            vec![0, 1],
        )
        .unwrap();
        let b = Bvh::new(&m).unwrap();
        let n = b.nearest([1.0, 1.0, 0.0]).unwrap();
        assert!((n.distance - 1.0).abs() < 1e-12);
        assert!(n.distance.is_finite());
    }
}
