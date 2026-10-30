//! Hand-made closed meshes for tests (outward winding).

use crate::mesh::Mesh;
use crate::types::Vec3;

#[derive(Default)]
pub struct Builder {
    pub positions: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
    pub faces: Vec<u32>,
}

impl Builder {
    fn v(&mut self, p: Vec3) -> u32 {
        self.positions.push(p);
        (self.positions.len() - 1) as u32
    }

    /// Quad `a b c d` (counter-clockwise seen from outside) on `face`.
    pub fn quad(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3, face: u32) {
        let (ia, ib, ic, id) = (self.v(a), self.v(b), self.v(c), self.v(d));
        self.triangles.push([ia, ib, ic]);
        self.triangles.push([ia, ic, id]);
        self.faces.push(face);
        self.faces.push(face);
    }

    pub fn tri(&mut self, a: Vec3, b: Vec3, c: Vec3, face: u32) {
        let (ia, ib, ic) = (self.v(a), self.v(b), self.v(c));
        self.triangles.push([ia, ib, ic]);
        self.faces.push(face);
    }

    /// Axis-aligned rectangle on plane `axis = at`, spanning `lo..hi` in the
    /// other two axes (in cyclic order), facing `+axis` when `positive`.
    pub fn rect(
        &mut self,
        axis: usize,
        at: f64,
        lo: [f64; 2],
        hi: [f64; 2],
        positive: bool,
        face: u32,
    ) {
        let a1 = (axis + 1) % 3;
        let a2 = (axis + 2) % 3;
        let p = |u: f64, v: f64| {
            let mut q = [0.0; 3];
            q[axis] = at;
            q[a1] = u;
            q[a2] = v;
            q
        };
        let (c0, c1, c2, c3) = (
            p(lo[0], lo[1]),
            p(hi[0], lo[1]),
            p(hi[0], hi[1]),
            p(lo[0], hi[1]),
        );
        if positive {
            self.quad(c0, c1, c2, c3, face);
        } else {
            self.quad(c0, c3, c2, c1, face);
        }
    }

    pub fn build(self) -> Mesh {
        Mesh::new(self.positions, self.triangles, self.faces).unwrap()
    }
}

/// Axis-aligned box. Faces as `testutil::box_solid`: 0 -x, 1 +x, 2 -y,
/// 3 +y, 4 -z, 5 +z.
pub fn box_mesh(lo: Vec3, hi: Vec3) -> Mesh {
    let mut b = Builder::default();
    for axis in 0..3 {
        let a1 = (axis + 1) % 3;
        let a2 = (axis + 2) % 3;
        let l = [lo[a1], lo[a2]];
        let h = [hi[a1], hi[a2]];
        b.rect(axis, lo[axis], l, h, false, (axis * 2) as u32);
        b.rect(axis, hi[axis], l, h, true, (axis * 2 + 1) as u32);
    }
    b.build()
}

/// Cube [0,10]³ with a square through-hole [4,6]² along z. Faces: 0 top,
/// 1 bottom, 2..5 outer walls (-y, +x, +y, -x), 6..9 hole walls.
pub fn holed_cube() -> Mesh {
    let mut b = Builder::default();
    let o = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
    let i = [[4.0, 4.0], [6.0, 4.0], [6.0, 6.0], [4.0, 6.0]];
    let at = |p: [f64; 2], z: f64| [p[0], p[1], z];
    for k in 0..4 {
        let n = (k + 1) % 4;
        // Top ring (+z) and bottom ring (-z).
        b.quad(
            at(o[k], 10.0),
            at(o[n], 10.0),
            at(i[n], 10.0),
            at(i[k], 10.0),
            0,
        );
        b.quad(
            at(o[k], 0.0),
            at(i[k], 0.0),
            at(i[n], 0.0),
            at(o[n], 0.0),
            1,
        );
        // Outer wall facing out, hole wall facing into the hole.
        b.quad(
            at(o[k], 0.0),
            at(o[n], 0.0),
            at(o[n], 10.0),
            at(o[k], 10.0),
            2 + k as u32,
        );
        b.quad(
            at(i[k], 0.0),
            at(i[k], 10.0),
            at(i[n], 10.0),
            at(i[n], 0.0),
            6 + k as u32,
        );
    }
    b.build()
}

/// A chiral stepped L: footprint [8,30]x[0,8] at height 5 and [0,8]x[0,20]
/// at height 12. No mirror symmetry, so a mirrored copy is not a rotated
/// one. Faces: 0 bottom, 1 low top, 2 high top, 3 x=8 walls, 4 x=30,
/// 5 x=0, 6 y=0, 7 y=8, 8 y=20.
pub fn step_l() -> Mesh {
    let mut b = Builder::default();
    // Bottom (z=0, facing -z).
    b.rect(2, 0.0, [8.0, 0.0], [30.0, 8.0], false, 0);
    b.rect(2, 0.0, [0.0, 0.0], [8.0, 20.0], false, 0);
    // Tops.
    b.rect(2, 5.0, [8.0, 0.0], [30.0, 8.0], true, 1);
    b.rect(2, 12.0, [0.0, 0.0], [8.0, 20.0], true, 2);
    // x = 8, facing +x: step [y 0..8, z 5..12] and wall [y 8..20, z 0..12].
    b.rect(0, 8.0, [0.0, 5.0], [8.0, 12.0], true, 3);
    b.rect(0, 8.0, [8.0, 0.0], [20.0, 12.0], true, 3);
    b.rect(0, 30.0, [0.0, 0.0], [8.0, 5.0], true, 4);
    b.rect(0, 0.0, [0.0, 0.0], [20.0, 12.0], false, 5);
    // y = 0 facing -y (axis 1: u = z, v = x).
    b.rect(1, 0.0, [0.0, 0.0], [12.0, 8.0], false, 6);
    b.rect(1, 0.0, [0.0, 8.0], [5.0, 30.0], false, 6);
    b.rect(1, 8.0, [0.0, 8.0], [5.0, 30.0], true, 7);
    b.rect(1, 20.0, [0.0, 0.0], [12.0, 8.0], true, 8);
    b.build()
}

/// UV sphere with `n_lat` bands and `n_lon` segments: about
/// `2 * n_lat * n_lon` triangles. Face 0 for the northern half, 1 for the
/// southern.
pub fn uv_sphere(center: Vec3, r: f64, n_lat: usize, n_lon: usize) -> Mesh {
    let mut b = Builder::default();
    let p = |i: usize, j: usize| {
        let th = std::f64::consts::PI * i as f64 / n_lat as f64;
        let ph = 2.0 * std::f64::consts::PI * j as f64 / n_lon as f64;
        [
            center[0] + r * th.sin() * ph.cos(),
            center[1] + r * th.sin() * ph.sin(),
            center[2] + r * th.cos(),
        ]
    };
    for i in 0..n_lat {
        let face = if 2 * i < n_lat { 0 } else { 1 };
        for j in 0..n_lon {
            let (a, bb, c, d) = (p(i, j), p(i + 1, j), p(i + 1, j + 1), p(i, j + 1));
            if i == 0 {
                b.tri(a, bb, c, face);
            } else if i + 1 == n_lat {
                b.tri(a, bb, d, face);
            } else {
                b.quad(a, bb, c, d, face);
            }
        }
    }
    b.build()
}
