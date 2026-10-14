//! The evaluated body as plain data, and the measurements process rules
//! make on it (spec §16.5): wall thickness by ray casting, downward faces,
//! whether it is a constant-thickness plate, and a plate's outline.
//!
//! The evaluator hands over a triangle mesh in the orientation the body is
//! made in, with the B-rep face of each triangle and how the source names
//! that face. Nothing here knows the kernel.

pub type V3 = [f64; 3];
pub type V2 = [f64; 2];

/// A body as a process sees it.
#[derive(Clone, Debug, Default)]
pub struct Shape {
    pub positions: Vec<V3>,
    /// Counter-clockwise seen from outside.
    pub triangles: Vec<[u32; 3]>,
    /// The B-rep face of each triangle.
    pub face_of_tri: Vec<u32>,
    /// Per B-rep face, by index.
    pub faces: Vec<Face>,
}

/// How the source names a face, for messages.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Face {
    /// The generator reference: `b.side(seat)`, `tower.left`.
    pub reference: Option<String>,
    /// 1-based line of the feature that made it.
    pub line: Option<u32>,
}

impl Shape {
    /// `` `b.side(seat)` (line 33) ``, or `a face` when the source doesn't
    /// name it.
    pub fn face_name(&self, f: u32) -> String {
        match self.faces.get(f as usize) {
            Some(Face {
                reference: Some(r),
                line: Some(l),
            }) => format!("`{r}` (line {l})"),
            Some(Face {
                reference: Some(r),
                line: None,
            }) => format!("`{r}`"),
            _ => "a face".into(),
        }
    }

    /// The names of several faces, each once, in order.
    pub fn face_names(&self, faces: &[u32]) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for &f in faces {
            let n = self.face_name(f);
            if !out.contains(&n) {
                out.push(n);
            }
        }
        out
    }

    pub(crate) fn tri(&self, t: usize) -> [V3; 3] {
        self.triangles[t].map(|i| self.positions[i as usize])
    }

    pub(crate) fn normal(&self, t: usize) -> V3 {
        let [a, b, c] = self.tri(t);
        normalize(cross(sub(b, a), sub(c, a)))
    }

    pub(crate) fn area(&self, t: usize) -> f64 {
        let [a, b, c] = self.tri(t);
        0.5 * norm(cross(sub(b, a), sub(c, a)))
    }

    pub fn bbox(&self) -> (V3, V3) {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for p in &self.positions {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        (lo, hi)
    }

    /// Enclosed volume, mm³.
    pub fn volume(&self) -> f64 {
        (0..self.triangles.len())
            .map(|t| {
                let [a, b, c] = self.tri(t);
                dot(a, cross(b, c)) / 6.0
            })
            .sum()
    }
}

// --- wall thickness -------------------------------------------------------

/// The thinnest spot found from one face to another.
#[derive(Clone, Debug, PartialEq)]
pub struct Thin {
    /// mm.
    pub thickness: f64,
    /// The face the ray started on, and the face it left the body through.
    pub from: u32,
    pub to: u32,
    pub at: V3,
}

/// Wall thickness: from points on every triangle, a ray goes straight into
/// the material, and the distance to where it leaves is the local
/// thickness. Returns, per pair of faces, the thinnest spot below
/// `limit`, thinnest first; and the thinnest spot overall.
pub fn thin_walls(s: &Shape, limit: f64) -> (Vec<Thin>, Option<Thin>) {
    thin_from(s, limit, |_| true)
}

fn thin_from(s: &Shape, limit: f64, start: impl Fn(usize) -> bool) -> (Vec<Thin>, Option<Thin>) {
    let bvh = Bvh::new(s);
    let mut pairs: Vec<Thin> = Vec::new();
    let mut thinnest: Option<Thin> = None;
    for t in 0..s.triangles.len() {
        let area = s.area(t);
        if area < 1e-9 || !start(t) {
            continue;
        }
        let n = s.normal(t);
        let dir = [-n[0], -n[1], -n[2]];
        for p in samples(s.tri(t), area) {
            let o = add(p, scale(dir, 1e-5));
            // tessellation leaves slivers where faces meet tangentially (a
            // fillet's foot): hits closer than the mesh resolves are noise,
            // and the ray goes on through them
            let Some((d, hit)) = bvh.first_hit(s, o, dir, MESH_NOISE) else {
                continue;
            };
            // the ray must leave the body there, not enter it again
            if dot(s.normal(hit), dir) <= 0.0 {
                continue;
            }
            let thin = Thin {
                thickness: d + 1e-5,
                from: s.face_of_tri[t],
                to: s.face_of_tri[hit],
                at: p,
            };
            if thinnest
                .as_ref()
                .is_none_or(|x| thin.thickness < x.thickness)
            {
                thinnest = Some(thin.clone());
            }
            if thin.thickness >= limit {
                continue;
            }
            let key = (thin.from.min(thin.to), thin.from.max(thin.to));
            match pairs
                .iter_mut()
                .find(|x| (x.from.min(x.to), x.from.max(x.to)) == key)
            {
                Some(x) if thin.thickness < x.thickness => *x = thin,
                Some(_) => {}
                None => pairs.push(thin),
            }
        }
    }
    pairs.sort_by(|a, b| {
        a.thickness
            .total_cmp(&b.thickness)
            .then(a.from.cmp(&b.from))
            .then(a.to.cmp(&b.to))
    });
    (pairs, thinnest)
}

/// Below this a measured thickness is the mesh's, not the body's, mm.
const MESH_NOISE: f64 = 0.05;

/// Sample points on a triangle, about one per 2 mm × 2 mm (at most 136).
pub(crate) fn samples([a, b, c]: [V3; 3], area: f64) -> Vec<V3> {
    let k = ((area.sqrt() / 2.0).ceil() as usize).clamp(1, 16);
    let at = |u: f64, v: f64| {
        let w = 1.0 - u - v;
        [
            w * a[0] + u * b[0] + v * c[0],
            w * a[1] + u * b[1] + v * c[1],
            w * a[2] + u * b[2] + v * c[2],
        ]
    };
    let kf = k as f64;
    let mut out = Vec::new();
    for i in 0..k {
        for j in 0..k - i {
            out.push(at((i as f64 + 1.0 / 3.0) / kf, (j as f64 + 1.0 / 3.0) / kf));
            if i + j + 1 < k {
                out.push(at((i as f64 + 2.0 / 3.0) / kf, (j as f64 + 2.0 / 3.0) / kf));
            }
        }
    }
    out
}

// --- overhangs ------------------------------------------------------------

/// A face that points down more steeply than the limit.
#[derive(Clone, Debug, PartialEq)]
pub struct Overhang {
    pub face: u32,
    /// The steepest part, in degrees from vertical (90 is a ceiling).
    pub angle: f64,
    /// The overhanging area, mm².
    pub area: f64,
    /// The narrower horizontal extent of the overhanging part, mm: the span
    /// a bridge would have to cross.
    pub span: f64,
    /// A hole's ceiling (a concave face) or a flat ceiling: held at both
    /// ends when it is narrow enough, so it can be bridged.
    pub bridgeable: bool,
}

/// Faces that overhang more than `max` degrees from vertical, with the
/// build direction +z. Faces resting on the bed (z = the lowest point)
/// don't count, nor overhanging parts under 1 mm².
pub fn overhangs(s: &Shape, max: f64) -> Vec<Overhang> {
    let limit = max.to_radians().sin() + 1e-3;
    let zmin = s.bbox().0[2];
    let mut flagged: std::collections::BTreeMap<u32, Vec<usize>> = Default::default();
    for t in 0..s.triangles.len() {
        let down = -s.normal(t)[2];
        if down <= limit {
            continue;
        }
        if down > 0.999 && s.tri(t).iter().all(|p| p[2] <= zmin + 1e-3) {
            continue;
        }
        flagged.entry(s.face_of_tri[t]).or_default().push(t);
    }
    let shapes = face_shapes(s);
    let adjacent = edge_triangles(s);
    let mut out = Vec::new();
    for (f, ts) in flagged {
        let area: f64 = ts.iter().map(|&t| s.area(t)).sum();
        if area < 1.0 {
            continue;
        }
        let down = ts.iter().map(|&t| -s.normal(t)[2]).fold(0.0, f64::max);
        let shape = shapes.get(&f).copied().unwrap_or(FaceShape::Convex);
        let extent = |dir: V3| {
            let (lo, hi) = ts
                .iter()
                .flat_map(|&t| s.tri(t))
                .map(|p| dot(p, dir))
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| {
                    (a.min(x), b.max(x))
                });
            hi - lo
        };
        let (x, y) = (extent([1.0, 0.0, 0.0]), extent([0.0, 1.0, 0.0]));
        let span = match shape {
            // a flat ceiling is held where walls go down from its edges
            FaceShape::Planar => planar_span(s, &adjacent, f, &ts),
            // a hole's ceiling is held along its axis: the span is across it
            _ => match cylinder_axis(s, &ts) {
                Some(a) if a[2].abs() < 0.3 => extent(normalize(cross(a, [0.0, 0.0, 1.0]))),
                _ => x.max(y),
            },
        };
        out.push(Overhang {
            face: f,
            angle: (down.clamp(-1.0, 1.0).asin().to_degrees() * 10.0).round() / 10.0,
            area,
            span,
            bridgeable: shape != FaceShape::Convex,
        });
    }
    out
}

/// For each undirected edge, the triangles that use it.
pub(crate) fn edge_triangles(s: &Shape) -> std::collections::HashMap<(u32, u32), Vec<usize>> {
    let mut m: std::collections::HashMap<(u32, u32), Vec<usize>> = Default::default();
    for (t, tri) in s.triangles.iter().enumerate() {
        for (a, b) in [(tri[0], tri[1]), (tri[1], tri[2]), (tri[2], tri[0])] {
            m.entry((a.min(b), a.max(b))).or_default().push(t);
        }
    }
    m
}

/// How far a flat ceiling has to bridge: for each of its points, the
/// distance between the supports on either side along x or y, whichever is
/// shorter; the worst point counts. A support is an edge of the ceiling
/// where a wall goes down from it. Infinite when some point is held on one
/// side only (a cantilever).
fn planar_span(
    s: &Shape,
    adjacent: &std::collections::HashMap<(u32, u32), Vec<usize>>,
    face: u32,
    ts: &[usize],
) -> f64 {
    let mut supports: Vec<(V2, V2)> = Vec::new();
    for &t in ts {
        let tri = s.triangles[t];
        for (a, b) in [(tri[0], tri[1]), (tri[1], tri[2]), (tri[2], tri[0])] {
            let Some(ns) = adjacent.get(&(a.min(b), a.max(b))) else {
                continue;
            };
            for &o in ns {
                if o == t || s.face_of_tri[o] == face {
                    continue;
                }
                let ot = s.triangles[o];
                let Some(&c) = ot.iter().find(|&&v| v != a && v != b) else {
                    continue;
                };
                let (pa, pb, pc) = (
                    s.positions[a as usize],
                    s.positions[b as usize],
                    s.positions[c as usize],
                );
                if pc[2] < pa[2].min(pb[2]) - 1e-6 {
                    supports.push(([pa[0], pa[1]], [pb[0], pb[1]]));
                }
            }
        }
    }
    // distance along a ray from c to the nearest support
    let reach = |c: V2, d: V2| -> f64 {
        let mut best = f64::INFINITY;
        for &(p, q) in &supports {
            let e = [q[0] - p[0], q[1] - p[1]];
            let den = d[0] * e[1] - d[1] * e[0];
            if den.abs() < 1e-12 {
                continue;
            }
            let w = [p[0] - c[0], p[1] - c[1]];
            let t = (w[0] * e[1] - w[1] * e[0]) / den;
            let u = (w[0] * d[1] - w[1] * d[0]) / den;
            if t > 1e-9 && (-1e-9..=1.0 + 1e-9).contains(&u) {
                best = best.min(t);
            }
        }
        best
    };
    let mut worst: f64 = 0.0;
    for &t in ts {
        for p in samples(s.tri(t), s.area(t)) {
            let c = [p[0], p[1]];
            let along = |d: V2| reach(c, d) + reach(c, [-d[0], -d[1]]);
            worst = worst.max(along([1.0, 0.0]).min(along([0.0, 1.0])));
        }
    }
    worst
}

/// The axis of a cylindrical patch: perpendicular to all its normals.
/// `None` when the normals don't share one (a sphere, a flat patch).
fn cylinder_axis(s: &Shape, ts: &[usize]) -> Option<V3> {
    let ns: Vec<V3> = ts.iter().map(|&t| s.normal(t)).collect();
    let (mut best, mut c) = (None, 1.0);
    for a in &ns {
        for b in &ns {
            let d = dot(*a, *b);
            if d < c {
                c = d;
                best = Some(cross(*a, *b));
            }
        }
    }
    let ax = normalize(best?);
    if norm(ax) < 0.5 || ns.iter().any(|n| dot(*n, ax).abs() > 0.05) {
        return None;
    }
    Some(ax)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FaceShape {
    Planar,
    Concave,
    Convex,
}

/// Whether each face is flat, or curves towards the inside (a hole) or the
/// outside (a boss).
pub(crate) fn face_shapes(s: &Shape) -> std::collections::BTreeMap<u32, FaceShape> {
    let mut tris: std::collections::BTreeMap<u32, Vec<usize>> = Default::default();
    for (t, &f) in s.face_of_tri.iter().enumerate() {
        tris.entry(f).or_default().push(t);
    }
    tris.into_iter()
        .map(|(f, ts)| {
            let n0 = s.normal(ts[0]);
            if ts.iter().all(|&t| dot(s.normal(t), n0) > 1.0 - 1e-6) {
                return (f, FaceShape::Planar);
            }
            let mut c = [0.0; 3];
            let mut w = 0.0;
            for &t in &ts {
                let a = s.area(t);
                c = add(c, scale(centroid(s.tri(t)), a));
                w += a;
            }
            let c = scale(c, 1.0 / w.max(1e-12));
            let side: f64 = ts
                .iter()
                .map(|&t| dot(sub(c, centroid(s.tri(t))), s.normal(t)) * s.area(t))
                .sum();
            (
                f,
                if side > 0.0 {
                    FaceShape::Concave
                } else {
                    FaceShape::Convex
                },
            )
        })
        .collect()
}

// --- plates ---------------------------------------------------------------

/// A body that is a flat plate of constant thickness: what a laser cuts.
#[derive(Clone, Debug, PartialEq)]
pub struct Plate {
    /// The plate's normal; the outline is seen from this side.
    pub normal: V3,
    pub thickness: f64,
    /// In-plane axes of the outline: `v = normal × u`.
    pub u: V3,
    pub v: V3,
    /// `normal · p` of the top face.
    pub top: f64,
}

/// Why a body is not a plate.
#[derive(Clone, Debug, PartialEq)]
pub enum NotPlate {
    Empty,
    /// Faces that are neither parallel nor perpendicular to the plate:
    /// chamfers, fillets on the faces, slanted sides.
    Slanted(Vec<u32>),
    /// Faces parallel to the plate between its top and bottom: pockets,
    /// steps, bosses.
    Steps(Vec<u32>),
}

/// Whether the body is a constant-thickness plate. Its plane is the one of
/// its largest flat face.
pub fn plate(s: &Shape) -> Result<Plate, NotPlate> {
    if s.triangles.is_empty() {
        return Err(NotPlate::Empty);
    }
    let shapes = face_shapes(s);
    let mut area: std::collections::BTreeMap<u32, (f64, V3)> = Default::default();
    for t in 0..s.triangles.len() {
        let f = s.face_of_tri[t];
        if shapes.get(&f) == Some(&FaceShape::Planar) {
            let e = area.entry(f).or_insert((0.0, s.normal(t)));
            e.0 += s.area(t);
        }
    }
    let Some((_, (_, n))) = area
        .iter()
        .max_by(|a, b| a.1.0.total_cmp(&b.1.0).then(b.0.cmp(a.0)))
    else {
        return Err(NotPlate::Slanted(Vec::new()));
    };
    let n = canonical(*n);
    let mut slanted = Vec::new();
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    let mut caps = Vec::new();
    for t in 0..s.triangles.len() {
        let c = dot(s.normal(t), n);
        if c.abs() > 1.0 - 1e-6 {
            let h = dot(centroid(s.tri(t)), n);
            lo = lo.min(h);
            hi = hi.max(h);
            caps.push((t, h));
        } else if c.abs() > 1e-3 {
            slanted.push(s.face_of_tri[t]);
        }
    }
    let dedup = |mut v: Vec<u32>| {
        v.sort();
        v.dedup();
        v
    };
    if !slanted.is_empty() {
        return Err(NotPlate::Slanted(dedup(slanted)));
    }
    let steps: Vec<u32> = caps
        .iter()
        .filter(|(_, h)| (h - lo).abs() > 1e-4 && (h - hi).abs() > 1e-4)
        .map(|(t, _)| s.face_of_tri[*t])
        .collect();
    if !steps.is_empty() {
        return Err(NotPlate::Steps(dedup(steps)));
    }
    let (u, v) = basis(n);
    Ok(Plate {
        normal: n,
        thickness: hi - lo,
        u,
        v,
        top: hi,
    })
}

/// The narrowest web of a plate: the in-plane thickness, measured from its
/// side faces. Like [`thin_walls`], but only from faces perpendicular to
/// the plate.
pub fn thin_webs(s: &Shape, p: &Plate, limit: f64) -> (Vec<Thin>, Option<Thin>) {
    thin_from(s, limit, |t| dot(s.normal(t), p.normal).abs() < 1e-3)
}

/// One closed contour of a plate's outline, in the plate's (u, v) plane.
#[derive(Clone, Debug, PartialEq)]
pub struct Contour {
    pub points: Vec<V2>,
    /// An inner contour: a hole or cut-out.
    pub inner: bool,
}

/// The plate's outline: the boundary of its top face, as closed contours.
/// Inner contours come first (a laser cuts them before the part comes
/// loose), then outer ones; each group from left to right.
pub fn outline(s: &Shape, p: &Plate) -> Vec<Contour> {
    use std::collections::{BTreeMap, BTreeSet};
    let mut edges: BTreeSet<(u32, u32)> = BTreeSet::new();
    for t in 0..s.triangles.len() {
        if dot(s.normal(t), p.normal) > 1.0 - 1e-6
            && (dot(centroid(s.tri(t)), p.normal) - p.top).abs() < 1e-4
        {
            let [a, b, c] = s.triangles[t];
            for e in [(a, b), (b, c), (c, a)] {
                edges.insert(e);
            }
        }
    }
    let mut next: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for &(a, b) in &edges {
        if !edges.contains(&(b, a)) {
            next.entry(a).or_default().push(b);
        }
    }
    let uv = |i: u32| {
        let q = s.positions[i as usize];
        [dot(q, p.u), dot(q, p.v)]
    };
    let mut out = Vec::new();
    while let Some((&start, _)) = next.iter().find(|(_, v)| !v.is_empty()) {
        let mut loop_ = vec![start];
        let mut at = start;
        while let Some(n) = next
            .get_mut(&at)
            .and_then(|v| (!v.is_empty()).then(|| v.remove(0)))
        {
            if n == start {
                break;
            }
            loop_.push(n);
            at = n;
        }
        let pts = simplify(loop_.into_iter().map(uv).collect());
        if pts.len() < 3 {
            continue;
        }
        let inner = signed_area(&pts) < 0.0;
        out.push(Contour { points: pts, inner });
    }
    let key = |c: &Contour| {
        let lo = c
            .points
            .iter()
            .fold([f64::INFINITY; 2], |m, p| [m[0].min(p[0]), m[1].min(p[1])]);
        (!c.inner, lo)
    };
    out.sort_by(|a, b| {
        let (ia, la) = key(a);
        let (ib, lb) = key(b);
        ia.cmp(&ib)
            .then(la[0].total_cmp(&lb[0]))
            .then(la[1].total_cmp(&lb[1]))
    });
    // each contour starts at its lowest-left point, so the output doesn't
    // depend on the mesh's vertex order
    for c in &mut out {
        let i = (0..c.points.len())
            .min_by(|&a, &b| {
                let (p, q) = (c.points[a], c.points[b]);
                p[0].total_cmp(&q[0]).then(p[1].total_cmp(&q[1]))
            })
            .unwrap_or(0);
        c.points.rotate_left(i);
    }
    out
}

/// Drops points on a straight line between their neighbours.
pub(crate) fn simplify(pts: Vec<V2>) -> Vec<V2> {
    let n = pts.len();
    if n < 4 {
        return pts;
    }
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let a = pts[(i + n - 1) % n];
        let b = pts[i];
        let c = pts[(i + 1) % n];
        let cr = (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]);
        let len = ((c[0] - a[0]).powi(2) + (c[1] - a[1]).powi(2)).sqrt();
        if cr.abs() > 1e-9 * len.max(1.0) {
            out.push(b);
        }
    }
    out
}

pub(crate) fn signed_area(p: &[V2]) -> f64 {
    let n = p.len();
    (0..n)
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum::<f64>()
        / 2.0
}

/// A plate normal pointing the conventional way: the first non-zero of its
/// z, y, x components is positive, so a plate lying flat is seen from above.
fn canonical(n: V3) -> V3 {
    for k in [2, 1, 0] {
        if n[k].abs() > 1e-6 {
            return if n[k] > 0.0 { n } else { scale(n, -1.0) };
        }
    }
    n
}

/// In-plane axes for a normal: u is the world axis least aligned with it,
/// made perpendicular (x first on ties), so a plate in xy keeps x and y.
pub(crate) fn basis(n: V3) -> (V3, V3) {
    let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let mut best = axes[0];
    let mut c = f64::INFINITY;
    for a in axes {
        let d = dot(a, n).abs();
        if d < c - 1e-9 {
            c = d;
            best = a;
        }
    }
    let u = normalize(sub(best, scale(n, dot(best, n))));
    let v = cross(n, u);
    (u, v)
}

// --- cups -----------------------------------------------------------------

/// A hollow open upwards as made, walled in on every side: on a resin
/// printer, whose film is above the layer being cured, each peel pulls a
/// vacuum in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Cup {
    /// The floor's face.
    pub face: u32,
    /// The walled-in floor area, mm².
    pub area: f64,
}

/// Floors (faces pointing up, below the top) from which a ray straight up
/// leaves the body while rays in eight horizontal directions all hit it:
/// the bottom of a cup. Floors under `min_area` don't count. Largest
/// first.
pub fn cups(s: &Shape, min_area: f64) -> Vec<Cup> {
    if s.triangles.is_empty() {
        return Vec::new();
    }
    let bvh = Bvh::new(s);
    let top = s.bbox().1[2];
    let dirs: Vec<V3> = (0..8)
        .map(|k| {
            let a = std::f64::consts::TAU * k as f64 / 8.0 + 0.1;
            [a.cos(), a.sin(), 0.0]
        })
        .collect();
    let mut area: std::collections::BTreeMap<u32, f64> = Default::default();
    for t in 0..s.triangles.len() {
        if s.normal(t)[2] < 1.0 - 1e-6 {
            continue;
        }
        let tri = s.tri(t);
        if tri.iter().all(|p| p[2] >= top - 1e-4) {
            continue;
        }
        let a = s.area(t);
        let pts = samples(tri, a);
        let each = a / pts.len() as f64;
        for p in pts {
            let o = [p[0], p[1], p[2] + 0.01];
            if bvh.first_hit(s, o, [0.0, 0.0, 1.0], 1e-6).is_some() {
                continue;
            }
            if dirs.iter().all(|d| bvh.first_hit(s, o, *d, 1e-6).is_some()) {
                *area.entry(s.face_of_tri[t]).or_default() += each;
            }
        }
    }
    let mut out: Vec<Cup> = area
        .into_iter()
        .filter(|(_, a)| *a >= min_area)
        .map(|(face, area)| Cup { face, area })
        .collect();
    out.sort_by(|a, b| b.area.total_cmp(&a.area).then(a.face.cmp(&b.face)));
    out
}

// --- closed voids -----------------------------------------------------------

/// A cavity with material all around it: resin or powder stays trapped in
/// it.
#[derive(Clone, Debug, PartialEq)]
pub struct Void {
    /// mm³.
    pub volume: f64,
    /// The B-rep faces around it, in order.
    pub faces: Vec<u32>,
    /// Its lowest point as made: where a drain hole works best.
    pub lowest: V3,
}

/// The body's closed voids: the connected parts of its surface (vertices
/// joined by position) that enclose a negative volume, because their
/// normals point into the cavity, away from the material. Largest first.
pub fn closed_voids(s: &Shape) -> Vec<Void> {
    use std::collections::HashMap;
    let key = |p: V3| p.map(|x| (x * 1e5).round() as i64);
    let mut ids: HashMap<[i64; 3], usize> = HashMap::new();
    let vert: Vec<usize> = s
        .positions
        .iter()
        .map(|&p| {
            let n = ids.len();
            *ids.entry(key(p)).or_insert(n)
        })
        .collect();
    let mut parent: Vec<usize> = (0..ids.len()).collect();
    fn find(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for t in &s.triangles {
        let a = find(&mut parent, vert[t[0] as usize]);
        for &v in &t[1..] {
            let b = find(&mut parent, vert[v as usize]);
            if a != b {
                parent[b] = a;
            }
        }
    }
    let mut parts: std::collections::BTreeMap<usize, (f64, Vec<u32>, V3)> = Default::default();
    for (t, tri) in s.triangles.iter().enumerate() {
        let root = find(&mut parent, vert[tri[0] as usize]);
        let [a, b, c] = s.tri(t);
        let e = parts
            .entry(root)
            .or_insert((0.0, Vec::new(), [f64::INFINITY; 3]));
        e.0 += dot(a, cross(b, c)) / 6.0;
        e.1.push(s.face_of_tri[t]);
        for q in [a, b, c] {
            if q[2] < e.2[2] {
                e.2 = q;
            }
        }
    }
    let mut out: Vec<Void> = parts
        .into_values()
        .filter(|(v, _, _)| *v < -1e-6)
        .map(|(v, mut faces, lowest)| {
            faces.sort();
            faces.dedup();
            Void {
                volume: -v,
                faces,
                lowest,
            }
        })
        .collect();
    out.sort_by(|a, b| b.volume.total_cmp(&a.volume).then(a.faces.cmp(&b.faces)));
    out
}

// --- ray casting ------------------------------------------------------------

/// A bounding volume hierarchy over the triangles, for ray casts.
pub(crate) struct Bvh {
    nodes: Vec<Node>,
    order: Vec<u32>,
}

struct Node {
    lo: V3,
    hi: V3,
    /// Leaf: `count > 0`, triangles `order[first..first + count]`;
    /// inner: children at `first` and `first + 1`.
    first: u32,
    count: u32,
}

impl Bvh {
    pub(crate) fn new(s: &Shape) -> Bvh {
        let mut order: Vec<u32> = (0..s.triangles.len() as u32).collect();
        let cents: Vec<V3> = (0..s.triangles.len()).map(|t| centroid(s.tri(t))).collect();
        let mut nodes = vec![Node {
            lo: [0.0; 3],
            hi: [0.0; 3],
            first: 0,
            count: 0,
        }];
        let mut stack = vec![(0usize, 0usize, order.len())];
        while let Some((ni, a, b)) = stack.pop() {
            let mut lo = [f64::INFINITY; 3];
            let mut hi = [f64::NEG_INFINITY; 3];
            for &t in &order[a..b] {
                for p in s.tri(t as usize) {
                    for k in 0..3 {
                        lo[k] = lo[k].min(p[k]);
                        hi[k] = hi[k].max(p[k]);
                    }
                }
            }
            nodes[ni].lo = lo;
            nodes[ni].hi = hi;
            if b - a <= 4 {
                nodes[ni].first = a as u32;
                nodes[ni].count = (b - a) as u32;
                continue;
            }
            let ext = sub(hi, lo);
            let k = if ext[0] >= ext[1] && ext[0] >= ext[2] {
                0
            } else if ext[1] >= ext[2] {
                1
            } else {
                2
            };
            order[a..b].sort_by(|&x, &y| {
                cents[x as usize][k]
                    .total_cmp(&cents[y as usize][k])
                    .then(x.cmp(&y))
            });
            let m = (a + b) / 2;
            let first = nodes.len();
            for _ in 0..2 {
                nodes.push(Node {
                    lo: [0.0; 3],
                    hi: [0.0; 3],
                    first: 0,
                    count: 0,
                });
            }
            nodes[ni].first = first as u32;
            stack.push((first, a, m));
            stack.push((first + 1, m, b));
        }
        Bvh { nodes, order }
    }

    /// The nearest triangle the ray from `o` along `d` hits beyond `min`.
    pub(crate) fn first_hit(&self, s: &Shape, o: V3, d: V3, min: f64) -> Option<(f64, usize)> {
        let inv = d.map(|x| if x.abs() > 1e-15 { 1.0 / x } else { 1e15 });
        let mut best: Option<(f64, usize)> = None;
        let mut stack = vec![0usize];
        while let Some(ni) = stack.pop() {
            let n = &self.nodes[ni];
            let limit = best.map_or(f64::INFINITY, |b| b.0);
            if !slab(n.lo, n.hi, o, inv, limit) {
                continue;
            }
            if n.count > 0 {
                for &t in &self.order[n.first as usize..(n.first + n.count) as usize] {
                    if let Some(h) = intersect(s.tri(t as usize), o, d)
                        && h > min
                        && best.is_none_or(|b| h < b.0)
                    {
                        best = Some((h, t as usize));
                    }
                }
            } else {
                stack.push(n.first as usize);
                stack.push(n.first as usize + 1);
            }
        }
        best
    }
}

fn slab(lo: V3, hi: V3, o: V3, inv: V3, limit: f64) -> bool {
    let mut t0 = 0.0f64;
    let mut t1 = limit;
    for k in 0..3 {
        let a = (lo[k] - 1e-9 - o[k]) * inv[k];
        let b = (hi[k] + 1e-9 - o[k]) * inv[k];
        t0 = t0.max(a.min(b));
        t1 = t1.min(a.max(b));
    }
    t0 <= t1
}

/// Möller–Trumbore: the ray parameter of the hit, if any.
fn intersect([a, b, c]: [V3; 3], o: V3, d: V3) -> Option<f64> {
    let e1 = sub(b, a);
    let e2 = sub(c, a);
    let p = cross(d, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-14 {
        return None;
    }
    let inv = 1.0 / det;
    let s = sub(o, a);
    let u = dot(s, p) * inv;
    if !(-1e-9..=1.0 + 1e-9).contains(&u) {
        return None;
    }
    let q = cross(s, e1);
    let v = dot(d, q) * inv;
    if v < -1e-9 || u + v > 1.0 + 1e-9 {
        return None;
    }
    Some(dot(e2, q) * inv)
}

// --- vector helpers ---------------------------------------------------------

pub(crate) fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub(crate) fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub(crate) fn scale(a: V3, k: f64) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
pub(crate) fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub(crate) fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub(crate) fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}
pub(crate) fn normalize(a: V3) -> V3 {
    let l = norm(a);
    if l > 0.0 { scale(a, 1.0 / l) } else { [0.0; 3] }
}
pub(crate) fn centroid([a, b, c]: [V3; 3]) -> V3 {
    scale(add(add(a, b), c), 1.0 / 3.0)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// An axis-aligned box as a mesh, one face per side (bottom, top, -y,
    /// +x, +y, -x), counter-clockwise from outside.
    pub fn cuboid(lo: V3, hi: V3) -> Shape {
        let p = |x: usize, y: usize, z: usize| {
            [
                if x == 0 { lo[0] } else { hi[0] },
                if y == 0 { lo[1] } else { hi[1] },
                if z == 0 { lo[2] } else { hi[2] },
            ]
        };
        let positions: Vec<V3> = (0..8)
            .map(|i| p(i & 1, (i >> 1) & 1, (i >> 2) & 1))
            .collect();
        let quads: [[u32; 4]; 6] = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [1, 3, 7, 5],
            [3, 2, 6, 7],
            [2, 0, 4, 6],
        ];
        let mut triangles = Vec::new();
        let mut face_of_tri = Vec::new();
        for (f, q) in quads.iter().enumerate() {
            triangles.push([q[0], q[1], q[2]]);
            triangles.push([q[0], q[2], q[3]]);
            face_of_tri.extend([f as u32, f as u32]);
        }
        Shape {
            positions,
            triangles,
            face_of_tri,
            faces: vec![Face::default(); 6],
        }
    }

    #[test]
    fn a_hollow_cube_has_one_void() {
        let mut s = cuboid([0.0; 3], [10.0; 3]);
        assert!(closed_voids(&s).is_empty());
        // an inner cube, turned inside out, is the cavity
        let inner = cuboid([3.0; 3], [7.0; 3]);
        let base = s.positions.len() as u32;
        s.positions.extend(inner.positions.iter().copied());
        s.triangles.extend(
            inner
                .triangles
                .iter()
                .map(|t| [t[0] + base, t[2] + base, t[1] + base]),
        );
        s.face_of_tri
            .extend(inner.face_of_tri.iter().map(|f| f + 6));
        let v = closed_voids(&s);
        assert_eq!(v.len(), 1, "{v:?}");
        assert!((v[0].volume - 64.0).abs() < 1e-9);
        assert_eq!(v[0].faces, vec![6, 7, 8, 9, 10, 11]);
        assert_eq!(v[0].lowest[2], 3.0);
    }

    #[test]
    fn a_cuboid_is_measured() {
        let s = cuboid([0.0; 3], [20.0, 10.0, 1.0]);
        assert!((s.volume() - 200.0).abs() < 1e-9);
        let (pairs, thinnest) = thin_walls(&s, 1.2);
        let t = thinnest.unwrap();
        assert!((t.thickness - 1.0).abs() < 1e-6, "{t:?}");
        assert_eq!(pairs.len(), 1);
        assert_eq!(
            (
                pairs[0].from.min(pairs[0].to),
                pairs[0].from.max(pairs[0].to)
            ),
            (0, 1)
        );
        let (pairs, _) = thin_walls(&s, 0.5);
        assert!(pairs.is_empty());
    }

    #[test]
    fn a_cuboid_is_a_plate_with_one_outline() {
        let s = cuboid([0.0; 3], [20.0, 10.0, 3.0]);
        let p = plate(&s).unwrap();
        assert_eq!(p.normal, [0.0, 0.0, 1.0]);
        assert!((p.thickness - 3.0).abs() < 1e-9);
        let o = outline(&s, &p);
        assert_eq!(o.len(), 1);
        assert!(!o[0].inner);
        assert_eq!(
            o[0].points,
            vec![[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [0.0, 10.0]]
        );
        // the same box standing up is a plate in xz
        let s = cuboid([0.0; 3], [20.0, 3.0, 10.0]);
        let p = plate(&s).unwrap();
        assert_eq!(p.normal, [0.0, 1.0, 0.0]);
    }

    #[test]
    fn a_floating_ceiling_overhangs() {
        // a box lifted off the bed by another one below part of it
        let mut s = cuboid([0.0, 0.0, 5.0], [20.0, 20.0, 8.0]);
        let below = cuboid([0.0, 0.0, 0.0], [2.0, 2.0, 5.0]);
        let off = s.positions.len() as u32;
        s.positions.extend(below.positions);
        s.triangles
            .extend(below.triangles.iter().map(|t| t.map(|i| i + off)));
        s.face_of_tri
            .extend(below.face_of_tri.iter().map(|f| f + 6));
        s.faces.extend(below.faces);
        let o = overhangs(&s, 45.0);
        assert_eq!(o.len(), 1, "{o:?}");
        assert_eq!(o[0].face, 0);
        assert_eq!(o[0].angle, 90.0);
        // nothing holds it: no wall goes down from its edges
        assert!(o[0].span.is_infinite());
        assert!(o[0].bridgeable);
        assert!(overhangs(&cuboid([0.0; 3], [5.0; 3]), 45.0).is_empty());
    }
}
