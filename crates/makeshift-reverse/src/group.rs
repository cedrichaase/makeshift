//! Grouping of faces by surface type and parameters, with coplanar splits
//! merged first (concept section 3.3 point 4).

use std::collections::BTreeMap;

use crate::fmt::{Json, f3, v3};
use crate::types::{Face, Solid, Surface, SurfaceKind, Vec3};
use crate::vec::{add, canon_axis, cross, dot, max_diff, norm, scale, sub, unit};

/// Default grouping tolerance.
pub const DEFAULT_TOL: f64 = 1e-4;

/// Adjacent faces on one plane, merged into a single face.
#[derive(Debug, Clone, PartialEq)]
pub struct MergedFace {
    /// Original face indices, ascending. The first one represents the face.
    pub indices: Vec<u32>,
    /// Surface of the first member.
    pub surface: Surface,
    pub area: f64,
    /// Area-weighted centroid.
    pub centroid: Vec3,
    pub bbox: (Vec3, Vec3),
    /// Neighbours outside the merged face, ascending, deduplicated.
    pub neighbours: Vec<u32>,
}

impl MergedFace {
    /// Representative face index.
    pub fn index(&self) -> u32 {
        self.indices.first().copied().unwrap_or(0)
    }
}

/// How a plane normal sits relative to the nearest frame axis.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaneAngle {
    /// `"+x"`, `"-z"`, ...
    pub from: &'static str,
    /// Angle between the normal and that axis, degrees.
    pub degrees: f64,
    /// The axis the normal is tilted about (`'x'`, `'y'`, `'z'`), when that
    /// is a coordinate axis (within 1e-3).
    pub about: Option<char>,
}

impl PlaneAngle {
    /// `"8.226deg from +z about y"`, or `"on +z"` when exact (below 0.0005deg).
    pub fn text(&self) -> String {
        if self.degrees < 0.0005 {
            return format!("on {}", self.from);
        }
        match self.about {
            Some(a) => format!("{}deg from {} about {a}", f3(self.degrees), self.from),
            None => format!("{}deg from {}", f3(self.degrees), self.from),
        }
    }
}

/// Faces of one type and parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct FaceGroup {
    pub kind: SurfaceKind,
    /// Representative surface (first member, axis directions as given).
    pub surface: Surface,
    /// Number of faces after merging coplanar splits.
    pub count: usize,
    pub total_area: f64,
    /// All original face indices, ascending (merged faces contribute every
    /// member).
    pub face_indices: Vec<u32>,
    /// Representative index of each merged face, ascending.
    pub merged_indices: Vec<u32>,
    /// Plane offset `d = n.origin` (planes only).
    pub d: Option<f64>,
    /// Unit normal (planes only).
    pub normal: Option<Vec3>,
    /// Angles from the frame axes (planes only).
    pub angle: Option<PlaneAngle>,
    /// Sweep range in radians over the members (cylinders only).
    pub sweep_range: Option<(f64, f64)>,
    /// Union bounding box.
    pub bbox: (Vec3, Vec3),
}

/// The point of the line (`origin`, `axis`) nearest the world origin.
pub(crate) fn line_position(origin: Vec3, axis: Vec3) -> Vec3 {
    let a = canon_axis(axis);
    sub(origin, scale(a, dot(origin, a)))
}

pub(crate) fn plane_nd(origin: Vec3, normal: Vec3) -> (Vec3, f64) {
    let n = unit(normal);
    (n, dot(n, origin))
}

/// Do two surfaces have the same type and parameters within `tol`?
/// Cylinder and torus axes are undirected; plane normals and cone axes are
/// directed.
pub fn same_surface(a: &Surface, b: &Surface, tol: f64) -> bool {
    match (a, b) {
        (
            Surface::Plane {
                origin: oa,
                normal: na,
            },
            Surface::Plane {
                origin: ob,
                normal: nb,
            },
        ) => {
            let (na, da) = plane_nd(*oa, *na);
            let (nb, db) = plane_nd(*ob, *nb);
            max_diff(na, nb) <= tol && (da - db).abs() <= tol
        }
        (
            Surface::Cylinder {
                origin: oa,
                axis: aa,
                radius: ra,
                concave: ca,
                ..
            },
            Surface::Cylinder {
                origin: ob,
                axis: ab,
                radius: rb,
                concave: cb,
                ..
            },
        ) => {
            ca == cb
                && (ra - rb).abs() <= tol
                && max_diff(canon_axis(*aa), canon_axis(*ab)) <= tol
                && max_diff(line_position(*oa, *aa), line_position(*ob, *ab)) <= tol
        }
        (
            Surface::Cone {
                apex: pa,
                axis: aa,
                half_angle: ha,
                concave: ca,
            },
            Surface::Cone {
                apex: pb,
                axis: ab,
                half_angle: hb,
                concave: cb,
            },
        ) => {
            ca == cb
                && (ha - hb).abs() <= tol
                && max_diff(*pa, *pb) <= tol
                && max_diff(unit(*aa), unit(*ab)) <= tol
        }
        (
            Surface::Sphere {
                center: ca,
                radius: ra,
                concave: xa,
            },
            Surface::Sphere {
                center: cb,
                radius: rb,
                concave: xb,
            },
        ) => xa == xb && (ra - rb).abs() <= tol && max_diff(*ca, *cb) <= tol,
        (
            Surface::Torus {
                center: ca,
                axis: aa,
                major: ma,
                minor: na,
                concave: xa,
            },
            Surface::Torus {
                center: cb,
                axis: ab,
                major: mb,
                minor: nb,
                concave: xb,
            },
        ) => {
            xa == xb
                && (ma - mb).abs() <= tol
                && (na - nb).abs() <= tol
                && max_diff(*ca, *cb) <= tol
                && max_diff(canon_axis(*aa), canon_axis(*ab)) <= tol
        }
        (Surface::Other { kind: ka }, Surface::Other { kind: kb }) => ka == kb,
        _ => false,
    }
}

fn union_bbox(a: (Vec3, Vec3), b: (Vec3, Vec3)) -> (Vec3, Vec3) {
    let mut lo = a.0;
    let mut hi = a.1;
    for i in 0..3 {
        lo[i] = lo[i].min(b.0[i]);
        hi[i] = hi[i].max(b.1[i]);
    }
    (lo, hi)
}

struct Dsu(Vec<usize>);

impl Dsu {
    fn find(&mut self, mut x: usize) -> usize {
        while self.0[x] != x {
            self.0[x] = self.0[self.0[x]];
            x = self.0[x];
        }
        x
    }

    /// Union keeping the smaller position as the root.
    fn union(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra < rb {
            self.0[rb] = ra;
        } else if rb < ra {
            self.0[ra] = rb;
        }
    }
}

/// Merge adjacent coplanar faces (same plane within `tol`, linked through
/// `neighbours`). Returned in the order of each merged face's first position
/// in `solid.faces`.
pub fn merged_faces(solid: &Solid, tol: f64) -> Vec<MergedFace> {
    merge_face_list(&solid.faces, tol)
}

/// As [`merged_faces`] on a bare face list.
pub fn merge_face_list(faces: &[Face], tol: f64) -> Vec<MergedFace> {
    let mut pos: BTreeMap<u32, usize> = BTreeMap::new();
    for (i, f) in faces.iter().enumerate() {
        pos.entry(f.index).or_insert(i);
    }
    let mut dsu = Dsu((0..faces.len()).collect());
    for (i, f) in faces.iter().enumerate() {
        if !matches!(f.surface, Surface::Plane { .. }) {
            continue;
        }
        for n in &f.neighbours {
            if let Some(&j) = pos.get(n)
                && j != i
                && same_surface(&f.surface, &faces[j].surface, tol)
            {
                dsu.union(i, j);
            }
        }
    }
    let mut members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..faces.len() {
        let r = dsu.find(i);
        members.entry(r).or_default().push(i);
    }
    let mut out = Vec::new();
    for (root, list) in members {
        let first = &faces[root];
        let mut area = 0.0;
        let mut weighted = [0.0; 3];
        let mut bbox = first.bbox;
        let mut indices = Vec::new();
        for &i in &list {
            let f = &faces[i];
            area += f.area;
            weighted = add(weighted, scale(f.centroid, f.area));
            bbox = union_bbox(bbox, f.bbox);
            indices.push(f.index);
        }
        indices.sort_unstable();
        indices.dedup();
        let centroid = if area.abs() > 1e-300 && area.is_finite() {
            scale(weighted, 1.0 / area)
        } else {
            first.centroid
        };
        let mut neighbours: Vec<u32> = list
            .iter()
            .flat_map(|&i| faces[i].neighbours.iter().copied())
            .filter(|n| !indices.contains(n))
            .collect();
        neighbours.sort_unstable();
        neighbours.dedup();
        out.push(MergedFace {
            indices,
            surface: first.surface.clone(),
            area,
            centroid,
            bbox,
            neighbours,
        });
    }
    out
}

/// Angles of a plane normal from the nearest frame axis.
pub fn plane_angle(normal: Vec3) -> PlaneAngle {
    let n = unit(normal);
    let mut best = 0;
    for i in 1..3 {
        if n[i].abs() > n[best].abs() {
            best = i;
        }
    }
    let sign = if n[best] < 0.0 { -1.0 } else { 1.0 };
    let mut axis = [0.0; 3];
    axis[best] = sign;
    let rest = ((best + 1) % 3, (best + 2) % 3);
    let off = (n[rest.0] * n[rest.0] + n[rest.1] * n[rest.1]).sqrt();
    let degrees = off.atan2(n[best].abs()).to_degrees();
    let from: &'static str = match (sign < 0.0, best) {
        (false, 0) => "+x",
        (true, 0) => "-x",
        (false, 1) => "+y",
        (true, 1) => "-y",
        (false, _) => "+z",
        (true, _) => "-z",
    };
    let about = {
        let c = cross(axis, n);
        let cn = norm(c);
        if cn < 1e-12 {
            None
        } else {
            let u = scale(c, 1.0 / cn);
            (0..3)
                .find(|&i| u[i].abs() > 1.0 - 1e-3)
                .map(|i| ['x', 'y', 'z'][i])
        }
    };
    PlaneAngle {
        from,
        degrees,
        about,
    }
}

/// Sort key making group order independent of input order: type, then
/// parameters (rounded to 1e-6 so noise cannot reorder), then index.
fn sort_key(s: &Surface) -> Vec<f64> {
    let r = |v: f64| (v * 1e6).round() / 1e6 + 0.0;
    let mut k: Vec<f64> = Vec::new();
    match s {
        Surface::Plane { origin, normal } => {
            let (n, d) = plane_nd(*origin, *normal);
            k.extend(n);
            k.push(d);
        }
        Surface::Cylinder {
            origin,
            axis,
            radius,
            concave,
            ..
        } => {
            k.push(*radius);
            k.extend(canon_axis(*axis));
            k.extend(line_position(*origin, *axis));
            k.push(f64::from(u8::from(*concave)));
        }
        Surface::Cone {
            apex,
            axis,
            half_angle,
            concave,
        } => {
            k.push(*half_angle);
            k.extend(unit(*axis));
            k.extend(*apex);
            k.push(f64::from(u8::from(*concave)));
        }
        Surface::Sphere {
            center,
            radius,
            concave,
        } => {
            k.push(*radius);
            k.extend(*center);
            k.push(f64::from(u8::from(*concave)));
        }
        Surface::Torus {
            center,
            axis,
            major,
            minor,
            concave,
        } => {
            k.push(*major);
            k.push(*minor);
            k.extend(canon_axis(*axis));
            k.extend(*center);
            k.push(f64::from(u8::from(*concave)));
        }
        Surface::Other { kind } => k.push(f64::from(*kind)),
    }
    k.into_iter().map(r).collect()
}

fn cmp_keys(a: &[f64], b: &[f64]) -> std::cmp::Ordering {
    for (x, y) in a.iter().zip(b) {
        let c = x.total_cmp(y);
        if c != std::cmp::Ordering::Equal {
            return c;
        }
    }
    a.len().cmp(&b.len())
}

/// Group the faces of a solid (coplanar splits merged first) by type and
/// parameters within `tol` (default [`DEFAULT_TOL`]). Order: type (plane,
/// cylinder, cone, sphere, torus, other), parameters, first index.
pub fn group_faces(solid: &Solid, tol: f64) -> Vec<FaceGroup> {
    group_merged(&merged_faces(solid, tol), tol)
}

/// Group already merged faces.
pub fn group_merged(merged: &[MergedFace], tol: f64) -> Vec<FaceGroup> {
    let mut groups: Vec<FaceGroup> = Vec::new();
    for m in merged {
        let found = groups
            .iter()
            .position(|g| same_surface(&g.surface, &m.surface, tol));
        let g = match found {
            Some(i) => &mut groups[i],
            None => {
                let (d, normal, angle) = match &m.surface {
                    Surface::Plane { origin, normal } => {
                        let (n, d) = plane_nd(*origin, *normal);
                        (Some(d), Some(n), Some(plane_angle(n)))
                    }
                    _ => (None, None, None),
                };
                groups.push(FaceGroup {
                    kind: m.surface.kind(),
                    surface: m.surface.clone(),
                    count: 0,
                    total_area: 0.0,
                    face_indices: Vec::new(),
                    merged_indices: Vec::new(),
                    d,
                    normal,
                    angle,
                    sweep_range: None,
                    bbox: m.bbox,
                });
                let last = groups.len() - 1;
                &mut groups[last]
            }
        };
        g.count += 1;
        g.total_area += m.area;
        g.face_indices.extend(&m.indices);
        g.merged_indices.push(m.index());
        g.bbox = union_bbox(g.bbox, m.bbox);
        if let Surface::Cylinder { sweep, .. } = &m.surface {
            g.sweep_range = Some(match g.sweep_range {
                Some((lo, hi)) => (lo.min(*sweep), hi.max(*sweep)),
                None => (*sweep, *sweep),
            });
        }
    }
    for g in &mut groups {
        g.face_indices.sort_unstable();
        g.merged_indices.sort_unstable();
    }
    groups.sort_by(|a, b| {
        a.kind
            .cmp(&b.kind)
            .then_with(|| cmp_keys(&sort_key(&a.surface), &sort_key(&b.surface)))
            .then_with(|| a.merged_indices.first().cmp(&b.merged_indices.first()))
    });
    groups
}

fn index_list(v: &[u32]) -> String {
    let mut s = String::new();
    for (i, x) in v.iter().take(12).enumerate() {
        if i > 0 {
            s.push(' ');
        }
        s.push_str(&x.to_string());
    }
    if v.len() > 12 {
        s.push_str(" ...");
    }
    s
}

/// Text lines for the grouped faces, close to the concept's illustration:
/// planes first, then cylinders, then the other types.
pub fn render_text(groups: &[FaceGroup], indent: &str) -> String {
    let mut out = String::new();
    let sections: [(&str, &[SurfaceKind]); 3] = [
        ("planes (grouped)", &[SurfaceKind::Plane]),
        ("cylinders (grouped)", &[SurfaceKind::Cylinder]),
        (
            "other surfaces (grouped)",
            &[
                SurfaceKind::Cone,
                SurfaceKind::Sphere,
                SurfaceKind::Torus,
                SurfaceKind::Other,
            ],
        ),
    ];
    for (title, kinds) in sections {
        let list: Vec<&FaceGroup> = groups.iter().filter(|g| kinds.contains(&g.kind)).collect();
        if list.is_empty() {
            continue;
        }
        out.push_str(&format!("{indent}{title}\n"));
        for g in list {
            out.push_str(&format!("{indent}  {}\n", group_line(g)));
        }
    }
    out
}

/// One group as a text row.
pub fn group_line(g: &FaceGroup) -> String {
    let tail = format!(
        "x{}  {} mm2  faces {}",
        g.count,
        f3(g.total_area),
        index_list(&g.merged_indices)
    );
    let conv = |c: bool| if c { "concave" } else { "convex" };
    match &g.surface {
        Surface::Plane { .. } => {
            let n = g.normal.unwrap_or([0.0; 3]);
            let ang = g.angle.as_ref().map(PlaneAngle::text).unwrap_or_default();
            format!(
                "n {}  d {:>7}  {tail}  {ang}",
                v3(n),
                f3(g.d.unwrap_or(0.0))
            )
        }
        Surface::Cylinder {
            origin,
            axis,
            radius,
            concave,
            ..
        } => {
            let a = canon_axis(*axis);
            let p = line_position(*origin, *axis);
            let sweep = g
                .sweep_range
                .map(|(lo, hi)| {
                    if (hi - lo).to_degrees() < 0.5 {
                        format!("sweep {}deg", f3(hi.to_degrees()))
                    } else {
                        format!("sweep {}..{}deg", f3(lo.to_degrees()), f3(hi.to_degrees()))
                    }
                })
                .unwrap_or_default();
            format!(
                "R {:>6}  {}  axis {} through {}  {sweep}  {tail}",
                f3(*radius),
                conv(*concave),
                crate::fmt::v3c(a),
                crate::fmt::v3c(p),
            )
        }
        Surface::Cone {
            apex,
            axis,
            half_angle,
            concave,
        } => format!(
            "cone half-angle {}deg  {}  apex {} axis {}  {tail}",
            f3(half_angle.to_degrees()),
            conv(*concave),
            crate::fmt::v3c(*apex),
            crate::fmt::v3c(unit(*axis)),
        ),
        Surface::Sphere {
            center,
            radius,
            concave,
        } => format!(
            "sphere R {}  {}  centre {}  {tail}",
            f3(*radius),
            conv(*concave),
            crate::fmt::v3c(*center),
        ),
        Surface::Torus {
            center,
            axis,
            major,
            minor,
            concave,
        } => format!(
            "torus R {} r {}  {}  centre {} axis {}  {tail}",
            f3(*major),
            f3(*minor),
            conv(*concave),
            crate::fmt::v3c(*center),
            crate::fmt::v3c(canon_axis(*axis)),
        ),
        Surface::Other { kind } => format!("other kind {kind}  {tail}"),
    }
}

fn surface_json(g: &FaceGroup) -> Vec<(&'static str, Json)> {
    match &g.surface {
        Surface::Plane { .. } => {
            let mut v = vec![
                ("normal", Json::unit3(g.normal.unwrap_or([0.0; 3]))),
                ("d", Json::num(g.d.unwrap_or(0.0))),
            ];
            if let Some(a) = &g.angle {
                v.push((
                    "angle",
                    Json::obj(vec![
                        ("from", Json::str(a.from)),
                        ("degrees", Json::num(a.degrees)),
                        (
                            "about",
                            Json::opt(a.about.map(|c| Json::str(c.to_string()))),
                        ),
                    ]),
                ));
            }
            v
        }
        Surface::Cylinder {
            origin,
            axis,
            radius,
            concave,
            ..
        } => vec![
            ("radius", Json::num(*radius)),
            ("axis", Json::unit3(canon_axis(*axis))),
            ("through", Json::vec3(line_position(*origin, *axis))),
            ("concave", Json::Bool(*concave)),
            (
                "sweep_deg",
                Json::opt(g.sweep_range.map(|(lo, hi)| {
                    Json::Arr(vec![Json::num(lo.to_degrees()), Json::num(hi.to_degrees())])
                })),
            ),
        ],
        Surface::Cone {
            apex,
            axis,
            half_angle,
            concave,
        } => vec![
            ("apex", Json::vec3(*apex)),
            ("axis", Json::unit3(unit(*axis))),
            ("half_angle_deg", Json::num(half_angle.to_degrees())),
            ("concave", Json::Bool(*concave)),
        ],
        Surface::Sphere {
            center,
            radius,
            concave,
        } => vec![
            ("center", Json::vec3(*center)),
            ("radius", Json::num(*radius)),
            ("concave", Json::Bool(*concave)),
        ],
        Surface::Torus {
            center,
            axis,
            major,
            minor,
            concave,
        } => vec![
            ("center", Json::vec3(*center)),
            ("axis", Json::unit3(canon_axis(*axis))),
            ("major", Json::num(*major)),
            ("minor", Json::num(*minor)),
            ("concave", Json::Bool(*concave)),
        ],
        Surface::Other { kind } => vec![("surface_kind", Json::Int(i64::from(*kind)))],
    }
}

/// JSON array of groups (fixed key order, face indices included).
pub fn to_json(groups: &[FaceGroup]) -> Json {
    Json::Arr(
        groups
            .iter()
            .map(|g| {
                let mut pairs: Vec<(&str, Json)> = vec![
                    ("type", Json::str(g.kind.name())),
                    ("count", Json::int(g.count)),
                    ("area", Json::num(g.total_area)),
                ];
                pairs.extend(surface_json(g));
                pairs.push((
                    "bbox",
                    Json::Arr(vec![Json::vec3(g.bbox.0), Json::vec3(g.bbox.1)]),
                ));
                pairs.push((
                    "faces",
                    Json::Arr(
                        g.merged_indices
                            .iter()
                            .map(|i| Json::Int(i64::from(*i)))
                            .collect(),
                    ),
                ));
                pairs.push((
                    "face_indices",
                    Json::Arr(
                        g.face_indices
                            .iter()
                            .map(|i| Json::Int(i64::from(*i)))
                            .collect(),
                    ),
                ));
                Json::obj(pairs)
            })
            .collect(),
    )
}

/// Flat face row for `--faces`: one text line per merged face.
pub fn face_line(m: &MergedFace) -> String {
    let g = group_merged(std::slice::from_ref(m), DEFAULT_TOL);
    match g.first() {
        Some(g) => format!(
            "face {:>3}  {}  bbox {}..{}",
            m.index(),
            group_line(g),
            crate::fmt::v3c(m.bbox.0),
            crate::fmt::v3c(m.bbox.1)
        ),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;

    #[test]
    fn box_groups_and_merges_coplanar_split() {
        // Box 10x20x30 with its +z face split into two coplanar halves.
        let mut s = box_solid("b", [0.0; 3], [10.0, 20.0, 30.0]);
        let top = s.faces.iter().position(|f| f.index == 5).unwrap();
        let mut half = s.faces[top].clone();
        half.index = 6;
        half.area /= 2.0;
        s.faces[top].area /= 2.0;
        s.faces[top].neighbours.push(6);
        half.neighbours = vec![5];
        s.faces.push(half);
        let merged = merged_faces(&s, 1e-4);
        assert_eq!(merged.len(), 6);
        let top = merged.iter().find(|m| m.indices.contains(&5)).unwrap();
        assert_eq!(top.indices, vec![5, 6]);
        assert!((top.area - 200.0).abs() < 1e-9);
        let groups = group_faces(&s, 1e-4);
        assert_eq!(groups.len(), 6);
        assert!(
            groups
                .iter()
                .all(|g| g.count == 1 && g.kind == SurfaceKind::Plane)
        );
        // Without merging the split, an unsplit box has the same grouping.
        let plain = group_faces(&box_solid("b", [0.0; 3], [10.0, 20.0, 30.0]), 1e-4);
        assert_eq!(plain.len(), groups.len());
        for (a, b) in plain.iter().zip(&groups) {
            assert_eq!(a.normal, b.normal);
            assert!((a.total_area - b.total_area).abs() < 1e-9);
        }
    }

    #[test]
    fn same_plane_not_adjacent_is_not_merged() {
        let mut s = box_solid("b", [0.0; 3], [10.0, 10.0, 10.0]);
        // A second face on the +z plane that is not adjacent: stays separate
        // but groups with the first (count 2).
        let mut f = s.faces[5].clone();
        f.index = 9;
        f.neighbours.clear();
        s.faces.push(f);
        let groups = group_faces(&s, 1e-4);
        let top = groups.iter().find(|g| g.face_indices.contains(&5)).unwrap();
        assert_eq!(top.count, 2);
        assert_eq!(top.face_indices, vec![5, 9]);
    }

    #[test]
    fn cylinders_group_by_radius_axis_position_and_concavity() {
        let mut s = box_solid("c", [0.0; 3], [10.0, 10.0, 10.0]);
        s.faces.clear();
        let cyl = |i: u32, r: f64, at: [f64; 3], axis: [f64; 3], concave: bool| Face {
            index: i,
            surface: Surface::Cylinder {
                origin: at,
                axis,
                radius: r,
                sweep: 1.0,
                concave,
            },
            area: 1.0,
            centroid: at,
            bbox: (at, at),
            neighbours: vec![],
        };
        s.faces
            .push(cyl(0, 2.0, [1.0, 1.0, 0.0], [0.0, 0.0, 1.0], false));
        // Same line (origin shifted along the axis, axis flipped).
        s.faces
            .push(cyl(1, 2.00001, [1.0, 1.0, 5.0], [0.0, 0.0, -1.0], false));
        s.faces
            .push(cyl(2, 2.0, [1.0, 1.0, 0.0], [0.0, 0.0, 1.0], true));
        s.faces
            .push(cyl(3, 2.0, [4.0, 1.0, 0.0], [0.0, 0.0, 1.0], false));
        s.faces
            .push(cyl(4, 1.0, [1.0, 1.0, 0.0], [0.0, 0.0, 1.0], false));
        let g = group_faces(&s, 1e-4);
        assert_eq!(g.len(), 4);
        // Sorted by radius first: R1, then R2 variants.
        assert_eq!(g[0].face_indices, vec![4]);
        let two = g.iter().find(|x| x.count == 2).unwrap();
        assert_eq!(two.face_indices, vec![0, 1]);
    }

    #[test]
    fn order_is_independent_of_input_order() {
        let a = box_solid("b", [0.0; 3], [1.0, 2.0, 3.0]);
        let mut b = a.clone();
        b.faces.reverse();
        let ga = group_faces(&a, 1e-4);
        let gb = group_faces(&b, 1e-4);
        let ka: Vec<_> = ga.iter().map(|g| g.merged_indices.clone()).collect();
        let kb: Vec<_> = gb.iter().map(|g| g.merged_indices.clone()).collect();
        assert_eq!(ka, kb);
    }

    #[test]
    fn plane_angle_text() {
        let a = 8.226f64.to_radians();
        let n = [a.sin(), 0.0, a.cos()];
        let p = plane_angle(n);
        assert_eq!(p.from, "+z");
        assert_eq!(p.about, Some('y'));
        assert_eq!(p.text(), "8.226deg from +z about y");
        assert_eq!(plane_angle([0.0, -1.0, 0.0]).text(), "on -y");
        assert_eq!(plane_angle([0.0; 3]).from, "+x");
    }

    #[test]
    fn renders_text_and_json_stably() {
        let s = box_solid("b", [0.0; 3], [10.0, 20.0, 30.0]);
        let g = group_faces(&s, 1e-4);
        let t = render_text(&g, "  ");
        assert!(t.starts_with("  planes (grouped)\n"));
        assert!(t.contains("n ( 0.000,  0.000,  1.000)"));
        assert_eq!(t, render_text(&group_faces(&s, 1e-4), "  "));
        let j = to_json(&g).render();
        assert!(j.contains("\"type\": \"plane\""));
        assert!(!j.contains("-0.000"));
    }
}
