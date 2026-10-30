//! Decoding measured values (concept section 3.11, T10): every measured
//! quantity of one or more solids, already in the chosen frame, classified as
//! round, derived, relation, noise or unround.
//!
//! Quantities, per solid, in this order (so "earlier" is well defined and
//! primitive sizes come before positions):
//! 1. radii of cylinders, spheres and tori (minor, and major radii);
//! 2. distances between parallel planes with opposed normals whose faces
//!    overlap when projected on the planes: for each plane the nearest such
//!    plane behind it (a thickness, "width") and in front of it (a gap);
//! 3. offsets of axis-aligned planes;
//! 4. positions of axis-aligned cylinder, cone and torus axes (the two
//!    coordinates of the axis line in the plane normal to it);
//! 5. angles of tilted plane normals from the nearest frame axis.
//!
//! Classification, first rule that applies (tolerances in [`ROUND_TOL`] and
//! friends):
//! 1. **round** at the coarse step (0.5 mm, 1 deg);
//! 2. **relation**: (plane offsets, axis positions) the negative of an
//!    earlier one on the same axis, so symmetric about that frame plane; or
//!    equal in magnitude to an earlier value. Equal to an earlier *derived*
//!    value, it is derived the same way (so a plane at x = -10.75 reads as
//!    6.75 + 4 when the width 10.75 did);
//! 3. **noise**: not round at any step, and another value lies within
//!    (1e-3, 0.01] mm of it (one of the two was probably meant equal);
//! 4. **derived**: `a + b`, `a - b` of two earlier values of the same solid
//!    (lengths, as magnitudes; noise values are not operands), or for an
//!    angle `atan(a / b)` of two earlier round lengths. Depth 1, operands
//!    capped at [`MAX_OPERANDS`] per solid. Values round only at a fine step
//!    (0.1, 0.05 mm or 0.5, 0.1 deg) are tried here too, so a cap at
//!    x = 10.75 reads as 6.75 + 4 rather than as a bare round number;
//! 5. **round** at a fine step;
//! 6. **unround**: kept as a literal and marked measured.
//!
//! Derivations are hints, never applied.

use std::collections::BTreeMap;

use crate::fmt::{Json, f3};
use crate::group::{plane_angle, same_surface};
use crate::types::{Face, Solid, Surface};
use crate::vec::{canon_axis, cross, dot, norm, unit};

/// A value is round when within this of a multiple of a step, mm.
pub const ROUND_TOL: f64 = 1e-3;
/// Angle roundness tolerance, degrees.
pub const ANGLE_ROUND_TOL: f64 = 1e-3;
/// Derivations must reproduce the value within this (mm, or degrees).
pub const DERIVED_TOL: f64 = 1e-3;
/// Two values within this are equal, mm or degrees.
pub const EQUAL_TOL: f64 = 1e-3;
/// Two lengths that differ by more than [`EQUAL_TOL`] and at most this are
/// noise.
pub const NOISE_MAX: f64 = 0.01;
/// Length steps, coarsest first, mm.
pub const LENGTH_STEPS: [f64; 3] = [0.5, 0.1, 0.05];
/// Angle steps, coarsest first, degrees.
pub const ANGLE_STEPS: [f64; 3] = [1.0, 0.5, 0.1];
/// At most this many operands per solid enter the derived search.
pub const MAX_OPERANDS: usize = 200;
/// Distinct planes per solid beyond which plane pairs are skipped.
pub const MAX_PLANES: usize = 2000;
/// Values closer than this are the same quantity (deduplication).
const SAME: f64 = 1e-6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Unit {
    Mm,
    Deg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum QuantityKind {
    Radius,
    /// Distance between two parallel planes with opposed normals.
    Distance,
    /// Offset of an axis-aligned plane along its axis.
    PlaneOffset,
    /// One coordinate of an axis-aligned axis line.
    AxisPosition,
    /// Angle of a tilted plane normal from the nearest frame axis.
    Angle,
}

impl QuantityKind {
    pub fn name(self) -> &'static str {
        match self {
            QuantityKind::Radius => "radius",
            QuantityKind::Distance => "distance",
            QuantityKind::PlaneOffset => "plane offset",
            QuantityKind::AxisPosition => "axis position",
            QuantityKind::Angle => "angle",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Add,
    Sub,
    /// `atan(a / b)`, degrees.
    Atan,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Class {
    /// Within tolerance of `value`, a multiple of `step`.
    Round {
        value: f64,
        step: f64,
    },
    /// `op(a, b)` of the values with these ids.
    Derived {
        op: Op,
        a: usize,
        b: usize,
    },
    /// Equal to the value with this id.
    Equal {
        other: usize,
    },
    /// The negative of the value with this id: symmetric about the frame
    /// plane `axis = 0`.
    Symmetric {
        other: usize,
        axis: char,
    },
    /// Within 0.01 mm of the value with this id, but not equal.
    Noise {
        other: usize,
    },
    Unround,
}

impl Class {
    /// `round`, `derived`, `relation`, `noise` or `unround`.
    pub fn name(&self) -> &'static str {
        match self {
            Class::Round { .. } => "round",
            Class::Derived { .. } => "derived",
            Class::Equal { .. } | Class::Symmetric { .. } => "relation",
            Class::Noise { .. } => "noise",
            Class::Unround => "unround",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Quantity {
    /// 1-based, in output order.
    pub id: usize,
    /// Index into the `solids` slice.
    pub solid: usize,
    pub kind: QuantityKind,
    pub unit: Unit,
    /// Frame axis of a plane offset, distance, axis position, or the axis an
    /// angle is about.
    pub axis: Option<char>,
    pub value: f64,
    /// Faces it was measured on, ascending.
    pub faces: Vec<u32>,
    /// What it is, e.g. `plane x = 6.750 (solid 1 faces 12)`.
    pub what: String,
    pub class: Class,
    /// Why, e.g. `6.750 + 4.000 (#1 + #3)`.
    pub explanation: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Decode {
    pub quantities: Vec<Quantity>,
}

const AXES: [char; 3] = ['x', 'y', 'z'];

fn axis_index(v: [f64; 3]) -> Option<usize> {
    let u = unit(v);
    (0..3).find(|&i| u[i].abs() > 1.0 - 1e-9)
}

fn faces_text(faces: &[u32]) -> String {
    let list: Vec<String> = faces.iter().map(u32::to_string).collect();
    let word = if faces.len() == 1 { "face" } else { "faces" };
    format!("{word} {}", list.join(", "))
}

fn deg(v: f64) -> String {
    format!("{}deg", f3(v))
}

fn val_text(v: f64, unit: Unit) -> String {
    match unit {
        Unit::Mm => f3(v),
        Unit::Deg => deg(v),
    }
}

/// Raw quantity before ids and classes.
struct Raw {
    kind: QuantityKind,
    unit: Unit,
    axis: Option<char>,
    value: f64,
    faces: Vec<u32>,
    /// Text without the faces, e.g. `plane x = 6.750`.
    what: String,
}

/// Add `faces` to an existing raw with the same key or push a new one.
fn merge_or_push(list: &mut Vec<Raw>, r: Raw, same: impl Fn(&Raw) -> bool) {
    if let Some(e) = list.iter_mut().find(|e| same(e)) {
        e.faces.extend(r.faces);
        e.faces.sort_unstable();
        e.faces.dedup();
    } else {
        list.push(r);
    }
}

fn finite3(v: [f64; 3]) -> bool {
    v.iter().all(|c| c.is_finite())
}

/// Bounding boxes of two faces overlap when projected on the plane with
/// normal `n` (conservative: boxes, not faces).
fn overlap_on_plane(a: &Face, b: &Face, n: [f64; 3]) -> bool {
    let helper = if n[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let u = unit(cross(n, helper));
    let v = cross(n, u);
    let range = |bx: ([f64; 3], [f64; 3]), dir: [f64; 3]| {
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
        let (a0, a1) = range(a.bbox, dir);
        let (b0, b1) = range(b.bbox, dir);
        a0 < b1 - 1e-9 && b0 < a1 - 1e-9
    })
}

fn collect(solid: &Solid) -> Vec<Raw> {
    let mut radii: Vec<(Surface, Raw)> = Vec::new();
    for f in &solid.faces {
        let (r, what) = match &f.surface {
            Surface::Cylinder {
                radius, concave, ..
            } => (
                *radius,
                format!("R {} {} cylinder", f3(*radius), cc(*concave)),
            ),
            Surface::Sphere {
                radius, concave, ..
            } => (
                *radius,
                format!("R {} {} sphere", f3(*radius), cc(*concave)),
            ),
            Surface::Torus { minor, concave, .. } => (
                *minor,
                format!("R {} {} torus (minor)", f3(*minor), cc(*concave)),
            ),
            _ => continue,
        };
        if !r.is_finite() || r <= 0.0 {
            continue;
        }
        let raw = Raw {
            kind: QuantityKind::Radius,
            unit: Unit::Mm,
            axis: None,
            value: r,
            faces: vec![f.index],
            what,
        };
        if let Some(e) = radii
            .iter_mut()
            .find(|(s, _)| same_surface(s, &f.surface, 1e-4))
        {
            e.1.faces.push(f.index);
            e.1.faces.sort_unstable();
            e.1.faces.dedup();
        } else {
            radii.push((f.surface.clone(), raw));
        }
    }
    // Torus major radii as their own quantities.
    let mut majors: Vec<Raw> = Vec::new();
    for f in &solid.faces {
        if let Surface::Torus {
            major,
            center,
            axis,
            ..
        } = &f.surface
            && major.is_finite()
            && *major > 0.0
            && finite3(*center)
            && finite3(*axis)
        {
            let raw = Raw {
                kind: QuantityKind::Radius,
                unit: Unit::Mm,
                axis: None,
                value: *major,
                faces: vec![f.index],
                what: format!("R {} torus (major)", f3(*major)),
            };
            merge_or_push(&mut majors, raw, |e| (e.value - major).abs() < SAME);
        }
    }

    // Planes: normal, offset, face.
    struct Pl<'a> {
        n: [f64; 3],
        d: f64,
        face: &'a Face,
    }
    let mut planes: Vec<Pl> = Vec::new();
    for f in &solid.faces {
        if let Surface::Plane { origin, normal } = &f.surface {
            let n = unit(*normal);
            if norm(n) < 0.5 || !finite3(*origin) {
                continue;
            }
            planes.push(Pl {
                n,
                d: dot(n, *origin),
                face: f,
            });
        }
    }

    // Distances between opposed parallel planes: for each plane, the nearest
    // overlapping opposed plane behind it (a thickness) and in front of it
    // (a gap), so the count stays linear in the planes.
    let mut dists: BTreeMap<[i64; 5], Raw> = BTreeMap::new();
    if planes.len() <= MAX_PLANES {
        for p in &planes {
            // (distance, index) of the nearest behind and in front.
            let mut near: [Option<(f64, usize)>; 2] = [None, None];
            for (qi, q) in planes.iter().enumerate() {
                if dot(p.n, q.n) > -1.0 + 1e-9 {
                    continue;
                }
                // Along p's normal, q sits at -q.d.
                let dq = -q.d;
                let dist = (p.d - dq).abs();
                if !(dist >= 1e-6) || !overlap_on_plane(p.face, q.face, p.n) {
                    continue;
                }
                let side = usize::from(dq > p.d);
                if near[side].is_none_or(|(d, _)| dist < d - 1e-12) {
                    near[side] = Some((dist, qi));
                }
            }
            for (side, found) in near.iter().enumerate() {
                let Some((dist, qi)) = *found else { continue };
                let q = &planes[qi];
                let thickness = side == 0;
                let cn = canon_axis(p.n);
                let sg = dot(cn, p.n).signum();
                let (lo, hi) = {
                    let (x, y) = (p.d * sg, -q.d * sg);
                    if x <= y { (x, y) } else { (y, x) }
                };
                let key = [
                    (cn[0] * 1e6).round() as i64,
                    (cn[1] * 1e6).round() as i64,
                    (cn[2] * 1e6).round() as i64,
                    (lo * 1e6).round() as i64,
                    (hi * 1e6).round() as i64,
                ];
                let axis = axis_index(cn).map(|k| AXES[k]);
                let word = if thickness { "width" } else { "gap" };
                let what = match axis {
                    Some(a) => format!(
                        "{word} along {a} between {a} = {} and {a} = {}",
                        f3(lo),
                        f3(hi)
                    ),
                    None => format!(
                        "{word} along ({}, {}, {}) between {} and {}",
                        crate::fmt::f6(cn[0]),
                        crate::fmt::f6(cn[1]),
                        crate::fmt::f6(cn[2]),
                        f3(lo),
                        f3(hi)
                    ),
                };
                let e = dists.entry(key).or_insert_with(|| Raw {
                    kind: QuantityKind::Distance,
                    unit: Unit::Mm,
                    axis,
                    value: dist,
                    faces: Vec::new(),
                    what,
                });
                e.faces.extend([p.face.index, q.face.index]);
                e.faces.sort_unstable();
                e.faces.dedup();
            }
        }
    }

    // Offsets of axis-aligned planes.
    let mut offsets: Vec<Raw> = Vec::new();
    for p in &planes {
        let Some(k) = axis_index(p.n) else { continue };
        let c = p.d * p.n[k].signum();
        let a = AXES[k];
        merge_or_push(
            &mut offsets,
            Raw {
                kind: QuantityKind::PlaneOffset,
                unit: Unit::Mm,
                axis: Some(a),
                value: c,
                faces: vec![p.face.index],
                what: format!("plane {a} = {}", f3(c)),
            },
            |e| e.axis == Some(a) && (e.value - c).abs() < SAME,
        );
    }

    // Axis positions of axis-aligned axes.
    let mut positions: Vec<Raw> = Vec::new();
    for f in &solid.faces {
        let (o, ax, what) = match &f.surface {
            Surface::Cylinder {
                origin,
                axis,
                radius,
                ..
            } => (*origin, *axis, format!("R {} cylinder", f3(*radius))),
            Surface::Cone { apex, axis, .. } => (*apex, *axis, "cone".to_string()),
            Surface::Torus { center, axis, .. } => (*center, *axis, "torus".to_string()),
            _ => continue,
        };
        if !finite3(o) {
            continue;
        }
        let Some(k) = axis_index(ax) else { continue };
        for j in 0..3 {
            if j == k {
                continue;
            }
            let a = AXES[j];
            let c = o[j];
            merge_or_push(
                &mut positions,
                Raw {
                    kind: QuantityKind::AxisPosition,
                    unit: Unit::Mm,
                    axis: Some(a),
                    value: c,
                    faces: vec![f.index],
                    what: format!("{} axis along {}: {a} = {}", what, AXES[k], f3(c)),
                },
                |e| e.axis == Some(a) && (e.value - c).abs() < SAME && e.what.starts_with(&what),
            );
        }
    }

    // Angles of tilted plane normals.
    let mut angles: Vec<Raw> = Vec::new();
    for p in &planes {
        let pa = plane_angle(p.n);
        if pa.degrees < 0.0005 || !pa.degrees.is_finite() {
            continue;
        }
        let from = &pa.from[1..];
        let what = match pa.about {
            Some(a) => format!("plane normal {} from {from} about {a}", deg(pa.degrees)),
            None => format!("plane normal {} from {from}", deg(pa.degrees)),
        };
        let v = pa.degrees;
        let about = pa.about;
        merge_or_push(
            &mut angles,
            Raw {
                kind: QuantityKind::Angle,
                unit: Unit::Deg,
                axis: about,
                value: v,
                faces: vec![p.face.index],
                what: what.clone(),
            },
            |e| e.axis == about && (e.value - v).abs() < SAME && e.what == what,
        );
    }

    let sort = |list: &mut Vec<Raw>| {
        list.sort_by(|a, b| {
            a.axis
                .cmp(&b.axis)
                .then(a.value.total_cmp(&b.value))
                .then(a.faces.cmp(&b.faces))
        })
    };
    let mut radii: Vec<Raw> = radii.into_iter().map(|(_, r)| r).chain(majors).collect();
    radii.sort_by(|a, b| a.value.total_cmp(&b.value).then(a.faces.cmp(&b.faces)));
    let mut dists: Vec<Raw> = dists.into_values().collect();
    sort(&mut dists);
    sort(&mut offsets);
    sort(&mut positions);
    sort(&mut angles);
    let mut out = radii;
    out.extend(dists);
    out.extend(offsets);
    out.extend(positions);
    out.extend(angles);
    out
}

fn cc(concave: bool) -> &'static str {
    if concave { "concave" } else { "convex" }
}

/// The coarsest step (from `steps`) that `v` is within `tol` of a multiple
/// of, with that multiple.
pub fn round_step(v: f64, steps: &[f64], tol: f64) -> Option<(f64, f64)> {
    if !v.is_finite() {
        return None;
    }
    steps.iter().find_map(|&s| {
        let r = (v / s).round() * s;
        ((v - r).abs() <= tol + 1e-12).then_some((r + 0.0, s))
    })
}

fn steps_of(unit: Unit) -> (&'static [f64], f64) {
    match unit {
        Unit::Mm => (&LENGTH_STEPS, ROUND_TOL),
        Unit::Deg => (&ANGLE_STEPS, ANGLE_ROUND_TOL),
    }
}

/// Collect and classify every measured quantity of `solids` (each already in
/// the chosen frame). Deterministic: input order of solids, then the order in
/// the module documentation.
pub fn decode(solids: &[Solid]) -> Decode {
    let mut qs: Vec<Quantity> = Vec::new();
    for (si, s) in solids.iter().enumerate() {
        for r in collect(s) {
            let id = qs.len() + 1;
            qs.push(Quantity {
                id,
                solid: si,
                kind: r.kind,
                unit: r.unit,
                axis: r.axis,
                value: r.value,
                what: format!("{} ({} {})", r.what, s.label, faces_text(&r.faces)),
                faces: r.faces,
                class: Class::Unround,
                explanation: String::new(),
            });
        }
    }
    for i in 0..qs.len() {
        let (class, expl) = classify(&qs, i);
        qs[i].class = class;
        qs[i].explanation = expl;
    }
    Decode { quantities: qs }
}

fn classify(qs: &[Quantity], i: usize) -> (Class, String) {
    let q = &qs[i];
    let v = q.value;
    let (steps, tol) = steps_of(q.unit);
    let unit_word = match q.unit {
        Unit::Mm => "mm",
        Unit::Deg => "deg",
    };
    // 1. Round at the coarse step.
    if let Some((r, s)) = round_step(v, &steps[..1], tol) {
        return (
            Class::Round { value: r, step: s },
            format!(
                "round: {} (step {} {unit_word})",
                val_text(r, q.unit),
                trim(s)
            ),
        );
    }
    // 2. Relations with earlier values: symmetric positions first, then
    // equal magnitudes.
    let positional =
        |k: QuantityKind| matches!(k, QuantityKind::PlaneOffset | QuantityKind::AxisPosition);
    if positional(q.kind)
        && v.abs() > EQUAL_TOL
        && let Some(a) = q.axis
        && let Some(p) = qs[..i].iter().find(|p| {
            positional(p.kind)
                && p.axis == q.axis
                && p.solid == q.solid
                && (p.value + v).abs() <= EQUAL_TOL
        })
    {
        return (
            Class::Symmetric {
                other: p.id,
                axis: a,
            },
            format!("-#{}: symmetric about {a} = 0 (±{})", p.id, f3(v.abs())),
        );
    }
    if let Some(p) = qs[..i]
        .iter()
        .find(|p| p.unit == q.unit && (p.value.abs() - v.abs()).abs() <= EQUAL_TOL)
    {
        // Equal to a derived value: the same derivation.
        if let Class::Derived { op, a, b } = p.class {
            return (
                Class::Derived { op, a, b },
                format!("{} (as #{})", p.explanation, p.id),
            );
        }
        return (
            Class::Equal { other: p.id },
            format!("equal to #{} ({})", p.id, val_text(p.value, p.unit)),
        );
    }
    let fine = round_step(v, steps, tol);
    // 3. Noise.
    if fine.is_none() && q.unit == Unit::Mm {
        // Prefer a round partner, then one of the same kind and axis, then
        // the closest, then the first.
        let mut best: Option<(&Quantity, (bool, bool), f64)> = None;
        for p in qs {
            if p.id == q.id || p.unit != Unit::Mm {
                continue;
            }
            // Positions on one axis compare signed, everything else by
            // magnitude.
            let d = if positional(p.kind) && p.kind == q.kind && p.axis == q.axis {
                (p.value - v).abs()
            } else {
                (p.value.abs() - v.abs()).abs()
            };
            if d > EQUAL_TOL && d <= NOISE_MAX {
                let rank = (
                    round_step(p.value, steps, tol).is_some(),
                    p.kind == q.kind && p.axis == q.axis,
                );
                let better = match best {
                    None => true,
                    Some((_, br, bd)) => rank > br || (rank == br && d < bd - 1e-12),
                };
                if better {
                    best = Some((p, rank, d));
                }
            }
        }
        if let Some((p, _, d)) = best {
            return (
                Class::Noise { other: p.id },
                format!(
                    "{} off #{} ({}): probably meant equal",
                    f3(d),
                    p.id,
                    f3(p.value)
                ),
            );
        }
    }
    // 4. Derived.
    if let Some(d) = derive(qs, i) {
        return d;
    }
    // 5. Round at a fine step.
    if let Some((r, s)) = fine {
        return (
            Class::Round { value: r, step: s },
            format!(
                "round: {} (step {} {unit_word})",
                val_text(r, q.unit),
                trim(s)
            ),
        );
    }
    (Class::Unround, "measured".into())
}

/// A step without trailing zeros: `0.5`, `0.05`, `1`.
fn trim(v: f64) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    s.to_string()
}

fn derive(qs: &[Quantity], i: usize) -> Option<(Class, String)> {
    let q = &qs[i];
    let ops: Vec<&Quantity> = qs[..i]
        .iter()
        .filter(|p| {
            p.solid == q.solid
                && p.unit == Unit::Mm
                && p.value.abs() > EQUAL_TOL
                && !matches!(p.class, Class::Noise { .. })
        })
        .take(MAX_OPERANDS)
        .collect();
    match q.unit {
        Unit::Mm => {
            let v = q.value.abs();
            for (ai, a) in ops.iter().enumerate() {
                for b in &ops[ai..] {
                    let (x, y) = (a.value.abs(), b.value.abs());
                    if ((x + y) - v).abs() <= DERIVED_TOL {
                        return Some((
                            Class::Derived {
                                op: Op::Add,
                                a: a.id,
                                b: b.id,
                            },
                            format!("{} + {} (#{} + #{})", f3(x), f3(y), a.id, b.id),
                        ));
                    }
                }
            }
            for (ai, a) in ops.iter().enumerate() {
                for b in &ops[ai + 1..] {
                    let (x, y) = (a.value.abs(), b.value.abs());
                    let (big, small) = if x >= y { (a, b) } else { (b, a) };
                    let (bx, sx) = (big.value.abs(), small.value.abs());
                    if (bx - sx) > EQUAL_TOL && ((bx - sx) - v).abs() <= DERIVED_TOL {
                        return Some((
                            Class::Derived {
                                op: Op::Sub,
                                a: big.id,
                                b: small.id,
                            },
                            format!("{} - {} (#{} - #{})", f3(bx), f3(sx), big.id, small.id),
                        ));
                    }
                }
            }
            None
        }
        Unit::Deg => {
            let round: Vec<&&Quantity> = ops
                .iter()
                .filter(|p| matches!(p.class, Class::Round { .. }))
                .collect();
            for a in &round {
                for b in &round {
                    if a.id == b.id {
                        continue;
                    }
                    let (x, y) = (a.value.abs(), b.value.abs());
                    let t = (x / y).atan().to_degrees();
                    if (t - q.value).abs() <= DERIVED_TOL {
                        return Some((
                            Class::Derived {
                                op: Op::Atan,
                                a: a.id,
                                b: b.id,
                            },
                            format!("atan({} / {}) (#{} / #{})", f3(x), f3(y), a.id, b.id),
                        ));
                    }
                }
            }
            None
        }
    }
}

impl Decode {
    /// Counts per class name, in the order round, derived, relation, noise,
    /// unround.
    pub fn counts(&self) -> [(&'static str, usize); 5] {
        let mut out = [
            ("round", 0),
            ("derived", 0),
            ("relation", 0),
            ("noise", 0),
            ("unround", 0),
        ];
        for q in &self.quantities {
            if let Some(e) = out.iter_mut().find(|e| e.0 == q.class.name()) {
                e.1 += 1;
            }
        }
        out
    }

    /// One line per value:
    /// `  #3   10.750  derived   plane x = 10.750 (solid 1 face 4)  6.750 + 4.000 (#1 + #2)`.
    pub fn render_text(&self) -> String {
        let c = self.counts();
        let mut out = format!(
            "decode: {} values ({})\n",
            self.quantities.len(),
            c.iter()
                .map(|(k, n)| format!("{n} {k}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        for q in &self.quantities {
            out.push_str(&format!(
                "  #{:<4} {:>13}  {:<8}  {}  -- {}\n",
                q.id,
                val_text(q.value, q.unit),
                q.class.name(),
                q.what,
                q.explanation
            ));
        }
        out
    }

    /// `{"values": [...]}` (the caller adds the schema).
    pub fn to_json(&self) -> Json {
        Json::obj(vec![(
            "values",
            Json::Arr(self.quantities.iter().map(quantity_json).collect()),
        )])
    }
}

fn quantity_json(q: &Quantity) -> Json {
    let mut pairs = vec![
        ("id", Json::int(q.id)),
        ("solid", Json::int(q.solid)),
        ("kind", Json::str(q.kind.name())),
        (
            "unit",
            Json::str(match q.unit {
                Unit::Mm => "mm",
                Unit::Deg => "deg",
            }),
        ),
        ("axis", Json::opt(q.axis.map(|a| Json::str(a.to_string())))),
        ("value", Json::num(q.value)),
        (
            "faces",
            Json::Arr(q.faces.iter().map(|f| Json::Int(i64::from(*f))).collect()),
        ),
        ("what", Json::str(q.what.clone())),
        ("class", Json::str(q.class.name())),
    ];
    match &q.class {
        Class::Round { value, step } => {
            pairs.push(("round", Json::num(*value)));
            pairs.push(("step", Json::num(*step)));
        }
        Class::Derived { op, a, b } => {
            pairs.push((
                "op",
                Json::str(match op {
                    Op::Add => "+",
                    Op::Sub => "-",
                    Op::Atan => "atan",
                }),
            ));
            pairs.push(("operands", Json::Arr(vec![Json::int(*a), Json::int(*b)])));
        }
        Class::Equal { other } => {
            pairs.push(("relation", Json::str("equal")));
            pairs.push(("other", Json::int(*other)));
        }
        Class::Symmetric { other, axis } => {
            pairs.push(("relation", Json::str("symmetric")));
            pairs.push(("other", Json::int(*other)));
            pairs.push(("about", Json::str(format!("{axis} = 0"))));
        }
        Class::Noise { other } => pairs.push(("other", Json::int(*other))),
        Class::Unround => {}
    }
    pairs.push(("explanation", Json::str(q.explanation.clone())));
    Json::obj(pairs)
}

/// Hand-made faces for the decode and features tests.
#[cfg(test)]
pub(crate) mod faces {
    use crate::types::{Face, Solid, Surface, Vec3};

    pub fn plane(index: u32, origin: Vec3, normal: Vec3, lo: Vec3, hi: Vec3) -> Face {
        let area = {
            let s = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
            let mut v: Vec<f64> = s.iter().copied().filter(|x| *x > 1e-9).collect();
            v.push(1.0);
            v.push(1.0);
            v[0] * v[1]
        };
        Face {
            index,
            surface: Surface::Plane { origin, normal },
            area,
            centroid: [
                (lo[0] + hi[0]) / 2.0,
                (lo[1] + hi[1]) / 2.0,
                (lo[2] + hi[2]) / 2.0,
            ],
            bbox: (lo, hi),
            neighbours: vec![],
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn cyl(
        index: u32,
        origin: Vec3,
        axis: Vec3,
        radius: f64,
        sweep: f64,
        concave: bool,
        lo: Vec3,
        hi: Vec3,
        area: f64,
    ) -> Face {
        Face {
            index,
            surface: Surface::Cylinder {
                origin,
                axis,
                radius,
                sweep,
                concave,
            },
            area,
            centroid: [
                (lo[0] + hi[0]) / 2.0,
                (lo[1] + hi[1]) / 2.0,
                (lo[2] + hi[2]) / 2.0,
            ],
            bbox: (lo, hi),
            neighbours: vec![],
        }
    }

    /// A solid around `faces`; neighbours are set from `adj` (both ways).
    pub fn solid(label: &str, mut faces: Vec<Face>, adj: &[(u32, u32)]) -> Solid {
        for &(a, b) in adj {
            for f in faces.iter_mut() {
                if f.index == a && !f.neighbours.contains(&b) {
                    f.neighbours.push(b);
                }
                if f.index == b && !f.neighbours.contains(&a) {
                    f.neighbours.push(a);
                }
            }
        }
        for f in faces.iter_mut() {
            f.neighbours.sort_unstable();
        }
        let mut lo = [f64::MAX; 3];
        let mut hi = [f64::MIN; 3];
        for f in &faces {
            for k in 0..3 {
                lo[k] = lo[k].min(f.bbox.0[k]);
                hi[k] = hi[k].max(f.bbox.1[k]);
            }
        }
        Solid {
            label: label.to_string(),
            product: None,
            volume: 1.0,
            area: faces.iter().map(|f| f.area).sum(),
            bbox: (lo, hi),
            center_of_mass: [
                (lo[0] + hi[0]) / 2.0,
                (lo[1] + hi[1]) / 2.0,
                (lo[2] + hi[2]) / 2.0,
            ],
            principal_axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            faces,
            edge_count: 0,
            shell_count: 1,
            valid: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::faces::*;
    use super::*;
    use std::f64::consts::PI;

    /// Like example 25's cap: half bore R 6.75 along z, outer face at
    /// x = -10.75, a flat at the bore's bottom (x = -6.75, so a 4 mm wall),
    /// split face x = 0, sides y = -11 and y = 11.006 (export noise) with a
    /// step at y = 11, top z = 12.5, a bottom tilted 1.274 deg about y and a
    /// face at 30 deg from +x about z.
    fn cap() -> Solid {
        let t = 1.274f64.to_radians();
        let s30 = 30f64.to_radians();
        solid(
            "solid 1",
            vec![
                cyl(
                    0,
                    [0.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0],
                    6.75,
                    PI,
                    true,
                    [-6.75, -6.75, -12.5],
                    [0.0, 6.75, 12.5],
                    530.0,
                ),
                plane(
                    1,
                    [-10.75, 0.0, 0.0],
                    [-1.0, 0.0, 0.0],
                    [-10.75, -11.0, -12.5],
                    [-10.75, 11.0, 12.5],
                ),
                plane(
                    2,
                    [0.0, 0.0, 0.0],
                    [1.0, 0.0, 0.0],
                    [0.0, -11.0, -12.5],
                    [0.0, 11.0, 12.5],
                ),
                plane(
                    3,
                    [0.0, -11.0, 0.0],
                    [0.0, -1.0, 0.0],
                    [-10.75, -11.0, -12.5],
                    [0.0, -11.0, 12.5],
                ),
                plane(
                    4,
                    [0.0, 11.006, 0.0],
                    [0.0, 1.0, 0.0],
                    [-8.0, 11.006, -12.5],
                    [0.0, 11.006, 12.5],
                ),
                plane(
                    5,
                    [0.0, 0.0, 12.5],
                    [0.0, 0.0, 1.0],
                    [-10.75, -11.0, 12.5],
                    [0.0, 11.0, 12.5],
                ),
                plane(
                    6,
                    [0.0, 0.0, -12.5],
                    [t.sin(), 0.0, -t.cos()],
                    [-10.75, -11.0, -12.7],
                    [0.0, 11.0, -12.5],
                ),
                plane(
                    7,
                    [-10.0, 0.0, 0.0],
                    [s30.cos(), s30.sin(), 0.0],
                    [-10.75, 8.0, -12.5],
                    [-9.0, 11.0, 12.5],
                ),
                plane(
                    8,
                    [0.0, 11.0, 0.0],
                    [0.0, 1.0, 0.0],
                    [-10.75, 11.0, -12.5],
                    [-8.0, 11.0, 12.5],
                ),
                plane(
                    9,
                    [-6.75, 0.0, 0.0],
                    [1.0, 0.0, 0.0],
                    [-6.75, -1.0, -12.5],
                    [-6.75, 1.0, 12.5],
                ),
            ],
            &[],
        )
    }

    fn find<'a>(d: &'a Decode, what: &str) -> &'a Quantity {
        d.quantities
            .iter()
            .find(|q| q.what.starts_with(what))
            .unwrap_or_else(|| panic!("no `{what}` in\n{}", d.render_text()))
    }

    #[test]
    fn round_steps() {
        assert_eq!(
            round_step(6.75, &LENGTH_STEPS, ROUND_TOL),
            Some((6.75, 0.05))
        );
        assert_eq!(
            round_step(22.0004, &LENGTH_STEPS, ROUND_TOL),
            Some((22.0, 0.5))
        );
        assert_eq!(round_step(22.006, &LENGTH_STEPS, ROUND_TOL), None);
        assert_eq!(
            round_step(30.0, &ANGLE_STEPS, ANGLE_ROUND_TOL),
            Some((30.0, 1.0))
        );
        assert_eq!(round_step(1.274, &ANGLE_STEPS, ANGLE_ROUND_TOL), None);
        assert_eq!(round_step(f64::NAN, &ANGLE_STEPS, ANGLE_ROUND_TOL), None);
    }

    #[test]
    fn example_25_cap() {
        let d = decode(&[cap()]);
        let text = d.render_text();
        // The bore radius is round at 0.05.
        let r = find(&d, "R 6.750 concave cylinder");
        assert_eq!(r.id, 1);
        assert_eq!(
            r.class,
            Class::Round {
                value: 6.75,
                step: 0.05
            },
            "{text}"
        );
        // The 4 mm wall is round, the cap's outer plane is bore + wall.
        let wall = find(&d, "width along x between x = -10.750 and x = -6.750");
        assert_eq!(
            wall.class,
            Class::Round {
                value: 4.0,
                step: 0.5
            },
            "{text}"
        );
        let outer = find(&d, "plane x = -10.750");
        assert!(
            matches!(outer.class, Class::Derived { op: Op::Add, a: 1, b } if b == wall.id),
            "{text}"
        );
        assert!(outer.explanation.starts_with("6.750 + 4.000"), "{text}");
        // The flat at the bore's bottom equals the bore radius.
        let flat = find(&d, "plane x = -6.750");
        assert_eq!(flat.class, Class::Equal { other: 1 }, "{text}");
        // 22.006 is noise next to 22.000.
        let w22 = find(&d, "width along y between y = -11.000 and y = 11.000");
        assert_eq!(
            w22.class,
            Class::Round {
                value: 22.0,
                step: 0.5
            }
        );
        let w22n = find(&d, "width along y between y = -11.000 and y = 11.006");
        assert_eq!(w22n.class, Class::Noise { other: w22.id }, "{text}");
        assert!(w22n.explanation.contains("0.006 off"), "{text}");
        // The plane y = 11.006 too, against y = 11.
        let y11 = find(&d, "plane y = 11.000");
        assert_eq!(
            find(&d, "plane y = 11.006").class,
            Class::Noise { other: y11.id }
        );
        // y = 11 against y = -11 is round (round wins).
        assert_eq!(y11.class.name(), "round");
        // Tilts: 1.274 deg unround, 30 deg round.
        let tilt = find(&d, "plane normal 1.274deg from z about y");
        assert_eq!(tilt.class, Class::Unround, "{text}");
        assert_eq!(tilt.explanation, "measured");
        let t30 = find(&d, "plane normal 30.000deg from x about z");
        assert_eq!(
            t30.class,
            Class::Round {
                value: 30.0,
                step: 1.0
            },
            "{text}"
        );
        // Axis positions.
        assert_eq!(
            find(&d, "R 6.750 cylinder axis along z: x = 0.000")
                .class
                .name(),
            "round"
        );
        // Deterministic, and the renderers agree on the count.
        assert_eq!(decode(&[cap()]), d);
        assert!(text.starts_with(&format!("decode: {} values (", d.quantities.len())));
        let json = d.to_json().render();
        assert!(json.contains("\"class\": \"noise\""));
        assert!(json.contains("\"op\": \"+\""));
        assert!(!json.contains("schema"));
    }

    #[test]
    fn symmetric_and_atan() {
        // Flanges at y = +-9.55 (fine-round, so symmetry shows), a slope of
        // atan(1 / 4) between round lengths 1 and 4.
        let a = (1.0f64 / 4.0).atan();
        let s = solid(
            "solid 1",
            vec![
                plane(
                    0,
                    [0.0, -9.55, 0.0],
                    [0.0, -1.0, 0.0],
                    [0.0, -9.55, 0.0],
                    [10.0, -9.55, 1.0],
                ),
                plane(
                    1,
                    [0.0, 9.55, 0.0],
                    [0.0, 1.0, 0.0],
                    [0.0, 9.55, 0.0],
                    [10.0, 9.55, 1.0],
                ),
                plane(
                    2,
                    [0.0, 0.0, 0.0],
                    [-1.0, 0.0, 0.0],
                    [0.0, 0.0, 0.0],
                    [0.0, 1.0, 1.0],
                ),
                plane(
                    3,
                    [4.0, 0.0, 0.0],
                    [1.0, 0.0, 0.0],
                    [4.0, 0.0, 0.0],
                    [4.0, 1.0, 1.0],
                ),
                plane(
                    4,
                    [0.0, 0.0, 0.0],
                    [0.0, 0.0, -1.0],
                    [0.0, 0.0, 0.0],
                    [1.0, 1.0, 0.0],
                ),
                plane(
                    5,
                    [0.0, 0.0, 1.0],
                    [0.0, 0.0, 1.0],
                    [0.0, 0.0, 1.0],
                    [1.0, 1.0, 1.0],
                ),
                plane(
                    6,
                    [5.0, 0.0, 0.0],
                    [a.sin(), 0.0, a.cos()],
                    [5.0, 0.0, 0.0],
                    [6.0, 1.0, 1.0],
                ),
            ],
            &[],
        );
        let d = decode(&[s]);
        let text = d.render_text();
        let lo = find(&d, "plane y = -9.550");
        let hi = find(&d, "plane y = 9.550");
        assert_eq!(
            hi.class,
            Class::Symmetric {
                other: lo.id,
                axis: 'y'
            },
            "{text}"
        );
        let slope = d
            .quantities
            .iter()
            .find(|q| q.kind == QuantityKind::Angle)
            .unwrap();
        assert!(
            matches!(slope.class, Class::Derived { op: Op::Atan, .. }),
            "{text}"
        );
        assert!(
            slope.explanation.starts_with("atan(1.000 / 4.000)"),
            "{text}"
        );
    }

    #[test]
    fn degenerate_input_does_not_panic() {
        let mut s = cap();
        s.faces
            .push(plane(10, [f64::NAN; 3], [0.0; 3], [0.0; 3], [0.0; 3]));
        s.faces.push(cyl(
            11,
            [0.0; 3],
            [0.0; 3],
            f64::NAN,
            1.0,
            true,
            [0.0; 3],
            [0.0; 3],
            1.0,
        ));
        let d = decode(&[s]);
        assert!(!d.quantities.is_empty());
        assert_eq!(decode(&[]).quantities.len(), 0);
    }
}
