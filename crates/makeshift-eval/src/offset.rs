//! The `offset` entity's geometry (spec §6.3): a closed outline moved
//! outward (`by:` positive) or inward (negative) by a distance.
//!
//! Each line moves along its normal and each arc keeps its centre and
//! changes its radius. Where the moved pieces leave a gap (an outward
//! offset at a convex corner, an inward one at a concave corner), a round
//! join of radius |by| centred on the corner fills it, so the result is
//! exactly the set of points at distance |by| from the outline. Where they
//! overlap, both are cut back to their intersection, so those corners stay
//! sharp. Pieces that vanish (a short edge, an arc smaller than an inward
//! offset) are dropped and their neighbours joined. An offset that would
//! split the outline or make it touch itself is a diagnostic, never a
//! wrong shape.

use std::f64::consts::{PI, TAU};

use makeshift_kernel::Vec2;

use crate::geom::circle3;
use crate::sketch::{Loop, PSeg, point_in, signed_area};
use crate::value::fmt_num;

fn add(a: Vec2, b: Vec2) -> Vec2 {
    [a[0] + b[0], a[1] + b[1]]
}
fn sub(a: Vec2, b: Vec2) -> Vec2 {
    [a[0] - b[0], a[1] - b[1]]
}
fn mul(a: Vec2, s: f64) -> Vec2 {
    [a[0] * s, a[1] * s]
}
fn dot(a: Vec2, b: Vec2) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: Vec2, b: Vec2) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn len(a: Vec2) -> f64 {
    dot(a, a).sqrt()
}
fn polar(c: Vec2, r: f64, t: f64) -> Vec2 {
    [c[0] + r * t.cos(), c[1] + r * t.sin()]
}
fn angle(v: Vec2) -> f64 {
    v[1].atan2(v[0])
}

/// Lengths below this are treated as zero.
const EPS: f64 = 1e-9;

/// A piece of an outline: a line, or an arc by centre, radius, start angle
/// and signed sweep (positive is counter-clockwise).
#[derive(Clone, Debug, PartialEq)]
enum G {
    Line {
        a: Vec2,
        b: Vec2,
    },
    Arc {
        c: Vec2,
        r: f64,
        t0: f64,
        sweep: f64,
    },
}

impl G {
    fn from_pseg(s: &PSeg) -> Result<G, String> {
        match s {
            PSeg::Line { a, b, .. } => Ok(G::Line { a: *a, b: *b }),
            PSeg::Arc { a, m, b, .. } => {
                let Some((c, r)) = circle3(*a, *m, *b) else {
                    return Ok(G::Line { a: *a, b: *b });
                };
                let (ta, tm, tb) = (angle(sub(*a, c)), angle(sub(*m, c)), angle(sub(*b, c)));
                let ccw = |from: f64, to: f64| (to - from).rem_euclid(TAU);
                let mut sweep = ccw(ta, tb);
                if ccw(ta, tm) > sweep {
                    sweep -= TAU;
                }
                Ok(G::Arc {
                    c,
                    r,
                    t0: ta,
                    sweep,
                })
            }
            PSeg::Bezier { .. } => Err("unsupported: `offset` of curved glyph outlines".into()),
        }
    }

    fn start(&self) -> Vec2 {
        match self {
            G::Line { a, .. } => *a,
            G::Arc { c, r, t0, .. } => polar(*c, *r, *t0),
        }
    }

    fn end(&self) -> Vec2 {
        match self {
            G::Line { b, .. } => *b,
            G::Arc { c, r, t0, sweep } => polar(*c, *r, t0 + sweep),
        }
    }

    /// Unit direction of travel at the start (`false`) or end (`true`).
    fn tangent(&self, at_end: bool) -> Vec2 {
        match self {
            G::Line { a, b } => mul(sub(*b, *a), 1.0 / len(sub(*b, *a))),
            G::Arc { t0, sweep, .. } => {
                let t = if at_end { t0 + sweep } else { *t0 };
                let s = sweep.signum();
                [-t.sin() * s, t.cos() * s]
            }
        }
    }

    /// Moved by `d` to the right of the direction of travel (outward for a
    /// counter-clockwise loop). `None` when an arc shrinks to nothing.
    fn offset(&self, d: f64) -> Option<G> {
        match self {
            G::Line { a, b } => {
                let t = self.tangent(false);
                let n = [t[1], -t[0]];
                Some(G::Line {
                    a: add(*a, mul(n, d)),
                    b: add(*b, mul(n, d)),
                })
            }
            G::Arc { c, r, t0, sweep } => {
                // counter-clockwise arcs have the centre on their left
                let r2 = if *sweep > 0.0 { r + d } else { r - d };
                (r2 > EPS).then_some(G::Arc {
                    c: *c,
                    r: r2,
                    t0: *t0,
                    sweep: *sweep,
                })
            }
        }
    }

    /// Position of `p` along the piece: length from the start for a line,
    /// angle from the start (in the direction of travel) for an arc,
    /// wrapped to within half a turn of the arc's middle.
    fn param(&self, p: Vec2) -> f64 {
        match self {
            G::Line { a, .. } => dot(sub(p, *a), self.tangent(false)),
            G::Arc { c, t0, sweep, .. } => {
                let mid = sweep.abs() / 2.0;
                let u = (angle(sub(p, *c)) - t0) * sweep.signum();
                (u - mid + PI).rem_euclid(TAU) - PI + mid
            }
        }
    }

    /// The same piece between two points on its line or circle, or `None`
    /// if `from` is not before `to` (the piece vanished or turned around).
    fn between(&self, from: Vec2, to: Vec2) -> Option<G> {
        let (u0, u1) = (self.param(from), self.param(to));
        match self {
            G::Line { .. } => (u1 - u0 > EPS).then_some(G::Line { a: from, b: to }),
            G::Arc { c, r, t0, sweep } => ((u1 - u0) * r > EPS).then(|| G::Arc {
                c: *c,
                r: *r,
                t0: t0 + u0 * sweep.signum(),
                sweep: (u1 - u0) * sweep.signum(),
            }),
        }
    }

    fn to_pseg(&self, tag: String) -> PSeg {
        match self {
            G::Line { a, b } => PSeg::Line { a: *a, b: *b, tag },
            G::Arc { c, r, t0, sweep } => PSeg::Arc {
                a: polar(*c, *r, *t0),
                m: polar(*c, *r, t0 + sweep / 2.0),
                b: polar(*c, *r, t0 + sweep),
                tag,
            },
        }
    }

    /// Distance from `p` to the piece.
    fn distance(&self, p: Vec2) -> f64 {
        match self {
            G::Line { a, b } => {
                let ab = sub(*b, *a);
                let t = (dot(sub(p, *a), ab) / dot(ab, ab)).clamp(0.0, 1.0);
                len(sub(p, add(*a, mul(ab, t))))
            }
            G::Arc { c, r, sweep, .. } => {
                let u = self.param(p);
                if (0.0..=sweep.abs()).contains(&u) {
                    (len(sub(p, *c)) - r).abs()
                } else {
                    len(sub(p, self.start())).min(len(sub(p, self.end())))
                }
            }
        }
    }

    /// Intersections of the pieces' full lines or circles.
    fn intersect(&self, o: &G) -> Vec<Vec2> {
        match (self, o) {
            (G::Line { a: p, b: p2 }, G::Line { a: q, b: q2 }) => {
                let (u, w) = (sub(*p2, *p), sub(*q2, *q));
                let den = cross(u, w);
                if den.abs() < 1e-12 * len(u) * len(w) {
                    return vec![];
                }
                vec![add(*p, mul(u, cross(sub(*q, *p), w) / den))]
            }
            (G::Line { a, b }, G::Arc { c, r, .. }) | (G::Arc { c, r, .. }, G::Line { a, b }) => {
                let u = sub(*b, *a);
                let f = sub(*a, *c);
                let (qa, qb, qc) = (dot(u, u), 2.0 * dot(f, u), dot(f, f) - r * r);
                let disc = qb * qb - 4.0 * qa * qc;
                if disc < -1e-9 * qa * r * r {
                    return vec![];
                }
                let s = disc.max(0.0).sqrt();
                [(-qb - s) / (2.0 * qa), (-qb + s) / (2.0 * qa)]
                    .iter()
                    .map(|t| add(*a, mul(u, *t)))
                    .collect()
            }
            (G::Arc { c: c1, r: r1, .. }, G::Arc { c: c2, r: r2, .. }) => {
                let dv = sub(*c2, *c1);
                let dd = len(dv);
                if dd < EPS || dd > r1 + r2 + 1e-9 || dd < (r1 - r2).abs() - 1e-9 {
                    return vec![];
                }
                let x = (dd * dd + r1 * r1 - r2 * r2) / (2.0 * dd);
                let h = (r1 * r1 - x * x).max(0.0).sqrt();
                let e = mul(dv, 1.0 / dd);
                let base = add(*c1, mul(e, x));
                let n = [-e[1], e[0]];
                vec![add(base, mul(n, h)), add(base, mul(n, -h))]
            }
        }
    }
}

/// How two consecutive moved pieces are joined.
enum Join {
    /// They already meet.
    Meet,
    /// A gap, closed by an arc around the original corner.
    Round(G),
    /// They overlap: both end at this point.
    Trim(Vec2),
}

/// The part name of a generator tag `"{id}.{part}"`.
fn part(tag: &str) -> &str {
    tag.split_once('.').map_or(tag, |(_, p)| p)
}

/// Offsets a closed loop by `d` (positive outward). Tags of the result are
/// `"{id}.{part}"`, with the part names of the pieces they came from, and
/// `"{id}.join{k}"` for the round join after piece k.
pub fn offset_loop(l: &Loop, d: f64, id: u32) -> Result<Loop, String> {
    let tag = |p: &str| format!("{id}.{p}");
    let pieces = match l.ccw() {
        Loop::Circle { c, r, tag: t } => {
            if r + d <= EPS {
                return Err(format!(
                    "`offset by: {}mm` leaves nothing of a circle of radius {}mm",
                    fmt_num(d),
                    fmt_num(r)
                ));
            }
            return Ok(Loop::Circle {
                c,
                r: r + d,
                tag: tag(part(&t)),
            });
        }
        Loop::Path(segs) => segs,
    };
    let orig = pieces
        .iter()
        .map(G::from_pseg)
        .collect::<Result<Vec<_>, _>>()?;
    let n = orig.len();
    // moved pieces; `None` where an arc shrank to nothing
    let moved: Vec<Option<G>> = orig.iter().map(|g| g.offset(d)).collect();
    let mut alive: Vec<usize> = (0..n).filter(|&i| moved[i].is_some()).collect();
    let nothing = || nothing_left(&orig, d);
    loop {
        if alive.len() < 2 {
            return Err(nothing());
        }
        let m = alive.len();
        // the join after each alive piece
        let mut joins = Vec::with_capacity(m);
        for k in 0..m {
            let (i, j) = (alive[k], alive[(k + 1) % m]);
            let (gi, gj) = (moved[i].as_ref().unwrap(), moved[j].as_ref().unwrap());
            let (t1, t2) = (orig[i].tangent(true), orig[j].tangent(false));
            let turn = cross(t1, t2).atan2(dot(t1, t2));
            let adjacent = (i + 1) % n == j;
            let (pe, ps) = (gi.end(), gj.start());
            joins.push(if len(sub(pe, ps)) < EPS {
                Join::Meet
            } else if turn != 0.0 && (turn > 0.0) == (d > 0.0) {
                if !adjacent {
                    return Err(split_or_touch(&orig, d));
                }
                let v = orig[i].end();
                Join::Round(G::Arc {
                    c: v,
                    r: d.abs(),
                    t0: angle(sub(pe, v)),
                    sweep: turn,
                })
            } else {
                let target = mul(add(pe, ps), 0.5);
                let best = gi
                    .intersect(gj)
                    .into_iter()
                    .min_by(|a, b| len(sub(*a, target)).total_cmp(&len(sub(*b, target))));
                match best {
                    Some(p) => Join::Trim(p),
                    None => return Err(split_or_touch(&orig, d)),
                }
            });
        }
        // cut each piece back to its joins; drop pieces that vanish
        let mut trimmed = Vec::with_capacity(m);
        let mut gone = Vec::new();
        for k in 0..m {
            let g = moved[alive[k]].as_ref().unwrap();
            let from = match &joins[(k + m - 1) % m] {
                Join::Trim(p) => *p,
                _ => g.start(),
            };
            let to = match &joins[k] {
                Join::Trim(p) => *p,
                _ => g.end(),
            };
            match g.between(from, to) {
                Some(t) => trimmed.push(t),
                None => gone.push(k),
            }
        }
        if !gone.is_empty() {
            for k in gone.into_iter().rev() {
                alive.remove(k);
            }
            continue;
        }
        let mut segs = Vec::new();
        for k in 0..m {
            let i = alive[k];
            segs.push(trimmed[k].to_pseg(tag(part(pieces[i].tag()))));
            if let Join::Round(g) = &joins[k] {
                segs.push(g.to_pseg(tag(&format!("join{i}"))));
            }
        }
        // share the joints exactly
        let s = segs.len();
        for k in 0..s {
            let e = segs[k].end();
            match &mut segs[(k + 1) % s] {
                PSeg::Line { a, .. } | PSeg::Arc { a, .. } | PSeg::Bezier { a, .. } => *a = e,
            }
        }
        let out = Loop::Path(segs);
        if !valid(&out, &orig, l, d) {
            return Err(split_or_touch(&orig, d));
        }
        return Ok(out);
    }
}

/// The result is a simple loop at distance |d| from the outline, on the
/// right side of it.
fn valid(out: &Loop, orig: &[G], l: &Loop, d: f64) -> bool {
    let pts = out.samples();
    let (a0, a1) = (signed_area(&l.samples()).abs(), signed_area(&pts));
    if a1 <= 0.0 || (d > 0.0) != (a1 > a0) {
        return false;
    }
    let tol = 1e-6 * (1.0 + d.abs());
    let far_enough = pts.iter().all(|&p| {
        let dist = orig
            .iter()
            .map(|g| g.distance(p))
            .fold(f64::INFINITY, f64::min);
        dist >= d.abs() - tol
    });
    far_enough && !self_intersects(&pts)
}

/// Whether two non-adjacent edges of the closed polygon cross or touch.
fn self_intersects(p: &[Vec2]) -> bool {
    let n = p.len();
    let hit = |a: Vec2, b: Vec2, c: Vec2, e: Vec2| {
        let (d1, d2) = (cross(sub(b, a), sub(c, a)), cross(sub(b, a), sub(e, a)));
        let (d3, d4) = (cross(sub(e, c), sub(a, c)), cross(sub(e, c), sub(b, c)));
        d1 * d2 < 0.0 && d3 * d4 < 0.0
    };
    for i in 0..n {
        for j in i + 2..n {
            if i == 0 && j == n - 1 {
                continue;
            }
            if hit(p[i], p[(i + 1) % n], p[j], p[(j + 1) % n]) {
                return true;
            }
        }
    }
    false
}

/// The deepest point inside the outline: its distance to the edge (a grid
/// estimate).
fn depth(orig: &[G]) -> f64 {
    let mut poly = Vec::new();
    for g in orig {
        let steps = match g {
            G::Line { .. } => 1,
            G::Arc { .. } => 24,
        };
        for s in 0..steps {
            let t = s as f64 / steps as f64;
            poly.push(match g {
                G::Line { a, b } => add(*a, mul(sub(*b, *a), t)),
                G::Arc { c, r, t0, sweep } => polar(*c, *r, t0 + sweep * t),
            });
        }
    }
    let (lo, hi) = crate::sketch::bounds_of(&poly);
    let n = 96;
    let mut best: f64 = 0.0;
    for i in 0..=n {
        for j in 0..=n {
            let p = [
                lo[0] + (hi[0] - lo[0]) * i as f64 / n as f64,
                lo[1] + (hi[1] - lo[1]) * j as f64 / n as f64,
            ];
            if point_in(&poly, p) {
                let dist = orig
                    .iter()
                    .map(|g| g.distance(p))
                    .fold(f64::INFINITY, f64::min);
                best = best.max(dist);
            }
        }
    }
    best
}

fn nothing_left(orig: &[G], d: f64) -> String {
    format!(
        "`offset by: {}mm` leaves nothing: no point of the outline is more than about {}mm from its edge",
        fmt_num(d),
        fmt_num((depth(orig) * 100.0).round() / 100.0)
    )
}

fn split_or_touch(orig: &[G], d: f64) -> String {
    if d < 0.0 && depth(orig) <= -d * (1.0 + 1e-3) {
        return nothing_left(orig, d);
    }
    format!(
        "unsupported: `offset by: {}mm` would split this outline or make it touch itself",
        fmt_num(d)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Frame;
    use crate::sketch;

    fn area(l: &Loop) -> f64 {
        match l {
            Loop::Circle { r, .. } => PI * r * r,
            Loop::Path(_) => signed_area(&l.samples()),
        }
    }

    fn rect_loop(w: f64, h: f64, round: f64) -> Loop {
        sketch::rect(1, Frame::XY, [0.0, 0.0], [w, h], [0.0, 0.0], round, 0.0)
            .unwrap()
            .closed
            .unwrap()
    }

    #[test]
    fn square_outward_has_round_corners() {
        let o = offset_loop(&rect_loop(10.0, 10.0, 0.0), 1.0, 7).unwrap();
        let Loop::Path(segs) = &o else { panic!() };
        assert_eq!(segs.len(), 8);
        assert!(segs.iter().any(|s| s.tag() == "7.bottom"));
        assert!(segs.iter().any(|s| s.tag() == "7.join0"));
        // 12² minus the four corner squares plus four quarter discs; arcs
        // are sampled, so allow the chord error
        let want = 144.0 - 4.0 + PI;
        assert!((area(&o) - want).abs() < 0.05, "{}", area(&o));
    }

    #[test]
    fn square_inward_stays_sharp() {
        let o = offset_loop(&rect_loop(10.0, 10.0, 0.0), -2.0, 7).unwrap();
        let Loop::Path(segs) = &o else { panic!() };
        assert_eq!(segs.len(), 4);
        assert!((area(&o) - 36.0).abs() < 1e-9);
    }

    #[test]
    fn rounded_rect_inward_past_its_radius_gets_sharp_corners() {
        let o = offset_loop(&rect_loop(20.0, 10.0, 1.0), -2.0, 7).unwrap();
        let Loop::Path(segs) = &o else { panic!() };
        assert_eq!(segs.len(), 4, "{segs:?}");
        assert!((area(&o) - 16.0 * 6.0).abs() < 1e-9);
        // a smaller offset keeps the arcs, with radius 0.5
        let o = offset_loop(&rect_loop(20.0, 10.0, 1.0), -0.5, 7).unwrap();
        let want = 19.0 * 9.0 - (4.0 - PI) * 0.25;
        assert!((area(&o) - want).abs() < 0.01, "{}", area(&o));
    }

    #[test]
    fn concave_corner_outward_is_sharp_and_inward_is_round() {
        // an L: (0,0) (20,0) (20,5) (5,5) (5,20) (0,20)
        let pts = vec![
            [0.0, 0.0],
            [20.0, 0.0],
            [20.0, 5.0],
            [5.0, 5.0],
            [5.0, 20.0],
            [0.0, 20.0],
        ];
        let l = sketch::polyline(1, Frame::XY, pts, true, 0.0)
            .unwrap()
            .closed
            .unwrap();
        let out = offset_loop(&l, 1.0, 2).unwrap();
        let Loop::Path(segs) = &out else { panic!() };
        // six moved edges, five round joins (the concave corner is cut)
        assert_eq!(segs.len(), 11);
        let inward = offset_loop(&l, -1.0, 2).unwrap();
        let Loop::Path(segs) = &inward else { panic!() };
        // the concave corner gets the only round join
        assert_eq!(segs.len(), 7);
        // the inner L (18 × 3 + 3 × 15) plus the corner square outside the disc
        let want = 18.0 * 3.0 + 3.0 * 15.0 + (1.0 - PI / 4.0);
        assert!((area(&inward) - want).abs() < 0.01, "{}", area(&inward));
    }

    #[test]
    fn too_far_inward_is_an_error() {
        let e = offset_loop(&rect_loop(10.0, 4.0, 0.0), -2.5, 7).unwrap_err();
        assert!(e.contains("leaves nothing"), "{e}");
        let c = Loop::Circle {
            c: [0.0, 0.0],
            r: 2.0,
            tag: "1.circle".into(),
        };
        assert!(offset_loop(&c, -2.0, 7).unwrap_err().contains("nothing"));
        let Loop::Circle { r, tag, .. } = offset_loop(&c, 1.5, 7).unwrap() else {
            panic!()
        };
        assert_eq!((r, tag.as_str()), (3.5, "7.circle"));
    }

    #[test]
    fn a_split_is_reported() {
        // a dumbbell: two 10 × 10 squares joined by a 2 mm wide neck
        let pts = vec![
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 4.0],
            [20.0, 4.0],
            [20.0, 0.0],
            [30.0, 0.0],
            [30.0, 10.0],
            [20.0, 10.0],
            [20.0, 6.0],
            [10.0, 6.0],
            [10.0, 10.0],
            [0.0, 10.0],
        ];
        let l = sketch::polyline(1, Frame::XY, pts, true, 0.0)
            .unwrap()
            .closed
            .unwrap();
        let e = offset_loop(&l, -1.5, 2).unwrap_err();
        assert!(e.starts_with("unsupported:"), "{e}");
        assert!(offset_loop(&l, -0.5, 2).is_ok());
    }
}
