//! Small vector and matrix helpers. Total functions: a zero or non-finite
//! vector normalises to zero instead of NaN.

use crate::types::Vec3;

pub type Mat3 = [[f64; 3]; 3];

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

pub fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn scale(a: Vec3, s: f64) -> Vec3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

pub fn norm(a: Vec3) -> f64 {
    dot(a, a).sqrt()
}

pub fn dist(a: Vec3, b: Vec3) -> f64 {
    norm(sub(a, b))
}

/// Unit vector, or zero when `a` is zero or not finite.
pub fn unit(a: Vec3) -> Vec3 {
    let n = norm(a);
    if n.is_finite() && n > 1e-300 {
        scale(a, 1.0 / n)
    } else {
        [0.0; 3]
    }
}

/// Unit vector with the sign fixed so that its first component of magnitude
/// above 1e-9 is positive: the direction of an undirected axis.
pub fn canon_axis(a: Vec3) -> Vec3 {
    let u = unit(a);
    for c in u {
        if c.abs() > 1e-9 {
            return if c < 0.0 { scale(u, -1.0) } else { u };
        }
    }
    u
}

/// Largest absolute componentwise difference.
pub fn max_diff(a: Vec3, b: Vec3) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).abs()).fold(0.0, f64::max)
}

pub fn mat_mul(a: &Mat3, b: &Mat3) -> Mat3 {
    let mut m = [[0.0; 3]; 3];
    for (i, row) in m.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().enumerate() {
            *cell = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    m
}

pub fn mat_vec(a: &Mat3, v: Vec3) -> Vec3 {
    [dot(a[0], v), dot(a[1], v), dot(a[2], v)]
}

pub fn transpose(a: &Mat3) -> Mat3 {
    let mut m = [[0.0; 3]; 3];
    for (i, row) in m.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().enumerate() {
            *cell = a[j][i];
        }
    }
    m
}

/// Rotation angle of a rotation matrix, radians in [0, pi].
pub fn rotation_angle(a: &Mat3) -> f64 {
    let tr = a[0][0] + a[1][1] + a[2][2];
    ((tr - 1.0) / 2.0).clamp(-1.0, 1.0).acos()
}

/// Mirror a point in the plane `n.p = d` (`n` unit).
pub fn mirror_point(p: Vec3, n: Vec3, d: f64) -> Vec3 {
    sub(p, scale(n, 2.0 * (dot(n, p) - d)))
}

/// Mirror a direction in the plane with unit normal `n`.
pub fn mirror_dir(v: Vec3, n: Vec3) -> Vec3 {
    sub(v, scale(n, 2.0 * dot(n, v)))
}
