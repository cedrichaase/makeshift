//! Relations between solids (concept section 3.3 point 5): shared planes and
//! parallel faces with their distance. Minimum distance, interference and the
//! nudge test come from the kernel; the caller fills those fields.

use crate::fmt::{Json, f3, v3c};
use crate::group::{DEFAULT_TOL, merged_faces};
use crate::types::{Solid, Surface, Vec3};
use crate::vec::{cross, dot, max_diff, norm, unit};

/// At most this many parallel pairs are reported (the closest).
pub const MAX_PAIRS: usize = 50;
/// Merged planes per solid beyond which parallel pairs are skipped.
pub const MAX_PLANES: usize = 3000;

/// A face of a solid: (index into the `solids` slice, face index).
pub type FaceRef = (usize, u32);

#[derive(Debug, Clone, PartialEq)]
pub struct SharedPlane {
    pub normal: Vec3,
    pub d: f64,
    /// Faces on this plane, from at least two solids, by (solid, face).
    pub members: Vec<FaceRef>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParallelPair {
    pub a: FaceRef,
    pub b: FaceRef,
    /// Unit normal of face `a`.
    pub normal: Vec3,
    /// Plane offsets along `normal` of `a` and of `b`.
    pub d_a: f64,
    pub d_b: f64,
    /// `|d_a - d_b|`.
    pub distance: f64,
    /// Axis letter when `normal` is a frame axis.
    pub axis: Option<char>,
    /// True when the faces face opposite ways (a slot or a gap) rather than
    /// the same way (a step or a split).
    pub opposed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Nudge {
    pub axis: char,
    pub offset: f64,
    pub common_volume: f64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Relations {
    pub shared_planes: Vec<SharedPlane>,
    pub parallel_faces: Vec<ParallelPair>,
    /// Filled by the caller from the kernel: distance and the two points.
    pub min_distance: Option<(f64, Vec3, Vec3)>,
    /// Filled by the caller: interference volume, mm3.
    pub interference: Option<f64>,
    /// Filled by the caller: common volume under small shifts.
    pub nudges: Vec<Nudge>,
}

struct Pl {
    solid: usize,
    face: u32,
    n: Vec3,
    d: f64,
    bbox: (Vec3, Vec3),
}

fn axis_letter(n: Vec3) -> Option<char> {
    (0..3)
        .find(|&i| n[i].abs() > 1.0 - 1e-9)
        .map(|i| ['x', 'y', 'z'][i])
}

/// Do the projections of two boxes onto the plane with normal `n` overlap?
/// A conservative test (boxes, not faces).
fn overlap_on_plane(a: (Vec3, Vec3), b: (Vec3, Vec3), n: Vec3, tol: f64) -> bool {
    let helper = if n[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let u = unit(cross(n, helper));
    let v = cross(n, u);
    let range = |bx: (Vec3, Vec3), dir: Vec3| {
        let (mut lo, mut hi) = (f64::MAX, f64::MIN);
        for i in 0..8 {
            let c = [
                if i & 1 == 0 { bx.0[0] } else { bx.1[0] },
                if i & 2 == 0 { bx.0[1] } else { bx.1[1] },
                if i & 4 == 0 { bx.0[2] } else { bx.1[2] },
            ];
            let t = dot(c, dir);
            lo = lo.min(t);
            hi = hi.max(t);
        }
        (lo, hi)
    };
    [u, v].iter().all(|&dir| {
        let (a0, a1) = range(a, dir);
        let (b0, b1) = range(b, dir);
        a0 <= b1 + tol && b0 <= a1 + tol
    })
}

/// Shared planes and parallel faces between different solids. `tol` is the
/// plane-matching tolerance (default 1e-4). The kernel-filled fields are left
/// empty.
pub fn relations(solids: &[Solid], tol: f64) -> Relations {
    let mut planes: Vec<Pl> = Vec::new();
    for (si, s) in solids.iter().enumerate() {
        let merged = merged_faces(s, DEFAULT_TOL);
        if merged.len() > MAX_PLANES {
            continue;
        }
        for m in merged {
            if let Surface::Plane { origin, normal } = &m.surface {
                let n = unit(*normal);
                if norm(n) < 0.5 {
                    continue;
                }
                planes.push(Pl {
                    solid: si,
                    face: m.index(),
                    n,
                    d: dot(n, *origin),
                    bbox: m.bbox,
                });
            }
        }
    }
    let mut out = Relations::default();

    // Shared planes: same n and d, at least two solids.
    let mut clusters: Vec<Vec<usize>> = Vec::new();
    for (i, p) in planes.iter().enumerate() {
        match clusters.iter_mut().find(|c| {
            let q = &planes[c[0]];
            max_diff(q.n, p.n) <= tol && (q.d - p.d).abs() <= tol
        }) {
            Some(c) => c.push(i),
            None => clusters.push(vec![i]),
        }
    }
    for c in clusters {
        let first = &planes[c[0]];
        if c.iter().any(|&i| planes[i].solid != first.solid) {
            let mut members: Vec<FaceRef> = c
                .iter()
                .map(|&i| (planes[i].solid, planes[i].face))
                .collect();
            members.sort_unstable();
            out.shared_planes.push(SharedPlane {
                normal: first.n,
                d: first.d,
                members,
            });
        }
    }
    out.shared_planes
        .sort_by(|a, b| a.members.cmp(&b.members).then(a.d.total_cmp(&b.d)));

    // Parallel faces of different solids at a distance.
    let mut pairs: Vec<ParallelPair> = Vec::new();
    for (i, a) in planes.iter().enumerate() {
        for b in &planes[i + 1..] {
            if a.solid == b.solid {
                continue;
            }
            let (a, b) = if (a.solid, a.face) <= (b.solid, b.face) {
                (a, b)
            } else {
                (b, a)
            };
            let along = dot(a.n, b.n);
            if norm(cross(a.n, b.n)) > tol {
                continue;
            }
            let db = if along > 0.0 { b.d } else { -b.d };
            let distance = (a.d - db).abs();
            if distance <= tol {
                continue; // shared plane (or touching), not a gap
            }
            if !overlap_on_plane(a.bbox, b.bbox, a.n, tol) {
                continue;
            }
            pairs.push(ParallelPair {
                a: (a.solid, a.face),
                b: (b.solid, b.face),
                normal: a.n,
                d_a: a.d,
                d_b: db,
                distance,
                axis: axis_letter(a.n),
                opposed: along < 0.0,
            });
        }
    }
    pairs.sort_by(|x, y| {
        x.distance
            .total_cmp(&y.distance)
            .then(x.a.cmp(&y.a))
            .then(x.b.cmp(&y.b))
    });
    pairs.truncate(MAX_PAIRS);
    out.parallel_faces = pairs;
    out
}

fn fref(solids: &[Solid], r: FaceRef) -> String {
    match solids.get(r.0) {
        Some(s) => format!("{} face {}", s.label, r.1),
        None => format!("solid #{} face {}", r.0, r.1),
    }
}

/// Text block for the `relations` section.
pub fn render_text(rel: &Relations, solids: &[Solid]) -> String {
    let mut out = String::from("relations\n");
    if rel.shared_planes.is_empty() {
        out.push_str("  shared planes: none\n");
    }
    for p in &rel.shared_planes {
        let m: Vec<String> = p.members.iter().map(|r| fref(solids, *r)).collect();
        out.push_str(&format!(
            "  shared planes: n {} d {} ({})\n",
            v3c(p.normal),
            f3(p.d),
            m.join(", ")
        ));
    }
    for p in &rel.parallel_faces {
        let pos = |d: f64| match p.axis {
            Some(a) => format!("{a} = {}", f3(sign_fix(p, d))),
            None => format!("d = {}", f3(d)),
        };
        out.push_str(&format!(
            "  parallel faces: {} {} / {} {}, {} apart{}\n",
            fref(solids, p.a),
            pos(p.d_a),
            fref(solids, p.b),
            pos(p.d_b),
            f3(p.distance),
            if p.opposed { " (opposed)" } else { "" }
        ));
    }
    if let Some((d, a, b)) = rel.min_distance {
        out.push_str(&format!(
            "  min distance {} mm  ({} , {})",
            f3(d),
            v3c(a),
            v3c(b)
        ));
        if let Some(i) = rel.interference {
            out.push_str(&format!("   interference {} mm3", f3(i)));
        }
        out.push('\n');
    } else if let Some(i) = rel.interference {
        out.push_str(&format!("  interference {} mm3\n", f3(i)));
    }
    for n in &rel.nudges {
        out.push_str(&format!(
            "  nudge {} {:+}: common volume {} mm3\n",
            n.axis,
            crate::fmt::r3(n.offset),
            f3(n.common_volume)
        ));
    }
    out
}

/// Plane offsets are along `a`'s normal; print the coordinate on the axis
/// (negative normals give negative coordinates).
fn sign_fix(p: &ParallelPair, d: f64) -> f64 {
    let s: f64 = p.normal.iter().sum();
    if s < 0.0 { -d } else { d }
}

pub fn to_json(rel: &Relations, solids: &[Solid]) -> Json {
    let label = |r: FaceRef| {
        Json::obj(vec![
            ("solid", Json::int(r.0)),
            (
                "label",
                Json::str(solids.get(r.0).map(|s| s.label.clone()).unwrap_or_default()),
            ),
            ("face", Json::Int(i64::from(r.1))),
        ])
    };
    Json::obj(vec![
        (
            "shared_planes",
            Json::Arr(
                rel.shared_planes
                    .iter()
                    .map(|p| {
                        Json::obj(vec![
                            ("normal", Json::unit3(p.normal)),
                            ("d", Json::num(p.d)),
                            (
                                "faces",
                                Json::Arr(p.members.iter().map(|r| label(*r)).collect()),
                            ),
                        ])
                    })
                    .collect(),
            ),
        ),
        (
            "parallel_faces",
            Json::Arr(
                rel.parallel_faces
                    .iter()
                    .map(|p| {
                        Json::obj(vec![
                            ("a", label(p.a)),
                            ("b", label(p.b)),
                            ("normal", Json::unit3(p.normal)),
                            ("d_a", Json::num(p.d_a)),
                            ("d_b", Json::num(p.d_b)),
                            ("distance", Json::num(p.distance)),
                            ("axis", Json::opt(p.axis.map(|a| Json::str(a.to_string())))),
                            ("opposed", Json::Bool(p.opposed)),
                        ])
                    })
                    .collect(),
            ),
        ),
        (
            "min_distance",
            Json::opt(rel.min_distance.map(|(d, a, b)| {
                Json::obj(vec![
                    ("distance", Json::num(d)),
                    ("a", Json::vec3(a)),
                    ("b", Json::vec3(b)),
                ])
            })),
        ),
        ("interference", Json::opt(rel.interference.map(Json::num))),
        (
            "nudges",
            Json::Arr(
                rel.nudges
                    .iter()
                    .map(|n| {
                        Json::obj(vec![
                            ("axis", Json::str(n.axis.to_string())),
                            ("offset", Json::num(n.offset)),
                            ("common_volume", Json::num(n.common_volume)),
                        ])
                    })
                    .collect(),
            ),
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;

    #[test]
    fn split_faces_one_apart_and_shared_envelope() {
        // Two stacked boxes sharing the y = 0 / z = 0 / z = 10 planes; the
        // second starts 1 mm further in x.
        let a = box_solid("solid 1", [-15.0, -5.0, 0.0], [10.0, 5.0, 10.0]);
        let b = box_solid("solid 2", [-14.0, -5.0, 0.0], [10.0, 5.0, 10.0]);
        let rel = relations(&[a.clone(), b.clone()], 1e-4);
        // Shared: +x, -y, +y, -z, +z planes (5), not the -x ones.
        assert_eq!(rel.shared_planes.len(), 5);
        assert!(rel.shared_planes.iter().all(|p| p.members.len() == 2));
        let near = &rel.parallel_faces[0];
        assert!((near.distance - 1.0).abs() < 1e-9);
        assert_eq!(near.axis, Some('x'));
        assert!(!near.opposed);
        let t = render_text(&rel, &[a, b]);
        assert!(
            t.contains("solid 1 face 0 x = -15.000 / solid 2 face 0 x = -14.000, 1.000 apart"),
            "{t}"
        );
        assert!(t.contains("shared planes:"));
    }

    #[test]
    fn disjoint_projections_are_not_paired_and_output_is_bounded() {
        let a = box_solid("a", [0.0; 3], [1.0, 1.0, 1.0]);
        let b = box_solid("b", [5.0, 5.0, 5.0], [6.0, 6.0, 6.0]);
        let rel = relations(&[a, b], 1e-4);
        assert!(rel.shared_planes.is_empty());
        // x faces of a and b: projections on yz do not overlap.
        assert!(rel.parallel_faces.is_empty());
        let many: Vec<_> = (0..12)
            .map(|i| {
                box_solid(
                    "s",
                    [i as f64 * 0.01, 0.0, 0.0],
                    [10.0 + i as f64 * 0.01, 10.0, 10.0],
                )
            })
            .collect();
        assert!(relations(&many, 1e-4).parallel_faces.len() <= MAX_PAIRS);
    }

    #[test]
    fn kernel_fields_render() {
        let a = box_solid("solid 1", [0.0; 3], [1.0, 1.0, 1.0]);
        let mut rel = relations(std::slice::from_ref(&a), 1e-4);
        rel.min_distance = Some((0.0394, [0.0, 0.0, 0.0], [0.0, 0.0, 0.0394]));
        rel.interference = Some(0.0);
        rel.nudges.push(Nudge {
            axis: 'x',
            offset: -0.04,
            common_volume: 9.5,
        });
        let t = render_text(&rel, &[a.clone()]);
        assert!(t.contains("min distance 0.039 mm"));
        assert!(t.contains("interference 0.000 mm3"));
        assert!(t.contains("nudge x -0.04"));
        let j = to_json(&rel, &[a]).render();
        assert!(j.contains("\"common_volume\": 9.500"));
    }
}
