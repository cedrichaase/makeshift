//! Mirror planes (concept section 3.3 point 6): planes through the centre of
//! mass, normal to a frame axis or a principal axis, that map the merged face
//! table onto itself.

use crate::fmt::{Json, f3, v3c};
use crate::group::{MergedFace, merged_faces, same_surface};
use crate::types::{Solid, Surface, Vec3};
use crate::vec::{dot, max_diff, mirror_dir, mirror_point, norm, unit};

/// Default tolerance, mm.
pub const DEFAULT_TOL: f64 = 1e-3;
/// Relative area tolerance.
pub const AREA_REL_TOL: f64 = 1e-4;
/// Above this many merged faces the search is skipped (quadratic matching).
pub const MAX_FACES: usize = 20_000;

#[derive(Debug, Clone, PartialEq)]
pub struct MirrorPlane {
    /// Unit normal, sign fixed so the first significant component is positive.
    pub normal: Vec3,
    /// `n . p = offset` for points of the plane.
    pub offset: f64,
    /// `'x'`, `'y'` or `'z'` when the normal is a frame axis.
    pub axis: Option<char>,
    /// `"frame axis"` or `"principal axis"`.
    pub source: &'static str,
}

impl MirrorPlane {
    /// `"y = 0.000"` for axis-aligned planes, else normal and offset.
    pub fn text(&self) -> String {
        match self.axis {
            Some(a) => format!("{a} = {}", f3(self.offset)),
            None => format!("n {}  d {}", v3c(self.normal), f3(self.offset)),
        }
    }
}

fn mirror_surface(s: &Surface, n: Vec3, d: f64) -> Surface {
    match s {
        Surface::Plane { origin, normal } => Surface::Plane {
            origin: mirror_point(*origin, n, d),
            normal: mirror_dir(*normal, n),
        },
        Surface::Cylinder {
            origin,
            axis,
            radius,
            sweep,
            concave,
        } => Surface::Cylinder {
            origin: mirror_point(*origin, n, d),
            axis: mirror_dir(*axis, n),
            radius: *radius,
            sweep: *sweep,
            concave: *concave,
        },
        Surface::Cone {
            apex,
            axis,
            half_angle,
            concave,
        } => Surface::Cone {
            apex: mirror_point(*apex, n, d),
            axis: mirror_dir(*axis, n),
            half_angle: *half_angle,
            concave: *concave,
        },
        Surface::Sphere {
            center,
            radius,
            concave,
        } => Surface::Sphere {
            center: mirror_point(*center, n, d),
            radius: *radius,
            concave: *concave,
        },
        Surface::Torus {
            center,
            axis,
            major,
            minor,
            concave,
        } => Surface::Torus {
            center: mirror_point(*center, n, d),
            axis: mirror_dir(*axis, n),
            major: *major,
            minor: *minor,
            concave: *concave,
        },
        Surface::Other { kind } => Surface::Other { kind: *kind },
    }
}

fn maps_onto_itself(faces: &[MergedFace], n: Vec3, d: f64, tol: f64) -> bool {
    let mut used = vec![false; faces.len()];
    for f in faces {
        let ms = mirror_surface(&f.surface, n, d);
        let mc = mirror_point(f.centroid, n, d);
        let found = faces.iter().enumerate().position(|(j, g)| {
            !used[j]
                && g.surface.kind() == f.surface.kind()
                && same_surface(&ms, &g.surface, tol)
                && max_diff(mc, g.centroid) <= tol
                && (g.area - f.area).abs() <= AREA_REL_TOL * f.area.abs().max(g.area.abs())
        });
        match found {
            Some(j) => used[j] = true,
            None => return false,
        }
    }
    true
}

/// Mirror planes of a solid, in a stable order: frame axes x, y, z first,
/// then principal axes that are not parallel to an earlier candidate.
pub fn mirror_planes(solid: &Solid, tol: f64) -> Vec<MirrorPlane> {
    let merged = merged_faces(solid, crate::group::DEFAULT_TOL);
    if merged.is_empty() || merged.len() > MAX_FACES {
        return Vec::new();
    }
    let com = solid.center_of_mass;
    if com.iter().any(|c| !c.is_finite()) {
        return Vec::new();
    }
    let mut cands: Vec<(Vec3, Option<char>, &'static str)> = vec![
        ([1.0, 0.0, 0.0], Some('x'), "frame axis"),
        ([0.0, 1.0, 0.0], Some('y'), "frame axis"),
        ([0.0, 0.0, 1.0], Some('z'), "frame axis"),
    ];
    for a in solid.principal_axes {
        let u = crate::vec::canon_axis(a);
        if norm(u) < 0.5 {
            continue;
        }
        if cands
            .iter()
            .all(|(c, _, _)| norm(crate::vec::cross(*c, u)) > 1e-6)
        {
            cands.push((u, None, "principal axis"));
        }
    }
    let mut out = Vec::new();
    for (n, axis, source) in cands {
        let n = unit(n);
        let d = dot(n, com);
        if maps_onto_itself(&merged, n, d, tol) {
            out.push(MirrorPlane {
                normal: n,
                offset: d,
                axis,
                source,
            });
        }
    }
    out
}

pub fn render_text(planes: &[MirrorPlane], indent: &str) -> String {
    if planes.is_empty() {
        return format!("{indent}mirror plane: none\n");
    }
    planes
        .iter()
        .map(|p| format!("{indent}mirror plane: {}\n", p.text()))
        .collect()
}

pub fn to_json(planes: &[MirrorPlane]) -> Json {
    Json::Arr(
        planes
            .iter()
            .map(|p| {
                Json::obj(vec![
                    ("normal", Json::unit3(p.normal)),
                    ("offset", Json::num(p.offset)),
                    ("axis", Json::opt(p.axis.map(|a| Json::str(a.to_string())))),
                    ("source", Json::str(p.source)),
                    ("text", Json::str(p.text())),
                ])
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;
    use crate::types::{Face, Frame};

    #[test]
    fn box_has_three_mirror_planes() {
        let s = box_solid("b", [-5.0, -10.0, -15.0], [5.0, 10.0, 15.0]);
        let m = mirror_planes(&s, DEFAULT_TOL);
        assert_eq!(m.len(), 3);
        assert_eq!(m[1].text(), "y = 0.000");
        assert_eq!(render_text(&m, "  ").lines().count(), 3);
    }

    #[test]
    fn off_centre_box_mirrors_about_its_centre() {
        let s = box_solid("b", [0.0, 0.0, 0.0], [10.0, 20.0, 30.0]);
        let m = mirror_planes(&s, DEFAULT_TOL);
        assert_eq!(m.len(), 3);
        assert_eq!(m[0].text(), "x = 5.000");
    }

    #[test]
    fn missing_feature_breaks_symmetry_about_that_axis() {
        // A cylinder on the +x side only: x symmetry is gone, y and z stay.
        let mut s = box_solid("b", [-5.0, -5.0, -5.0], [5.0, 5.0, 5.0]);
        s.faces.push(Face {
            index: 10,
            surface: Surface::Cylinder {
                origin: [5.0, 0.0, 0.0],
                axis: [1.0, 0.0, 0.0],
                radius: 1.0,
                sweep: 6.28,
                concave: true,
            },
            area: 5.0,
            centroid: [4.0, 0.0, 0.0],
            bbox: ([3.0, -1.0, -1.0], [5.0, 1.0, 1.0]),
            neighbours: vec![],
        });
        let m = mirror_planes(&s, DEFAULT_TOL);
        let names: Vec<String> = m.iter().map(MirrorPlane::text).collect();
        assert_eq!(names, vec!["y = 0.000", "z = 0.000"]);
    }

    #[test]
    fn rotated_box_found_through_principal_axes() {
        let base = box_solid("b", [-5.0, -10.0, -15.0], [5.0, 10.0, 15.0]);
        let s = rotate_solid(
            &base,
            Frame {
                rx: 0.0,
                ry: 0.0,
                rz: 30.0,
            },
        );
        let m = mirror_planes(&s, DEFAULT_TOL);
        // z is a frame axis and a principal axis; the other two come from
        // the principal axes.
        assert_eq!(m.len(), 3, "{m:?}");
        assert_eq!(m[0].axis, Some('z'));
        assert!(m.iter().skip(1).all(|p| p.axis.is_none()));
    }

    #[test]
    fn degenerate_input_is_empty() {
        let mut s = box_solid("b", [0.0; 3], [1.0; 3]);
        s.faces.clear();
        assert!(mirror_planes(&s, DEFAULT_TOL).is_empty());
        let mut s = box_solid("b", [0.0; 3], [1.0; 3]);
        s.center_of_mass = [f64::NAN; 3];
        assert!(mirror_planes(&s, DEFAULT_TOL).is_empty());
    }
}
