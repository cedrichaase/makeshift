//! Indexed triangle meshes and sanity checks.

use crate::Vec3;
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub positions: Vec<Vec3>,
    /// Counter-clockwise seen from outside.
    pub triangles: Vec<[u32; 3]>,
    /// Owning B-rep face per triangle (index into the shape's faces).
    pub face_of_tri: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeshReport {
    pub triangles: usize,
    pub vertices: usize,
    pub degenerate: usize,
    /// Undirected edges not shared by exactly two triangles.
    pub non_manifold_edges: usize,
    /// Directed edges used twice (inconsistent winding).
    pub misoriented_edges: usize,
    pub bbox: (Vec3, Vec3),
    /// Enclosed volume by the divergence theorem (positive if outward-facing).
    pub volume: f64,
}

impl MeshReport {
    pub fn watertight(&self) -> bool {
        self.non_manifold_edges == 0 && self.misoriented_edges == 0
    }
}

impl Mesh {
    /// Build an indexed mesh from per-face triangulations, merging nodes that
    /// coincide within `eps` (faces are meshed separately, so shared boundary
    /// nodes and cylinder seams arrive duplicated).
    pub fn weld(flat: &[f64], indices: &[u32], face_of_tri: &[u32], eps: f64) -> Mesh {
        let q = |v: f64| (v / eps).round() as i64;
        let mut map: HashMap<(i64, i64, i64), u32> = HashMap::new();
        let mut positions = Vec::new();
        let remap: Vec<u32> = flat
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| {
                *map.entry((q(p[0]), q(p[1]), q(p[2]))).or_insert_with(|| {
                    positions.push([p[0], p[1], p[2]]);
                    (positions.len() - 1) as u32
                })
            })
            .collect();
        let mut triangles = Vec::new();
        let mut faces = Vec::new();
        for (t, f) in indices.as_chunks::<3>().0.iter().zip(face_of_tri) {
            let tri = [
                remap[t[0] as usize],
                remap[t[1] as usize],
                remap[t[2] as usize],
            ];
            // drop triangles that collapsed in welding
            if tri[0] != tri[1] && tri[1] != tri[2] && tri[0] != tri[2] {
                triangles.push(tri);
                faces.push(*f);
            }
        }
        Mesh {
            positions,
            triangles,
            face_of_tri: faces,
        }
    }

    pub fn report(&self) -> MeshReport {
        let mut undirected: HashMap<(u32, u32), u32> = HashMap::new();
        let mut directed: HashMap<(u32, u32), u32> = HashMap::new();
        let mut degenerate = 0;
        let mut volume = 0.0;
        for t in &self.triangles {
            let [a, b, c] = t.map(|i| self.positions[i as usize]);
            let cr = cross(sub(b, a), sub(c, a));
            if norm(cr) < 1e-12 {
                degenerate += 1;
            }
            volume += dot(a, cross(b, c)) / 6.0;
            for (i, j) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                *directed.entry((i, j)).or_default() += 1;
                *undirected.entry((i.min(j), i.max(j))).or_default() += 1;
            }
        }
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for p in &self.positions {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        MeshReport {
            triangles: self.triangles.len(),
            vertices: self.positions.len(),
            degenerate,
            non_manifold_edges: undirected.values().filter(|&&n| n != 2).count(),
            misoriented_edges: directed.values().filter(|&&n| n > 1).count(),
            bbox: (lo, hi),
            volume,
        }
    }

    pub fn triangle_normal(&self, t: usize) -> Vec3 {
        let [a, b, c] = self.triangles[t].map(|i| self.positions[i as usize]);
        let n = cross(sub(b, a), sub(c, a));
        let l = norm(n);
        if l > 0.0 {
            [n[0] / l, n[1] / l, n[2] / l]
        } else {
            [0.0; 3]
        }
    }
}

pub(crate) fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub(crate) fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub(crate) fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub(crate) fn norm(a: Vec3) -> f64 {
    dot(a, a).sqrt()
}
