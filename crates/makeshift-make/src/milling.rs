//! 2.5D milling geometry for the router (spec §16.5): whether a body can be
//! milled from the top with a flat end mill, its pocket levels, its
//! horizontal cross-sections, inner corner radii and narrow gaps.
//!
//! The body is as made (`make … rotate:` applied), resting on z = 0, cut
//! from stock of its full height. Floors are up-facing horizontal faces,
//! walls vertical ones; anything else a flat end mill can't make.

use std::collections::BTreeMap;

use crate::geometry::{
    Bvh, Shape, V2, V3, add, centroid, dot, norm, normalize, samples, scale, signed_area,
};

/// A body that can be milled from the top.
#[derive(Clone, Debug, PartialEq)]
pub struct Milled {
    /// top − bottom, mm: the stock it is cut from.
    pub thickness: f64,
    pub top: f64,
    pub bottom: f64,
    /// The pocket floors below the top, shallowest first. The through cut
    /// (depth = thickness) has no floor and no level: it is the outline
    /// and holes of the slice just above the bottom.
    pub levels: Vec<Level>,
}

/// The floor of one pocket depth.
#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    /// top − z, mm.
    pub depth: f64,
    /// The B-rep faces of its floor, in order.
    pub faces: Vec<u32>,
    pub z: f64,
}

/// Why a body can't be milled from the top.
#[derive(Clone, Debug, PartialEq)]
pub enum NotMilled {
    Empty,
    /// Faces neither horizontal nor vertical: chamfers, fillets on
    /// horizontal edges, tapers.
    Slanted(Vec<u32>),
    /// Faces the tool can't reach from above: ceilings above the bottom,
    /// and faces hidden under them.
    Undercut(Vec<u32>),
}

const FLAT: f64 = 1.0 - 1e-6;
const VERTICAL: f64 = 1e-3;
const ZTOL: f64 = 1e-4;

fn round4(v: f64) -> f64 {
    (v * 1e4).round() / 1e4
}

fn dedup(mut v: Vec<u32>) -> Vec<u32> {
    v.sort();
    v.dedup();
    v
}

/// Whether the body can be milled from the top, and its levels.
pub fn milled(s: &Shape) -> Result<Milled, NotMilled> {
    if s.triangles.is_empty() {
        return Err(NotMilled::Empty);
    }
    let (lo, hi) = s.bbox();
    let (bottom, top) = (lo[2], hi[2]);
    let mut slanted = Vec::new();
    let mut under = Vec::new();
    let mut floors: BTreeMap<i64, Vec<u32>> = BTreeMap::new();
    let mut starts: Vec<(V3, u32)> = Vec::new();
    for t in 0..s.triangles.len() {
        if s.area(t) < 1e-12 {
            continue;
        }
        let n = s.normal(t);
        let f = s.face_of_tri[t];
        let z = centroid(s.tri(t))[2];
        if n[2] > FLAT {
            if z < top - ZTOL {
                floors.entry((round4(z) * 1e4) as i64).or_default().push(f);
            }
            for p in samples(s.tri(t), s.area(t)) {
                starts.push((add(p, [0.0, 0.0, 1e-4]), f));
            }
        } else if n[2] < -FLAT {
            if z > bottom + ZTOL {
                under.push(f);
            }
        } else if n[2].abs() < VERTICAL {
            let h = normalize([n[0], n[1], 0.0]);
            for p in samples(s.tri(t), s.area(t)) {
                starts.push((add(p, scale(h, 1e-3)), f));
            }
        } else {
            slanted.push(f);
        }
    }
    if !slanted.is_empty() {
        return Err(NotMilled::Slanted(dedup(slanted)));
    }
    let bvh = Bvh::new(s);
    for (o, f) in starts {
        if bvh.first_hit(s, o, [0.0, 0.0, 1.0], 1e-6).is_some() {
            under.push(f);
        }
    }
    if !under.is_empty() {
        return Err(NotMilled::Undercut(dedup(under)));
    }
    let levels = floors
        .into_iter()
        .rev()
        .map(|(k, faces)| {
            let z = k as f64 / 1e4;
            Level {
                depth: round4(top - z),
                faces: dedup(faces),
                z,
            }
        })
        .collect();
    Ok(Milled {
        thickness: top - bottom,
        top,
        bottom,
        levels,
    })
}

impl Milled {
    /// The heights to slice at: the middle of each band between the bottom,
    /// the floors and the top, lowest first. The first is the through cut's.
    pub fn bands(&self) -> Vec<f64> {
        let mut zs: Vec<f64> = vec![self.bottom];
        zs.extend(self.levels.iter().rev().map(|l| l.z));
        zs.push(self.top);
        zs.windows(2).map(|w| (w[0] + w[1]) / 2.0).collect()
    }
}

/// A closed 2D contour with the material on its left: outer contours run
/// counter-clockwise, holes clockwise.
#[derive(Clone, Debug, PartialEq)]
pub struct Contour {
    pub points: Vec<V2>,
    /// The B-rep face of each segment, `points[i]` to `points[i + 1]`.
    pub faces: Vec<u32>,
    /// A hole or cut-out.
    pub inner: bool,
}

type Key = [i64; 3];

fn key(p: V3) -> Key {
    p.map(|x| (x * 1e6).round() as i64)
}

/// The material's cross-section at height `z`: closed contours, inner ones
/// first, each from its lowest-left point.
pub fn slice(s: &Shape, z: f64) -> Vec<Contour> {
    let mut segs: Vec<Seg> = Vec::new();
    for t in 0..s.triangles.len() {
        let n = s.normal(t);
        if n[2].abs() > FLAT || s.area(t) < 1e-12 {
            continue;
        }
        let tri = s.tri(t);
        let above = tri.map(|p| p[2] > z);
        let mut pts: Vec<((Key, Key), V2)> = Vec::new();
        for (i, j) in [(0, 1), (1, 2), (2, 0)] {
            if above[i] == above[j] {
                continue;
            }
            // the same point from both triangles of an edge
            let (a, b) = if key(tri[i]) <= key(tri[j]) {
                (tri[i], tri[j])
            } else {
                (tri[j], tri[i])
            };
            let u = (z - a[2]) / (b[2] - a[2]);
            let p = [a[0] + u * (b[0] - a[0]), a[1] + u * (b[1] - a[1])];
            pts.push(((key(a), key(b)), p));
        }
        let [(ka, pa), (kb, pb)] = match pts[..] {
            [x, y] => [x, y],
            _ => continue,
        };
        if norm([pb[0] - pa[0], pb[1] - pa[1], 0.0]) < 1e-9 {
            continue;
        }
        let d = [pb[0] - pa[0], pb[1] - pa[1]];
        let left = [-n[1], n[0]];
        let f = s.face_of_tri[t];
        if d[0] * left[0] + d[1] * left[1] >= 0.0 {
            segs.push(Seg::new(ka, kb, pa, f));
        } else {
            segs.push(Seg::new(kb, ka, pb, f));
        }
    }
    chain(segs)
}

/// The boundary loops of a level's floor, seen from above.
pub fn floor_loops(s: &Shape, level: &Level) -> Vec<Contour> {
    let mut edges: BTreeMap<(Key, Key), (V2, V2, u32)> = BTreeMap::new();
    for t in 0..s.triangles.len() {
        if s.normal(t)[2] <= FLAT || (centroid(s.tri(t))[2] - level.z).abs() > ZTOL {
            continue;
        }
        let tri = s.tri(t);
        for (i, j) in [(0, 1), (1, 2), (2, 0)] {
            let (a, b) = (tri[i], tri[j]);
            edges.insert(
                (flat_key(a), flat_key(b)),
                ([a[0], a[1]], [b[0], b[1]], s.face_of_tri[t]),
            );
        }
    }
    let segs = edges
        .iter()
        .filter(|((a, b), _)| !edges.contains_key(&(*b, *a)))
        .map(|(&(a, b), &(pa, _, f))| Seg::new((a, a), (b, b), pa, f))
        .collect();
    chain(segs)
}

fn flat_key(p: V3) -> Key {
    let k = key(p);
    [k[0], k[1], 0]
}

struct Seg {
    a: (Key, Key),
    b: (Key, Key),
    pa: V2,
    face: u32,
}

impl Seg {
    fn new(a: (Key, Key), b: (Key, Key), pa: V2, face: u32) -> Seg {
        Seg { a, b, pa, face }
    }
}

/// Joins directed segments end to start into closed contours.
fn chain(segs: Vec<Seg>) -> Vec<Contour> {
    let mut from: BTreeMap<(Key, Key), Vec<usize>> = BTreeMap::new();
    for (i, s) in segs.iter().enumerate() {
        from.entry(s.a).or_default().push(i);
    }
    let mut used = vec![false; segs.len()];
    let mut out = Vec::new();
    for start in 0..segs.len() {
        if used[start] {
            continue;
        }
        let mut pts = Vec::new();
        let mut faces = Vec::new();
        let mut at = start;
        let mut closed = false;
        loop {
            used[at] = true;
            pts.push(segs[at].pa);
            faces.push(segs[at].face);
            let end = segs[at].b;
            if end == segs[start].a {
                closed = true;
                break;
            }
            match from
                .get(&end)
                .and_then(|v| v.iter().copied().find(|&i| !used[i]))
            {
                Some(n) => at = n,
                None => break,
            }
        }
        if !closed {
            continue;
        }
        let (pts, faces) = simplify(pts, faces);
        if pts.len() < 3 {
            continue;
        }
        let inner = signed_area(&pts) < 0.0;
        out.push(Contour {
            points: pts,
            faces,
            inner,
        });
    }
    for c in &mut out {
        let i = (0..c.points.len())
            .min_by(|&a, &b| {
                let (p, q) = (c.points[a], c.points[b]);
                p[0].total_cmp(&q[0]).then(p[1].total_cmp(&q[1]))
            })
            .unwrap_or(0);
        c.points.rotate_left(i);
        c.faces.rotate_left(i);
    }
    out.sort_by(|a, b| {
        (!a.inner)
            .cmp(&!b.inner)
            .then(a.points[0][0].total_cmp(&b.points[0][0]))
            .then(a.points[0][1].total_cmp(&b.points[0][1]))
    });
    out
}

/// Drops points on a straight line between their neighbours; the merged
/// segment keeps the first one's face.
fn simplify(pts: Vec<V2>, faces: Vec<u32>) -> (Vec<V2>, Vec<u32>) {
    let n = pts.len();
    if n < 4 {
        return (pts, faces);
    }
    let keep: Vec<bool> = (0..n)
        .map(|i| {
            let a = pts[(i + n - 1) % n];
            let b = pts[i];
            let c = pts[(i + 1) % n];
            let cr = (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]);
            let len = ((c[0] - a[0]).powi(2) + (c[1] - a[1]).powi(2)).sqrt();
            cr.abs() > 1e-9 * len.max(1.0)
        })
        .collect();
    let Some(first) = keep.iter().position(|&k| k) else {
        return (Vec::new(), Vec::new());
    };
    let (mut p, mut f) = (Vec::new(), Vec::new());
    for k in 0..n {
        let i = (first + k) % n;
        if keep[i] {
            p.push(pts[i]);
            f.push(faces[i]);
        }
    }
    (p, f)
}

/// An inner corner of the material: where the tool's side is convex.
#[derive(Clone, Debug, PartialEq)]
pub struct Corner {
    /// mm; 0 for a sharp one.
    pub radius: f64,
    /// The wall before the corner and the wall after it.
    pub walls: [u32; 2],
    pub at: V2,
}

/// A hole the tool must go all the way round: every vertex of the contour
/// turns the same way.
#[derive(Clone, Debug, PartialEq)]
pub struct RoundHole {
    pub radius: f64,
    pub faces: Vec<u32>,
    pub at: V2,
}

/// Above this a turn is a sharp corner of its own, not a chord of an arc.
const SHARP: f64 = 0.9;

/// The inner corners of a contour, and the contour itself when it is a
/// round hole (a run of reflex vertices all the way round).
pub fn inner_corners(c: &Contour) -> (Vec<Corner>, Option<RoundHole>) {
    let p = &c.points;
    let n = p.len();
    let len = |i: usize| {
        let (a, b) = (p[i], p[(i + 1) % n]);
        ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt()
    };
    let turn: Vec<f64> = (0..n)
        .map(|i| {
            let (a, b, q) = (p[(i + n - 1) % n], p[i], p[(i + 1) % n]);
            let e1 = [b[0] - a[0], b[1] - a[1]];
            let e2 = [q[0] - b[0], q[1] - b[1]];
            (e1[0] * e2[1] - e1[1] * e2[0]).atan2(e1[0] * e2[0] + e1[1] * e2[1])
        })
        .collect();
    // a chord of an inner arc; a sharp reflex vertex is a corner alone
    let arc = |i: usize| turn[i] < -1e-6 && -turn[i] <= SHARP;
    let mut out = Vec::new();
    if (0..n).all(arc) {
        let per: f64 = (0..n).map(len).sum();
        let total: f64 = turn.iter().map(|t| -t).sum();
        let mut faces = c.faces.clone();
        faces.sort();
        faces.dedup();
        return (
            out,
            Some(RoundHole {
                radius: per / total,
                faces,
                at: p[0],
            }),
        );
    }
    for (i, &t) in turn.iter().enumerate() {
        if -t > SHARP {
            out.push(Corner {
                radius: 0.0,
                walls: [c.faces[(i + n - 1) % n], c.faces[i]],
                at: p[i],
            });
        }
    }
    // runs of arc vertices, starting after a vertex that is not one
    let Some(s0) = (0..n).find(|&i| !arc(i)) else {
        return (out, None);
    };
    let mut k = 1;
    while k <= n {
        let i = (s0 + k) % n;
        if !arc(i) {
            k += 1;
            continue;
        }
        let mut run = vec![i];
        while k < n && arc((s0 + k + 1) % n) {
            k += 1;
            run.push((s0 + k) % n);
        }
        k += 1;
        let length: f64 = run[..run.len() - 1].iter().map(|&j| len(j)).sum();
        let total: f64 = run.iter().map(|&j| -turn[j]).sum();
        let (first, last) = (run[0], run[run.len() - 1]);
        let mid = run[run.len() / 2];
        out.push(Corner {
            radius: length / total,
            walls: [c.faces[(first + n - 1) % n], c.faces[last]],
            at: p[mid],
        });
    }
    out.sort_by(|a, b| {
        a.at[0]
            .total_cmp(&b.at[0])
            .then(a.at[1].total_cmp(&b.at[1]))
    });
    (out, None)
}

/// A gap across air narrower than a limit.
#[derive(Clone, Debug, PartialEq)]
pub struct Gap {
    pub width: f64,
    pub from: u32,
    pub to: u32,
    pub at: V3,
}

/// Gaps narrower than `limit` between different walls: from points on each
/// wall a ray goes out horizontally through the air, and the distance to
/// where it meets the body again is the gap. Per pair of faces the
/// narrowest, narrowest first.
pub fn narrow_gaps(s: &Shape, limit: f64) -> Vec<Gap> {
    let bvh = Bvh::new(s);
    let mut out: Vec<Gap> = Vec::new();
    for t in 0..s.triangles.len() {
        let n = s.normal(t);
        if n[2].abs() >= VERTICAL || s.area(t) < 1e-9 {
            continue;
        }
        let d = normalize([n[0], n[1], 0.0]);
        let from = s.face_of_tri[t];
        for p in samples(s.tri(t), s.area(t)) {
            let o = add(p, scale(d, 1e-5));
            let Some((w, hit)) = bvh.first_hit(s, o, d, 1e-6) else {
                continue;
            };
            let to = s.face_of_tri[hit];
            // entering the body again, at another face
            if to == from || dot(s.normal(hit), d) >= 0.0 || w + 1e-5 >= limit {
                continue;
            }
            let g = Gap {
                width: w + 1e-5,
                from,
                to,
                at: p,
            };
            let k = (from.min(to), from.max(to));
            match out
                .iter_mut()
                .find(|x| (x.from.min(x.to), x.from.max(x.to)) == k)
            {
                Some(x) if g.width < x.width => *x = g,
                Some(_) => {}
                None => out.push(g),
            }
        }
    }
    out.sort_by(|a, b| {
        a.width
            .total_cmp(&b.width)
            .then(a.from.cmp(&b.from))
            .then(a.to.cmp(&b.to))
    });
    out
}

/// The body turned by a rotation, for trying other orientations.
pub(crate) fn turned(s: &Shape, r: impl Fn(V3) -> V3) -> Shape {
    Shape {
        positions: s.positions.iter().map(|&p| r(p)).collect(),
        ..s.clone()
    }
}

/// Whether some other quarter turn would make the body millable.
pub(crate) fn another_way_up(s: &Shape) -> bool {
    let rots: [fn(V3) -> V3; 5] = [
        |p| [p[0], -p[1], -p[2]],
        |p| [p[0], -p[2], p[1]],
        |p| [p[0], p[2], -p[1]],
        |p| [-p[2], p[1], p[0]],
        |p| [p[2], p[1], -p[0]],
    ];
    rots.iter().any(|r| milled(&turned(s, r)).is_ok())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::geometry::Face;
    use crate::geometry::tests::cuboid;

    /// Appends another mesh, its faces after ours; `flip` turns it inside
    /// out (a cavity).
    pub fn append(s: &mut Shape, o: &Shape, flip: bool) {
        let base = s.positions.len() as u32;
        let fb = s.faces.len() as u32;
        s.positions.extend(o.positions.iter().copied());
        s.triangles.extend(o.triangles.iter().map(|t| {
            if flip {
                [t[0] + base, t[2] + base, t[1] + base]
            } else {
                t.map(|i| i + base)
            }
        }));
        s.face_of_tri.extend(o.face_of_tri.iter().map(|f| f + fb));
        s.faces.extend(o.faces.iter().cloned());
    }

    /// A plate from boxes in xy: a grid mesh. `cells` lists the height of
    /// each unit cell of a `nx × ny` grid of `cell`-sized squares (0: no
    /// material); faces get one id per (direction, height) pair so walls
    /// of one cut share a face.
    pub fn heightfield(nx: usize, ny: usize, cell: f64, h: &dyn Fn(usize, usize) -> f64) -> Shape {
        let mut s = Shape::default();
        let mut face_ids: BTreeMap<(u8, i64, i64), u32> = BTreeMap::new();
        let mut quad = |s: &mut Shape, q: [V3; 4], id: (u8, i64, i64)| {
            let n = face_ids.len() as u32;
            let f = *face_ids.entry(id).or_insert(n);
            while s.faces.len() <= f as usize {
                s.faces.push(Face::default());
            }
            let b = s.positions.len() as u32;
            s.positions.extend(q);
            s.triangles.push([b, b + 1, b + 2]);
            s.triangles.push([b, b + 2, b + 3]);
            s.face_of_tri.extend([f, f]);
        };
        let hh = |i: i64, j: i64| {
            if i < 0 || j < 0 || i >= nx as i64 || j >= ny as i64 {
                0.0
            } else {
                h(i as usize, j as usize)
            }
        };
        let k = |v: f64| (v * 1000.0) as i64;
        for i in 0..nx as i64 {
            for j in 0..ny as i64 {
                let z = hh(i, j);
                if z <= 0.0 {
                    continue;
                }
                let (x0, y0) = (i as f64 * cell, j as f64 * cell);
                let (x1, y1) = (x0 + cell, y0 + cell);
                quad(
                    &mut s,
                    [[x0, y0, z], [x1, y0, z], [x1, y1, z], [x0, y1, z]],
                    (0, k(z), 0),
                );
                quad(
                    &mut s,
                    [[x0, y0, 0.0], [x0, y1, 0.0], [x1, y1, 0.0], [x1, y0, 0.0]],
                    (1, 0, 0),
                );
                // walls where the neighbour is lower: from its height up
                let sides: [(i64, i64, u8); 4] = [(1, 0, 2), (-1, 0, 3), (0, 1, 4), (0, -1, 5)];
                for (di, dj, dir) in sides {
                    let zn = hh(i + di, j + dj);
                    if zn >= z {
                        continue;
                    }
                    let q = match dir {
                        2 => [[x1, y0, zn], [x1, y1, zn], [x1, y1, z], [x1, y0, z]],
                        3 => [[x0, y1, zn], [x0, y0, zn], [x0, y0, z], [x0, y1, z]],
                        4 => [[x1, y1, zn], [x0, y1, zn], [x0, y1, z], [x1, y1, z]],
                        _ => [[x0, y0, zn], [x1, y0, zn], [x1, y0, z], [x0, y0, z]],
                    };
                    let line = match dir {
                        2 => k(x1),
                        3 => k(x0),
                        4 => k(y1),
                        _ => k(y0),
                    };
                    quad(&mut s, q, (dir, line, k(zn)));
                }
            }
        }
        s
    }

    #[test]
    fn a_box_has_no_levels_and_one_outline() {
        let s = cuboid([0.0; 3], [40.0, 20.0, 12.0]);
        let m = milled(&s).unwrap();
        assert_eq!(m.thickness, 12.0);
        assert!(m.levels.is_empty());
        let c = slice(&s, 6.0);
        assert_eq!(c.len(), 1);
        assert!(!c[0].inner);
        assert_eq!(
            c[0].points,
            vec![[0.0, 0.0], [40.0, 0.0], [40.0, 20.0], [0.0, 20.0]]
        );
        // its corners are convex
        assert!(inner_corners(&c[0]).0.is_empty());
    }

    #[test]
    fn a_pocket_is_a_level_with_sharp_corners() {
        // 10 × 10 cells of 5mm, 12mm high, a 6mm deep pocket in the middle
        let s = heightfield(10, 10, 5.0, &|i, j| {
            if (3..7).contains(&i) && (3..7).contains(&j) {
                6.0
            } else {
                12.0
            }
        });
        let m = milled(&s).unwrap();
        assert_eq!(m.levels.len(), 1);
        assert_eq!(m.levels[0].depth, 6.0);
        let bands = m.bands();
        assert_eq!(bands, vec![3.0, 9.0]);
        let c = slice(&s, 9.0);
        assert_eq!(c.len(), 2, "{c:?}");
        assert!(c[0].inner);
        assert_eq!(c[0].points.len(), 4);
        let (corners, round) = inner_corners(&c[0]);
        assert!(round.is_none());
        assert_eq!(corners.len(), 4);
        assert!(
            corners
                .iter()
                .all(|k| k.radius == 0.0 && k.walls[0] != k.walls[1])
        );
        let f = floor_loops(&s, &m.levels[0]);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].points.len(), 4);
        assert!(!f[0].inner);
    }

    #[test]
    fn a_cavity_is_an_undercut() {
        let mut s = cuboid([0.0; 3], [10.0; 3]);
        append(&mut s, &cuboid([3.0; 3], [7.0; 3]), true);
        match milled(&s) {
            Err(NotMilled::Undercut(f)) => assert!(f.contains(&7), "{f:?}"),
            other => panic!("{other:?}"),
        }
        assert!(!another_way_up(&s));
    }

    #[test]
    fn a_plate_milled_from_below_turns_over() {
        // a boss on a plate, upside down: the plate's top faces down
        let s = heightfield(6, 6, 5.0, &|i, j| {
            if (2..4).contains(&i) && (2..4).contains(&j) {
                10.0
            } else {
                6.0
            }
        });
        assert!(milled(&s).is_ok());
        let down = turned(&s, |p| [p[0], -p[1], 10.0 - p[2]]);
        assert!(matches!(milled(&down), Err(NotMilled::Undercut(_))));
        assert!(another_way_up(&down));
    }

    #[test]
    fn slanted_faces_are_found() {
        let mut s = cuboid([0.0; 3], [10.0; 3]);
        // lean the top's +x edge over: the +x side slants
        for p in &mut s.positions {
            if p[0] > 5.0 && p[2] > 5.0 {
                p[0] = 8.0;
            }
        }
        assert_eq!(milled(&s), Err(NotMilled::Slanted(vec![3])));
    }

    #[test]
    fn narrow_slots_are_found() {
        // a 3mm wide slot (one cell) through a plate of 3mm cells
        let s = heightfield(10, 5, 3.0, &|i, _| if i == 4 { 0.0 } else { 6.0 });
        let g = narrow_gaps(&s, 6.35 - 0.01);
        assert_eq!(g.len(), 1, "{g:?}");
        assert!((g[0].width - 3.0).abs() < 1e-3);
        assert!(narrow_gaps(&s, 2.0).is_empty());
    }

    #[test]
    fn a_fillet_has_its_radius() {
        // an L contour with a rounded inner corner of r = 2
        let mut pts = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 4.0]];
        let r = 2.0;
        // inner corner centre at (6, 6): arc from (8, 4)... use a quarter
        // arc from (6 + r, 4) going to (4, 6 + r)? keep it simple: centre
        // (4 + r, 4 + r) = (6, 6), from (6, 4) to (4, 6)
        pts.push([6.0, 4.0]);
        for k in 1..8 {
            let a = -std::f64::consts::FRAC_PI_2 - k as f64 * std::f64::consts::FRAC_PI_2 / 8.0;
            pts.push([6.0 + r * a.cos(), 6.0 + r * a.sin()]);
        }
        pts.push([4.0, 6.0]);
        pts.push([4.0, 10.0]);
        pts.push([0.0, 10.0]);
        let n = pts.len();
        let c = Contour {
            points: pts,
            faces: (0..n as u32).collect(),
            inner: false,
        };
        let (k, round) = inner_corners(&c);
        assert!(round.is_none());
        assert_eq!(k.len(), 1, "{k:?}");
        assert!((k[0].radius - 2.0).abs() < 0.05, "{k:?}");
        assert_eq!(k[0].walls, [2, 11]);
    }
}
