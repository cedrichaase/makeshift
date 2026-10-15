//! Strength estimates for `load` (spec §16.9, ADR 0007).
//!
//! A load with `held:` faces is estimated by cutting the body with planes
//! that separate the faces it acts on from the faces it is held by.
//! Whatever the shape, the material on the load's side of such a cut is in
//! equilibrium with the load alone, so the force and the moment the cut
//! carries are exact. Only connected material counts: a cut's sections
//! carry load where they join a loaded piece to a held one, and `bear`
//! joints join pieces that touch under load (a gate in its notch). How they spread over the cut is beam theory: bending
//! and axial stress linear across it, peak shear 1.5 × the mean, torsion
//! with Saint-Venant's approximate constant. Inner corners raise the
//! stress by a concentration factor from their radius; FDM parts are
//! weaker across their layers and in their infill. The weakest cut
//! decides.
//!
//! It is an estimate for comparing designs and catching the hopeless ones
//! (P4 of the note): no FEA, no buckling, no creep, no fatigue curve. The
//! duty's safety factor stands in for what it leaves out.

use std::collections::BTreeMap;

use crate::geometry::{
    FaceShape, Shape, V2, V3, add, basis, centroid, dot, norm, normalize, scale, sub,
};
use crate::materials::Material;
use crate::{Check, CheckOutcome, Duty, Finding, Fix, Job, ReqKind, Status, num};

/// The faces of one `load`, as indices of the made body's faces.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoadFaces {
    /// The requirement's index in [`Job::requirements`].
    pub req: usize,
    pub on: Vec<u32>,
    pub held: Vec<u32>,
    /// The body's `bear` joints: pairs of faces that touch under load.
    pub bears: Vec<[Vec<u32>; 2]>,
    /// Why there are no faces: `on:` faces a later feature removed.
    pub missing: Option<String>,
}

/// A load as the estimate sees it, in the made orientation.
#[derive(Clone, Debug)]
pub struct LoadCase<'a> {
    /// N.
    pub force: f64,
    /// The direction it acts in (unit), made coordinates; `None`: into its
    /// faces.
    pub dir: Option<V3>,
    pub on: &'a [u32],
    pub held: &'a [u32],
    /// Faces that bear on each other under load (`bear`, §16.9): the
    /// pieces they are on act as one.
    pub bears: &'a [[Vec<u32>; 2]],
    pub duty: Duty,
}

/// What the material takes, MPa, and how it is filled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strength {
    /// In the plane of the layers, or the solid material.
    pub along: f64,
    /// Pulling the layers apart (FDM); `along` for the others.
    pub across: f64,
    /// FDM: the solid shell's thickness (perimeters, mm) and the infill
    /// fraction inside it. `None`: solid.
    pub fill: Option<(f64, f64)>,
}

/// An inner corner at the weakest spot.
#[derive(Clone, Debug, PartialEq)]
pub enum Corner {
    /// Two faces meet in a sharp inner corner.
    Sharp([u32; 2]),
    /// A concave rounded face (a fillet, a hole) of this radius.
    Round { face: u32, radius: f64 },
}

/// The weakest cut found.
#[derive(Clone, Debug, PartialEq)]
pub struct Estimate {
    /// The peak stress, MPa: von Mises of the normal stress (with the
    /// corner's concentration factor) and the shear.
    pub stress: f64,
    /// What the material takes there, MPa.
    pub allowed: f64,
    /// `allowed / stress`.
    pub factor: f64,
    /// The factor the duty wants.
    pub needed: f64,
    /// The point of peak stress, made coordinates.
    pub at: V3,
    /// The cut's normal.
    pub normal: V3,
    /// The cut's area, mm², and its thickness ([`thickness`]).
    pub area: f64,
    pub thickness: f64,
    /// The stress concentration factor at the peak.
    pub kt: f64,
    pub corner: Option<Corner>,
    /// The faces the peak is on, most telling first.
    pub faces: Vec<u32>,
    /// How much the cut lies in a layer: |normal · up|, 1 for a cut along a
    /// layer (the stress then pulls layers apart).
    pub layers: f64,
}

impl Estimate {
    pub fn holds(&self) -> bool {
        self.factor + 1e-9 >= self.needed
    }
}

/// The safety factor a duty wants: margins for what the estimate leaves
/// out (fatigue for a cyclic load, the unknown energy of an impact).
pub fn needed(d: Duty) -> f64 {
    match d {
        Duty::Static => 2.0,
        Duty::Cyclic => 4.0,
        Duty::Impact => 5.0,
    }
}

/// The smallest radius an inner corner counts with: a printed or cut
/// "sharp" corner is never perfectly sharp.
const R_MIN: f64 = 0.2;
/// Cut positions per direction.
const STEPS: usize = 40;

/// The stress concentration factor of an inner corner of radius `r` in a
/// section `t` thick, capped at 3: a rough fit to Peterson's shoulder
/// fillets in bending (about 2.1 at r/t = 0.05, 1.5 at 0.25, 1.25 at 1).
pub fn kt(t: f64, r: f64) -> f64 {
    (1.0 + 0.25 * (t / r.max(R_MIN)).sqrt()).min(3.0)
}

/// The cut normals tried: the axes and the diagonals between them.
fn normals() -> Vec<V3> {
    let h = std::f64::consts::FRAC_1_SQRT_2;
    vec![
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [h, h, 0.0],
        [h, -h, 0.0],
        [h, 0.0, h],
        [h, 0.0, -h],
        [0.0, h, h],
        [0.0, h, -h],
    ]
}

/// A sharp inner edge of the mesh between two faces.
struct Edge {
    a: V3,
    b: V3,
    faces: [u32; 2],
    /// How far the surface turns there, radians: π/2 for a square corner.
    turn: f64,
}

/// Mesh edges where two faces meet in an inner corner sharper than 160deg
/// (their normals more than 20deg apart).
fn inner_edges(s: &Shape) -> Vec<Edge> {
    let adj = crate::geometry::edge_triangles(s);
    let mut out = Vec::new();
    let mut keys: Vec<_> = adj.keys().copied().collect();
    keys.sort_unstable();
    for k in keys {
        let ts = &adj[&k];
        if ts.len() != 2 {
            continue;
        }
        let (t1, t2) = (ts[0], ts[1]);
        let (f1, f2) = (s.face_of_tri[t1], s.face_of_tri[t2]);
        if f1 == f2 {
            continue;
        }
        let (n1, n2) = (s.normal(t1), s.normal(t2));
        if dot(n1, n2) > 20f64.to_radians().cos() {
            continue;
        }
        // concave: the other triangle rises above this one's outside
        let c2 = centroid(s.tri(t2));
        let a = s.positions[k.0 as usize];
        if dot(sub(c2, a), n1) <= 1e-9 {
            continue;
        }
        out.push(Edge {
            a,
            b: s.positions[k.1 as usize],
            faces: [f1.min(f2), f1.max(f2)],
            turn: dot(n1, n2).clamp(-1.0, 1.0).acos(),
        });
    }
    out
}

/// The radius of each concave curved face: from its two triangles whose
/// normals differ most (`c_a + r n_a` and `c_b + r n_b` are the same point
/// on the axis).
fn round_faces(s: &Shape) -> BTreeMap<u32, f64> {
    let shapes = crate::geometry::face_shapes(s);
    let mut tris: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (t, &f) in s.face_of_tri.iter().enumerate() {
        if shapes.get(&f) == Some(&FaceShape::Concave) {
            tris.entry(f).or_default().push(t);
        }
    }
    let mut out = BTreeMap::new();
    for (f, ts) in tris {
        let mut best: Option<(usize, usize)> = None;
        let mut c = 1.0;
        for &a in &ts {
            for &b in &ts {
                let d = dot(s.normal(a), s.normal(b));
                if d < c {
                    c = d;
                    best = Some((a, b));
                }
            }
        }
        let Some((a, b)) = best else { continue };
        let dn = sub(s.normal(b), s.normal(a));
        let l2 = dot(dn, dn);
        if l2 < 1e-6 {
            continue;
        }
        let r = dot(sub(centroid(s.tri(a)), centroid(s.tri(b))), dn) / l2;
        if r > 0.0 {
            out.insert(f, r);
        }
    }
    out
}

fn dist_to_segment(p: V3, a: V3, b: V3) -> f64 {
    let ab = sub(b, a);
    let l2 = dot(ab, ab);
    let t = if l2 < 1e-18 {
        0.0
    } else {
        (dot(sub(p, a), ab) / l2).clamp(0.0, 1.0)
    };
    norm(sub(p, add(a, scale(ab, t))))
}

/// One segment of a cut, oriented with the material on its left seen from
/// the cut's normal.
struct Seg {
    a: V2,
    b: V2,
    a3: V3,
    b3: V3,
    face: u32,
    tri: usize,
}

/// The cut of the mesh by the plane `n · p = d`, in the plane's (u, v).
fn cut(s: &Shape, n: V3, d: f64, u: V3, v: V3) -> Vec<Seg> {
    let mut out = Vec::new();
    for t in 0..s.triangles.len() {
        let p = s.tri(t);
        let h = p.map(|q| dot(n, q) - d);
        let side = h.map(|x| x >= 0.0);
        if side[0] == side[1] && side[1] == side[2] {
            continue;
        }
        let mut pts = Vec::with_capacity(2);
        for (i, j) in [(0, 1), (1, 2), (2, 0)] {
            if side[i] != side[j] {
                let k = h[i] / (h[i] - h[j]);
                pts.push(add(p[i], scale(sub(p[j], p[i]), k)));
            }
        }
        if pts.len() != 2 {
            continue;
        }
        let dir = crate::geometry::cross(n, s.normal(t));
        let (a3, b3) = if dot(sub(pts[1], pts[0]), dir) >= 0.0 {
            (pts[0], pts[1])
        } else {
            (pts[1], pts[0])
        };
        out.push(Seg {
            a: [dot(a3, u), dot(a3, v)],
            b: [dot(b3, u), dot(b3, v)],
            a3,
            b3,
            face: s.face_of_tri[t],
            tri: t,
        });
    }
    out
}

/// A cut's thickness: the short side of the rectangle with its area and
/// perimeter, or 2 × area / perimeter when no rectangle has them (a
/// round section, several pieces).
fn thickness(a: f64, p: f64) -> f64 {
    let h = p / 4.0;
    let disc = h * h - a;
    if disc >= 0.0 {
        h - disc.sqrt()
    } else {
        2.0 * a / p.max(1e-12)
    }
}

/// The area and centroid of the part of a triangle on the `sign` side of
/// the plane `n · p = d`.
fn clipped(tri: [V3; 3], n: V3, d: f64, sign: f64) -> (f64, V3) {
    let h = tri.map(|q| sign * (dot(n, q) - d));
    let mut poly: Vec<V3> = Vec::with_capacity(4);
    for i in 0..3 {
        let j = (i + 1) % 3;
        if h[i] >= 0.0 {
            poly.push(tri[i]);
        }
        if (h[i] >= 0.0) != (h[j] >= 0.0) {
            let k = h[i] / (h[i] - h[j]);
            poly.push(add(tri[i], scale(sub(tri[j], tri[i]), k)));
        }
    }
    let (mut a, mut c) = (0.0, [0.0; 3]);
    for i in 1..poly.len().saturating_sub(1) {
        let t = [poly[0], poly[i], poly[i + 1]];
        let ai = 0.5 * norm(crate::geometry::cross(sub(t[1], t[0]), sub(t[2], t[0])));
        a += ai;
        c = add(c, scale(centroid(t), ai));
    }
    if a > 0.0 {
        (a, scale(c, 1.0 / a))
    } else {
        (0.0, [0.0; 3])
    }
}

/// Area properties of a cut, from its oriented segments (Green's theorem:
/// they needn't be chained into loops).
struct Props {
    area: f64,
    c: V2,
    /// Centroidal ∫y², ∫x², ∫xy.
    ixx: f64,
    iyy: f64,
    ixy: f64,
    perimeter: f64,
}

fn props(segs: &[Seg]) -> Option<Props> {
    let (mut a, mut sx, mut sy, mut ixx, mut iyy, mut ixy, mut per) =
        (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for g in segs {
        let ([x0, y0], [x1, y1]) = (g.a, g.b);
        let cr = x0 * y1 - x1 * y0;
        a += cr / 2.0;
        sx += (x0 + x1) * cr / 6.0;
        sy += (y0 + y1) * cr / 6.0;
        ixx += (y0 * y0 + y0 * y1 + y1 * y1) * cr / 12.0;
        iyy += (x0 * x0 + x0 * x1 + x1 * x1) * cr / 12.0;
        ixy += (x0 * y1 + 2.0 * x0 * y0 + 2.0 * x1 * y1 + x1 * y0) * cr / 24.0;
        per += ((x1 - x0).powi(2) + (y1 - y0).powi(2)).sqrt();
    }
    if a < 1e-6 {
        return None;
    }
    let c = [sx / a, sy / a];
    Some(Props {
        area: a,
        c,
        ixx: ixx - a * c[1] * c[1],
        iyy: iyy - a * c[0] * c[0],
        ixy: ixy - a * c[0] * c[1],
        perimeter: per,
    })
}

/// Union-find over the pieces of a cut: node `2t` is the part of
/// triangle `t` on the plane's positive side, `2t + 1` the part on its
/// negative side.
struct Pieces(Vec<u32>);

impl Pieces {
    fn new(n: usize) -> Self {
        Pieces((0..n as u32).collect())
    }

    fn find(&mut self, mut x: u32) -> u32 {
        while self.0[x as usize] != x {
            let up = self.0[self.0[x as usize] as usize];
            self.0[x as usize] = up;
            x = up;
        }
        x
    }

    fn union(&mut self, a: u32, b: u32) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.0[a.max(b) as usize] = a.min(b);
        }
    }
}

fn node(t: usize, positive: bool) -> u32 {
    (2 * t + usize::from(!positive)) as u32
}

/// One cut of a group of pieces: the plane `n · p = d`, its sections
/// into the anchored pieces, and the group's share of the load `f` at `p`.
struct Cut<'a> {
    n: V3,
    d: f64,
    segs: &'a [Seg],
    f: V3,
    p: V3,
}

/// The weakest point of a cut, kept in `best` when it is weaker.
fn weakest_point(
    c: &Cut,
    m: &Strength,
    edges: &[Edge],
    rounds: &BTreeMap<u32, f64>,
    needed: f64,
    up: V3,
    best: &mut Option<Estimate>,
) {
    let Cut { n, d, segs, f, p } = *c;
    let (u, v) = basis(n);
    let Some(pr) = props(segs) else { return };
    let c3 = add(add(scale(n, d), scale(u, pr.c[0])), scale(v, pr.c[1]));
    let mo = crate::geometry::cross(sub(p, c3), f);
    let axial = dot(f, n);
    let shear = norm(sub(f, scale(n, axial)));
    let (mu, mv, tor) = (dot(mo, u), dot(mo, v), dot(mo, n));
    // σ = N/A + bX + cY with Mu = ∫σY = b Ixy + c Ixx and
    // -Mv = ∫σX = b Iyy + c Ixy
    let det = pr.ixy * pr.ixy - pr.ixx * pr.iyy;
    if det.abs() < 1e-12 {
        return;
    }
    let b = (mu * pr.ixy - pr.ixx * (-mv)) / det;
    let cc = (pr.ixy * (-mv) - pr.iyy * mu) / det;
    let t = thickness(pr.area, pr.perimeter);
    // FDM: the solid shell carries most of it, the infill the rest
    let (ka, kb) = match m.fill {
        Some((shell, rho)) if t > 2.0 * shell => {
            let core = 1.0 - 2.0 * shell / t;
            (1.0 - (1.0 - rho) * core, 1.0 - (1.0 - rho) * core.powi(3))
        }
        _ => (1.0, 1.0),
    };
    let ip = pr.ixx + pr.iyy;
    let j = pr.area.powi(4) / (4.0 * std::f64::consts::PI.powi(2) * ip.max(1e-12));
    let tau = 1.5 * shear / (pr.area * ka) + tor.abs() * t / (j * kb);
    let layers = dot(n, up).abs();
    let c2 = layers * layers;
    let allowed = m.along * (1.0 - c2) + m.across * c2;
    let delta = (0.2 * t).max(0.5);
    for g in segs {
        for (q, q3) in [(g.a, g.a3), (g.b, g.b3)] {
            let (x, y) = (q[0] - pr.c[0], q[1] - pr.c[1]);
            let sigma = axial / (pr.area * ka) + (b * x + cc * y) / kb;
            let (k, corner) = match rounds.get(&g.face) {
                Some(&r) => (
                    kt(t, r),
                    Some(Corner::Round {
                        face: g.face,
                        radius: r,
                    }),
                ),
                // the nearby inner corner that concentrates most: one
                // that turns less concentrates less (a chamfer), and
                // one running along the stress hardly at all (a
                // gusset's sides)
                None => edges
                    .iter()
                    .filter(|e| dist_to_segment(q3, e.a, e.b) <= delta)
                    .map(|e| {
                        let along = dot(normalize(sub(e.b, e.a)), n).abs();
                        let w = (e.turn / std::f64::consts::FRAC_PI_2).min(1.0) * (1.0 - along);
                        (1.0 + (kt(t, 0.0) - 1.0) * w, e)
                    })
                    .filter(|(k, _)| *k > 1.0 + 1e-9)
                    .max_by(|a, b| a.0.total_cmp(&b.0))
                    .map_or((1.0, None), |(k, e)| (k, Some(Corner::Sharp(e.faces)))),
            };
            let vm = ((k * sigma).powi(2) + 3.0 * tau * tau).sqrt();
            if vm < 1e-12 {
                continue;
            }
            let factor = allowed / vm;
            if best.as_ref().is_some_and(|e| e.factor <= factor) {
                continue;
            }
            let mut faces = match &corner {
                Some(Corner::Sharp(fs)) => fs.to_vec(),
                _ => Vec::new(),
            };
            if !faces.contains(&g.face) {
                faces.push(g.face);
            }
            *best = Some(Estimate {
                stress: vm,
                allowed,
                factor,
                needed,
                at: q3,
                normal: n,
                area: pr.area,
                thickness: t,
                kt: k,
                corner,
                faces,
                layers,
            });
        }
    }
}

/// Estimates how well the body takes the load: the weakest of the cuts
/// that separate the load's faces from the faces it is held by.
pub fn estimate(s: &Shape, l: &LoadCase, m: &Strength) -> Result<Estimate, String> {
    let tris = |faces: &[u32]| -> Vec<usize> {
        (0..s.triangles.len())
            .filter(|&t| faces.contains(&s.face_of_tri[t]))
            .collect()
    };
    let on = tris(l.on);
    let held = tris(l.held);
    if on.is_empty() {
        return Err("its `on:` faces aren't on the body as made".into());
    }
    if held.is_empty() {
        return Err("its `held:` faces aren't on the body as made".into());
    }
    // the load's direction, into its faces by default; it is spread
    // evenly over them
    let mut into = [0.0; 3];
    let mut total = 0.0;
    for &t in &on {
        into = sub(into, scale(s.normal(t), s.area(t)));
        total += s.area(t);
    }
    let dir = match l.dir {
        Some(d) => normalize(d),
        None if norm(into) > 1e-9 => normalize(into),
        None => return Err("its faces point every way: write `dir:`".into()),
    };
    let held_pts: Vec<V3> = held
        .iter()
        .flat_map(|&t| s.triangles[t].map(|i| s.positions[i as usize]))
        .collect();

    let edges = inner_edges(s);
    let rounds = round_faces(s);
    let up = [0.0, 0.0, 1.0];
    // the mesh's edges and the triangles on them, for the pieces of a cut
    let mut links: Vec<((u32, u32), Vec<usize>)> =
        crate::geometry::edge_triangles(s).into_iter().collect();
    links.sort_unstable();
    let bear_tris: Vec<Vec<usize>> = l
        .bears
        .iter()
        .map(|[a, b]| {
            (0..s.triangles.len())
                .filter(|&t| a.contains(&s.face_of_tri[t]) || b.contains(&s.face_of_tri[t]))
                .collect()
        })
        .collect();

    // the cuts: evenly spaced along each normal, and through each inner
    // corner (both sides of it), where the weakest section usually is
    let mut corner_pts: BTreeMap<[u32; 2], (V3, f64)> = BTreeMap::new();
    for e in &edges {
        let c = corner_pts.entry(e.faces).or_insert(([0.0; 3], 0.0));
        let len = norm(sub(e.b, e.a));
        c.0 = add(c.0, scale(add(e.a, e.b), 0.5 * len));
        c.1 += len;
    }
    let mut planes: Vec<(V3, f64)> = Vec::new();
    for n in normals() {
        let (lo, hi) = s
            .positions
            .iter()
            .map(|q| dot(n, *q))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| {
                (a.min(x), b.max(x))
            });
        if hi <= lo {
            continue;
        }
        for i in 0..STEPS {
            planes.push((n, lo + (hi - lo) * (i as f64 + 0.5) / STEPS as f64));
        }
        let eps = 1e-4 * (hi - lo);
        for (q, len) in corner_pts.values().take(64) {
            let d = dot(n, scale(*q, 1.0 / len.max(1e-12)));
            planes.push((n, d - eps));
            planes.push((n, d + eps));
        }
    }

    let mut best: Option<Estimate> = None;
    for (n, d) in planes {
        // the held faces on one side; the free side is the other
        let side = |q: &V3| dot(n, *q) - d;
        let held_positive = if held_pts.iter().all(|q| side(q) > 1e-6) {
            true
        } else if held_pts.iter().all(|q| side(q) < -1e-6) {
            false
        } else {
            continue;
        };
        let h: Vec<f64> = s.positions.iter().map(side).collect();
        let tri_sides = |t: usize| {
            let p = s.triangles[t].map(|i| h[i as usize] >= 0.0);
            (p.contains(&true), p.contains(&false))
        };
        // a cut between the faces of a joint would need the joint's own
        // stress, which the estimate doesn't know: not tried
        if bear_tris.iter().any(|ts| {
            let (mut pos, mut neg) = (false, false);
            for &t in ts {
                let (p, q) = tri_sides(t);
                pos |= p;
                neg |= q;
            }
            pos && neg
        }) {
            continue;
        }
        // the pieces on either side: parts of triangles joined across the
        // mesh's edges, and by the joints
        let mut pieces = Pieces::new(2 * s.triangles.len());
        for ((a, b), ts) in &links {
            let (ha, hb) = (h[*a as usize], h[*b as usize]);
            for positive in [true, false] {
                let touches = if positive {
                    ha >= 0.0 || hb >= 0.0
                } else {
                    ha < 0.0 || hb < 0.0
                };
                if touches {
                    for &t in &ts[1..] {
                        pieces.union(node(ts[0], positive), node(t, positive));
                    }
                }
            }
        }
        for ts in bear_tris.iter().filter(|ts| !ts.is_empty()) {
            let positive = tri_sides(ts[0]).0;
            for &t in &ts[1..] {
                pieces.union(node(ts[0], positive), node(t, positive));
            }
        }
        let nodes = 2 * s.triangles.len() as u32;
        let piece: Vec<u32> = (0..nodes).map(|x| pieces.find(x)).collect();
        // pieces holding a `held:` face carry the load away; the others
        // on the held side hang off the free side and go with it
        let anchored: std::collections::BTreeSet<u32> = held
            .iter()
            .map(|&t| piece[node(t, held_positive) as usize])
            .collect();
        let is_anchored = |t: usize| anchored.contains(&piece[node(t, held_positive) as usize]);
        let segs = {
            let (u, v) = basis(n);
            cut(s, n, d, u, v)
        };
        let mut groups = Pieces::new(nodes as usize);
        for g in &segs {
            if !is_anchored(g.tri) {
                groups.union(
                    piece[node(g.tri, !held_positive) as usize],
                    piece[node(g.tri, held_positive) as usize],
                );
            }
        }
        let group: Vec<u32> = piece.iter().map(|&r| groups.find(r)).collect();
        // each group's share of the load acts at the centroid of its part
        // of the faces, and only its cuts into anchored pieces carry it
        let mut share: BTreeMap<u32, (f64, V3)> = BTreeMap::new();
        for &t in &on {
            for positive in [!held_positive, held_positive] {
                if positive == held_positive && is_anchored(t) {
                    continue;
                }
                let (a, c) = clipped(s.tri(t), n, d, if positive { 1.0 } else { -1.0 });
                if a <= 0.0 {
                    continue;
                }
                let e = share
                    .entry(group[node(t, positive) as usize])
                    .or_insert((0.0, [0.0; 3]));
                e.0 += a;
                e.1 = add(e.1, scale(c, a));
            }
        }
        let mut by_group: BTreeMap<u32, Vec<Seg>> = BTreeMap::new();
        for g in segs {
            if is_anchored(g.tri) {
                by_group
                    .entry(group[node(g.tri, !held_positive) as usize])
                    .or_default()
                    .push(g);
            }
        }
        for (gr, (a_free, m_free)) in share {
            if a_free < 1e-9 * total.max(1.0) {
                continue;
            }
            let Some(segs) = by_group.get(&gr) else {
                continue;
            };
            let p = scale(m_free, 1.0 / a_free);
            let f = scale(dir, l.force * (a_free / total).min(1.0));
            weakest_point(
                &Cut { n, d, segs, f, p },
                m,
                &edges,
                &rounds,
                needed(l.duty),
                up,
                &mut best,
            );
        }
    }
    best.ok_or_else(|| "no cut through the body separates its `on:` faces from `held:`".into())
}

/// A number for a report: two significant digits, at most one decimal.
fn sig(v: f64) -> String {
    if v >= 10.0 {
        num(v.round())
    } else {
        num((v * 10.0).round() / 10.0)
    }
}

/// The estimates of a job's loads, and the `strength` rule.
#[derive(Clone, Debug, Default)]
pub struct Assessment {
    /// Per requirement index: the estimate, or why there is none. Absent
    /// for requirements that aren't loads.
    pub results: BTreeMap<usize, Result<Estimate, String>>,
    /// The material's name, for notes.
    material: String,
    anisotropic: bool,
    check: Option<Check>,
}

/// Turns a model direction by `rotate` (radians, x then y then z), as
/// the evaluator turns the body for making.
fn turn(p: V3, r: [f64; 3]) -> V3 {
    let (s, c) = r[0].sin_cos();
    let p = [p[0], p[1] * c - p[2] * s, p[1] * s + p[2] * c];
    let (s, c) = r[1].sin_cos();
    let p = [p[0] * c + p[2] * s, p[1], -p[0] * s + p[2] * c];
    let (s, c) = r[2].sin_cos();
    [p[0] * c - p[1] * s, p[0] * s + p[1] * c, p[2]]
}

/// What a material takes, MPa: along and across the layers when the
/// process builds in layers (FDM), else solid.
pub fn strength_of(m: &Material, layered: bool, fill: Option<(f64, f64)>) -> Strength {
    Strength {
        along: m.strength,
        across: if layered {
            m.layer_strength
        } else {
            m.strength
        },
        fill,
    }
}

/// Estimates every load of `job` with `held:` faces, in `material`.
pub fn assess(
    job: &Job,
    material: Option<&Material>,
    layered: bool,
    fill: Option<(f64, f64)>,
) -> Assessment {
    let mut a = Assessment {
        material: material.map(|m| m.name.clone()).unwrap_or_default(),
        anisotropic: layered && material.is_some_and(|m| m.layer_strength < m.strength),
        ..Assessment::default()
    };
    let loads: Vec<usize> = job
        .requirements
        .iter()
        .enumerate()
        .filter(|(_, r)| matches!(r.kind, ReqKind::Load { .. }))
        .map(|(i, _)| i)
        .collect();
    if loads.is_empty() {
        return a;
    }
    let rotate = job.overrides.rotate.unwrap_or([0.0; 3]);
    for &i in &loads {
        let r = &job.requirements[i];
        let ReqKind::Load {
            force,
            duty,
            dir,
            held,
            ..
        } = &r.kind
        else {
            continue;
        };
        let res = (|| {
            if !held {
                return Err(
                    "no strength estimate: write `held:` with the faces it is held by".to_string(),
                );
            }
            let faces = job
                .loads
                .iter()
                .find(|l| l.req == i)
                .ok_or("no strength estimate: its faces are unknown")?;
            if let Some(m) = &faces.missing {
                return Err(m.clone());
            }
            let shape = job
                .shape
                .ok_or("no strength estimate: the body has no mesh")?;
            let m = material.ok_or("no strength estimate without a material")?;
            estimate(
                shape,
                &LoadCase {
                    force: *force,
                    dir: dir.map(|d| turn(d, rotate)),
                    on: &faces.on,
                    held: &faces.held,
                    bears: &faces.bears,
                    duty: *duty,
                },
                &strength_of(m, layered, fill),
            )
        })();
        a.results.insert(i, res);
    }
    let mut findings = Vec::new();
    // the weakest relative to what its duty wants
    let mut weakest: Option<(f64, f64)> = None;
    for (&i, res) in &a.results {
        let Ok(e) = res else { continue };
        if weakest.is_none_or(|(f, n)| e.factor / e.needed < f / n) {
            weakest = Some((e.factor, e.needed));
        }
        if e.holds() {
            continue;
        }
        let r = &job.requirements[i];
        let shape = job.shape.expect("an estimate has a shape");
        findings.push(Finding {
            rule: "strength",
            message: format!("`{}`: {}", r.name, a.describe(e, shape)),
            faces: e.faces.clone(),
            help: Some(match &e.corner {
                Some(Corner::Sharp(_)) => {
                    "a gusset or a fillet in the corner, or a thicker section (`makeshift remedies`)".into()
                }
                _ => "a thicker or deeper section, or a stronger material".into(),
            }),
            fix: Some(Fix::Strength {
                load: r.name.clone(),
                thickness: e.thickness,
                // bending goes with the thickness squared
                thicker: e.thickness * (e.needed / e.factor).sqrt(),
                corner: match &e.corner {
                    Some(Corner::Sharp(f)) => Some(*f),
                    _ => None,
                },
                radius: match &e.corner {
                    Some(Corner::Round { radius, .. }) => Some(*radius),
                    _ => None,
                },
                layered: a.anisotropic && e.layers > 0.5,
            }),
        });
    }
    let estimated = a.results.values().filter(|r| r.is_ok()).count();
    a.check = Some(Check {
        rule: "strength",
        title: "loads hold, estimated".into(),
        outcome: if !findings.is_empty() {
            CheckOutcome::Fail
        } else if estimated == 0 {
            CheckOutcome::NotChecked
        } else {
            CheckOutcome::Pass
        },
        note: match (estimated, weakest) {
            (0, _) => Some("no load says where it is `held:`".into()),
            (_, Some((f, n))) => Some(format!("weakest factor {}, {} wanted", sig(f), sig(n))),
            _ => None,
        },
        findings,
    });
    a
}

impl Assessment {
    /// The `strength` rule, when the body has loads.
    pub fn check(&self) -> Option<Check> {
        self.check.clone()
    }

    /// One line on an estimate.
    fn describe(&self, e: &Estimate, s: &Shape) -> String {
        let at = match &e.corner {
            Some(Corner::Sharp([a, b])) => format!(
                "the sharp inner corner between {} and {} (×{} for the corner)",
                s.face_name(*a),
                s.face_name(*b),
                sig(e.kt)
            ),
            Some(Corner::Round { face, radius }) => format!(
                "{}, r {}mm (×{} for the curve)",
                s.face_name(*face),
                sig(*radius),
                sig(e.kt)
            ),
            None => e
                .faces
                .first()
                .map(|f| s.face_name(*f))
                .unwrap_or_else(|| "a face".into()),
        };
        let layers = if self.anisotropic && e.layers > 0.5 {
            " across the layers"
        } else {
            ""
        };
        format!(
            "about {} MPa at {at}, where {}{layers} takes about {} MPa: factor {}, {} wanted",
            sig(e.stress),
            self.material,
            sig(e.allowed),
            sig(e.factor),
            sig(e.needed)
        )
    }

    /// The status of load requirement `i`, with its notes.
    pub fn status(&self, i: usize, shape: Option<&Shape>, notes: &mut Vec<String>) -> Status {
        match self.results.get(&i) {
            Some(Ok(e)) => {
                let s = shape.expect("an estimate has a shape");
                notes.push(format!("estimate: {}", self.describe(e, s)));
                notes.push(format!(
                    "a beam estimate of the cut at {} mm²{}, not a test",
                    sig(e.area),
                    if e.thickness > 0.0 {
                        format!(", {}mm thick", sig(e.thickness))
                    } else {
                        String::new()
                    }
                ));
                if e.holds() {
                    Status::Estimated
                } else {
                    Status::Violated
                }
            }
            Some(Err(why)) => {
                notes.push(why.clone());
                Status::Unverified
            }
            None => {
                notes.push("no strength estimate for this shape".into());
                Status::Unverified
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The triangles of a simple counter-clockwise polygon, by ear clipping.
    fn ears(p: &[[f64; 2]]) -> Vec<[u32; 3]> {
        let cross = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| {
            (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
        };
        let mut idx: Vec<usize> = (0..p.len()).collect();
        let mut out = Vec::new();
        while idx.len() > 3 {
            let k = idx.len();
            let ear = (0..k)
                .find(|&i| {
                    let (a, b, c) = (idx[(i + k - 1) % k], idx[i], idx[(i + 1) % k]);
                    cross(p[a], p[b], p[c]) > 1e-12
                        && idx.iter().all(|&j| {
                            j == a
                                || j == b
                                || j == c
                                || cross(p[a], p[b], p[j]) < 0.0
                                || cross(p[b], p[c], p[j]) < 0.0
                                || cross(p[c], p[a], p[j]) < 0.0
                        })
                })
                .expect("an ear");
            out.push([idx[(ear + k - 1) % k], idx[ear], idx[(ear + 1) % k]].map(|i| i as u32));
            idx.remove(ear);
        }
        out.push([idx[0], idx[1], idx[2]].map(|i| i as u32));
        out
    }

    /// A prism: the outline (in x, z, counter-clockwise) from y = 0 to `w`. Face 0
    /// is at y = 0, face 1 at y = w, then one per side.
    fn prism(outline: &[[f64; 2]], w: f64) -> Shape {
        let n = outline.len();
        let mut positions = Vec::new();
        for y in [0.0, w] {
            for p in outline {
                positions.push([p[0], y, p[1]]);
            }
        }
        let mut triangles = Vec::new();
        let mut face_of_tri = Vec::new();
        for [a, b, c] in ears(outline) {
            triangles.push([a, c, b]);
            face_of_tri.push(0);
            triangles.push([n as u32 + a, n as u32 + b, n as u32 + c]);
            face_of_tri.push(1);
        }
        for i in 0..n {
            let j = (i + 1) % n;
            let (a, b, c, d) = (i as u32, j as u32, (n + j) as u32, (n + i) as u32);
            triangles.push([a, b, c]);
            triangles.push([a, c, d]);
            face_of_tri.extend([2 + i as u32; 2]);
        }
        // the windings above face inwards
        for t in &mut triangles {
            t.swap(1, 2);
        }
        let s = Shape {
            positions,
            triangles,
            face_of_tri,
            faces: vec![Default::default(); n + 2],
        };
        assert!(s.volume() > 0.0, "outward normals");
        s
    }

    fn cuboids(b: &[(V3, V3)]) -> Shape {
        let ([x0, _, z0], [x1, w, z1]) = b[0];
        prism(&[[x0, z0], [x1, z0], [x1, z1], [x0, z1]], w)
    }

    const PLA: Strength = Strength {
        along: 45.0,
        across: 20.0,
        fill: None,
    };

    /// A cantilever 100 long (x), 10 wide (y), 10 high (z), held at x = 0,
    /// loaded on its end face downwards.
    fn beam() -> Shape {
        cuboids(&[([0.0, 0.0, 0.0], [100.0, 10.0, 10.0])])
    }

    fn face_at(s: &Shape, n: V3) -> u32 {
        (0..s.triangles.len())
            .find(|&t| dot(s.normal(t), n) > 0.999)
            .map(|t| s.face_of_tri[t])
            .unwrap()
    }

    #[test]
    fn a_cantilever_matches_beam_theory() {
        let s = beam();
        let on = [face_at(&s, [1.0, 0.0, 0.0])];
        let held = [face_at(&s, [-1.0, 0.0, 0.0])];
        let e = estimate(
            &s,
            &LoadCase {
                force: 10.0,
                dir: Some([0.0, 0.0, -1.0]),
                on: &on,
                held: &held,
                bears: &[],
                duty: Duty::Static,
            },
            &Strength {
                across: 45.0,
                ..PLA
            },
        )
        .unwrap();
        // M at the root ≈ 10N × 100mm, S = b h² / 6 = 166.7mm³: 6 MPa (the
        // first cut is 1.25mm from the wall)
        let m = 10.0 * (100.0 - 100.0 * 0.5 / STEPS as f64);
        let sigma = m / (10.0 * 100.0 / 6.0);
        assert!((e.stress - sigma).abs() / sigma < 0.02, "{e:?}");
        assert!((e.factor - 45.0 / e.stress).abs() < 1e-9);
        assert!(e.holds());
        assert_eq!(e.kt, 1.0);
    }

    #[test]
    fn layers_weaken_a_beam_pulled_across_them() {
        // standing upright, the beam's root cut is a layer
        let s = cuboids(&[([0.0, 0.0, 0.0], [10.0, 10.0, 100.0])]);
        let on = [face_at(&s, [0.0, 0.0, 1.0])];
        let held = [face_at(&s, [0.0, 0.0, -1.0])];
        let lc = LoadCase {
            force: 10.0,
            dir: Some([1.0, 0.0, 0.0]),
            on: &on,
            held: &held,
            bears: &[],
            duty: Duty::Static,
        };
        let e = estimate(&s, &lc, &PLA).unwrap();
        assert!((e.allowed - 20.0).abs() < 1e-9, "{e:?}");
        assert!((e.layers - 1.0).abs() < 1e-9);
    }

    #[test]
    fn an_l_bracket_peaks_in_its_inner_corner() {
        // a wall plate x ∈ [0, 5], z ∈ [0, 50]; a shelf z ∈ [0, 5] out to 40
        let s = prism(
            &[
                [5.0, 5.0],
                [5.0, 50.0],
                [0.0, 50.0],
                [0.0, 0.0],
                [40.0, 0.0],
                [40.0, 5.0],
            ],
            20.0,
        );
        let on = [face_at_point(&s, [1.0, 0.0, 0.0], [40.0, 10.0, 2.5])];
        let held = [face_at(&s, [-1.0, 0.0, 0.0])];
        let e = estimate(
            &s,
            &LoadCase {
                force: 50.0,
                dir: Some([0.0, 0.0, -1.0]),
                on: &on,
                held: &held,
                bears: &[],
                duty: Duty::Static,
            },
            &PLA,
        )
        .unwrap();
        assert!(matches!(e.corner, Some(Corner::Sharp(_))), "{e:?}");
        assert!(e.kt > 2.0);
        // the shelf's root: M = 50N × 35mm, S = 20 × 25 / 6
        let sigma = 50.0 * 35.0 / (20.0 * 25.0 / 6.0);
        assert!(e.stress > sigma * 2.0, "{e:?}");
    }

    #[test]
    fn a_load_up_to_the_corner_is_shared_by_the_cuts() {
        let s = prism(
            &[
                [5.0, 5.0],
                [5.0, 50.0],
                [0.0, 50.0],
                [0.0, 0.0],
                [40.0, 0.0],
                [40.0, 5.0],
            ],
            20.0,
        );
        // the shelf's top, from the corner out
        let on = [face_at_point(&s, [0.0, 0.0, 1.0], [20.0, 10.0, 5.0])];
        let held = [face_at(&s, [-1.0, 0.0, 0.0])];
        let e = estimate(
            &s,
            &LoadCase {
                force: 50.0,
                dir: None,
                on: &on,
                held: &held,
                bears: &[],
                duty: Duty::Static,
            },
            &Strength {
                across: 45.0,
                ..PLA
            },
        )
        .unwrap();
        // at the root, the whole load at the shelf's middle: M = 50N × 17.5
        let sigma = 50.0 * 17.5 / (20.0 * 25.0 / 6.0);
        assert!(matches!(e.corner, Some(Corner::Sharp(_))), "{e:?}");
        assert!((e.stress / e.kt - sigma).abs() / sigma < 0.05, "{e:?}");
    }

    fn face_at_point(s: &Shape, n: V3, p: V3) -> u32 {
        (0..s.triangles.len())
            .find(|&t| {
                dot(s.normal(t), n) > 0.999 && (dot(sub(centroid(s.tri(t)), p), n)).abs() < 1e-6
            })
            .map(|t| s.face_of_tri[t])
            .unwrap()
    }

    #[test]
    fn no_cut_between_overlapping_faces() {
        let s = beam();
        let top = [face_at(&s, [0.0, 0.0, 1.0])];
        let e = estimate(
            &s,
            &LoadCase {
                force: 10.0,
                dir: None,
                on: &top,
                held: &top,
                bears: &[],
                duty: Duty::Static,
            },
            &PLA,
        );
        assert!(e.unwrap_err().contains("no cut"));
    }

    #[test]
    fn infill_weakens_a_thick_section() {
        let s = beam();
        let on = [face_at(&s, [1.0, 0.0, 0.0])];
        let held = [face_at(&s, [-1.0, 0.0, 0.0])];
        let lc = LoadCase {
            force: 10.0,
            dir: Some([0.0, 0.0, -1.0]),
            on: &on,
            held: &held,
            bears: &[],
            duty: Duty::Static,
        };
        let solid = estimate(&s, &lc, &PLA).unwrap();
        let filled = estimate(
            &s,
            &lc,
            &Strength {
                fill: Some((1.0, 0.2)),
                ..PLA
            },
        )
        .unwrap();
        // 10mm thick, a 1mm shell, 20 % infill: 1 - 0.8 × 0.8³ = 0.59 of
        // a solid section in bending
        assert!((solid.thickness - 10.0).abs() < 1e-6, "{solid:?}");
        assert!(
            (solid.stress / filled.stress - 0.5904).abs() < 0.02,
            "{solid:?} {filled:?}"
        );
    }

    /// A beam out from a wall with a tongue above it, fixed to the wall
    /// only, and a post at the beam's tip 1mm from the tongue's end.
    /// Faces: 3 the beam's end, 5 the post's side facing the tongue, 9
    /// the tongue's end, 11 the wall's back.
    fn fork() -> Shape {
        prism(
            &[
                [0.0, 0.0],
                [100.0, 0.0],
                [100.0, 30.0],
                [97.0, 30.0],
                [97.0, 10.0],
                [5.0, 10.0],
                [5.0, 20.0],
                [96.0, 20.0],
                [96.0, 30.0],
                [0.0, 30.0],
            ],
            10.0,
        )
    }

    fn fork_load(bears: &[[Vec<u32>; 2]]) -> Estimate {
        let s = fork();
        estimate(
            &s,
            &LoadCase {
                force: 100.0,
                dir: Some([0.0, 0.0, 1.0]),
                on: &[3],
                held: &[11],
                bears,
                duty: Duty::Static,
            },
            &Strength {
                across: 45.0,
                ..PLA
            },
        )
        .unwrap()
    }

    #[test]
    fn a_tongue_fixed_at_one_end_carries_nothing() {
        // the beam alone takes the bending: M ≈ 100N × 95mm at its root,
        // S = 10 × 10² / 6
        let e = fork_load(&[]);
        let sigma = 100.0 * 94.0 / (10.0 * 100.0 / 6.0);
        assert!(e.stress / e.kt > sigma * 0.95, "{e:?}");
    }

    #[test]
    fn a_tongue_bearing_on_the_tip_shares_the_load() {
        // pushed up, the post bears on the tongue's end: the beam and the
        // tongue bend as one deep section
        let alone = fork_load(&[]);
        let joined = fork_load(&[[vec![9], vec![5]]]);
        assert!(joined.stress < alone.stress * 0.5, "{alone:?} {joined:?}");
    }

    #[test]
    fn concentration_factors() {
        assert_eq!(kt(50.0, 0.0), 3.0);
        assert!((kt(5.0, 0.0) - 2.25).abs() < 1e-12);
        assert!((kt(4.0, 4.0) - 1.25).abs() < 1e-12);
        assert!(kt(4.0, 2.0) > kt(4.0, 4.0));
    }
}
