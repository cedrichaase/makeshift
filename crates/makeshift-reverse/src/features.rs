//! Feature candidates (concept section 3.11, T11): faces grouped into the
//! features they probably came from, each with an evidence score, ranked.
//! Faces no candidate covers stay listed as plain faces.
//!
//! Works on the merged face table (coplanar splits joined), reports original
//! face indices. Heuristics, all on the face table alone (no edges):
//! - **prism** along a direction `d` (the frame axes, then cylinder axes):
//!   side faces are planes with normals perpendicular to `d` and cylinders
//!   with axes along `d`; caps are planes normal to `d` at both ends of the
//!   solid's extent along `d`. Score: the area fraction of sides and caps;
//!   reported from 0.5.
//! - **revolve** about an axis line shared by cylinders, cones and tori (and
//!   spheres centred on it), with planar caps normal to it. Needs two such
//!   surfaces or one that is not a cylinder; score: covered area fraction,
//!   reported from 0.6.
//! - **hole / bore**: a concave cylinder (its coaxial pieces joined); a full
//!   sweep is a hole, a partial one a bore. Blind when, at one end of its
//!   extent along the axis, a neighbour is a floor: a plane normal to the
//!   axis whose normal points into the hole, or a coaxial cone (drill
//!   point). Otherwise through. Depth is the extent along the axis.
//! - **round / fillet family**: a partial cylinder (sweep below 180 deg) of
//!   radius at most a quarter of the solid's smallest extent, tangent to two
//!   neighbours: a plane parallel to its axis at distance r from it, or a
//!   parallel cylinder at axis distance r1 + r2 or |r1 - r2| (1e-3 mm).
//!   Convex is a round, concave a fillet; grouped by radius and convexity,
//!   with the face pairs each one joins. Tori with that minor radius and
//!   convexity join the family (corner blends; tangency not checked).
//! - **chamfer**: a plane between two planar neighbours `A`, `B` whose
//!   normal bisects theirs (equal setback) and runs along their common edge
//!   direction, narrow: width (area / length along the edge) at most a fifth
//!   of its length. Grouped by setback.
//! - **pattern**: identical holes or bores (radius, axis, depth, through)
//!   at positions forming a line or a full grid of translations, at least
//!   two repeats; **mirror**: the mirror planes of [`crate::symmetry`].
//!
//! Scores: the area fraction for prism and revolve; fixed evidence for the
//! rest (hole 0.9, bore 0.7, round/fillet 0.8 or 0.5 for tori alone,
//! chamfer 0.6, pattern 0.85, mirror 0.95). Ranked by score, then kind,
//! then first face.

use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

use crate::fmt::{Json, f3, f6};
use crate::group::{DEFAULT_TOL, MergedFace, line_position, merged_faces, same_surface};
use crate::symmetry::{MirrorPlane, mirror_planes};
use crate::types::{Solid, Surface, Vec3};
use crate::vec::{add, canon_axis, cross, dot, norm, scale, sub, unit};

/// Parallel / perpendicular tolerance on unit vectors.
const DIR_TOL: f64 = 1e-6;
/// Distance tolerance for tangency, caps and floors, mm.
const POS_TOL: f64 = 1e-3;
/// A fillet's radius is at most this fraction of the solid's smallest extent.
pub const FILLET_REL: f64 = 0.25;
/// A chamfer's width is at most this fraction of its length.
pub const CHAMFER_REL: f64 = 0.2;
/// Minimum score for prism candidates.
pub const PRISM_MIN: f64 = 0.5;
/// Minimum score for revolve candidates.
pub const REVOLVE_MIN: f64 = 0.6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FeatureKind {
    Prism,
    Revolve,
    Hole,
    Bore,
    Round,
    Fillet,
    Chamfer,
    Pattern,
    Mirror,
}

impl FeatureKind {
    pub fn name(self) -> &'static str {
        match self {
            FeatureKind::Prism => "prism",
            FeatureKind::Revolve => "revolve",
            FeatureKind::Hole => "hole",
            FeatureKind::Bore => "bore",
            FeatureKind::Round => "round",
            FeatureKind::Fillet => "fillet",
            FeatureKind::Chamfer => "chamfer",
            FeatureKind::Pattern => "pattern",
            FeatureKind::Mirror => "mirror",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum FeatureData {
    Prism {
        /// Unit direction.
        dir: Vec3,
        axis: Option<char>,
        /// Extent along `dir`.
        from: f64,
        to: f64,
        caps: (Vec<u32>, Vec<u32>),
        sides: Vec<u32>,
    },
    Revolve {
        dir: Vec3,
        /// Point of the axis line closest to the origin.
        point: Vec3,
        caps: Vec<u32>,
    },
    /// Hole or bore.
    Hole {
        radius: f64,
        /// Total swept angle, degrees.
        sweep_deg: f64,
        dir: Vec3,
        point: Vec3,
        depth: f64,
        through: bool,
        /// Floor faces (blind holes).
        floor: Vec<u32>,
    },
    /// Round or fillet family.
    Blend {
        radius: f64,
        convex: bool,
        /// The faces each member joins, (lower, higher) index.
        joins: Vec<(u32, u32)>,
        /// Number of member faces (cylinders and tori).
        members: usize,
    },
    Chamfer {
        setback: f64,
        width: f64,
        joins: Vec<(u32, u32)>,
    },
    Pattern {
        /// Text of the repeated element, e.g. `hole D 3.000`.
        element: String,
        count: usize,
        /// Translations and how many elements along each (a grid has two).
        steps: Vec<(Vec3, usize)>,
    },
    Mirror {
        plane: MirrorPlane,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Feature {
    pub kind: FeatureKind,
    /// Evidence, 0..1.
    pub score: f64,
    /// Original face indices covered, ascending.
    pub faces: Vec<u32>,
    /// One-line description.
    pub text: String,
    pub data: FeatureData,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Features {
    /// Ranked: score, then kind, then first face.
    pub candidates: Vec<Feature>,
    /// Faces no candidate covers (mirror planes don't count), ascending.
    pub plain_faces: Vec<u32>,
}

const AXES: [char; 3] = ['x', 'y', 'z'];

fn axis_letter(d: Vec3) -> Option<char> {
    (0..3)
        .find(|&i| d[i].abs() > 1.0 - DIR_TOL)
        .map(|i| AXES[i])
}

fn dir_text(d: Vec3) -> String {
    match axis_letter(d) {
        Some(a) => a.to_string(),
        None => format!("({}, {}, {})", f6(d[0]), f6(d[1]), f6(d[2])),
    }
}

/// `at (x, y) = (5.000, 5.000)` for a frame axis, else a point.
fn line_text(dir: Vec3, point: Vec3) -> String {
    match (0..3).find(|&i| dir[i].abs() > 1.0 - DIR_TOL) {
        Some(k) => {
            let (i, j) = match k {
                0 => (1, 2),
                1 => (0, 2),
                _ => (0, 1),
            };
            format!(
                "axis {} at ({}, {}) = ({}, {})",
                AXES[k],
                AXES[i],
                AXES[j],
                f3(point[i]),
                f3(point[j])
            )
        }
        None => format!("axis {} through {}", dir_text(dir), crate::fmt::v3c(point)),
    }
}

fn faces_list(f: &[u32]) -> String {
    f.iter().map(u32::to_string).collect::<Vec<_>>().join(", ")
}

fn sorted(mut v: Vec<u32>) -> Vec<u32> {
    v.sort_unstable();
    v.dedup();
    v
}

/// Range of a box projected on a direction.
fn project_box(b: (Vec3, Vec3), d: Vec3) -> (f64, f64) {
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    for i in 0..8 {
        let c = [
            if i & 1 == 0 { b.0[0] } else { b.1[0] },
            if i & 2 == 0 { b.0[1] } else { b.1[1] },
            if i & 4 == 0 { b.0[2] } else { b.1[2] },
        ];
        let t = dot(c, d);
        lo = lo.min(t);
        hi = hi.max(t);
    }
    (lo, hi)
}

fn parallel(a: Vec3, b: Vec3) -> bool {
    norm(cross(unit(a), unit(b))) < DIR_TOL && norm(a) > 0.0 && norm(b) > 0.0
}

/// Axis line of a surface of revolution: (direction, point nearest origin).
fn axis_of(s: &Surface) -> Option<(Vec3, Vec3)> {
    let (o, a) = match s {
        Surface::Cylinder { origin, axis, .. } => (*origin, *axis),
        Surface::Cone { apex, axis, .. } => (*apex, *axis),
        Surface::Torus { center, axis, .. } => (*center, *axis),
        _ => return None,
    };
    let d = canon_axis(a);
    if norm(d) < 0.5 || o.iter().any(|c| !c.is_finite()) {
        return None;
    }
    Some((d, line_position(o, a)))
}

fn same_line(a: (Vec3, Vec3), b: (Vec3, Vec3)) -> bool {
    crate::vec::max_diff(a.0, b.0) <= 1e-4 && crate::vec::max_diff(a.1, b.1) <= 1e-4
}

fn plane_of(s: &Surface) -> Option<(Vec3, f64)> {
    match s {
        Surface::Plane { origin, normal } => {
            let n = unit(*normal);
            (norm(n) > 0.5 && origin.iter().all(|c| c.is_finite())).then(|| (n, dot(n, *origin)))
        }
        _ => None,
    }
}

struct Ctx<'a> {
    merged: Vec<MergedFace>,
    /// Original face index -> merged index.
    pos: BTreeMap<u32, usize>,
    total_area: f64,
    solid: &'a Solid,
}

impl Ctx<'_> {
    fn area(&self, ms: &[usize]) -> f64 {
        ms.iter().map(|&m| self.merged[m].area).sum()
    }

    fn faces(&self, ms: &[usize]) -> Vec<u32> {
        sorted(
            ms.iter()
                .flat_map(|&m| self.merged[m].indices.iter().copied())
                .collect(),
        )
    }

    /// Merged neighbours of a merged face, ascending.
    fn neighbours(&self, m: usize) -> Vec<usize> {
        let mut v: Vec<usize> = self.merged[m]
            .neighbours
            .iter()
            .filter_map(|n| self.pos.get(n).copied())
            .filter(|&j| j != m)
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }
}

/// Feature candidates of one solid (in the chosen frame).
pub fn features(solid: &Solid) -> Features {
    let merged = merged_faces(solid, DEFAULT_TOL);
    let mut pos = BTreeMap::new();
    for (i, m) in merged.iter().enumerate() {
        for &f in &m.indices {
            pos.entry(f).or_insert(i);
        }
    }
    let total_area: f64 = merged
        .iter()
        .map(|m| m.area)
        .filter(|a| a.is_finite())
        .sum();
    let cx = Ctx {
        merged,
        pos,
        total_area,
        solid,
    };
    let mut out: Vec<Feature> = Vec::new();
    out.extend(prisms(&cx));
    out.extend(revolves(&cx));
    let (blends, blend_members) = blends(&cx);
    out.extend(blends);
    let holes = holes(&cx, &blend_members);
    out.extend(patterns(&holes));
    out.extend(holes.into_iter().map(|h| h.feature));
    out.extend(chamfers(&cx));
    for p in mirror_planes(solid, crate::symmetry::DEFAULT_TOL) {
        out.push(Feature {
            kind: FeatureKind::Mirror,
            score: 0.95,
            faces: cx.faces(&(0..cx.merged.len()).collect::<Vec<_>>()),
            text: format!("mirror about {} ({})", p.text(), p.source),
            data: FeatureData::Mirror { plane: p },
        });
    }
    out.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then(a.kind.cmp(&b.kind))
            .then(a.faces.first().cmp(&b.faces.first()))
            .then(a.text.cmp(&b.text))
    });
    let covered: std::collections::BTreeSet<u32> = out
        .iter()
        .filter(|f| f.kind != FeatureKind::Mirror)
        .flat_map(|f| f.faces.iter().copied())
        .collect();
    let plain_faces = sorted(
        solid
            .faces
            .iter()
            .map(|f| f.index)
            .filter(|i| !covered.contains(i))
            .collect(),
    );
    Features {
        candidates: out,
        plain_faces,
    }
}

fn prisms(cx: &Ctx) -> Vec<Feature> {
    let mut dirs: Vec<Vec3> = vec![[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for m in &cx.merged {
        if let Surface::Cylinder { .. } = m.surface
            && let Some((d, _)) = axis_of(&m.surface)
            && dirs.iter().all(|e| !parallel(*e, d))
        {
            dirs.push(d);
        }
    }
    let mut out = Vec::new();
    if cx.total_area <= 0.0 {
        return out;
    }
    for d in dirs {
        let (lo, hi) = project_box(cx.solid.bbox, d);
        let (mut cap_lo, mut cap_hi, mut sides) = (Vec::new(), Vec::new(), Vec::new());
        for (i, m) in cx.merged.iter().enumerate() {
            match &m.surface {
                Surface::Plane { .. } => {
                    let Some((n, off)) = plane_of(&m.surface) else {
                        continue;
                    };
                    let c = dot(n, d);
                    if c.abs() < DIR_TOL {
                        sides.push(i);
                    } else if c.abs() > 1.0 - DIR_TOL {
                        let t = off * c.signum();
                        if (t - lo).abs() <= POS_TOL {
                            cap_lo.push(i);
                        } else if (t - hi).abs() <= POS_TOL {
                            cap_hi.push(i);
                        }
                    }
                }
                Surface::Cylinder { axis, .. } if parallel(*axis, d) => sides.push(i),
                _ => {}
            }
        }
        if cap_lo.is_empty() || cap_hi.is_empty() || sides.is_empty() {
            continue;
        }
        let all: Vec<usize> = cap_lo
            .iter()
            .chain(&cap_hi)
            .chain(&sides)
            .copied()
            .collect();
        let score = (cx.area(&all) / cx.total_area).min(1.0);
        if score < PRISM_MIN {
            continue;
        }
        let mid = (lo + hi) / 2.0;
        let name = dir_text(d);
        let at = match axis_letter(d) {
            Some(a) => format!("{a} = {}", f3(mid)),
            None => format!("{} along it", f3(mid)),
        };
        let text = format!(
            "extrude along {name}, {} mm, symmetric about {at}; profile = section at {at}; caps faces {} / {}, {} side faces",
            f3(hi - lo),
            faces_list(&cx.faces(&cap_lo)),
            faces_list(&cx.faces(&cap_hi)),
            cx.faces(&sides).len()
        );
        out.push(Feature {
            kind: FeatureKind::Prism,
            score,
            faces: cx.faces(&all),
            text,
            data: FeatureData::Prism {
                dir: d,
                axis: axis_letter(d),
                from: lo,
                to: hi,
                caps: (cx.faces(&cap_lo), cx.faces(&cap_hi)),
                sides: cx.faces(&sides),
            },
        });
    }
    out
}

fn revolves(cx: &Ctx) -> Vec<Feature> {
    let mut lines: Vec<(Vec3, Vec3)> = Vec::new();
    for m in &cx.merged {
        if let Some(l) = axis_of(&m.surface)
            && !lines.iter().any(|e| same_line(*e, l))
        {
            lines.push(l);
        }
    }
    let mut out = Vec::new();
    if cx.total_area <= 0.0 {
        return out;
    }
    for (d, p) in lines {
        let mut members = Vec::new();
        let mut caps = Vec::new();
        let mut non_cyl = false;
        for (i, m) in cx.merged.iter().enumerate() {
            match &m.surface {
                Surface::Plane { .. } => {
                    if let Some((n, _)) = plane_of(&m.surface)
                        && dot(n, d).abs() > 1.0 - DIR_TOL
                    {
                        caps.push(i);
                    }
                }
                Surface::Sphere { center, .. } => {
                    let off = sub(*center, p);
                    if norm(cross(off, d)) <= 1e-4 {
                        members.push(i);
                        non_cyl = true;
                    }
                }
                s => {
                    if let Some(l) = axis_of(s)
                        && same_line(l, (d, p))
                    {
                        members.push(i);
                        if !matches!(s, Surface::Cylinder { .. }) {
                            non_cyl = true;
                        }
                    }
                }
            }
        }
        if members.len() < 2 && !non_cyl {
            continue;
        }
        let all: Vec<usize> = members.iter().chain(&caps).copied().collect();
        let score = (cx.area(&all) / cx.total_area).min(1.0);
        if score < REVOLVE_MIN {
            continue;
        }
        out.push(Feature {
            kind: FeatureKind::Revolve,
            score,
            faces: cx.faces(&all),
            text: format!(
                "revolve about {}; {} surfaces of revolution, caps faces {}",
                line_text(d, p),
                members.len(),
                faces_list(&cx.faces(&caps))
            ),
            data: FeatureData::Revolve {
                dir: d,
                point: p,
                caps: cx.faces(&caps),
            },
        });
    }
    out
}

/// Is merged face `n` tangent to the cylinder (axis line `l`, radius `r`)?
fn tangent_to_cylinder(s: &Surface, l: (Vec3, Vec3), r: f64) -> bool {
    match s {
        Surface::Plane { .. } => {
            let Some((n, off)) = plane_of(s) else {
                return false;
            };
            dot(n, l.0).abs() < DIR_TOL && ((dot(n, l.1) - off).abs() - r).abs() <= POS_TOL
        }
        Surface::Cylinder { radius, .. } => {
            let Some(m) = axis_of(s) else { return false };
            if !parallel(m.0, l.0) {
                return false;
            }
            let off = sub(m.1, l.1);
            let dist = norm(sub(off, scale(l.0, dot(off, l.0))));
            (dist - (r + radius)).abs() <= POS_TOL || (dist - (r - radius).abs()).abs() <= POS_TOL
        }
        _ => false,
    }
}

/// Round/fillet families, and the merged faces they claim.
fn blends(cx: &Ctx) -> (Vec<Feature>, Vec<usize>) {
    let size = cx.solid.size();
    let smallest = size
        .iter()
        .copied()
        .filter(|s| s.is_finite() && *s > 1e-9)
        .fold(f64::MAX, f64::min);
    if smallest == f64::MAX {
        return (Vec::new(), Vec::new());
    }
    let limit = FILLET_REL * smallest;
    // (radius, convex) -> (members, joins, confirmed)
    let mut fams: Vec<(f64, bool, Vec<usize>, Vec<(u32, u32)>, bool)> = Vec::new();
    let mut add_member = |r: f64, convex: bool, m: usize, join: Option<(u32, u32)>| {
        let fam = match fams
            .iter_mut()
            .position(|f| f.1 == convex && (f.0 - r).abs() <= DEFAULT_TOL)
        {
            Some(i) => &mut fams[i],
            None => {
                fams.push((r, convex, Vec::new(), Vec::new(), false));
                let last = fams.len() - 1;
                &mut fams[last]
            }
        };
        fam.2.push(m);
        if let Some(j) = join {
            fam.3.push(j);
            fam.4 = true;
        }
    };
    for (i, m) in cx.merged.iter().enumerate() {
        if let Surface::Cylinder {
            radius,
            sweep,
            concave,
            ..
        } = &m.surface
        {
            if !(radius.is_finite() && *radius > 0.0 && *radius <= limit && *sweep < PI - 1e-6) {
                continue;
            }
            let Some(l) = axis_of(&m.surface) else {
                continue;
            };
            let tangent: Vec<usize> = cx
                .neighbours(i)
                .into_iter()
                .filter(|&n| tangent_to_cylinder(&cx.merged[n].surface, l, *radius))
                .collect();
            if tangent.len() >= 2 {
                let a = cx.merged[tangent[0]].index();
                let b = cx.merged[tangent[1]].index();
                add_member(*radius, !concave, i, Some((a.min(b), a.max(b))));
            }
        }
    }
    for (i, m) in cx.merged.iter().enumerate() {
        if let Surface::Torus { minor, concave, .. } = &m.surface
            && minor.is_finite()
            && *minor > 0.0
            && *minor <= limit
        {
            add_member(*minor, !concave, i, None);
        }
    }
    let mut out = Vec::new();
    let mut claimed = Vec::new();
    fams.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
    for (r, convex, members, mut joins, confirmed) in fams {
        claimed.extend(&members);
        joins.sort_unstable();
        let kind = if convex {
            FeatureKind::Round
        } else {
            FeatureKind::Fillet
        };
        let joins_text = if joins.is_empty() {
            "corner blends".to_string()
        } else {
            format!(
                "between faces {}",
                joins
                    .iter()
                    .map(|(a, b)| format!("{a}/{b}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        out.push(Feature {
            kind,
            score: if confirmed { 0.8 } else { 0.5 },
            faces: cx.faces(&members),
            text: format!(
                "R {} {} on {} faces, {joins_text}",
                f3(r),
                kind.name(),
                members.len()
            ),
            data: FeatureData::Blend {
                radius: r,
                convex,
                joins,
                members: members.len(),
            },
        });
    }
    (out, claimed)
}

struct HoleCand {
    feature: Feature,
    /// Position: axis point at the middle of the extent.
    at: Vec3,
    key: (FeatureKind, f64, Vec3, f64, bool, f64),
}

fn holes(cx: &Ctx, skip: &[usize]) -> Vec<HoleCand> {
    // Coaxial concave cylinders of one radius, joined.
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (i, m) in cx.merged.iter().enumerate() {
        if skip.contains(&i) {
            continue;
        }
        if let Surface::Cylinder { concave: true, .. } = m.surface {
            match groups
                .iter_mut()
                .find(|g| same_surface(&cx.merged[g[0]].surface, &m.surface, DEFAULT_TOL))
            {
                Some(g) => g.push(i),
                None => groups.push(vec![i]),
            }
        }
    }
    let mut out = Vec::new();
    for g in groups {
        let Surface::Cylinder { radius, .. } = cx.merged[g[0]].surface else {
            continue;
        };
        let Some((d, p)) = axis_of(&cx.merged[g[0]].surface) else {
            continue;
        };
        let sweep: f64 = g
            .iter()
            .map(|&i| match cx.merged[i].surface {
                Surface::Cylinder { sweep, .. } if sweep.is_finite() => sweep,
                _ => 0.0,
            })
            .sum::<f64>()
            .min(TAU);
        let (mut lo, mut hi) = (f64::MAX, f64::MIN);
        for &i in &g {
            let (a, b) = project_box(cx.merged[i].bbox, d);
            lo = lo.min(a);
            hi = hi.max(b);
        }
        if !(lo.is_finite() && hi.is_finite()) {
            continue;
        }
        let mut floor = Vec::new();
        let mut nbrs: Vec<usize> = g.iter().flat_map(|&i| cx.neighbours(i)).collect();
        nbrs.sort_unstable();
        nbrs.dedup();
        for n in nbrs {
            if g.contains(&n) {
                continue;
            }
            let s = &cx.merged[n].surface;
            match s {
                Surface::Plane { .. } => {
                    let Some((nn, off)) = plane_of(s) else {
                        continue;
                    };
                    let c = dot(nn, d);
                    if c.abs() < 1.0 - DIR_TOL {
                        continue;
                    }
                    let t = off * c.signum();
                    // A floor's normal points into the hole.
                    if ((t - lo).abs() <= POS_TOL && c > 0.0)
                        || ((t - hi).abs() <= POS_TOL && c < 0.0)
                    {
                        floor.push(n);
                    }
                }
                Surface::Cone { .. } => {
                    if let Some(l) = axis_of(s)
                        && same_line(l, (d, p))
                    {
                        floor.push(n);
                    }
                }
                _ => {}
            }
        }
        let full = sweep >= TAU - 1e-3;
        let kind = if full {
            FeatureKind::Hole
        } else {
            FeatureKind::Bore
        };
        let through = floor.is_empty();
        let depth = hi - lo;
        let size = if full {
            format!("D {}", f3(2.0 * radius))
        } else {
            format!("R {}, sweep {}deg", f3(radius), f3(sweep.to_degrees()))
        };
        let element = format!("{} {size}", kind.name());
        let text = format!(
            "{element}, {}, depth {}, {}",
            if through { "through" } else { "blind" },
            f3(depth),
            line_text(d, p)
        );
        let members: Vec<usize> = g.iter().chain(&floor).copied().collect();
        out.push(HoleCand {
            at: add(p, scale(d, (lo + hi) / 2.0)),
            key: (kind, radius, d, depth, through, sweep),
            feature: Feature {
                kind,
                score: if full { 0.9 } else { 0.7 },
                faces: cx.faces(&members),
                text,
                data: FeatureData::Hole {
                    radius,
                    sweep_deg: sweep.to_degrees(),
                    dir: d,
                    point: p,
                    depth,
                    through,
                    floor: cx.faces(&floor),
                },
            },
        });
    }
    out
}

fn vec_text(v: Vec3) -> String {
    let n = norm(v);
    match axis_letter(unit(v)) {
        Some(a) => {
            let k = AXES.iter().position(|&c| c == a).unwrap_or(0);
            format!("{} along {a}", f3(v[k]))
        }
        None => format!("{} ({})", crate::fmt::v3c(v), f3(n)),
    }
}

/// Translation patterns among identical holes and bores.
fn patterns(holes: &[HoleCand]) -> Vec<Feature> {
    let same = |a: &HoleCand, b: &HoleCand| {
        a.key.0 == b.key.0
            && (a.key.1 - b.key.1).abs() <= DEFAULT_TOL
            && crate::vec::max_diff(a.key.2, b.key.2) <= DIR_TOL
            && (a.key.3 - b.key.3).abs() <= POS_TOL
            && a.key.4 == b.key.4
            && (a.key.5 - b.key.5).abs() <= 1e-3
    };
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (i, h) in holes.iter().enumerate() {
        match groups.iter_mut().find(|g| same(&holes[g[0]], h)) {
            Some(g) => g.push(i),
            None => groups.push(vec![i]),
        }
    }
    let mut out = Vec::new();
    for g in groups {
        if g.len() < 2 {
            continue;
        }
        let mut pts: Vec<Vec3> = g.iter().map(|&i| holes[i].at).collect();
        pts.sort_by(|a, b| {
            a[0].total_cmp(&b[0])
                .then(a[1].total_cmp(&b[1]))
                .then(a[2].total_cmp(&b[2]))
        });
        let Some(steps) = lattice(&pts) else { continue };
        let faces = sorted(
            g.iter()
                .flat_map(|&i| holes[i].feature.faces.clone())
                .collect(),
        );
        let element = holes[g[0]]
            .feature
            .text
            .split(", ")
            .next()
            .unwrap_or("")
            .to_string();
        let text = format!(
            "pattern of {} x {element}: {}",
            g.len(),
            steps
                .iter()
                .map(|(v, n)| format!("{n} x {}", vec_text(*v)))
                .collect::<Vec<_>>()
                .join(", ")
        );
        out.push(Feature {
            kind: FeatureKind::Pattern,
            score: 0.85,
            faces,
            text,
            data: FeatureData::Pattern {
                element,
                count: g.len(),
                steps,
            },
        });
    }
    out
}

/// A line or full grid of translations through sorted points: the steps and
/// counts, or `None`.
fn lattice(pts: &[Vec3]) -> Option<Vec<(Vec3, usize)>> {
    let n = pts.len();
    let p0 = *pts.first()?;
    let has = |q: Vec3| pts.iter().any(|p| crate::vec::max_diff(*p, q) <= POS_TOL);
    let mut diffs: Vec<Vec3> = pts[1..].iter().map(|p| sub(*p, p0)).collect();
    diffs.sort_by(|a, b| norm(*a).total_cmp(&norm(*b)));
    let u = *diffs.first()?;
    if norm(u) <= POS_TOL {
        return None;
    }
    let count = |v: Vec3| {
        let mut k = 1;
        while k <= n && has(add(p0, scale(v, k as f64))) {
            k += 1;
        }
        k
    };
    let m = count(u);
    if m == n {
        return Some(vec![(u, m)]);
    }
    let v = diffs
        .iter()
        .find(|d| norm(cross(unit(**d), unit(u))) > 1e-3)
        .copied()?;
    let k = count(v);
    if m * k != n {
        return None;
    }
    for i in 0..m {
        for j in 0..k {
            if !has(add(p0, add(scale(u, i as f64), scale(v, j as f64)))) {
                return None;
            }
        }
    }
    Some(vec![(u, m), (v, k)])
}

fn chamfers(cx: &Ctx) -> Vec<Feature> {
    // setback -> (members, joins, width)
    let mut fams: Vec<(f64, f64, Vec<usize>, Vec<(u32, u32)>)> = Vec::new();
    for (i, m) in cx.merged.iter().enumerate() {
        let Some((np, _)) = plane_of(&m.surface) else {
            continue;
        };
        let planes: Vec<(usize, Vec3)> = cx
            .neighbours(i)
            .into_iter()
            .filter_map(|n| plane_of(&cx.merged[n].surface).map(|(nn, _)| (n, nn)))
            .collect();
        let mut found = None;
        'pairs: for (ai, &(a, na)) in planes.iter().enumerate() {
            for &(b, nb) in &planes[ai + 1..] {
                let c = cross(na, nb);
                if norm(c) < 1e-3 {
                    continue;
                }
                let e = unit(c);
                let bis = unit(add(na, nb));
                if dot(np, e).abs() >= DIR_TOL || dot(np, bis) < 1.0 - DIR_TOL {
                    continue;
                }
                let (lo, hi) = project_box(m.bbox, e);
                let len = hi - lo;
                if !(len > 1e-9) {
                    continue;
                }
                let width = m.area / len;
                if !(width > 0.0 && width <= CHAMFER_REL * len) {
                    continue;
                }
                let phi = dot(na, nb).clamp(-1.0, 1.0).acos();
                let setback = width / (2.0 * (phi / 2.0).cos());
                let (fa, fb) = (cx.merged[a].index(), cx.merged[b].index());
                found = Some((setback, width, (fa.min(fb), fa.max(fb))));
                break 'pairs;
            }
        }
        if let Some((s, w, j)) = found {
            match fams.iter_mut().find(|f| (f.0 - s).abs() <= POS_TOL) {
                Some(f) => {
                    f.2.push(i);
                    f.3.push(j);
                }
                None => fams.push((s, w, vec![i], vec![j])),
            }
        }
    }
    fams.sort_by(|a, b| a.0.total_cmp(&b.0));
    fams.into_iter()
        .map(|(s, w, members, mut joins)| {
            joins.sort_unstable();
            Feature {
                kind: FeatureKind::Chamfer,
                score: 0.6,
                faces: cx.faces(&members),
                text: format!(
                    "chamfer {} setback (width {}) on {} faces, between faces {}",
                    f3(s),
                    f3(w),
                    members.len(),
                    joins
                        .iter()
                        .map(|(a, b)| format!("{a}/{b}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                data: FeatureData::Chamfer {
                    setback: s,
                    width: w,
                    joins,
                },
            }
        })
        .collect()
}

impl Features {
    pub fn render_text(&self) -> String {
        let mut out = format!("features: {} candidates\n", self.candidates.len());
        for (i, f) in self.candidates.iter().enumerate() {
            out.push_str(&format!(
                "  {:>2}. {:<8} {}  {}\n      faces {}\n",
                i + 1,
                f.kind.name(),
                f3(f.score),
                f.text,
                faces_list(&f.faces)
            ));
        }
        if self.plain_faces.is_empty() {
            out.push_str("plain faces: none\n");
        } else {
            out.push_str(&format!("plain faces: {}\n", faces_list(&self.plain_faces)));
        }
        out
    }

    /// `{"candidates": [...], "plain_faces": [...]}` (the caller adds the
    /// schema).
    pub fn to_json(&self) -> Json {
        let ints = |v: &[u32]| Json::Arr(v.iter().map(|f| Json::Int(i64::from(*f))).collect());
        let pairs = |v: &[(u32, u32)]| {
            Json::Arr(
                v.iter()
                    .map(|(a, b)| {
                        Json::Arr(vec![Json::Int(i64::from(*a)), Json::Int(i64::from(*b))])
                    })
                    .collect(),
            )
        };
        let cands = self
            .candidates
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let mut p = vec![
                    ("rank", Json::int(i + 1)),
                    ("kind", Json::str(f.kind.name())),
                    ("score", Json::num(f.score)),
                    ("text", Json::str(f.text.clone())),
                    ("faces", ints(&f.faces)),
                ];
                match &f.data {
                    FeatureData::Prism {
                        dir,
                        axis,
                        from,
                        to,
                        caps,
                        sides,
                    } => {
                        p.push(("dir", Json::unit3(*dir)));
                        p.push(("axis", Json::opt(axis.map(|a| Json::str(a.to_string())))));
                        p.push(("from", Json::num(*from)));
                        p.push(("to", Json::num(*to)));
                        p.push(("length", Json::num(to - from)));
                        p.push(("caps", Json::Arr(vec![ints(&caps.0), ints(&caps.1)])));
                        p.push(("sides", ints(sides)));
                    }
                    FeatureData::Revolve { dir, point, caps } => {
                        p.push(("dir", Json::unit3(*dir)));
                        p.push(("point", Json::vec3(*point)));
                        p.push(("caps", ints(caps)));
                    }
                    FeatureData::Hole {
                        radius,
                        sweep_deg,
                        dir,
                        point,
                        depth,
                        through,
                        floor,
                    } => {
                        p.push(("radius", Json::num(*radius)));
                        p.push(("sweep_deg", Json::num(*sweep_deg)));
                        p.push(("dir", Json::unit3(*dir)));
                        p.push(("point", Json::vec3(*point)));
                        p.push(("depth", Json::num(*depth)));
                        p.push(("through", Json::Bool(*through)));
                        p.push(("floor", ints(floor)));
                    }
                    FeatureData::Blend {
                        radius,
                        convex,
                        joins,
                        members,
                    } => {
                        p.push(("radius", Json::num(*radius)));
                        p.push(("convex", Json::Bool(*convex)));
                        p.push(("members", Json::int(*members)));
                        p.push(("joins", pairs(joins)));
                    }
                    FeatureData::Chamfer {
                        setback,
                        width,
                        joins,
                    } => {
                        p.push(("setback", Json::num(*setback)));
                        p.push(("width", Json::num(*width)));
                        p.push(("joins", pairs(joins)));
                    }
                    FeatureData::Pattern {
                        element,
                        count,
                        steps,
                    } => {
                        p.push(("element", Json::str(element.clone())));
                        p.push(("count", Json::int(*count)));
                        p.push((
                            "steps",
                            Json::Arr(
                                steps
                                    .iter()
                                    .map(|(v, n)| {
                                        Json::obj(vec![
                                            ("vector", Json::vec3(*v)),
                                            ("count", Json::int(*n)),
                                        ])
                                    })
                                    .collect(),
                            ),
                        ));
                    }
                    FeatureData::Mirror { plane } => {
                        p.push(("normal", Json::unit3(plane.normal)));
                        p.push(("offset", Json::num(plane.offset)));
                        p.push(("plane", Json::str(plane.text())));
                    }
                }
                Json::obj(p)
            })
            .collect();
        Json::obj(vec![
            ("candidates", Json::Arr(cands)),
            ("plain_faces", ints(&self.plain_faces)),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::faces::{cyl, plane, solid};
    use crate::testutil::box_solid;
    use crate::types::Face;

    fn with(mut s: Solid, extra: Vec<Face>, adj: &[(u32, u32)]) -> Solid {
        s.faces.extend(extra);
        for &(a, b) in adj {
            for f in s.faces.iter_mut() {
                if f.index == a && !f.neighbours.contains(&b) {
                    f.neighbours.push(b);
                }
                if f.index == b && !f.neighbours.contains(&a) {
                    f.neighbours.push(a);
                }
            }
        }
        s
    }

    fn of(f: &Features, kind: FeatureKind) -> Vec<&Feature> {
        f.candidates.iter().filter(|c| c.kind == kind).collect()
    }

    #[test]
    fn prism_along_y_with_a_through_hole() {
        // Box faces 0..5 (-x +x -y +y -z +z), hole 6 along y.
        let s = with(
            box_solid("b", [-10.0, -11.0, 0.0], [10.0, 11.0, 10.0]),
            vec![cyl(
                6,
                [0.0, 0.0, 5.0],
                [0.0, 1.0, 0.0],
                2.0,
                TAU,
                true,
                [-2.0, -11.0, 3.0],
                [2.0, 11.0, 7.0],
                2.0 * PI * 2.0 * 22.0,
            )],
            &[(6, 2), (6, 3)],
        );
        let f = features(&s);
        let text = f.render_text();
        let prisms = of(&f, FeatureKind::Prism);
        assert_eq!(prisms[0].score, 1.0, "{text}");
        assert!(
            prisms[0]
                .text
                .starts_with("extrude along y, 22.000 mm, symmetric about y = 0.000"),
            "{text}"
        );
        match &prisms[0].data {
            FeatureData::Prism { caps, sides, .. } => {
                assert_eq!(caps, &(vec![2], vec![3]));
                assert_eq!(sides, &vec![0, 1, 4, 5, 6]);
            }
            d => panic!("{d:?}"),
        }
        // Along x and z the hole is not a side.
        assert!(prisms[1..].iter().all(|p| p.score < 1.0), "{text}");
        assert_eq!(f.candidates[0].kind, FeatureKind::Prism);
        let holes = of(&f, FeatureKind::Hole);
        assert_eq!(holes.len(), 1);
        assert_eq!(
            holes[0].text,
            "hole D 4.000, through, depth 22.000, axis y at (x, z) = (0.000, 5.000)"
        );
        assert!(f.plain_faces.is_empty(), "{text}");
        // Mirror planes x = 0 and y = 0 come from symmetry.rs.
        assert!(of(&f, FeatureKind::Mirror).len() >= 2, "{text}");
        assert_eq!(features(&s), f);
        let json = f.to_json().render();
        assert!(json.contains("\"kind\": \"prism\"") && json.contains("\"through\": true"));
    }

    #[test]
    fn blind_hole_has_a_floor() {
        let s = with(
            box_solid("b", [-20.0, -15.0, 0.0], [20.0, 15.0, 5.0]),
            vec![
                cyl(
                    6,
                    [0.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0],
                    1.5,
                    TAU,
                    true,
                    [-1.5, -1.5, 2.0],
                    [1.5, 1.5, 5.0],
                    28.0,
                ),
                plane(
                    7,
                    [0.0, 0.0, 2.0],
                    [0.0, 0.0, 1.0],
                    [-1.5, -1.5, 2.0],
                    [1.5, 1.5, 2.0],
                ),
            ],
            &[(6, 5), (6, 7)],
        );
        let f = features(&s);
        let holes = of(&f, FeatureKind::Hole);
        assert_eq!(
            holes[0].text,
            "hole D 3.000, blind, depth 3.000, axis z at (x, y) = (0.000, 0.000)"
        );
        assert_eq!(holes[0].faces, vec![6, 7]);
    }

    #[test]
    fn partial_cylinder_is_a_bore() {
        let s = with(
            box_solid("b", [-10.0, -11.0, 0.0], [0.0, 11.0, 10.0]),
            vec![cyl(
                6,
                [0.0, 0.0, 5.0],
                [0.0, 1.0, 0.0],
                4.0,
                PI,
                true,
                [-4.0, -11.0, 1.0],
                [0.0, 11.0, 9.0],
                100.0,
            )],
            &[(6, 2), (6, 3), (6, 1)],
        );
        let f = features(&s);
        let bores = of(&f, FeatureKind::Bore);
        assert_eq!(bores.len(), 1, "{}", f.render_text());
        assert!(
            bores[0]
                .text
                .starts_with("bore R 4.000, sweep 180.000deg, through")
        );
    }

    #[test]
    fn hole_grid_is_a_pattern() {
        let mut extra = Vec::new();
        let mut adj = Vec::new();
        let mut i = 6;
        for x in [-10.0, 10.0] {
            for y in [-7.5, 7.5] {
                extra.push(cyl(
                    i,
                    [x, y, 0.0],
                    [0.0, 0.0, -1.0],
                    1.5,
                    TAU,
                    true,
                    [x - 1.5, y - 1.5, 0.0],
                    [x + 1.5, y + 1.5, 5.0],
                    47.0,
                ));
                adj.push((i, 4));
                adj.push((i, 5));
                i += 1;
            }
        }
        let s = with(
            box_solid("b", [-20.0, -15.0, 0.0], [20.0, 15.0, 5.0]),
            extra,
            &adj,
        );
        let f = features(&s);
        let text = f.render_text();
        let p = of(&f, FeatureKind::Pattern);
        assert_eq!(p.len(), 1, "{text}");
        assert_eq!(
            p[0].text,
            "pattern of 4 x hole D 3.000: 2 x 15.000 along y, 2 x 20.000 along x"
        );
        assert_eq!(p[0].faces, vec![6, 7, 8, 9]);
        assert_eq!(of(&f, FeatureKind::Hole).len(), 4);
        // Three in a row, one missing from the grid: a line, no grid.
        let mut s3 = s.clone();
        s3.faces.retain(|f| f.index != 9);
        let f3 = features(&s3);
        let p3 = of(&f3, FeatureKind::Pattern);
        assert!(p3.is_empty(), "{}", f3.render_text());
    }

    #[test]
    fn four_r1_rounds_are_one_family() {
        // A 20 x 20 x 10 block with its four vertical edges rounded R1.
        let mut faces = vec![
            plane(
                0,
                [-10.0, 0.0, 0.0],
                [-1.0, 0.0, 0.0],
                [-10.0, -9.0, 0.0],
                [-10.0, 9.0, 10.0],
            ),
            plane(
                1,
                [10.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [10.0, -9.0, 0.0],
                [10.0, 9.0, 10.0],
            ),
            plane(
                2,
                [0.0, -10.0, 0.0],
                [0.0, -1.0, 0.0],
                [-9.0, -10.0, 0.0],
                [9.0, -10.0, 10.0],
            ),
            plane(
                3,
                [0.0, 10.0, 0.0],
                [0.0, 1.0, 0.0],
                [-9.0, 10.0, 0.0],
                [9.0, 10.0, 10.0],
            ),
            plane(
                4,
                [0.0, 0.0, 0.0],
                [0.0, 0.0, -1.0],
                [-10.0, -10.0, 0.0],
                [10.0, 10.0, 0.0],
            ),
            plane(
                5,
                [0.0, 0.0, 10.0],
                [0.0, 0.0, 1.0],
                [-10.0, -10.0, 10.0],
                [10.0, 10.0, 10.0],
            ),
        ];
        let mut adj = Vec::new();
        let corners = [
            (-9.0, -9.0, 0, 2),
            (9.0, -9.0, 1, 2),
            (9.0, 9.0, 1, 3),
            (-9.0, 9.0, 0, 3),
        ];
        for (k, (x, y, fx, fy)) in corners.iter().enumerate() {
            let i = 6 + k as u32;
            faces.push(cyl(
                i,
                [*x, *y, 0.0],
                [0.0, 0.0, 1.0],
                1.0,
                PI / 2.0,
                false,
                [x - 1.0, y - 1.0, 0.0],
                [x + 1.0, y + 1.0, 10.0],
                15.7,
            ));
            adj.extend([(i, *fx), (i, *fy), (i, 4), (i, 5)]);
        }
        let s = solid("b", faces, &adj);
        let f = features(&s);
        let text = f.render_text();
        let r = of(&f, FeatureKind::Round);
        assert_eq!(r.len(), 1, "{text}");
        assert_eq!(
            r[0].text,
            "R 1.000 round on 4 faces, between faces 0/2, 0/3, 1/2, 1/3"
        );
        assert_eq!(r[0].faces, vec![6, 7, 8, 9]);
        assert!(of(&f, FeatureKind::Fillet).is_empty());
        // The rounds are prism sides along z, not holes or bores.
        assert!(of(&f, FeatureKind::Bore).is_empty());
        assert_eq!(of(&f, FeatureKind::Prism)[0].score, 1.0);
        let json = f.to_json().render();
        assert!(json.contains("\"convex\": true"));
    }

    #[test]
    fn chamfer_with_equal_setback() {
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let s = with(
            box_solid("b", [-10.0, -10.0, -10.0], [10.0, 10.0, 10.0]),
            vec![plane(
                6,
                [9.5, 0.0, 9.5],
                [h, 0.0, h],
                [9.0, -10.0, 9.0],
                [10.0, 10.0, 10.0],
            )],
            &[(6, 1), (6, 5), (6, 2), (6, 3)],
        );
        let mut s = s;
        // `plane` sizes the face from its box; set the true area.
        s.faces[6].area = 20.0 * 2f64.sqrt();
        let f = features(&s);
        let c = of(&f, FeatureKind::Chamfer);
        assert_eq!(c.len(), 1, "{}", f.render_text());
        assert_eq!(
            c[0].text,
            "chamfer 1.000 setback (width 1.414) on 1 faces, between faces 1/5"
        );
    }

    #[test]
    fn empty_and_degenerate_solids() {
        let mut s = box_solid("b", [0.0; 3], [1.0; 3]);
        s.faces.clear();
        let f = features(&s);
        assert!(f.candidates.is_empty() && f.plain_faces.is_empty());
        let mut s = box_solid("b", [0.0; 3], [1.0; 3]);
        s.faces.push(cyl(
            6,
            [f64::NAN; 3],
            [0.0; 3],
            f64::NAN,
            f64::NAN,
            true,
            [0.0; 3],
            [0.0; 3],
            f64::NAN,
        ));
        let f = features(&s);
        assert_eq!(f.plain_faces, vec![6]);
    }
}
