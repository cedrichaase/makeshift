//! Plain input types. They mirror the kernel's planned face-table types
//! exactly; the CLI converts from kernel types.

use crate::vec::{Mat3, mat_mul, mat_vec, rotation_angle};

pub type Vec3 = [f64; 3];
pub type Vec2 = [f64; 2];

/// Surface geometry of a face.
#[derive(Debug, Clone, PartialEq)]
pub enum Surface {
    Plane {
        origin: Vec3,
        normal: Vec3,
    },
    Cylinder {
        origin: Vec3,
        axis: Vec3,
        radius: f64,
        /// Swept angle of the face, radians.
        sweep: f64,
        concave: bool,
    },
    Cone {
        apex: Vec3,
        axis: Vec3,
        half_angle: f64,
        concave: bool,
    },
    Sphere {
        center: Vec3,
        radius: f64,
        concave: bool,
    },
    Torus {
        center: Vec3,
        axis: Vec3,
        major: f64,
        minor: f64,
        concave: bool,
    },
    Other {
        kind: i32,
    },
}

/// Surface type, in the stable order used for grouping and output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SurfaceKind {
    Plane,
    Cylinder,
    Cone,
    Sphere,
    Torus,
    Other,
}

impl SurfaceKind {
    pub fn name(self) -> &'static str {
        match self {
            SurfaceKind::Plane => "plane",
            SurfaceKind::Cylinder => "cylinder",
            SurfaceKind::Cone => "cone",
            SurfaceKind::Sphere => "sphere",
            SurfaceKind::Torus => "torus",
            SurfaceKind::Other => "other",
        }
    }
}

impl Surface {
    pub fn kind(&self) -> SurfaceKind {
        match self {
            Surface::Plane { .. } => SurfaceKind::Plane,
            Surface::Cylinder { .. } => SurfaceKind::Cylinder,
            Surface::Cone { .. } => SurfaceKind::Cone,
            Surface::Sphere { .. } => SurfaceKind::Sphere,
            Surface::Torus { .. } => SurfaceKind::Torus,
            Surface::Other { .. } => SurfaceKind::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    pub index: u32,
    pub surface: Surface,
    pub area: f64,
    pub centroid: Vec3,
    pub bbox: (Vec3, Vec3),
    pub neighbours: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Solid {
    /// `"solid 1"` or a body name.
    pub label: String,
    pub product: Option<String>,
    pub volume: f64,
    pub area: f64,
    pub bbox: (Vec3, Vec3),
    pub center_of_mass: Vec3,
    pub principal_axes: [Vec3; 3],
    pub faces: Vec<Face>,
    pub edge_count: usize,
    pub shell_count: usize,
    pub valid: bool,
}

impl Solid {
    /// Bounding box size.
    pub fn size(&self) -> Vec3 {
        [
            self.bbox.1[0] - self.bbox.0[0],
            self.bbox.1[1] - self.bbox.0[1],
            self.bbox.1[2] - self.bbox.0[2],
        ]
    }
}

/// One segment of a section loop, in the plane's (u, v) coordinates.
#[derive(Debug, Clone, PartialEq)]
pub enum Seg {
    /// `sampled`: the line is a piece of a sampled curve (for example a
    /// B-spline), not a true line.
    Line { a: Vec2, b: Vec2, sampled: bool },
    /// Circular arc from `a` through `m` (a point on the arc) to `b`.
    Arc { a: Vec2, m: Vec2, b: Vec2 },
}

/// A rotation exactly as makeshift's `rotate by: (rx, ry, rz)`: about world X
/// by `rx`, then world Y by `ry`, then world Z by `rz` (extrinsic,
/// right-handed; `R = Rz * Ry * Rx`). Degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub rx: f64,
    pub ry: f64,
    pub rz: f64,
}

impl Frame {
    pub fn identity() -> Frame {
        Frame {
            rx: 0.0,
            ry: 0.0,
            rz: 0.0,
        }
    }

    pub fn is_identity(&self) -> bool {
        self.rx == 0.0 && self.ry == 0.0 && self.rz == 0.0
    }

    /// Parse `"rx,ry,rz"` in degrees, numbers only (`"0,-30,0"`).
    pub fn parse(s: &str) -> Result<Frame, String> {
        let parts: Vec<&str> = s.split(',').collect();
        if parts.len() != 3 {
            return Err(format!(
                "a frame is three comma-separated angles in degrees (rx,ry,rz), got `{s}`"
            ));
        }
        let mut v = [0.0; 3];
        for (i, p) in parts.iter().enumerate() {
            let x: f64 = p
                .trim()
                .parse()
                .map_err(|_| format!("`{}` is not a number in frame `{s}`", p.trim()))?;
            if !x.is_finite() {
                return Err(format!("frame angle `{}` is not finite", p.trim()));
            }
            v[i] = x;
        }
        Ok(Frame {
            rx: v[0],
            ry: v[1],
            rz: v[2],
        })
    }

    /// `R = Rz * Ry * Rx`.
    pub fn matrix(&self) -> Mat3 {
        let (sa, ca) = self.rx.to_radians().sin_cos();
        let (sb, cb) = self.ry.to_radians().sin_cos();
        let (sc, cc) = self.rz.to_radians().sin_cos();
        let rx = [[1.0, 0.0, 0.0], [0.0, ca, -sa], [0.0, sa, ca]];
        let ry = [[cb, 0.0, sb], [0.0, 1.0, 0.0], [-sb, 0.0, cb]];
        let rz = [[cc, -sc, 0.0], [sc, cc, 0.0], [0.0, 0.0, 1.0]];
        mat_mul(&rz, &mat_mul(&ry, &rx))
    }

    /// Rotate a vector or point.
    pub fn apply(&self, v: Vec3) -> Vec3 {
        mat_vec(&self.matrix(), v)
    }

    /// The Euler angles (principal solution, `ry` in [-90, 90]) of a rotation
    /// matrix, degrees. Gimbal lock sets `rx` to zero.
    pub fn from_matrix(m: &Mat3) -> Frame {
        Self::from_matrix_both(m).0
    }

    /// Both Euler solutions of a rotation matrix (the second equals the first
    /// at gimbal lock).
    pub fn from_matrix_both(m: &Mat3) -> (Frame, Frame) {
        let b = (-m[2][0]).clamp(-1.0, 1.0).asin();
        let cb = b.cos();
        let (a, c) = if cb > 1e-9 {
            (m[2][1].atan2(m[2][2]), m[1][0].atan2(m[0][0]))
        } else {
            (0.0, (-m[0][1]).atan2(m[1][1]))
        };
        let first = Frame {
            rx: clean(a.to_degrees()),
            ry: clean(b.to_degrees()),
            rz: clean(c.to_degrees()),
        };
        let second = if cb > 1e-9 {
            Frame {
                rx: wrap(a.to_degrees() + 180.0),
                ry: clean(180.0 - b.to_degrees()),
                rz: wrap(c.to_degrees() + 180.0),
            }
        } else {
            first
        };
        (first, second)
    }

    /// Sum of the absolute angles, degrees.
    pub fn total_angle(&self) -> f64 {
        self.rx.abs() + self.ry.abs() + self.rz.abs()
    }

    /// Angle of the rotation taking `self` to `other`, radians.
    pub fn angle_to(&self, other: &Frame) -> f64 {
        let a = self.matrix();
        let b = other.matrix();
        let rel = mat_mul(&b, &crate::vec::transpose(&a));
        rotation_angle(&rel)
    }
}

/// Wrap to (-180, 180] and drop negative zero.
fn wrap(deg: f64) -> f64 {
    let mut d = deg % 360.0;
    if d > 180.0 {
        d -= 360.0;
    } else if d <= -180.0 {
        d += 360.0;
    }
    clean(d)
}

fn clean(v: f64) -> f64 {
    if v == 0.0 { 0.0 } else { v }
}

impl std::fmt::Display for Frame {
    /// `0,-30,0` with up to three decimals, trailing zeros dropped.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = |v: f64| {
            let s = format!("{:.3}", crate::fmt::r3(v));
            let s = s.trim_end_matches('0').trim_end_matches('.').to_string();
            if s.is_empty() || s == "-0" {
                "0".into()
            } else {
                s
            }
        };
        write!(f, "{},{},{}", n(self.rx), n(self.ry), n(self.rz))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_display() {
        let f = Frame::parse("0, -30,0").unwrap();
        assert_eq!(
            f,
            Frame {
                rx: 0.0,
                ry: -30.0,
                rz: 0.0
            }
        );
        assert_eq!(f.to_string(), "0,-30,0");
        assert!(Frame::parse("1,2").is_err());
        assert!(Frame::parse("1,2,x").is_err());
        assert!(Frame::parse("1,2,inf").is_err());
        assert_eq!(Frame::identity().to_string(), "0,0,0");
    }

    #[test]
    fn rotation_order_is_x_then_y_then_z() {
        // rx=90 sends +y to +z; then rz=90 leaves +z alone.
        let f = Frame {
            rx: 90.0,
            ry: 0.0,
            rz: 90.0,
        };
        let v = f.apply([0.0, 1.0, 0.0]);
        assert!((v[2] - 1.0).abs() < 1e-12 && v[0].abs() < 1e-12);
        // rx=90 then rz=90: +x stays under rx, then goes to +y under rz.
        let v = f.apply([1.0, 0.0, 0.0]);
        assert!((v[1] - 1.0).abs() < 1e-12);
    }

    #[test]
    fn euler_round_trip() {
        for f in [
            Frame {
                rx: 10.0,
                ry: 20.0,
                rz: 30.0,
            },
            Frame {
                rx: -170.0,
                ry: 45.0,
                rz: 100.0,
            },
            Frame {
                rx: 0.0,
                ry: 90.0,
                rz: 33.0,
            },
        ] {
            let m = f.matrix();
            let (a, b) = Frame::from_matrix_both(&m);
            for g in [a, b] {
                let m2 = g.matrix();
                for i in 0..3 {
                    for j in 0..3 {
                        assert!((m[i][j] - m2[i][j]).abs() < 1e-9, "{f:?} -> {g:?}");
                    }
                }
            }
        }
    }
}
