//! Small vector helpers and sketch frames (spec §6.2).

use makeshift_kernel::{Plane, Vec2, Vec3};

pub fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn scale(a: Vec3, s: f64) -> Vec3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
pub fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub fn norm(a: Vec3) -> f64 {
    dot(a, a).sqrt()
}
pub fn normalize(a: Vec3) -> Option<Vec3> {
    let n = norm(a);
    (n > 1e-12).then(|| scale(a, 1.0 / n))
}

/// Distance from `p` to the closest point of a polyline (∞ if empty).
pub fn polyline_distance(pl: &[Vec3], p: Vec3) -> f64 {
    let seg = |a: Vec3, b: Vec3| {
        let ab = sub(b, a);
        let l2 = dot(ab, ab);
        let t = if l2 > 0.0 {
            (dot(sub(p, a), ab) / l2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        norm(sub(p, add(a, scale(ab, t))))
    };
    match pl {
        [] => f64::INFINITY,
        [a] => norm(sub(p, *a)),
        _ => pl
            .windows(2)
            .map(|w| seg(w[0], w[1]))
            .fold(f64::INFINITY, f64::min),
    }
}

/// Cleans `-0.0` and tiny rounding noise off a direction so frames are
/// bit-identical however they were derived (determinism).
fn clean(a: Vec3) -> Vec3 {
    a.map(|c| {
        let r = c.round();
        if (c - r).abs() < 1e-12 { r + 0.0 } else { c }
    })
}

/// A sketch frame: origin, in-plane axes u and v, and normal n, with
/// v = n × u (and u = v × n).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub origin: Vec3,
    pub u: Vec3,
    pub v: Vec3,
    pub n: Vec3,
}

impl Frame {
    pub const XY: Frame = Frame {
        origin: [0.0; 3],
        u: [1.0, 0.0, 0.0],
        v: [0.0, 1.0, 0.0],
        n: [0.0, 0.0, 1.0],
    };
    /// Seen from the front: n = −y.
    pub const XZ: Frame = Frame {
        origin: [0.0; 3],
        u: [1.0, 0.0, 0.0],
        v: [0.0, 0.0, 1.0],
        n: [0.0, -1.0, 0.0],
    };
    /// Seen from the right: n = +x.
    pub const YZ: Frame = Frame {
        origin: [0.0; 3],
        u: [0.0, 1.0, 0.0],
        v: [0.0, 0.0, 1.0],
        n: [1.0, 0.0, 0.0],
    };

    /// The frame of a planar face with outward normal `n` through `point`
    /// (§6.2): v = world +z projected onto the plane (+y if the face is
    /// horizontal), u = v × n, origin = the world origin projected onto the
    /// plane.
    pub fn on_face(n: Vec3, point: Vec3) -> Frame {
        let n = clean(normalize(n).unwrap_or([0.0, 0.0, 1.0]));
        let up = if n[2].abs() > 1.0 - 1e-9 {
            [0.0, 1.0, 0.0]
        } else {
            [0.0, 0.0, 1.0]
        };
        let v = clean(normalize(sub(up, scale(n, dot(up, n)))).expect("not parallel"));
        let u = clean(cross(v, n));
        let origin = scale(n, dot(point, n)).map(|c| c + 0.0);
        Frame { origin, u, v, n }
    }

    pub fn offset(&self, d: f64) -> Frame {
        Frame {
            origin: add(self.origin, scale(self.n, d)),
            ..*self
        }
    }

    pub fn to3d(&self, p: Vec2) -> Vec3 {
        add(self.origin, add(scale(self.u, p[0]), scale(self.v, p[1])))
    }

    pub fn dir3d(&self, d: Vec2) -> Vec3 {
        add(scale(self.u, d[0]), scale(self.v, d[1]))
    }

    /// Projects a 3D point into the frame.
    pub fn project(&self, p: Vec3) -> Vec2 {
        let d = sub(p, self.origin);
        [dot(d, self.u), dot(d, self.v)]
    }

    pub fn plane(&self) -> Plane {
        Plane {
            origin: self.origin,
            normal: self.n,
            u_axis: self.u,
        }
    }
}

/// Circle through three points: (center, radius).
pub fn circle3(a: Vec2, b: Vec2, c: Vec2) -> Option<(Vec2, f64)> {
    let d = 2.0 * (a[0] * (b[1] - c[1]) + b[0] * (c[1] - a[1]) + c[0] * (a[1] - b[1]));
    if d.abs() < 1e-12 {
        return None;
    }
    let sq = |p: Vec2| p[0] * p[0] + p[1] * p[1];
    let ux = (sq(a) * (b[1] - c[1]) + sq(b) * (c[1] - a[1]) + sq(c) * (a[1] - b[1])) / d;
    let uy = (sq(a) * (c[0] - b[0]) + sq(b) * (a[0] - c[0]) + sq(c) * (b[0] - a[0])) / d;
    let r = ((a[0] - ux).powi(2) + (a[1] - uy).powi(2)).sqrt();
    Some(([ux, uy], r))
}

/// Rotates a 2D vector by `a` radians.
pub fn rot2(p: Vec2, a: f64) -> Vec2 {
    let (s, c) = a.sin_cos();
    [p[0] * c - p[1] * s, p[0] * s + p[1] * c]
}

/// Rotation of a point about the x, then y, then z axis (radians).
pub fn rotate_xyz(p: Vec3, r: Vec3) -> Vec3 {
    let (s, c) = r[0].sin_cos();
    let p = [p[0], p[1] * c - p[2] * s, p[1] * s + p[2] * c];
    let (s, c) = r[1].sin_cos();
    let p = [p[0] * c + p[2] * s, p[1], -p[0] * s + p[2] * c];
    let (s, c) = r[2].sin_cos();
    [p[0] * c - p[1] * s, p[0] * s + p[1] * c, p[2]]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-12)
    }

    #[test]
    fn datum_frames_are_right_handed() {
        for f in [Frame::XY, Frame::XZ, Frame::YZ] {
            assert!(close(cross(f.n, f.u), f.v));
            assert!(close(cross(f.v, f.n), f.u));
        }
    }

    #[test]
    fn face_frames_follow_the_spec_table() {
        // top: u = +x, v = +y
        let f = Frame::on_face([0.0, 0.0, 1.0], [3.0, 4.0, 5.0]);
        assert!(close(f.u, [1.0, 0.0, 0.0]) && close(f.v, [0.0, 1.0, 0.0]));
        assert!(close(f.origin, [0.0, 0.0, 5.0]));
        // bottom: u = −x, v = +y
        let f = Frame::on_face([0.0, 0.0, -1.0], [0.0, 0.0, 0.0]);
        assert!(close(f.u, [-1.0, 0.0, 0.0]) && close(f.v, [0.0, 1.0, 0.0]));
        // front (−y): u = +x, v = +z
        let f = Frame::on_face([0.0, -1.0, 0.0], [1.0, -7.0, 2.0]);
        assert!(close(f.u, [1.0, 0.0, 0.0]) && close(f.v, [0.0, 0.0, 1.0]));
        assert!(close(f.origin, [0.0, -7.0, 0.0]));
        // right (+x): u = +y; back (−x): u = −y
        let f = Frame::on_face([1.0, 0.0, 0.0], [0.0; 3]);
        assert!(close(f.u, [0.0, 1.0, 0.0]));
        let f = Frame::on_face([-1.0, 0.0, 0.0], [0.0; 3]);
        assert!(close(f.u, [0.0, -1.0, 0.0]));
    }
}
