//! Chaining unordered 2D curve pieces (a planar section's edges) into
//! oriented loops of [`Seg`]s, kernel-free and deterministic.
//!
//! See [`crate::Kernel::section`] for the order and orientation of the
//! result.

use crate::{Seg, Vec2};
use std::cmp::Ordering;
use std::f64::consts::TAU;

/// What a [`Piece`]'s points mean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PieceKind {
    /// `points = [a, b]`.
    Line,
    /// A circular arc, `points = [a, m, b]`.
    Arc,
    /// A polyline sampled from another curve.
    Sampled,
}

/// One curve of a section, from vertex `v0` to vertex `v1` (indices into
/// the vertex list given to [`chain`], or `None` when the curve has no
/// vertex there; its end point is used then).
#[derive(Clone, Debug)]
pub struct Piece {
    pub kind: PieceKind,
    pub points: Vec<Vec2>,
    pub v0: Option<usize>,
    pub v1: Option<usize>,
}

/// Chain `pieces` into loops (see [`crate::Kernel::section`]). End points
/// closer than `1e-6 × max(1, extent)` are the same vertex.
pub fn chain(vertices: &[Vec2], pieces: &[Piece]) -> Vec<Vec<Seg>> {
    // vertices: the given ones, then the ends of pieces without one
    let mut verts: Vec<Vec2> = vertices.to_vec();
    let mut ends: Vec<(usize, usize)> = Vec::new();
    let mut pieces: Vec<Piece> = pieces
        .iter()
        .filter(|p| p.points.len() >= 2 && p.points.iter().flatten().all(|c| c.is_finite()))
        .cloned()
        .collect();
    for p in &pieces {
        let mut end = |v: Option<usize>, pt: Vec2| match v {
            Some(i) if i < verts.len() => i,
            _ => {
                verts.push(pt);
                verts.len() - 1
            }
        };
        let a = end(p.v0, p.points[0]);
        let b = end(p.v1, p.points[p.points.len() - 1]);
        ends.push((a, b));
    }
    let rep = merge_vertices(&verts);
    for (p, e) in pieces.iter_mut().zip(ends.iter_mut()) {
        *e = (rep[e.0], rep[e.1]);
        // exact end points, so consecutive segments chain exactly
        let n = p.points.len();
        p.points[0] = verts[e.0];
        p.points[n - 1] = verts[e.1];
    }

    // vertex -> incident pieces, in piece order
    let mut inc: Vec<Vec<usize>> = vec![Vec::new(); verts.len()];
    for (i, &(a, b)) in ends.iter().enumerate() {
        inc[a].push(i);
        if b != a {
            inc[b].push(i);
        }
    }
    let mut used = vec![false; pieces.len()];
    let mut chains: Vec<(Vec<(usize, bool)>, bool)> = Vec::new();
    let walk = |start: usize, from: usize, used: &mut Vec<bool>| {
        let mut out = Vec::new();
        let (mut piece, mut at) = (start, from);
        loop {
            used[piece] = true;
            let (a, b) = ends[piece];
            let fwd = a == at;
            out.push((piece, fwd));
            at = if fwd { b } else { a };
            if at == from {
                return (out, true);
            }
            match inc[at].iter().copied().find(|&q| !used[q]) {
                Some(q) => piece = q,
                None => return (out, false),
            }
        }
    };
    // open chains from their ends first, then the closed loops
    for v in 0..verts.len() {
        if inc[v].len() % 2 == 1 {
            while let Some(q) = inc[v].iter().copied().find(|&q| !used[q]) {
                chains.push(walk(q, v, &mut used));
            }
        }
    }
    for q in 0..pieces.len() {
        if !used[q] {
            chains.push(walk(q, ends[q].0, &mut used));
        }
    }

    struct Loop {
        segs: Vec<Seg>,
        area: f64,
        poly: Vec<Vec2>,
    }
    let mut closed: Vec<Loop> = Vec::new();
    let mut open: Vec<Vec<Seg>> = Vec::new();
    for (ch, is_closed) in chains {
        let mut segs = Vec::new();
        for (q, fwd) in ch {
            let mut pts = pieces[q].points.clone();
            if !fwd {
                pts.reverse();
            }
            push_segs(&mut segs, pieces[q].kind, &pts);
        }
        if segs.is_empty() {
            continue;
        }
        if is_closed {
            let area = signed_area(&segs);
            let poly = polyline(&segs);
            closed.push(Loop { segs, area, poly });
        } else {
            // start at the end with the smaller point
            if cmp_pt(seg_b(&segs[segs.len() - 1]), seg_a(&segs[0])) == Ordering::Less {
                segs = reversed(&segs);
            }
            set_tag(&mut segs[0], "open");
            open.push(segs);
        }
    }
    // orientation by nesting depth: outer CCW, holes CW
    let depths: Vec<usize> = (0..closed.len())
        .map(|i| {
            let p = seg_a(&closed[i].segs[0]);
            (0..closed.len())
                .filter(|&j| j != i && inside(p, &closed[j].poly))
                .count()
        })
        .collect();
    for (l, d) in closed.iter_mut().zip(depths) {
        let want_ccw = d % 2 == 0;
        if (l.area > 0.0) != want_ccw {
            l.segs = reversed(&l.segs);
            l.area = -l.area;
        }
        l.segs = rotate_to_smallest(std::mem::take(&mut l.segs));
    }
    closed.sort_by(|x, y| {
        y.area
            .abs()
            .total_cmp(&x.area.abs())
            .then_with(|| cmp_pt(seg_a(&x.segs[0]), seg_a(&y.segs[0])))
    });
    closed
        .into_iter()
        .map(|l| l.segs)
        .chain(open)
        .collect()
}

/// For each vertex, the lowest-index vertex within tolerance of it
/// (transitively, by a sweep along x).
fn merge_vertices(v: &[Vec2]) -> Vec<usize> {
    let ext = v
        .iter()
        .flatten()
        .fold(0.0f64, |m, c| m.max(c.abs()))
        .max(1.0);
    let tol = 1e-6 * ext;
    let mut parent: Vec<usize> = (0..v.len()).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    let mut order: Vec<usize> = (0..v.len()).collect();
    order.sort_by(|&a, &b| v[a][0].total_cmp(&v[b][0]).then(a.cmp(&b)));
    for (k, &i) in order.iter().enumerate() {
        for &j in &order[k + 1..] {
            if v[j][0] - v[i][0] > tol {
                break;
            }
            if (v[j][1] - v[i][1]).abs() <= tol && dist(v[i], v[j]) <= tol {
                let (ri, rj) = (root(&mut parent, i), root(&mut parent, j));
                let (lo, hi) = (ri.min(rj), ri.max(rj));
                parent[hi] = lo;
            }
        }
    }
    (0..v.len()).map(|i| root(&mut parent, i)).collect()
}

fn dist(a: Vec2, b: Vec2) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

fn cmp_pt(a: Vec2, b: Vec2) -> Ordering {
    a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1]))
}

fn push_segs(out: &mut Vec<Seg>, kind: PieceKind, pts: &[Vec2]) {
    match kind {
        PieceKind::Line => out.push(Seg::Line {
            a: pts[0],
            b: pts[pts.len() - 1],
            tag: String::new(),
        }),
        PieceKind::Arc if pts.len() == 3 => out.push(Seg::Arc {
            a: pts[0],
            m: pts[1],
            b: pts[2],
            tag: String::new(),
        }),
        PieceKind::Arc | PieceKind::Sampled => {
            for w in pts.windows(2) {
                if w[0] != w[1] {
                    out.push(Seg::Line {
                        a: w[0],
                        b: w[1],
                        tag: "sampled".into(),
                    });
                }
            }
        }
    }
}

fn seg_a(s: &Seg) -> Vec2 {
    match s {
        Seg::Line { a, .. } | Seg::Arc { a, .. } | Seg::Bezier { a, .. } => *a,
    }
}

fn seg_b(s: &Seg) -> Vec2 {
    match s {
        Seg::Line { b, .. } | Seg::Arc { b, .. } | Seg::Bezier { b, .. } => *b,
    }
}

fn set_tag(s: &mut Seg, t: &str) {
    match s {
        Seg::Line { tag, .. } | Seg::Arc { tag, .. } | Seg::Bezier { tag, .. } => *tag = t.into(),
    }
}

fn reversed(segs: &[Seg]) -> Vec<Seg> {
    segs.iter()
        .rev()
        .map(|s| match s.clone() {
            Seg::Line { a, b, tag } => Seg::Line { a: b, b: a, tag },
            Seg::Arc { a, m, b, tag } => Seg::Arc { a: b, m, b: a, tag },
            Seg::Bezier { a, c1, c2, b, tag } => Seg::Bezier {
                a: b,
                c1: c2,
                c2: c1,
                b: a,
                tag,
            },
        })
        .collect()
}

fn rotate_to_smallest(mut segs: Vec<Seg>) -> Vec<Seg> {
    let k = (0..segs.len())
        .min_by(|&i, &j| cmp_pt(seg_a(&segs[i]), seg_a(&segs[j])).then(i.cmp(&j)))
        .unwrap_or(0);
    segs.rotate_left(k);
    segs
}

/// Centre, radius and signed sweep (positive = counter-clockwise) of the
/// arc from `a` through `m` to `b`; `None` if the points are collinear.
pub(crate) fn arc_geometry(a: Vec2, m: Vec2, b: Vec2) -> Option<(Vec2, f64, f64, f64)> {
    let d = 2.0 * (a[0] * (m[1] - b[1]) + m[0] * (b[1] - a[1]) + b[0] * (a[1] - m[1]));
    let scale = dist(a, m).max(dist(m, b)).max(dist(a, b));
    if d.abs() <= 1e-12 * scale * scale {
        return None;
    }
    let sq = |p: Vec2| p[0] * p[0] + p[1] * p[1];
    let cx = (sq(a) * (m[1] - b[1]) + sq(m) * (b[1] - a[1]) + sq(b) * (a[1] - m[1])) / d;
    let cy = (sq(a) * (b[0] - m[0]) + sq(m) * (a[0] - b[0]) + sq(b) * (m[0] - a[0])) / d;
    let c = [cx, cy];
    let r = dist(c, a);
    let ang = |p: Vec2| (p[1] - cy).atan2(p[0] - cx);
    let norm = |x: f64| x.rem_euclid(TAU);
    let (ta, tm, tb) = (ang(a), ang(m), ang(b));
    let (dm, db) = (norm(tm - ta), norm(tb - ta));
    let sweep = if dm <= db { db } else { -(TAU - db) };
    Some((c, r, ta, sweep))
}

/// Signed area enclosed by a closed chain of segments (CCW positive).
fn signed_area(segs: &[Seg]) -> f64 {
    let cross = |a: Vec2, b: Vec2| a[0] * b[1] - a[1] * b[0];
    let mut s = 0.0;
    for seg in segs {
        let (a, b) = (seg_a(seg), seg_b(seg));
        s += 0.5 * cross(a, b);
        if let Seg::Arc { a, m, b, .. } = seg
            && let Some((_, r, _, phi)) = arc_geometry(*a, *m, *b)
        {
            s += 0.5 * r * r * (phi - phi.sin());
        }
    }
    s
}

/// The chain as a polyline, arcs sampled (for containment tests).
fn polyline(segs: &[Seg]) -> Vec<Vec2> {
    let mut out = Vec::new();
    for seg in segs {
        out.push(seg_a(seg));
        if let Seg::Arc { a, m, b, .. } = seg {
            match arc_geometry(*a, *m, *b) {
                Some((c, r, t0, phi)) => {
                    for k in 1..16 {
                        let t = t0 + phi * k as f64 / 16.0;
                        out.push([c[0] + r * t.cos(), c[1] + r * t.sin()]);
                    }
                }
                None => out.push(*m),
            }
        }
    }
    out
}

/// Even-odd point-in-polygon test.
fn inside(p: Vec2, poly: &[Vec2]) -> bool {
    let mut c = false;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let x = a[0] + (p[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
            if p[0] < x {
                c = !c;
            }
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(a: Vec2, b: Vec2) -> Piece {
        Piece {
            kind: PieceKind::Line,
            points: vec![a, b],
            v0: None,
            v1: None,
        }
    }

    #[test]
    fn square_with_a_round_hole() {
        let s = 1.0 / 2f64.sqrt();
        let pieces = vec![
            line([10.0, 0.0], [10.0, 10.0]),
            line([0.0, 0.0], [10.0, 0.0]),
            line([0.0, 10.0], [0.0, 0.0]),
            line([10.0, 10.0], [0.0, 10.0]),
            // a circle of radius 2 about (5, 5), as two arcs, counter-clockwise
            Piece {
                kind: PieceKind::Arc,
                points: vec![[7.0, 5.0], [5.0 + 2.0 * s, 5.0 + 2.0 * s], [3.0, 5.0]],
                v0: None,
                v1: None,
            },
            Piece {
                kind: PieceKind::Arc,
                points: vec![[3.0, 5.0], [5.0, 3.0], [7.0, 5.0]],
                v0: None,
                v1: None,
            },
        ];
        let loops = chain(&[], &pieces);
        assert_eq!(loops.len(), 2);
        assert_eq!(loops[0].len(), 4);
        assert_eq!(seg_a(&loops[0][0]), [0.0, 0.0]);
        assert!((signed_area(&loops[0]) - 100.0).abs() < 1e-9);
        let hole = signed_area(&loops[1]);
        assert!(
            (hole + std::f64::consts::PI * 4.0).abs() < 1e-9,
            "hole {hole}"
        );
        assert_eq!(seg_a(&loops[1][0]), [3.0, 5.0]);
        // chained exactly
        for l in &loops {
            for k in 0..l.len() {
                assert_eq!(seg_b(&l[k]), seg_a(&l[(k + 1) % l.len()]));
            }
        }
    }

    #[test]
    fn open_chains_are_tagged() {
        let loops = chain(
            &[],
            &[line([1.0, 0.0], [2.0, 0.0]), line([2.0, 0.0], [2.0, 1.0])],
        );
        assert_eq!(loops.len(), 1);
        assert!(matches!(&loops[0][0], Seg::Line { a, tag, .. } if *a == [1.0, 0.0] && tag == "open"));
    }

    #[test]
    fn arc_geometry_signs() {
        let (_, r, _, phi) = arc_geometry([1.0, 0.0], [0.0, 1.0], [-1.0, 0.0]).unwrap();
        assert!((r - 1.0).abs() < 1e-12 && (phi - std::f64::consts::PI).abs() < 1e-12);
        let (_, _, _, phi) = arc_geometry([1.0, 0.0], [0.0, -1.0], [-1.0, 0.0]).unwrap();
        assert!((phi + std::f64::consts::PI).abs() < 1e-12);
    }
}
