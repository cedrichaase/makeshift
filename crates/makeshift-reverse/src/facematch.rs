//! Face-by-face match of a reference and a model (concept section 3.5
//! "Faces"): after coplanar splits are merged ([`merged_faces`]), faces are
//! matched one to one by type and parameters ([`same_surface`]: plane normal
//! and offset; cylinder radius, axis direction and axis line; cone, sphere
//! and torus parameters), with an area check.
//!
//! Matching is greedy and deterministic: all candidate pairs with the same
//! surface are ranked by (area within 1e-3 relative first, centroid
//! distance, relative area delta, reference index, model index) and taken
//! in that order while both faces are free. A pair whose areas differ by
//! more than [`AREA_REL_TOL`] is still a match, flagged.
//!
//! Hints: for each unmatched model face, the best unmatched reference face of
//! the same type nearby whose only differing parameter is a radius (or, for
//! a plane, the offset; for a cone, the half-angle) gives one hint line,
//! "a radius 0.5mm smaller than the model's?". A hint is never a rewrite.

use crate::fmt::{Json, f3, v3c};
use crate::group::{line_position, merged_faces, plane_nd, same_surface};
use crate::types::{Solid, Surface, SurfaceKind, Vec3};
use crate::vec::{canon_axis, dist, dot, max_diff, norm, scale, sub, unit};

/// Relative area difference above which a matched pair is flagged.
pub const AREA_REL_TOL: f64 = 1e-3;

/// A merged face.
#[derive(Debug, Clone, PartialEq)]
pub struct FaceInfo {
    /// Representative (lowest) face index.
    pub index: u32,
    /// All original face indices merged into it.
    pub indices: Vec<u32>,
    pub surface: Surface,
    pub area: f64,
    pub centroid: Vec3,
    pub bbox: (Vec3, Vec3),
}

#[derive(Debug, Clone, PartialEq)]
pub struct FacePair {
    pub reference: FaceInfo,
    pub model: FaceInfo,
    /// Model area minus reference area, mm².
    pub area_delta: f64,
    /// The areas agree within [`AREA_REL_TOL`].
    pub area_ok: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FaceHint {
    pub model_face: u32,
    pub ref_face: u32,
    /// `"radius"`, `"offset"`, `"half-angle"`, `"major radius"`, `"minor
    /// radius"`.
    pub param: &'static str,
    pub reference_value: f64,
    pub model_value: f64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FaceMatch {
    pub tol: f64,
    /// Merged face counts.
    pub reference_faces: usize,
    pub model_faces: usize,
    /// In reference index order.
    pub pairs: Vec<FacePair>,
    /// In index order.
    pub unmatched_reference: Vec<FaceInfo>,
    pub unmatched_model: Vec<FaceInfo>,
    /// In model index order.
    pub hints: Vec<FaceHint>,
}

fn infos(s: &Solid, tol: f64) -> Vec<FaceInfo> {
    let mut v: Vec<FaceInfo> = merged_faces(s, tol)
        .into_iter()
        .map(|m| FaceInfo {
            index: m.index(),
            indices: m.indices.clone(),
            surface: m.surface,
            area: m.area,
            centroid: m.centroid,
            bbox: m.bbox,
        })
        .collect();
    v.sort_by_key(|f| f.index);
    v
}

fn rel_delta(a: f64, b: f64) -> f64 {
    let m = a.abs().max(b.abs());
    if m > 0.0 && m.is_finite() {
        (b - a).abs() / m
    } else if a == b {
        0.0
    } else {
        f64::INFINITY
    }
}

/// Match the faces of `reference` and `model` (parameter tolerance `tol`,
/// mm and unit-vector components, as [`same_surface`]).
pub fn match_faces(reference: &Solid, model: &Solid, tol: f64) -> FaceMatch {
    let refs = infos(reference, tol);
    let mods = infos(model, tol);
    // (area mismatch, centroid distance, relative area delta, i, j)
    let mut cands: Vec<(bool, f64, f64, usize, usize)> = Vec::new();
    for (i, r) in refs.iter().enumerate() {
        for (j, m) in mods.iter().enumerate() {
            if same_surface(&r.surface, &m.surface, tol) {
                let rd = rel_delta(r.area, m.area);
                cands.push((
                    !(rd <= AREA_REL_TOL),
                    dist(r.centroid, m.centroid),
                    rd,
                    i,
                    j,
                ));
            }
        }
    }
    cands.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(a.1.total_cmp(&b.1))
            .then(a.2.total_cmp(&b.2))
            .then(a.3.cmp(&b.3))
            .then(a.4.cmp(&b.4))
    });
    let mut ref_used = vec![false; refs.len()];
    let mut mod_used = vec![false; mods.len()];
    let mut pairs = Vec::new();
    for (mismatch, _, _, i, j) in cands {
        if ref_used[i] || mod_used[j] {
            continue;
        }
        ref_used[i] = true;
        mod_used[j] = true;
        pairs.push(FacePair {
            reference: refs[i].clone(),
            model: mods[j].clone(),
            area_delta: mods[j].area - refs[i].area,
            area_ok: !mismatch,
        });
    }
    pairs.sort_by_key(|p| (p.reference.index, p.model.index));
    let unmatched_reference: Vec<FaceInfo> = refs
        .iter()
        .zip(&ref_used)
        .filter(|(_, u)| !**u)
        .map(|(f, _)| f.clone())
        .collect();
    let unmatched_model: Vec<FaceInfo> = mods
        .iter()
        .zip(&mod_used)
        .filter(|(_, u)| !**u)
        .map(|(f, _)| f.clone())
        .collect();
    let mut hints = Vec::new();
    for m in &unmatched_model {
        let mut best: Option<(f64, f64, u32, Diff)> = None;
        for r in &unmatched_reference {
            let Some(d) = param_diff(&r.surface, &m.surface, tol) else {
                continue;
            };
            let reach = 2.0 * d.delta().abs() + tol;
            if !boxes_touch(r.bbox, m.bbox, reach) {
                continue;
            }
            let key = (d.delta().abs(), dist(r.centroid, m.centroid), r.index);
            let better = match &best {
                None => true,
                Some((a, b, c, _)) => key
                    .0
                    .total_cmp(a)
                    .then(key.1.total_cmp(b))
                    .then(key.2.cmp(c))
                    .is_lt(),
            };
            if better {
                best = Some((key.0, key.1, key.2, d));
            }
        }
        if let Some((_, _, rf, d)) = best {
            hints.push(FaceHint {
                model_face: m.index,
                ref_face: rf,
                param: d.param,
                reference_value: d.reference,
                model_value: d.model,
                text: d.text(rf),
            });
        }
    }
    FaceMatch {
        tol,
        reference_faces: refs.len(),
        model_faces: mods.len(),
        pairs,
        unmatched_reference,
        unmatched_model,
        hints,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Diff {
    param: &'static str,
    reference: f64,
    model: f64,
    /// Displayed in degrees.
    angle: bool,
}

impl Diff {
    fn delta(&self) -> f64 {
        self.reference - self.model
    }

    fn text(&self, ref_face: u32) -> String {
        let d = self.delta();
        let (unit, conv) = if self.angle {
            ("deg", 180.0 / std::f64::consts::PI)
        } else {
            ("mm", 1.0)
        };
        if self.param == "offset" {
            return format!(
                "reference face {ref_face} is the same plane offset by {}{unit} along its normal?",
                signed(d * conv)
            );
        }
        format!(
            "reference face {ref_face} has a {} {}{unit} {} than the model's ({} vs {})?",
            self.param,
            f3(d.abs() * conv),
            if d < 0.0 { "smaller" } else { "larger" },
            f3(self.reference * conv),
            f3(self.model * conv)
        )
    }
}

fn signed(v: f64) -> String {
    let s = f3(v);
    if s.starts_with('-') || s == "0.000" {
        s
    } else {
        format!("+{s}")
    }
}

/// Distance between two parallel lines through `a` and `b` along `axis`.
fn line_gap(a: Vec3, b: Vec3, axis: Vec3) -> f64 {
    let u = unit(axis);
    let d = sub(a, b);
    norm(sub(d, scale(u, dot(d, u))))
}

/// The one differing parameter of two surfaces of one type, if that is the
/// only difference (a radius change may move a fillet's axis by up to twice
/// the change).
fn param_diff(r: &Surface, m: &Surface, tol: f64) -> Option<Diff> {
    let diff = |param, reference: f64, model: f64, angle| {
        ((reference - model).abs() > tol).then_some(Diff {
            param,
            reference,
            model,
            angle,
        })
    };
    match (r, m) {
        (
            Surface::Plane {
                origin: or,
                normal: nr,
            },
            Surface::Plane {
                origin: om,
                normal: nm,
            },
        ) => {
            let (nr, dr) = plane_nd(*or, *nr);
            let (nm, dm) = plane_nd(*om, *nm);
            if max_diff(nr, nm) > tol {
                return None;
            }
            diff("offset", dr, dm, false)
        }
        (
            Surface::Cylinder {
                origin: or,
                axis: ar,
                radius: rr,
                concave: cr,
                ..
            },
            Surface::Cylinder {
                origin: om,
                axis: am,
                radius: rm,
                concave: cm,
                ..
            },
        ) => {
            if cr != cm || max_diff(canon_axis(*ar), canon_axis(*am)) > tol {
                return None;
            }
            let d = diff("radius", *rr, *rm, false)?;
            let gap = line_gap(line_position(*or, *ar), line_position(*om, *am), *ar);
            (gap <= 2.0 * d.delta().abs() + tol).then_some(d)
        }
        (
            Surface::Sphere {
                center: cr,
                radius: rr,
                concave: xr,
            },
            Surface::Sphere {
                center: cm,
                radius: rm,
                concave: xm,
            },
        ) => {
            if xr != xm {
                return None;
            }
            let d = diff("radius", *rr, *rm, false)?;
            (dist(*cr, *cm) <= 2.0 * d.delta().abs() + tol).then_some(d)
        }
        (
            Surface::Torus {
                center: cr,
                axis: ar,
                major: mr,
                minor: nr,
                concave: xr,
            },
            Surface::Torus {
                center: cm,
                axis: am,
                major: mm,
                minor: nm,
                concave: xm,
            },
        ) => {
            if xr != xm
                || max_diff(canon_axis(*ar), canon_axis(*am)) > tol
                || max_diff(*cr, *cm) > tol
            {
                return None;
            }
            match ((mr - mm).abs() > tol, (nr - nm).abs() > tol) {
                (false, true) => diff("minor radius", *nr, *nm, false),
                (true, false) => diff("major radius", *mr, *mm, false),
                _ => None,
            }
        }
        (
            Surface::Cone {
                apex: pr,
                axis: ar,
                half_angle: hr,
                concave: xr,
            },
            Surface::Cone {
                apex: pm,
                axis: am,
                half_angle: hm,
                concave: xm,
            },
        ) => {
            if xr != xm || max_diff(unit(*ar), unit(*am)) > tol || max_diff(*pr, *pm) > tol {
                return None;
            }
            diff("half-angle", *hr, *hm, true)
        }
        _ => None,
    }
}

fn boxes_touch(a: (Vec3, Vec3), b: (Vec3, Vec3), reach: f64) -> bool {
    (0..3).all(|k| a.0[k] <= b.1[k] + reach && b.0[k] <= a.1[k] + reach)
}

/// A surface in one line: `plane n (0.000000, 0.000000, 1.000000) d 5.000`,
/// `cylinder R 0.500 convex axis (..) through (..)`, ...
pub fn surface_desc(s: &Surface) -> String {
    let conv = |c: bool| if c { "concave" } else { "convex" };
    let u3 = |v: Vec3| {
        format!(
            "({}, {}, {})",
            crate::fmt::f6(v[0]),
            crate::fmt::f6(v[1]),
            crate::fmt::f6(v[2])
        )
    };
    match s {
        Surface::Plane { origin, normal } => {
            let (n, d) = plane_nd(*origin, *normal);
            format!("plane n {} d {}", u3(n), f3(d))
        }
        Surface::Cylinder {
            origin,
            axis,
            radius,
            concave,
            ..
        } => format!(
            "cylinder R {} {} axis {} through {}",
            f3(*radius),
            conv(*concave),
            u3(canon_axis(*axis)),
            v3c(line_position(*origin, *axis))
        ),
        Surface::Cone {
            apex,
            axis,
            half_angle,
            concave,
        } => format!(
            "cone half-angle {}deg {} apex {} axis {}",
            f3(half_angle.to_degrees()),
            conv(*concave),
            v3c(*apex),
            u3(unit(*axis))
        ),
        Surface::Sphere {
            center,
            radius,
            concave,
        } => format!(
            "sphere R {} {} centre {}",
            f3(*radius),
            conv(*concave),
            v3c(*center)
        ),
        Surface::Torus {
            center,
            axis,
            major,
            minor,
            concave,
        } => format!(
            "torus R {} r {} {} centre {} axis {}",
            f3(*major),
            f3(*minor),
            conv(*concave),
            v3c(*center),
            u3(canon_axis(*axis))
        ),
        Surface::Other { kind } => format!("other kind {kind}"),
    }
}

fn kind_of(s: &Surface) -> SurfaceKind {
    s.kind()
}

fn face_json(f: &FaceInfo) -> Json {
    Json::obj(vec![
        ("face", Json::int(f.index as usize)),
        (
            "faces",
            Json::Arr(f.indices.iter().map(|i| Json::int(*i as usize)).collect()),
        ),
        ("type", Json::str(kind_of(&f.surface).name())),
        ("area", Json::num(f.area)),
        ("surface", Json::str(surface_desc(&f.surface))),
    ])
}

impl FaceMatch {
    /// The hint for a model face (any of a merged face's indices).
    pub fn hint_for_model_face(&self, face: u32) -> Option<&FaceHint> {
        let rep = self
            .unmatched_model
            .iter()
            .find(|f| f.indices.contains(&face))?
            .index;
        self.hints.iter().find(|h| h.model_face == rep)
    }

    /// Pairs whose areas differ by more than [`AREA_REL_TOL`].
    pub fn area_mismatches(&self) -> usize {
        self.pairs.iter().filter(|p| !p.area_ok).count()
    }

    pub fn render_text(&self) -> String {
        let mut out = format!(
            "faces  reference {}  model {}  matched {} ({} with area off by more than {} %)\n",
            self.reference_faces,
            self.model_faces,
            self.pairs.len(),
            self.area_mismatches(),
            AREA_REL_TOL * 100.0
        );
        if !self.pairs.is_empty() {
            out.push_str("  matched:\n");
            for p in &self.pairs {
                out.push_str(&format!(
                    "    ref {:>3} = model {:>3}  {}  area {} vs {} ({}){}\n",
                    p.reference.index,
                    p.model.index,
                    surface_desc(&p.reference.surface),
                    f3(p.reference.area),
                    f3(p.model.area),
                    signed(p.area_delta),
                    if p.area_ok { "" } else { "  AREA" }
                ));
            }
        }
        for (title, list) in [
            ("unmatched reference", &self.unmatched_reference),
            ("unmatched model", &self.unmatched_model),
        ] {
            if list.is_empty() {
                continue;
            }
            out.push_str(&format!("  {title} ({}):\n", list.len()));
            for f in list {
                out.push_str(&format!(
                    "    face {:>3}  {}  area {}\n",
                    f.index,
                    surface_desc(&f.surface),
                    f3(f.area)
                ));
            }
        }
        if !self.hints.is_empty() {
            out.push_str("  hints:\n");
            for h in &self.hints {
                out.push_str(&format!("    model face {}: {}\n", h.model_face, h.text));
            }
        }
        out
    }

    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("tol", Json::Num(self.tol, 6)),
            ("reference_faces", Json::int(self.reference_faces)),
            ("model_faces", Json::int(self.model_faces)),
            (
                "pairs",
                Json::Arr(
                    self.pairs
                        .iter()
                        .map(|p| {
                            Json::obj(vec![
                                ("reference", Json::int(p.reference.index as usize)),
                                ("model", Json::int(p.model.index as usize)),
                                ("type", Json::str(kind_of(&p.reference.surface).name())),
                                ("reference_area", Json::num(p.reference.area)),
                                ("model_area", Json::num(p.model.area)),
                                ("area_delta", Json::num(p.area_delta)),
                                ("area_ok", Json::Bool(p.area_ok)),
                                ("surface", Json::str(surface_desc(&p.reference.surface))),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "unmatched_reference",
                Json::Arr(self.unmatched_reference.iter().map(face_json).collect()),
            ),
            (
                "unmatched_model",
                Json::Arr(self.unmatched_model.iter().map(face_json).collect()),
            ),
            (
                "hints",
                Json::Arr(
                    self.hints
                        .iter()
                        .map(|h| {
                            let k = if h.param == "half-angle" {
                                180.0 / std::f64::consts::PI
                            } else {
                                1.0
                            };
                            Json::obj(vec![
                                ("model_face", Json::int(h.model_face as usize)),
                                ("ref_face", Json::int(h.ref_face as usize)),
                                ("param", Json::str(h.param)),
                                ("reference_value", Json::num(h.reference_value * k)),
                                ("model_value", Json::num(h.model_value * k)),
                                ("text", Json::str(h.text.clone())),
                            ])
                        })
                        .collect(),
                ),
            ),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::box_solid;
    use crate::types::Face;

    fn fillet(index: u32, radius: f64, through: Vec3) -> Face {
        // A quarter-round fillet along z.
        Face {
            index,
            surface: Surface::Cylinder {
                origin: through,
                axis: [0.0, 0.0, 1.0],
                radius,
                sweep: std::f64::consts::FRAC_PI_2,
                concave: false,
            },
            area: radius * std::f64::consts::FRAC_PI_2 * 10.0,
            centroid: [through[0] + radius * 0.6, through[1] + radius * 0.6, 5.0],
            bbox: (
                [through[0], through[1], 0.0],
                [through[0] + radius, through[1] + radius, 10.0],
            ),
            neighbours: vec![],
        }
    }

    #[test]
    fn identical_boxes_match_fully() {
        let a = box_solid("a", [0.0; 3], [10.0, 20.0, 30.0]);
        let m = match_faces(&a, &a, 1e-4);
        assert_eq!(m.pairs.len(), 6);
        assert!(m.unmatched_model.is_empty() && m.unmatched_reference.is_empty());
        assert!(
            m.pairs
                .iter()
                .all(|p| p.area_ok && p.reference.index == p.model.index)
        );
    }

    #[test]
    fn moved_face_and_radius_hints() {
        let mut r = box_solid("r", [0.0; 3], [10.0, 10.0, 10.0]);
        let mut m = box_solid("m", [0.0; 3], [10.5, 10.0, 10.0]);
        r.faces.push(fillet(6, 0.5, [9.5, 9.5, 0.0]));
        m.faces.push(fillet(6, 1.0, [9.0, 9.0, 0.0]));
        let fm = match_faces(&r, &m, 1e-4);
        // -x, -y, +y... planes: +x moved (unmatched), the y/z faces match
        // with area deltas.
        let unm: Vec<u32> = fm.unmatched_model.iter().map(|f| f.index).collect();
        assert_eq!(unm, vec![1, 6]);
        assert_eq!(fm.pairs.len(), 5);
        assert_eq!(fm.area_mismatches(), 4);
        let h = fm.hint_for_model_face(6).unwrap();
        assert_eq!(h.param, "radius");
        assert_eq!(h.ref_face, 6);
        assert_eq!(
            h.text,
            "reference face 6 has a radius 0.500mm smaller than the model's (0.500 vs 1.000)?"
        );
        let h = fm.hint_for_model_face(1).unwrap();
        assert_eq!(h.param, "offset");
        assert_eq!(
            h.text,
            "reference face 1 is the same plane offset by -0.500mm along its normal?"
        );
        let t = fm.render_text();
        assert!(t.contains("  hints:\n    model face 1: "), "{t}");
        assert_eq!(
            fm.to_json().render(),
            match_faces(&r, &m, 1e-4).to_json().render()
        );
    }

    #[test]
    fn coplanar_split_merges_before_matching() {
        let r = box_solid("r", [0.0; 3], [10.0, 10.0, 10.0]);
        let mut m = r.clone();
        let top = m.faces.iter().position(|f| f.index == 5).unwrap();
        let mut half = m.faces[top].clone();
        half.index = 6;
        half.area /= 2.0;
        m.faces[top].area /= 2.0;
        m.faces[top].neighbours.push(6);
        half.neighbours = vec![5];
        m.faces.push(half);
        let fm = match_faces(&r, &m, 1e-4);
        assert_eq!(fm.pairs.len(), 6);
        assert_eq!(fm.area_mismatches(), 0);
        let top = fm.pairs.iter().find(|p| p.reference.index == 5).unwrap();
        assert_eq!(top.model.indices, vec![5, 6]);
    }
}
