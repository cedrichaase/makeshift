//! Freehand shape recognition (design doc §5.2, ADR 0005): a stroke drawn on
//! a sketch plane, as ranked sketch entities to write in its place.
//!
//! The stroke itself is never written. [`recognize`] fits the shapes the
//! viewport can write (a line, a circle, a rect or square, triangles, a
//! regular polygon, a chain of lines) and ranks them by how well they match
//! the stroke and how simple they are; a simplified `polyline` ("keep
//! freehand") is always last but one resort. The app shows the list, and
//! the chosen one is written like any shape tool's statement, so its
//! handles, locks and sizes work on it afterwards.
//!
//! Values are what people mean, not what the hand drew: sizes, centres and
//! angles snap to the roundest number within the stroke's noise band
//! (multiples of 10, then 5, whole and half millimetres; multiples of 90°,
//! 45° and 15°, else 5°), the way the intent detectors snap a polygon drawn
//! on the grid (ADR 0003).
//!
//! Kernel-free and dependency-free, so the app can use it on every target
//! (iOS included) and `makeshift freehand` can replay recorded strokes.
//! Deterministic: the same stroke gives the same list.

use std::collections::BTreeSet;
use std::f64::consts::{PI, TAU};

/// A point on the sketch plane (mm).
pub type P2 = [f64; 2];

/// How the stroke was drawn.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// The grid step at the current zoom (mm). Values snap no finer than
    /// half of it, however small the shape.
    pub grid: f64,
}

impl Default for Options {
    fn default() -> Self {
        Options { grid: 1.0 }
    }
}

/// A recognised shape, in sketch coordinates.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Line {
        from: P2,
        to: P2,
    },
    Circle {
        center: P2,
        d: f64,
    },
    /// `angle` in degrees, in (-45, 45].
    Rect {
        center: P2,
        size: [f64; 2],
        angle: f64,
    },
    /// Corner `k` at `angle + k·360°/sides` (degrees), as in the evaluator.
    Polygon {
        sides: usize,
        center: P2,
        d: f64,
        flats: bool,
        angle: f64,
    },
    /// Chained `line`s through `points`, as the Line tool writes them.
    /// `right`: the corner at `points[0]` is a right angle, locked with
    /// `perpendicular` (the free points become `~` hints, spec §13).
    Lines {
        points: Vec<P2>,
        closed: bool,
        right: bool,
    },
    Polyline {
        points: Vec<P2>,
        closed: bool,
    },
}

/// One way to write the stroke.
#[derive(Clone, Debug)]
pub struct Candidate {
    /// `line`, `lines`, `circle`, `rect`, `square`, `triangle`,
    /// `right-triangle`, `equilateral-triangle`, `regular-polygon`,
    /// `polygon` or `freehand`.
    pub kind: &'static str,
    /// For the chip: "Rectangle 40 × 25".
    pub title: String,
    /// In (0, 1], best first. Not a probability.
    pub score: f64,
    pub shape: Shape,
}

impl Candidate {
    /// The statements to write, one per line, with fresh `l1`, `l2`, …
    /// names for lines (the first not used as a word in `source`).
    pub fn statements(&self, source: &str) -> Vec<String> {
        self.shape.statements(source)
    }

    /// The outline to preview, and whether it is closed.
    pub fn outline(&self) -> (Vec<P2>, bool) {
        self.shape.outline()
    }
}

/// The ways to write `stroke` (points in drawing order, sketch
/// coordinates), best first. Empty for a stroke too short to read.
pub fn recognize(stroke: &[P2], o: &Options) -> Vec<Candidate> {
    let pts = dedupe(stroke);
    if pts.len() < 2 {
        return Vec::new();
    }
    let (lo, hi) = bbox(&pts);
    let diag = dist(lo, hi);
    if diag < 1e-6 {
        return Vec::new();
    }
    let len = path_len(&pts, false);
    let q = resample(&pts, 128);
    // Closed: it ends near where it started, after going round.
    let gap = dist(pts[0], pts[pts.len() - 1]);
    let closed = gap <= 0.25 * diag && len >= 1.6 * diag;
    let path = if closed { trim_loop(&q, diag) } else { q };
    let ctx = Ctx {
        path: &path,
        closed,
        diag,
        band: (0.035 * diag).max(0.5 * o.grid),
        grid: o.grid,
    };
    let mut out = Vec::new();
    if closed {
        closed_candidates(&ctx, &mut out);
    } else {
        open_candidates(&ctx, &mut out);
    }
    if let Some(c) = freehand(&ctx) {
        out.push(c);
    }
    out.retain(|c| c.score >= 0.05);
    // stable: ties keep the order they were made in
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut seen: Vec<Shape> = Vec::new();
    out.retain(|c| {
        if seen.contains(&c.shape) {
            return false;
        }
        seen.push(c.shape.clone());
        true
    });
    out
}

struct Ctx<'a> {
    /// The stroke resampled evenly; for a closed one, trimmed to one loop.
    path: &'a [P2],
    closed: bool,
    /// Size of the stroke: its bounding box diagonal.
    diag: f64,
    /// How far a value may move to become round.
    band: f64,
    grid: f64,
}

impl Ctx<'_> {
    /// How well an outline matches the stroke, in (0, 1]: 1 for a perfect
    /// match, 1/e when they are [`SIGMA`] of the stroke's size apart (RMS).
    fn fit(&self, outline: &[P2], closed: bool) -> f64 {
        let e = mismatch(self.path, self.closed, outline, closed) / self.diag;
        (-(e / SIGMA).powi(2)).exp()
    }
}

fn candidate(kind: &'static str, title: String, shape: Shape, score: f64) -> Candidate {
    Candidate {
        kind,
        title,
        // rounded so tiny float differences never reorder the list
        score: (score * 1e6).round() / 1e6,
        shape,
    }
}

/// The mismatch (relative to the stroke's size) that costs a class of
/// shape 1/e of its score. A hand's wobble is well below it; a hexagon's
/// corners against the best ellipse are about at it.
const SIGMA: f64 = 0.015;

/// How far a hand drawing a special shape strays from it: the deviation
/// that costs the special shape 1/e of its score.
const ANGLE_SLACK: f64 = 12.0; // degrees
const RATIO_SLACK: f64 = 0.2; // side lengths, relative

/// Gaussian falloff: 1 at 0, 1/e at `slack`.
fn near(x: f64, slack: f64) -> f64 {
    (-(x / slack).powi(2)).exp()
}

// ---------------------------------------------------------------------------
// Closed strokes
//
// A hand distorts what it draws: a circle comes out as an ellipse, a
// hexagon squashed. So each class is fitted up to that (an ellipse for
// round shapes, a polygon with free corners for k corners), and each
// special shape scores its class's fit times how close the class's fit is
// to it (a right angle within ~10°, equal sides within ~20 %).

fn closed_candidates(ctx: &Ctx, out: &mut Vec<Candidate>) {
    let b = ctx.band;
    if let Some(e) = fit_ellipse(ctx.path) {
        let fit = ctx.fit(&e.outline(), true);
        let round = near(1.0 - e.b / e.a, RATIO_SLACK);
        let center = snap_pt(e.c, b);
        let d = snap_len(e.a + e.b, b);
        out.push(candidate(
            "circle",
            format!("Circle ⌀ {}", num(d)),
            Shape::Circle { center, d },
            fit * round,
        ));
    }
    let mut seen = BTreeSet::new();
    for tol in [0.025, 0.05, 0.09] {
        let poly = corners(ctx.path, true, tol * ctx.diag, ctx.diag);
        let k = poly.len();
        if !(3..=12).contains(&k) || !seen.insert(k) {
            continue;
        }
        let fit = ctx.fit(&poly, true);
        match k {
            3 => triangles(ctx, &poly, fit, out),
            4 => quads(ctx, &poly, fit, out),
            _ => regular(ctx, &poly, fit, out),
        }
        // any k corners, as drawn: the fallback when nothing special fits
        if let Some(points) = snap_corners(&poly, true, b / 2.0) {
            let (kind, title, prior) = if k == 3 {
                ("triangle", "Triangle".to_string(), 0.55)
            } else {
                let title = format!("{} ({k} lines)", capital(&polygon_name(k)));
                (
                    "polygon",
                    title,
                    if k == 4 { 0.45 } else { 0.45 - 0.03 * k as f64 },
                )
            };
            let shape = Shape::Lines {
                points,
                closed: true,
                right: false,
            };
            out.push(candidate(kind, title, shape, fit * prior));
        }
    }
}

fn triangles(ctx: &Ctx, p: &[P2], fit: f64, out: &mut Vec<Candidate>) {
    let b = ctx.band;
    let angles: Vec<f64> = (0..3).map(|i| inner_angle(p, i)).collect();
    // right: the corner closest to 90°, its legs at right angles
    let (bi, ba) = angles
        .iter()
        .copied()
        .enumerate()
        .min_by(|x, y| (x.1 - 90.0).abs().total_cmp(&(y.1 - 90.0).abs()))
        .unwrap();
    let right = near(ba - 90.0, ANGLE_SLACK);
    if right >= 0.05 {
        let corner = p[bi];
        let u = sub(p[(bi + 1) % 3], corner);
        let v = sub(p[(bi + 2) % 3], corner);
        let s = cross(u, v).signum();
        // the legs' common direction: u, and v turned back by 90°
        let tu = deg(u[1].atan2(u[0]));
        let tv = deg(v[1].atan2(v[0])) - s * 90.0;
        let phi = snap_dir(circ_mean(&[tu, tv], 360.0), 360.0);
        let (du, dv) = (dir(phi), dir(phi + s * 90.0));
        let la = snap_len(dot(u, du), b);
        let lc = snap_len(dot(v, dv), b);
        let corner = snap_pt(corner, b);
        let pa = r2p(add(corner, mul(du, la)));
        let pc = r2p(add(corner, mul(dv, lc)));
        out.push(candidate(
            "right-triangle",
            format!("Right triangle {} × {}", num(la), num(lc)),
            Shape::Lines {
                points: vec![corner, pa, pc],
                closed: true,
                right: true,
            },
            fit * right,
        ));
    }
    let worst = angles.iter().map(|a| (a - 60.0).abs()).fold(0.0, f64::max);
    let equal = near(worst, ANGLE_SLACK);
    if equal >= 0.05 {
        out.push(regular_shape(ctx, p, fit * equal));
    }
}

fn quads(ctx: &Ctx, p: &[P2], fit: f64, out: &mut Vec<Candidate>) {
    let b = ctx.band;
    let worst = (0..4)
        .map(|i| (inner_angle(p, i) - 90.0).abs())
        .fold(0.0, f64::max);
    let square_corners = near(worst, ANGLE_SLACK);
    if square_corners < 0.05 {
        return;
    }
    // the sides' common direction, modulo 90°
    let dirs: Vec<f64> = (0..4)
        .map(|i| {
            let d = sub(p[(i + 1) % 4], p[i]);
            deg(d[1].atan2(d[0]))
        })
        .collect();
    let mut angle = snap_dir(circ_mean(&dirs, 90.0), 90.0);
    if angle > 45.0 {
        angle -= 90.0;
    }
    let (u, v) = (dir(angle), dir(angle + 90.0));
    let mut xs: Vec<f64> = p.iter().map(|q| dot(*q, u)).collect();
    let mut ys: Vec<f64> = p.iter().map(|q| dot(*q, v)).collect();
    xs.sort_by(f64::total_cmp);
    ys.sort_by(f64::total_cmp);
    // between the two lower and the two upper corners
    let w = (xs[2] + xs[3] - xs[0] - xs[1]) / 2.0;
    let h = (ys[2] + ys[3] - ys[0] - ys[1]) / 2.0;
    let cu = xs.iter().sum::<f64>() / 4.0;
    let cv = ys.iter().sum::<f64>() / 4.0;
    let center = snap_pt(add(mul(u, cu), mul(v, cv)), b);
    let tilt = if angle == 0.0 {
        String::new()
    } else {
        format!(" at {}°", num(angle))
    };
    let (sw, sh) = (snap_len(w, b), snap_len(h, b));
    out.push(candidate(
        "rect",
        format!("Rectangle {} × {}{tilt}", num(sw), num(sh)),
        Shape::Rect {
            center,
            size: [sw, sh],
            angle,
        },
        // a little less than a square that fits as well
        fit * square_corners * 0.85,
    ));
    let square = near((w - h).abs() / w.max(h), 0.15);
    if square >= 0.05 {
        let s = snap_len((w + h) / 2.0, b);
        out.push(candidate(
            "square",
            format!("Square {}{tilt}", num(s)),
            Shape::Rect {
                center,
                size: [s, s],
                angle,
            },
            fit * square_corners * square,
        ));
    }
}

/// A regular polygon through k ≥ 5 corners `p`, if they are close to one.
fn regular(ctx: &Ctx, p: &[P2], fit: f64, out: &mut Vec<Candidate>) {
    let n = p.len();
    let want = 180.0 * (n as f64 - 2.0) / n as f64;
    let worst = (0..n)
        .map(|i| (inner_angle(p, i) - want).abs())
        .fold(0.0, f64::max);
    let sides: Vec<f64> = (0..n).map(|i| dist(p[i], p[(i + 1) % n])).collect();
    let mean = sides.iter().sum::<f64>() / n as f64;
    let spread = sides
        .iter()
        .map(|s| (s / mean - 1.0).abs())
        .fold(0.0, f64::max);
    let score = fit * near(worst, ANGLE_SLACK) * near(spread, RATIO_SLACK);
    if score >= 0.05 {
        out.push(regular_shape(ctx, p, score));
    }
}

/// The regular polygon closest to corners `p` (an equilateral triangle
/// for 3), snapped.
fn regular_shape(ctx: &Ctx, p: &[P2], score: f64) -> Candidate {
    let n = p.len();
    let nf = n as f64;
    let ccw: Vec<P2> = if signed_area(p) < 0.0 {
        p.iter().rev().copied().collect()
    } else {
        p.to_vec()
    };
    let c = centroid(&ccw);
    let r = ccw.iter().map(|q| dist(*q, c)).sum::<f64>() / nf;
    // each corner's angle less its share: the rotation, modulo a sector
    let sector = 360.0 / nf;
    let shares: Vec<f64> = ccw
        .iter()
        .enumerate()
        .map(|(k, q)| deg((q[1] - c[1]).atan2(q[0] - c[0])) - sector * k as f64)
        .collect();
    let angle = snap_dir(circ_mean(&shares, sector), sector);
    // even polygons across flats (nuts, sockets), odd ones across corners
    let flats = n.is_multiple_of(2);
    let d = if flats {
        2.0 * r * (PI / nf).cos()
    } else {
        2.0 * r
    };
    let d = snap_len(d, ctx.band);
    let center = snap_pt(c, ctx.band);
    let (kind, title) = if n == 3 {
        (
            "equilateral-triangle",
            format!("Equilateral triangle ⌀ {}", num(d)),
        )
    } else {
        let size = if flats {
            format!("{} across flats", num(d))
        } else {
            format!("⌀ {}", num(d))
        };
        (
            "regular-polygon",
            format!("Regular {} {size}", polygon_name(n)),
        )
    };
    candidate(
        kind,
        title,
        Shape::Polygon {
            sides: n,
            center,
            d,
            flats,
            angle,
        },
        score,
    )
}

// ---------------------------------------------------------------------------
// Open strokes

fn open_candidates(ctx: &Ctx, out: &mut Vec<Candidate>) {
    let b = ctx.band;
    let path = ctx.path;
    // a line: the best-fitting one, between the projections of the ends
    let line = fit_line(path);
    let a = project(path[0], line);
    let z = project(path[path.len() - 1], line);
    let fit = ctx.fit(&[a, z], false);
    let v = sub(z, a);
    let phi = snap_dir(deg(v[1].atan2(v[0])), 360.0);
    let len = snap_len(norm(v), b);
    let from = snap_pt(a, b);
    let to = r2p(add(from, mul(dir(phi), len)));
    out.push(candidate(
        "line",
        format!("Line {} mm", num(len)),
        Shape::Line { from, to },
        fit,
    ));
    let mut seen = BTreeSet::new();
    for tol in [0.025, 0.05, 0.09] {
        let poly = corners(path, false, tol * ctx.diag, ctx.diag);
        let k = poly.len() - 1;
        if !(2..=12).contains(&k) || !seen.insert(k) {
            continue;
        }
        let fit = ctx.fit(&poly, false);
        if let Some(points) = snap_corners(&poly, false, b / 2.0) {
            out.push(candidate(
                "lines",
                format!("{k} connected lines"),
                Shape::Lines {
                    points,
                    closed: false,
                    right: false,
                },
                fit * (0.8 - 0.02 * k as f64),
            ));
        }
    }
}

/// Keep freehand: the stroke as a simplified polyline, rounded to 0.1 mm
/// (or the grid, when that is finer). Always offered, below anything that
/// fits.
fn freehand(ctx: &Ctx) -> Option<Candidate> {
    let step = ctx.grid.clamp(0.01, 0.1);
    let mut tol = 0.008 * ctx.diag;
    let mut pts;
    loop {
        let idx = dp_cyclic_or_open(ctx.path, ctx.closed, tol);
        pts = Vec::new();
        for i in idx {
            let p = ctx.path[i];
            let q = [round_to(p[0], step), round_to(p[1], step)];
            if pts.last() != Some(&q) {
                pts.push(q);
            }
        }
        if ctx.closed && pts.len() > 1 && pts.first() == pts.last() {
            pts.pop();
        }
        if pts.len() <= 64 {
            break;
        }
        tol *= 1.5;
    }
    if pts.len() < if ctx.closed { 3 } else { 2 } {
        return None;
    }
    let n = pts.len();
    Some(candidate(
        "freehand",
        format!("Keep freehand ({n} points)"),
        Shape::Polyline {
            points: pts,
            closed: ctx.closed,
        },
        0.2,
    ))
}

// ---------------------------------------------------------------------------
// Corners

/// The corners of `path` as fitted points: Douglas–Peucker at `tol`, then
/// near-straight corners and short sides (a rounded corner) merged, then
/// each corner placed where the lines fitted to its two sides meet. For an
/// open path the ends are included.
fn corners(path: &[P2], closed: bool, tol: f64, diag: f64) -> Vec<P2> {
    let n = path.len();
    // A closed loop starts at the point furthest from its centre, which is
    // a corner if it has any.
    let pts: Vec<P2> = if closed {
        let c = centroid(path);
        let s = (0..n)
            .max_by(|a, b| dist(path[*a], c).total_cmp(&dist(path[*b], c)))
            .unwrap_or(0);
        (0..n).map(|i| path[(s + i) % n]).collect()
    } else {
        path.to_vec()
    };
    let mut idx = dp_cyclic_or_open(&pts, closed, tol);
    let min_corners = if closed { 3 } else { 2 };
    loop {
        let m = idx.len();
        if m <= min_corners {
            break;
        }
        let interior: Vec<usize> = if closed {
            (0..m).collect()
        } else {
            (1..m - 1).collect()
        };
        let turn = |j: usize| {
            let a = pts[idx[(j + m - 1) % m]];
            let b = pts[idx[j]];
            let c = pts[idx[(j + 1) % m]];
            angle_between(sub(b, a), sub(c, b))
        };
        // a corner that hardly turns is part of a straight side
        if let Some(j) = interior
            .iter()
            .copied()
            .min_by(|x, y| turn(*x).total_cmp(&turn(*y)))
            && turn(j) < 30.0
        {
            idx.remove(j);
            continue;
        }
        // a short side between two corners is one rounded corner
        let sides = if closed { m } else { m - 1 };
        let len = |j: usize| dist(pts[idx[j]], pts[idx[(j + 1) % m]]);
        let j = (0..sides)
            .min_by(|x, y| len(*x).total_cmp(&len(*y)))
            .unwrap();
        if len(j) < 0.12 * diag {
            let (a, b) = (idx[j], idx[(j + 1) % m]);
            if !closed && j == 0 {
                idx.remove(1);
            } else if !closed && j == sides - 1 {
                idx.remove(m - 2);
            } else {
                let mid = if b > a {
                    (a + b) / 2
                } else {
                    ((a + b + n) / 2) % n
                };
                idx.retain(|i| *i != a && *i != b);
                idx.push(mid);
                idx.sort_unstable();
            }
            continue;
        }
        break;
    }
    // fit a line to the middle of each side
    let m = idx.len();
    let sides = if closed { m } else { m - 1 };
    let lines: Vec<(P2, P2)> = (0..sides)
        .map(|j| {
            let a = idx[j];
            let b = if j + 1 < m { idx[j + 1] } else { idx[0] + n };
            let cut = (b - a) / 5;
            let seg: Vec<P2> = (a + cut..=b - cut).map(|i| pts[i % n]).collect();
            if seg.len() >= 2 {
                fit_line(&seg)
            } else {
                let d = sub(pts[b % n], pts[a]);
                (pts[a], mul(d, 1.0 / norm(d).max(1e-12)))
            }
        })
        .collect();
    let mut out = Vec::with_capacity(m);
    for j in 0..m {
        let p = pts[idx[j]];
        let q = if !closed && j == 0 {
            project(p, lines[0])
        } else if !closed && j == m - 1 {
            project(p, lines[sides - 1])
        } else {
            let l0 = lines[(j + sides - 1) % sides];
            let l1 = lines[j % sides];
            // where the sides meet, even if the hand rounded the corner off
            // or stopped short of it
            match intersect(l0, l1) {
                Some(x) if dist(x, p) <= 0.35 * diag => x,
                _ => p,
            }
        };
        out.push(q);
    }
    out
}

/// Corners snapped: sides within 6° of horizontal or vertical made exactly
/// so, then every coordinate made round within `band`. None if a side
/// collapses.
fn snap_corners(p: &[P2], closed: bool, band: f64) -> Option<Vec<P2>> {
    let m = p.len();
    let mut q = p.to_vec();
    let sides = if closed { m } else { m - 1 };
    for j in 0..sides {
        let (a, b) = (j, (j + 1) % m);
        let d = sub(p[b], p[a]);
        let t = deg(d[1].atan2(d[0])).rem_euclid(180.0);
        if t.min(180.0 - t) <= 6.0 {
            let y = (q[a][1] + q[b][1]) / 2.0;
            q[a][1] = y;
            q[b][1] = y;
        } else if (t - 90.0).abs() <= 6.0 {
            let x = (q[a][0] + q[b][0]) / 2.0;
            q[a][0] = x;
            q[b][0] = x;
        }
    }
    let q: Vec<P2> = q.iter().map(|v| snap_pt(*v, band)).collect();
    for j in 0..sides {
        if dist(q[j], q[(j + 1) % m]) < band {
            return None;
        }
    }
    Some(q)
}

/// Douglas–Peucker indices into `pts`; a closed one is split at its first
/// point and the point furthest from it.
fn dp_cyclic_or_open(pts: &[P2], closed: bool, tol: f64) -> Vec<usize> {
    let n = pts.len();
    if !closed {
        let mut keep = vec![0, n - 1];
        dp(pts, 0, n - 1, tol, &mut keep);
        keep.sort_unstable();
        keep.dedup();
        return keep;
    }
    let far = (0..n)
        .max_by(|a, b| dist(pts[*a], pts[0]).total_cmp(&dist(pts[*b], pts[0])))
        .unwrap_or(0);
    let mut ring: Vec<P2> = pts.to_vec();
    ring.push(pts[0]);
    let mut keep = vec![0, far];
    dp(&ring, 0, far, tol, &mut keep);
    dp(&ring, far, n, tol, &mut keep);
    keep.retain(|i| *i < n);
    keep.sort_unstable();
    keep.dedup();
    keep
}

fn dp(pts: &[P2], a: usize, b: usize, tol: f64, keep: &mut Vec<usize>) {
    if b <= a + 1 {
        return;
    }
    let (mut best, mut at) = (0.0, a);
    for i in a + 1..b {
        let d = seg_dist(pts[i], pts[a], pts[b]);
        if d > best {
            (best, at) = (d, i);
        }
    }
    if best > tol {
        keep.push(at);
        dp(pts, a, at, tol, keep);
        dp(pts, at, b, tol, keep);
    }
}

/// One loop of a closed stroke: an end that runs past the start (crossing
/// it, or doubling back right over it) is cut where it does, so the
/// overshoot doesn't count as a side. One that stops short keeps all of
/// it; so does a sharp corner whose sides merely come close.
fn trim_loop(q: &[P2], diag: f64) -> Vec<P2> {
    let n = q.len();
    let k = n / 5;
    for i in 0..k {
        for j in (n - k..n - 1).rev() {
            if crosses(q[i], q[i + 1], q[j], q[j + 1]) {
                return resample(&q[i + 1..=j], 128);
            }
        }
    }
    let mut best = (f64::INFINITY, 0, n - 1);
    for i in 0..k {
        for j in n - k..n {
            let d = dist(q[i], q[j]);
            if d < best.0 {
                best = (d, i, j);
            }
        }
    }
    if best.0 < 0.02 * diag && best.2 > best.1 + 2 {
        return resample(&q[best.1..=best.2], 128);
    }
    q.to_vec()
}

/// Whether segments a–b and c–d cross.
fn crosses(a: P2, b: P2, c: P2, d: P2) -> bool {
    let side = |p: P2, q: P2, r: P2| cross(sub(q, p), sub(r, p));
    let (d1, d2) = (side(c, d, a), side(c, d, b));
    let (d3, d4) = (side(a, b, c), side(a, b, d));
    d1 * d2 < 0.0 && d3 * d4 < 0.0
}

// ---------------------------------------------------------------------------
// Fitting

/// An ellipse: centre, semi-axes `a` ≥ `b`, and the direction of `a`.
struct Ellipse {
    c: P2,
    a: f64,
    b: f64,
    u: P2,
}

impl Ellipse {
    fn outline(&self) -> Vec<P2> {
        let v = [-self.u[1], self.u[0]];
        (0..72)
            .map(|i| {
                let t = TAU * i as f64 / 72.0;
                add(
                    self.c,
                    add(mul(self.u, self.a * t.cos()), mul(v, self.b * t.sin())),
                )
            })
            .collect()
    }
}

/// The ellipse through an evenly sampled loop: the least-squares conic
/// (jitter across the stroke averages out), or, if that isn't an
/// ellipse, one from the loop's principal directions.
fn fit_ellipse(p: &[P2]) -> Option<Ellipse> {
    fit_conic(p).or_else(|| fit_ellipse_pca(p))
}

/// Least squares `A x² + B xy + C y² + D x + E y = 1` about the centroid,
/// as an ellipse.
fn fit_conic(p: &[P2]) -> Option<Ellipse> {
    let c = centroid(p);
    let mut m = [[0.0f64; 6]; 5];
    for q in p {
        let (x, y) = (q[0] - c[0], q[1] - c[1]);
        let row = [x * x, x * y, y * y, x, y];
        for i in 0..5 {
            for j in 0..5 {
                m[i][j] += row[i] * row[j];
            }
            m[i][5] += row[i];
        }
    }
    let [a, b, cc, d, e] = solve5(m)?;
    if b * b - 4.0 * a * cc >= 0.0 {
        return None; // a hyperbola or parabola: not round
    }
    // centre, and the constant once the conic is moved there
    let det = 4.0 * a * cc - b * b;
    let x0 = (b * e - 2.0 * cc * d) / det;
    let y0 = (b * d - 2.0 * a * e) / det;
    let f = -1.0 + (d * x0 + e * y0) / 2.0;
    // axes: eigen of [[a, b/2], [b/2, cc]]
    let mean = (a + cc) / 2.0;
    let diff = ((a - cc) / 2.0).hypot(b / 2.0);
    let (l_small, l_big) = (mean - diff, mean + diff);
    if l_small <= 0.0 || f >= 0.0 {
        return None;
    }
    let major = (-f / l_small).sqrt();
    let minor = (-f / l_big).sqrt();
    // the major axis is the eigenvector of the smaller eigenvalue
    let t = 0.5 * b.atan2(a - cc) + PI / 2.0;
    let u = [t.cos(), t.sin()];
    Some(Ellipse {
        c: [c[0] + x0, c[1] + y0],
        a: major,
        b: minor,
        u,
    })
}

/// Gaussian elimination with partial pivoting on an augmented 5 × 6 matrix.
fn solve5(mut m: [[f64; 6]; 5]) -> Option<[f64; 5]> {
    for col in 0..5 {
        let piv = (col..5).max_by(|x, y| m[*x][col].abs().total_cmp(&m[*y][col].abs()))?;
        if m[piv][col].abs() < 1e-12 {
            return None;
        }
        m.swap(col, piv);
        for r in 0..5 {
            if r != col {
                let k = m[r][col] / m[col][col];
                for j in col..6 {
                    m[r][j] -= k * m[col][j];
                }
            }
        }
    }
    let mut out = [0.0; 5];
    for i in 0..5 {
        out[i] = m[i][5] / m[i][i];
    }
    Some(out)
}

/// The ellipse round an evenly sampled loop: axes from its principal
/// directions, then scaled so the points lie on it on average.
fn fit_ellipse_pca(p: &[P2]) -> Option<Ellipse> {
    let c = centroid(p);
    let (mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0);
    for q in p {
        let (x, y) = (q[0] - c[0], q[1] - c[1]);
        sxx += x * x;
        syy += y * y;
        sxy += x * y;
    }
    let n = p.len() as f64;
    let (sxx, syy, sxy) = (sxx / n, syy / n, sxy / n);
    let t = 0.5 * (2.0 * sxy).atan2(sxx - syy);
    let u = [t.cos(), t.sin()];
    let v = [-u[1], u[0]];
    let var = |d: P2| p.iter().map(|q| dot(sub(*q, c), d).powi(2)).sum::<f64>() / n;
    // a circle of radius r sampled evenly has variance r²/2 along any axis
    let (mut a, mut b) = ((2.0 * var(u)).sqrt(), (2.0 * var(v)).sqrt());
    if b < 1e-9 {
        return None;
    }
    let rho = p
        .iter()
        .map(|q| {
            let d = sub(*q, c);
            ((dot(d, u) / a).powi(2) + (dot(d, v) / b).powi(2)).sqrt()
        })
        .sum::<f64>()
        / n;
    a *= rho;
    b *= rho;
    Some(if a >= b {
        Ellipse { c, a, b, u }
    } else {
        Ellipse {
            c,
            a: b,
            b: a,
            u: v,
        }
    })
}

/// Total least-squares line: a point on it and its unit direction.
fn fit_line(p: &[P2]) -> (P2, P2) {
    let c = centroid(p);
    let (mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0);
    for q in p {
        let (x, y) = (q[0] - c[0], q[1] - c[1]);
        sxx += x * x;
        syy += y * y;
        sxy += x * y;
    }
    let t = 0.5 * (2.0 * sxy).atan2(sxx - syy);
    (c, [t.cos(), t.sin()])
}

/// Symmetric RMS distance between the stroke and an outline: stroke
/// points to the outline, and outline points to the stroke (so a shape
/// with parts nobody drew is penalised too).
fn mismatch(path: &[P2], path_closed: bool, outline: &[P2], closed: bool) -> f64 {
    let to_outline = rms(path.iter().map(|p| poly_dist(*p, outline, closed)));
    let samples = resample_closed(outline, closed, 96);
    // A closed stroke that stops short of its start leaves a gap: what
    // lies across it wasn't drawn yet, and isn't held against the outline.
    let (first, last) = (path[0], path[path.len() - 1]);
    let to_path = rms(samples.iter().filter_map(|p| {
        let d = poly_dist(*p, path, false);
        (!path_closed || seg_dist(*p, last, first) >= d).then_some(d)
    }));
    ((to_outline.powi(2) + to_path.powi(2)) / 2.0).sqrt()
}

fn rms(xs: impl Iterator<Item = f64>) -> f64 {
    let (mut s, mut n) = (0.0, 0.0);
    for x in xs {
        s += x * x;
        n += 1.0;
    }
    if n == 0.0 { 0.0 } else { (s / n).sqrt() }
}

// ---------------------------------------------------------------------------
// Snapping

/// The roundest positive length within `band` of `v`: a multiple of 10,
/// then 5, 1, 0.5, 0.1; else `v` to 0.01 mm.
fn snap_len(v: f64, band: f64) -> f64 {
    for step in [10.0, 5.0, 1.0, 0.5, 0.1] {
        let m = round_to(v, step);
        if m > 0.0 && (m - v).abs() <= band {
            return m;
        }
    }
    round_to(v, 0.01).max(0.01)
}

/// The roundest coordinate within `band` of `v`.
fn snap_coord(v: f64, band: f64) -> f64 {
    for step in [10.0, 5.0, 1.0, 0.5, 0.1] {
        let m = round_to(v, step);
        if (m - v).abs() <= band {
            return m;
        }
    }
    round_to(v, 0.01)
}

fn snap_pt(p: P2, band: f64) -> P2 {
    [snap_coord(p[0], band), snap_coord(p[1], band)]
}

/// A drawn direction (degrees, modulo the shape's symmetry `period`) as the
/// angle meant: multiples of 90° within 8°, of 45°, 15° and half the
/// period (a pentagon's 36°) within 5°, else the nearest 5°. In
/// [0, period).
fn snap_dir(a: f64, period: f64) -> f64 {
    let a = a.rem_euclid(period);
    for (step, within) in [(90.0, 8.0), (45.0, 5.0), (15.0, 5.0), (period / 2.0, 5.0)] {
        // the multiples of `step` in [0, period], nearest first
        let lo = (a / step).floor() * step;
        let m = if a - lo <= lo + step - a {
            lo
        } else {
            lo + step
        };
        if m <= period + 1e-9 && (m - a).abs() <= within {
            return round_to(m, 1e-6).rem_euclid(period);
        }
    }
    round_to(a, 5.0).rem_euclid(period)
}

fn round_to(v: f64, step: f64) -> f64 {
    let r = (v / step).round() * step;
    // 0.30000000000000004 → 0.3
    (r * 1e6).round() / 1e6 + 0.0
}

fn r2p(p: P2) -> P2 {
    [round_to(p[0], 0.01), round_to(p[1], 0.01)]
}

// ---------------------------------------------------------------------------
// Writing

impl Shape {
    /// The statements to write, one per line (see [`Candidate::statements`]).
    pub fn statements(&self, source: &str) -> Vec<String> {
        match self {
            Shape::Line { from, to } => {
                let name = Names::new(source).next();
                vec![format!("{name} = line from: {} to: {}", pt(*from), pt(*to))]
            }
            Shape::Circle { center, d } => {
                vec![format!("circle at: {} d: {}", pt(*center), num(*d))]
            }
            Shape::Rect {
                center,
                size,
                angle,
            } => {
                let mut s = format!(
                    "rect at: {} size: ({}, {})",
                    pt(*center),
                    num(size[0]),
                    num(size[1])
                );
                if *angle != 0.0 {
                    s.push_str(&format!(" angle: {}deg", num(*angle)));
                }
                vec![s]
            }
            Shape::Polygon {
                sides,
                center,
                d,
                flats,
                angle,
            } => {
                let mut s = format!("polygon sides: {sides} at: {} d: {}", pt(*center), num(*d));
                if *flats {
                    s.push_str(" across: flats");
                }
                if *angle != 0.0 {
                    s.push_str(&format!(" angle: {}deg", num(*angle)));
                }
                vec![s]
            }
            Shape::Lines {
                points,
                closed,
                right,
            } => {
                let mut names = Names::new(source);
                let n = points.len();
                let count = if *closed { n } else { n - 1 };
                let ids: Vec<String> = (0..count).map(|_| names.next()).collect();
                // with a lock, the free points are hints (spec §13)
                let hint = if *right { "~" } else { "" };
                let mut out = Vec::new();
                for (i, id) in ids.iter().enumerate() {
                    let from = if i == 0 {
                        pt(points[0])
                    } else {
                        format!("{}.end", ids[i - 1])
                    };
                    let to = if i + 1 < n {
                        format!("{hint}{}", pt(points[i + 1]))
                    } else {
                        format!("{}.start", ids[0])
                    };
                    out.push(format!("{id} = line from: {from} to: {to}"));
                }
                if *right {
                    // the corner where the last line meets the first, named in
                    // drawing order like the GUI's corner locks
                    out.push(format!(
                        "constrain perpendicular({}, {})",
                        ids[count - 1],
                        ids[0]
                    ));
                }
                out
            }
            Shape::Polyline { points, closed } => {
                let list = points.iter().map(|p| pt(*p)).collect::<Vec<_>>().join(", ");
                let tail = if *closed { " closed: true" } else { "" };
                vec![format!("polyline points: [{list}]{tail}")]
            }
        }
    }

    /// The outline (for previews and scoring), and whether it is closed.
    pub fn outline(&self) -> (Vec<P2>, bool) {
        match self {
            Shape::Line { from, to } => (vec![*from, *to], false),
            Shape::Circle { center, d } => {
                let pts = (0..72)
                    .map(|i| {
                        let t = TAU * i as f64 / 72.0;
                        [center[0] + d / 2.0 * t.cos(), center[1] + d / 2.0 * t.sin()]
                    })
                    .collect();
                (pts, true)
            }
            Shape::Rect {
                center,
                size,
                angle,
            } => {
                let (u, v) = (dir(*angle), dir(angle + 90.0));
                let pts = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
                    .iter()
                    .map(|(a, b)| {
                        add(
                            *center,
                            add(mul(u, a * size[0] / 2.0), mul(v, b * size[1] / 2.0)),
                        )
                    })
                    .collect();
                (pts, true)
            }
            Shape::Polygon {
                sides,
                center,
                d,
                flats,
                angle,
            } => {
                let n = *sides as f64;
                let r = if *flats {
                    d / 2.0 / (PI / n).cos()
                } else {
                    d / 2.0
                };
                let pts = (0..*sides)
                    .map(|k| {
                        let t = angle.to_radians() + TAU * k as f64 / n;
                        [center[0] + r * t.cos(), center[1] + r * t.sin()]
                    })
                    .collect();
                (pts, true)
            }
            Shape::Lines { points, closed, .. } | Shape::Polyline { points, closed } => {
                (points.clone(), *closed)
            }
        }
    }
}

/// Fresh `l1`, `l2`, … : names not used as a word in the source (the same
/// rule as the app's `freshName`).
struct Names {
    taken: BTreeSet<String>,
    i: usize,
}

impl Names {
    fn new(source: &str) -> Self {
        let taken = source
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect();
        Names { taken, i: 0 }
    }

    fn next(&mut self) -> String {
        loop {
            self.i += 1;
            let name = format!("l{}", self.i);
            if !self.taken.contains(&name) {
                self.taken.insert(name.clone());
                return name;
            }
        }
    }
}

/// A number as the GUI writes it: to 0.01 mm, no trailing zeros.
pub fn num(v: f64) -> String {
    let s = format!("{:.2}", (v * 100.0).round() / 100.0);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".to_string()
    } else {
        s.to_string()
    }
}

fn pt(p: P2) -> String {
    format!("({}, {})", num(p[0]), num(p[1]))
}

fn polygon_name(n: usize) -> String {
    match n {
        3 => "triangle".into(),
        4 => "quadrilateral".into(),
        5 => "pentagon".into(),
        6 => "hexagon".into(),
        7 => "heptagon".into(),
        8 => "octagon".into(),
        9 => "nonagon".into(),
        10 => "decagon".into(),
        12 => "dodecagon".into(),
        _ => format!("{n}-gon"),
    }
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

// ---------------------------------------------------------------------------
// Geometry

fn add(a: P2, b: P2) -> P2 {
    [a[0] + b[0], a[1] + b[1]]
}
fn sub(a: P2, b: P2) -> P2 {
    [a[0] - b[0], a[1] - b[1]]
}
fn mul(a: P2, s: f64) -> P2 {
    [a[0] * s, a[1] * s]
}
fn dot(a: P2, b: P2) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: P2, b: P2) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn norm(a: P2) -> f64 {
    a[0].hypot(a[1])
}
fn dist(a: P2, b: P2) -> f64 {
    norm(sub(a, b))
}
fn deg(r: f64) -> f64 {
    r.to_degrees()
}
fn dir(deg: f64) -> P2 {
    let t = deg.to_radians();
    [t.cos(), t.sin()]
}

/// Unsigned angle between two directions, in degrees.
fn angle_between(a: P2, b: P2) -> f64 {
    deg(cross(a, b).atan2(dot(a, b))).abs()
}

/// The inner angle at corner `i` of a polygon (degrees, ≤ 180).
fn inner_angle(p: &[P2], i: usize) -> f64 {
    let m = p.len();
    let a = sub(p[(i + m - 1) % m], p[i]);
    let b = sub(p[(i + 1) % m], p[i]);
    angle_between(a, b)
}

/// Circular mean of angles (degrees) with the given period.
fn circ_mean(a: &[f64], period: f64) -> f64 {
    let k = TAU / period;
    let (s, c) = a.iter().fold((0.0, 0.0), |(s, c), x| {
        (s + (x * k).sin(), c + (x * k).cos())
    });
    (s.atan2(c) / k).rem_euclid(period)
}

fn centroid(p: &[P2]) -> P2 {
    let n = p.len() as f64;
    [
        p.iter().map(|q| q[0]).sum::<f64>() / n,
        p.iter().map(|q| q[1]).sum::<f64>() / n,
    ]
}

fn signed_area(p: &[P2]) -> f64 {
    let n = p.len();
    (0..n).map(|i| cross(p[i], p[(i + 1) % n])).sum::<f64>() / 2.0
}

fn bbox(p: &[P2]) -> (P2, P2) {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for q in p {
        for k in 0..2 {
            lo[k] = lo[k].min(q[k]);
            hi[k] = hi[k].max(q[k]);
        }
    }
    (lo, hi)
}

fn dedupe(p: &[P2]) -> Vec<P2> {
    let mut out: Vec<P2> = Vec::with_capacity(p.len());
    for q in p {
        if !q[0].is_finite() || !q[1].is_finite() {
            continue;
        }
        if out.last().is_none_or(|l| dist(*l, *q) > 1e-9) {
            out.push(*q);
        }
    }
    out
}

fn path_len(p: &[P2], closed: bool) -> f64 {
    let mut l: f64 = p.windows(2).map(|w| dist(w[0], w[1])).sum();
    if closed && p.len() > 1 {
        l += dist(p[p.len() - 1], p[0]);
    }
    l
}

/// `n` points evenly spaced along an open path.
fn resample(p: &[P2], n: usize) -> Vec<P2> {
    let total = path_len(p, false);
    if p.len() < 2 || total == 0.0 {
        return p.to_vec();
    }
    let step = total / (n - 1) as f64;
    let mut out = vec![p[0]];
    let mut seg = 0;
    let mut at = 0.0; // distance travelled up to p[seg]
    for k in 1..n - 1 {
        let want = step * k as f64;
        while seg + 1 < p.len() - 1 && at + dist(p[seg], p[seg + 1]) < want {
            at += dist(p[seg], p[seg + 1]);
            seg += 1;
        }
        let l = dist(p[seg], p[seg + 1]);
        let t = if l > 0.0 {
            ((want - at) / l).clamp(0.0, 1.0)
        } else {
            0.0
        };
        out.push(add(p[seg], mul(sub(p[seg + 1], p[seg]), t)));
    }
    out.push(p[p.len() - 1]);
    out
}

fn resample_closed(p: &[P2], closed: bool, n: usize) -> Vec<P2> {
    if closed && !p.is_empty() {
        let mut ring = p.to_vec();
        ring.push(p[0]);
        let mut r = resample(&ring, n + 1);
        r.pop();
        r
    } else {
        resample(p, n)
    }
}

fn seg_dist(p: P2, a: P2, b: P2) -> f64 {
    let d = sub(b, a);
    let l2 = dot(d, d);
    let t = if l2 > 0.0 {
        (dot(sub(p, a), d) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    dist(p, add(a, mul(d, t)))
}

fn poly_dist(p: P2, poly: &[P2], closed: bool) -> f64 {
    let n = poly.len();
    if n == 1 {
        return dist(p, poly[0]);
    }
    let segs = if closed { n } else { n - 1 };
    (0..segs)
        .map(|i| seg_dist(p, poly[i], poly[(i + 1) % n]))
        .fold(f64::INFINITY, f64::min)
}

fn project(p: P2, (c, d): (P2, P2)) -> P2 {
    add(c, mul(d, dot(sub(p, c), d)))
}

fn intersect((p, d): (P2, P2), (q, e): (P2, P2)) -> Option<P2> {
    let den = cross(d, e);
    // nearly parallel sides: no corner to speak of
    if den.abs() < (15f64).to_radians().sin() {
        return None;
    }
    let t = cross(sub(q, p), e) / den;
    Some(add(p, mul(d, t)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapping_prefers_round_numbers_within_the_band() {
        assert_eq!(snap_len(48.9, 1.2), 50.0);
        assert_eq!(snap_len(37.3, 1.2), 37.0);
        assert_eq!(snap_len(4.7, 0.5), 5.0);
        assert_eq!(snap_len(0.62, 0.05), 0.6);
        assert_eq!(snap_coord(-0.4, 1.0), 0.0);
        assert_eq!(snap_dir(3.0, 360.0), 0.0);
        assert_eq!(snap_dir(358.0, 360.0), 0.0);
        assert_eq!(snap_dir(87.0, 90.0), 0.0);
        assert_eq!(snap_dir(32.0, 360.0), 30.0);
        assert_eq!(snap_dir(37.0, 360.0), 35.0);
        assert_eq!(snap_dir(47.0, 360.0), 45.0);
    }

    #[test]
    fn numbers_are_written_like_the_gui_writes_them() {
        assert_eq!(num(30.0), "30");
        assert_eq!(num(12.5), "12.5");
        assert_eq!(num(-0.001), "0");
        assert_eq!(num(1.006), "1.01");
    }

    #[test]
    fn line_names_are_fresh() {
        let s = Shape::Lines {
            points: vec![[0.0, 0.0], [30.0, 0.0], [0.0, 20.0]],
            closed: true,
            right: true,
        };
        assert_eq!(
            s.statements("sketch s on: xy\n  l1 = line from: (0, 0) to: (1, 1)\n"),
            vec![
                "l2 = line from: (0, 0) to: ~(30, 0)",
                "l3 = line from: l2.end to: ~(0, 20)",
                "l4 = line from: l3.end to: l2.start",
                "constrain perpendicular(l4, l2)",
            ]
        );
    }
}
