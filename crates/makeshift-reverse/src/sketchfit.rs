//! Section loops to a sketch (concept section 3.4, T12 `section --sketch`):
//! the kernel-free core. The caller evaluates the returned sketch and
//! compares its profile with the section (verification needs the kernel).
//!
//! - Loops are normalised by [`crate::section::analyse_loops`]: outer loops
//!   first, holes after.
//! - Every loop vertex (a segment's start, which is the previous segment's
//!   end) is rounded once, so loops stay closed exactly: a coordinate goes to
//!   the coarsest of 0.5 / 0.1 / 0.05 mm within 1e-3 mm, else to 0.01 mm.
//!   Segments that collapse to a point after rounding are dropped.
//! - Lines are `line from: (u, v) to: (u, v)`. A loop that is one full
//!   circle is `circle at: r:`.
//! - Arcs use the form of example 25, `arc r: at: start: end:`, with the
//!   centre and radius rounded as points are and the angles measured from
//!   the rounded centre to the rounded end points (to 1 / 0.5 / 0.1 deg
//!   within 1e-3 deg, else four decimals); `end - start` is the signed sweep
//!   (negative runs clockwise), as the evaluator reads it. When the rounded
//!   centre and radius don't put both rounded end points on the arc within
//!   [`AT_FORM_TOL`] (the evaluator chains entities at 1e-3 mm), the arc is
//!   written `arc from: to: through:` with exact end points instead, so the
//!   loop still closes.
//! - Sampled segments (pieces of a B-spline) are refused with their span,
//!   never fitted.
//!
//! Output follows spec section 12: two-space indentation, labels in
//! signature order (`crates/makeshift-syntax/src/signatures.rs`: `line`
//! from, to; `arc` from, to, through, r, at, start, end; `circle` at, d, r),
//! numbers in their shortest form, lengths in mm with the `mm` suffix on
//! radii and `deg` on angles; points are bare numbers (mm in a point).
//! Entities are not named: names are the author's job.

use std::f64::consts::TAU;

use crate::decode::{ANGLE_STEPS, LENGTH_STEPS, round_step};
use crate::section::{analyse_loops, arc_geom};
use crate::types::{Seg, Vec2};

/// Fallback rounding for lengths, mm.
pub const LENGTH_GRID: f64 = 0.01;
/// Arcs keep the `at:` form when both end points computed from the printed
/// centre, radius and angles are within this of the rounded end points.
pub const AT_FORM_TOL: f64 = 1e-4;
/// Rounder steps must be within this, mm (and degrees for angles).
pub const ROUND_TOL: f64 = 1e-3;
/// Line width of spec section 12.
const WIDTH: usize = 100;

#[derive(Debug, Clone, PartialEq)]
pub enum SketchFitError {
    /// No loops.
    Empty,
    /// The sketch name is not an identifier.
    BadName(String),
    /// Loop `loop_index` (1-based, in output order) has sampled segments
    /// (a B-spline) from `from` to `to`.
    Sampled {
        loop_index: usize,
        from: Vec2,
        to: Vec2,
    },
    /// Loop `loop_index` (1-based) isn't closed.
    Open { loop_index: usize, gap: f64 },
    /// Loop `loop_index` (1-based) has a degenerate arc or collapses after
    /// rounding.
    Degenerate { loop_index: usize, what: String },
}

impl std::fmt::Display for SketchFitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use crate::fmt::{f3, v2c};
        match self {
            SketchFitError::Empty => write!(f, "the section has no loops"),
            SketchFitError::BadName(n) => write!(f, "`{n}` is not a valid sketch name"),
            SketchFitError::Sampled {
                loop_index,
                from,
                to,
            } => write!(
                f,
                "unsupported: loop {loop_index} has a sampled curve (B-spline) from {} to {}; \
                 it is not fitted (model it, for example as a fillet, and section again)",
                v2c(*from),
                v2c(*to)
            ),
            SketchFitError::Open { loop_index, gap } => {
                write!(f, "loop {loop_index} is not closed (gap {})", f3(*gap))
            }
            SketchFitError::Degenerate { loop_index, what } => {
                write!(f, "loop {loop_index}: {what}")
            }
        }
    }
}

impl std::error::Error for SketchFitError {}

#[derive(Debug, Clone, PartialEq)]
pub struct SketchFit {
    /// `sketch NAME on: PLANE` and its entities, one newline at the end.
    pub text: String,
    /// The rounded loops, as written (outer first). Arcs carry a point on
    /// the written arc as `m`.
    pub loops: Vec<Vec<Seg>>,
}

/// Round a length: the coarsest of 0.5 / 0.1 / 0.05 within 1e-3, else 0.01.
pub fn round_len(v: f64) -> f64 {
    match round_step(v, &LENGTH_STEPS, ROUND_TOL) {
        Some((r, _)) => r + 0.0,
        None => (v / LENGTH_GRID).round() * LENGTH_GRID + 0.0,
    }
}

/// Round an angle in degrees: 1 / 0.5 / 0.1 within 1e-3, else 1e-4.
pub fn round_deg(v: f64) -> f64 {
    match round_step(v, &ANGLE_STEPS, ROUND_TOL) {
        Some((r, _)) => r + 0.0,
        None => (v * 1e4).round() / 1e4 + 0.0,
    }
}

fn round_pt(p: Vec2) -> Vec2 {
    [round_len(p[0]), round_len(p[1])]
}

/// Shortest decimal form (spec 12.7): at most four decimals, trailing zeros
/// dropped, never `-0`.
pub fn num(v: f64) -> String {
    let r = (v * 1e4).round() / 1e4;
    let s = format!("{:.4}", r + 0.0);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() {
        "0".into()
    } else {
        s.to_string()
    }
}

fn pt(p: Vec2) -> String {
    format!("({}, {})", num(p[0]), num(p[1]))
}

fn dist(a: Vec2, b: Vec2) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

fn valid_name(n: &str) -> bool {
    let mut c = n.chars();
    matches!(c.next(), Some(ch) if ch.is_ascii_alphabetic() || ch == '_')
        && c.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

/// A command with labels, broken one label per continuation line (+4) when
/// longer than the line width.
fn command(indent: &str, head: &str, labels: &[(&str, String)]) -> String {
    let one: String = labels
        .iter()
        .map(|(k, v)| format!(" {k}: {v}"))
        .collect::<String>();
    let line = format!("{indent}{head}{one}");
    if line.chars().count() <= WIDTH {
        return format!("{line}\n");
    }
    let mut out = format!("{indent}{head}\n");
    for (k, v) in labels {
        out.push_str(&format!("{indent}    {k}: {v}\n"));
    }
    out
}

/// Turn section loops into a `sketch NAME on: PLANE` block of chained lines
/// and arcs (see the module documentation). `plane` is written as given
/// (`xz`, `xy.offset(5mm)`, ...).
pub fn sketch_fit(
    name: &str,
    plane: &str,
    loops: &[Vec<Seg>],
) -> Result<SketchFit, SketchFitError> {
    if !valid_name(name) {
        return Err(SketchFitError::BadName(name.to_string()));
    }
    if loops.iter().all(|l| l.is_empty()) {
        return Err(SketchFitError::Empty);
    }
    let infos = analyse_loops(loops);
    let mut text = format!("sketch {name} on: {plane}\n");
    let mut out_loops = Vec::new();
    for (li, info) in infos.iter().enumerate() {
        let loop_index = li + 1;
        let segs = &info.segments;
        if segs.is_empty() {
            continue;
        }
        if let Some(span) = sampled_span(segs) {
            return Err(SketchFitError::Sampled {
                loop_index,
                from: span.0,
                to: span.1,
            });
        }
        if !info.closed {
            return Err(SketchFitError::Open {
                loop_index,
                gap: info.gap,
            });
        }
        let (lines, rounded) = fit_loop(segs, loop_index)?;
        for l in lines {
            text.push_str(&l);
        }
        out_loops.push(rounded);
    }
    if out_loops.is_empty() {
        return Err(SketchFitError::Empty);
    }
    Ok(SketchFit {
        text,
        loops: out_loops,
    })
}

/// The first run of sampled segments (wrapping round the loop): its start
/// and end points.
fn sampled_span(segs: &[Seg]) -> Option<(Vec2, Vec2)> {
    let is = |s: &Seg| matches!(s, Seg::Line { sampled: true, .. });
    let n = segs.len();
    let first = (0..n).find(|&i| is(&segs[i]))?;
    // Walk back to the run's start (wrapping), unless all are sampled.
    let mut start = first;
    if segs.iter().all(is) {
        return Some((ends(&segs[0]).0, ends(&segs[n - 1]).1));
    }
    while is(&segs[(start + n - 1) % n]) {
        start = (start + n - 1) % n;
    }
    let mut end = start;
    while is(&segs[(end + 1) % n]) {
        end = (end + 1) % n;
    }
    Some((ends(&segs[start]).0, ends(&segs[end]).1))
}

fn ends(s: &Seg) -> (Vec2, Vec2) {
    match s {
        Seg::Line { a, b, .. } | Seg::Arc { a, b, .. } => (*a, *b),
    }
}

/// Entities of one closed loop and the loop as written.
fn fit_loop(segs: &[Seg], loop_index: usize) -> Result<(Vec<String>, Vec<Seg>), SketchFitError> {
    let degenerate = |what: &str| SketchFitError::Degenerate {
        loop_index,
        what: what.to_string(),
    };
    // A single full circle.
    if let [Seg::Arc { a, m, b }] = segs {
        let g = arc_geom(*a, *m, *b).ok_or_else(|| degenerate("degenerate circle"))?;
        if g.sweep.abs() < TAU - 1e-9 {
            return Err(degenerate("a loop of one arc that is not a full circle"));
        }
        let c = round_pt(g.c);
        let r = round_len(g.r);
        if r <= 0.0 {
            return Err(degenerate("circle radius rounds to zero"));
        }
        let line = command(
            "  ",
            "circle",
            &[("at", pt(c)), ("r", format!("{}mm", num(r)))],
        );
        let at = |t: f64| [c[0] + r * t.cos(), c[1] + r * t.sin()];
        return Ok((
            vec![line],
            vec![Seg::Arc {
                a: at(0.0),
                m: at(TAU / 2.0),
                b: at(0.0),
            }],
        ));
    }
    // Round each vertex once; drop segments that collapse.
    let verts: Vec<Vec2> = segs.iter().map(|s| round_pt(ends(s).0)).collect();
    let n = segs.len();
    let mut kept: Vec<(usize, Vec2, Vec2)> = Vec::new();
    for i in 0..n {
        let (a, b) = (verts[i], verts[(i + 1) % n]);
        if dist(a, b) < 1e-9 {
            continue;
        }
        kept.push((i, a, b));
    }
    // Re-link: a dropped segment's start and end merge into one vertex, so
    // each kept segment ends where the next kept one starts.
    let k = kept.len();
    for j in 0..k {
        let next_start = kept[(j + 1) % k].1;
        kept[j].2 = next_start;
    }
    if k < 2
        || (k == 2
            && kept
                .iter()
                .all(|(i, _, _)| matches!(segs[*i], Seg::Line { .. })))
    {
        return Err(degenerate("the loop collapses when rounded to 0.01 mm"));
    }
    let mut lines = Vec::new();
    let mut rounded = Vec::new();
    for (i, a, b) in kept {
        match &segs[i] {
            Seg::Line { .. } => {
                lines.push(command("  ", "line", &[("from", pt(a)), ("to", pt(b))]));
                rounded.push(Seg::Line {
                    a,
                    b,
                    sampled: false,
                });
            }
            Seg::Arc {
                a: oa,
                m: om,
                b: ob,
            } => {
                let g = arc_geom(*oa, *om, *ob).ok_or_else(|| degenerate("degenerate arc"))?;
                let (line, seg) = fit_arc(a, b, g.c, g.r, g.sweep, g.a0)
                    .ok_or_else(|| degenerate("an arc collapses when rounded"))?;
                lines.push(line);
                rounded.push(seg);
            }
        }
    }
    Ok((lines, rounded))
}

/// An arc from `a` to `b` (rounded) for the original circle (`c`, `r`) and
/// signed `sweep` starting at angle `a0`.
fn fit_arc(a: Vec2, b: Vec2, c: Vec2, r: f64, sweep: f64, a0: f64) -> Option<(String, Seg)> {
    let cr = round_pt(c);
    let rr = round_len(r);
    let ang = |p: Vec2| (p[1] - cr[1]).atan2(p[0] - cr[0]);
    if rr > 0.0 && dist(a, cr) > 1e-9 && dist(b, cr) > 1e-9 {
        let s = ang(a).to_degrees().rem_euclid(360.0);
        let mut d = (ang(b) - ang(a)).to_degrees().rem_euclid(360.0);
        if sweep < 0.0 {
            d -= 360.0;
        }
        if d.abs() < 1e-9 {
            d = if sweep < 0.0 { -360.0 } else { 360.0 };
        }
        let s = round_deg(s);
        let e = round_deg(s + d);
        // What the evaluator will compute from the printed values.
        let (sp, ep): (f64, f64) = (num(s).parse().ok()?, num(e).parse().ok()?);
        let at = |t: f64| {
            let t = t.to_radians();
            [cr[0] + rr * t.cos(), cr[1] + rr * t.sin()]
        };
        if dist(at(sp), a) <= AT_FORM_TOL
            && dist(at(ep), b) <= AT_FORM_TOL
            && (ep - sp).abs() > 1e-9
        {
            let line = command(
                "  ",
                "arc",
                &[
                    ("r", format!("{}mm", num(rr))),
                    ("at", pt(cr)),
                    ("start", format!("{}deg", num(s))),
                    ("end", format!("{}deg", num(e))),
                ],
            );
            return Some((
                line,
                Seg::Arc {
                    a,
                    m: at((sp + ep) / 2.0),
                    b,
                },
            ));
        }
    }
    // Fallback: exact end points and a rounded point at the middle of the
    // original arc.
    let mid = a0 + sweep / 2.0;
    let m = round_pt([c[0] + r * mid.cos(), c[1] + r * mid.sin()]);
    arc_geom(a, m, b)?;
    let line = command(
        "  ",
        "arc",
        &[("from", pt(a)), ("to", pt(b)), ("through", pt(m))],
    );
    Some((line, Seg::Arc { a, m, b }))
}

/// Points sampled on each segment for [`loops_distance`].
const SAMPLES_PER_SEG: usize = 32;

fn sample_seg(s: &Seg) -> Vec<Vec2> {
    match s {
        Seg::Line { a, b, .. } => (0..=SAMPLES_PER_SEG)
            .map(|i| {
                let t = i as f64 / SAMPLES_PER_SEG as f64;
                [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
            })
            .collect(),
        Seg::Arc { a, m, b } => match arc_geom(*a, *m, *b) {
            Some(g) => (0..=SAMPLES_PER_SEG)
                .map(|i| {
                    let t = g.a0 + g.sweep * i as f64 / SAMPLES_PER_SEG as f64;
                    [g.c[0] + g.r * t.cos(), g.c[1] + g.r * t.sin()]
                })
                .collect(),
            None => vec![*a, *m, *b],
        },
    }
}

fn dist_pt(p: Vec2, q: Vec2) -> f64 {
    ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt()
}

/// Distance from `p` to a segment (exact for lines and arcs).
fn dist_to_seg(p: Vec2, s: &Seg) -> f64 {
    match s {
        Seg::Line { a, b, .. } => {
            let d = [b[0] - a[0], b[1] - a[1]];
            let l2 = d[0] * d[0] + d[1] * d[1];
            if !(l2 > 1e-24) {
                return dist_pt(p, *a);
            }
            let t = (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l2).clamp(0.0, 1.0);
            dist_pt(p, [a[0] + d[0] * t, a[1] + d[1] * t])
        }
        Seg::Arc { a, m, b } => {
            let Some(g) = arc_geom(*a, *m, *b) else {
                return dist_pt(p, *a).min(dist_pt(p, *b));
            };
            let ang = (p[1] - g.c[1]).atan2(p[0] - g.c[0]);
            // the angle from the start along the sweep's direction
            let rel = if g.sweep >= 0.0 {
                (ang - g.a0).rem_euclid(TAU)
            } else {
                (g.a0 - ang).rem_euclid(TAU)
            };
            if rel <= g.sweep.abs() + 1e-12 {
                (dist_pt(p, g.c) - g.r).abs()
            } else {
                dist_pt(p, *a).min(dist_pt(p, *b))
            }
        }
    }
}

/// The largest distance, both ways, between the curves of two sets of loops
/// (every segment sampled at 33 points, measured exactly to the nearest
/// segment of the other set). Infinite when one set is empty and the other
/// is not. Used to verify a fitted sketch against the section it came from.
pub fn loops_distance(a: &[Vec<Seg>], b: &[Vec<Seg>]) -> f64 {
    let sa: Vec<&Seg> = a.iter().flatten().collect();
    let sb: Vec<&Seg> = b.iter().flatten().collect();
    if sa.is_empty() || sb.is_empty() {
        return if sa.is_empty() && sb.is_empty() {
            0.0
        } else {
            f64::INFINITY
        };
    }
    let one_way = |from: &[&Seg], to: &[&Seg]| {
        let mut worst = 0.0f64;
        for s in from {
            for p in sample_seg(s) {
                let d = to
                    .iter()
                    .map(|t| dist_to_seg(p, t))
                    .fold(f64::INFINITY, f64::min);
                if d.is_nan() {
                    return f64::INFINITY;
                }
                worst = worst.max(d);
            }
        }
        worst
    };
    one_way(&sa, &sb).max(one_way(&sb, &sa))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(a: Vec2, b: Vec2) -> Seg {
        Seg::Line {
            a,
            b,
            sampled: false,
        }
    }

    fn arc(c: Vec2, r: f64, a0: f64, a1: f64) -> Seg {
        let p = |t: f64| {
            let t = t.to_radians();
            [c[0] + r * t.cos(), c[1] + r * t.sin()]
        };
        Seg::Arc {
            a: p(a0),
            m: p((a0 + a1) / 2.0),
            b: p(a1),
        }
    }

    fn ends_of(s: &Seg) -> (Vec2, Vec2) {
        ends(s)
    }

    /// Every segment starts exactly where the previous one ended.
    fn assert_closed(loops: &[Vec<Seg>]) {
        for l in loops {
            for i in 0..l.len() {
                let (_, b) = ends_of(&l[i]);
                let (a, _) = ends_of(&l[(i + 1) % l.len()]);
                assert_eq!(a, b, "{l:?}");
            }
        }
    }

    #[test]
    fn rectangle_with_a_hole() {
        // Export noise below 1e-3 rounds away; the hole comes after the
        // outer loop although it is first in the input.
        let hole = vec![arc([5.0, 5.0004], 1.9996, 0.0, 360.0)];
        let outer = vec![
            line([0.0, 0.0], [10.0004, 0.0]),
            line([10.0004, 0.0], [10.0, 9.9997]),
            line([10.0, 9.9997], [0.0, 10.0]),
            line([0.0, 10.0], [0.0, 0.0]),
        ];
        let s = sketch_fit("plate", "xy", &[hole, outer]).unwrap();
        assert_eq!(
            s.text,
            "sketch plate on: xy\n  \
             line from: (0, 0) to: (10, 0)\n  \
             line from: (10, 0) to: (10, 10)\n  \
             line from: (10, 10) to: (0, 10)\n  \
             line from: (0, 10) to: (0, 0)\n  \
             circle at: (5, 5) r: 2mm\n"
        );
        assert_eq!(s.loops.len(), 2);
        assert_closed(&s.loops);
    }

    #[test]
    fn stadium_uses_centre_arcs() {
        let st = vec![
            line([0.0, 0.0], [10.0, 0.0]),
            arc([10.0, 2.0], 2.0, -90.0, 90.0),
            line([10.0, 4.0], [0.0, 4.0]),
            arc([0.0, 2.0], 2.0, 90.0, 270.0),
        ];
        let s = sketch_fit("stadium", "xz", &[st]).unwrap();
        assert_eq!(
            s.text,
            "sketch stadium on: xz\n  \
             line from: (0, 0) to: (10, 0)\n  \
             arc r: 2mm at: (10, 2) start: 270deg end: 450deg\n  \
             line from: (10, 4) to: (0, 4)\n  \
             arc r: 2mm at: (0, 2) start: 90deg end: 270deg\n"
        );
        assert_closed(&s.loops);
        // The arcs' middle points are on the written arcs.
        match &s.loops[0][1] {
            Seg::Arc { m, .. } => assert!(dist(*m, [12.0, 2.0]) < 1e-9),
            l => panic!("{l:?}"),
        }
    }

    #[test]
    fn clockwise_hole_arcs_run_backwards() {
        let outer = vec![
            line([-10.0, -10.0], [10.0, -10.0]),
            line([10.0, -10.0], [10.0, 10.0]),
            line([10.0, 10.0], [-10.0, 10.0]),
            line([-10.0, 10.0], [-10.0, -10.0]),
        ];
        // A stadium hole, counter-clockwise in the input: written clockwise.
        let hole = vec![
            line([0.0, 0.0], [5.0, 0.0]),
            arc([5.0, 1.5], 1.5, -90.0, 90.0),
            line([5.0, 3.0], [0.0, 3.0]),
            arc([0.0, 1.5], 1.5, 90.0, 270.0),
        ];
        let s = sketch_fit("s", "xy", &[outer, hole]).unwrap();
        assert!(
            s.text
                .contains("arc r: 1.5mm at: (0, 1.5) start: 270deg end: 90deg\n"),
            "{}",
            s.text
        );
        assert!(
            s.text
                .contains("arc r: 1.5mm at: (5, 1.5) start: 90deg end: -90deg\n"),
            "{}",
            s.text
        );
        assert_closed(&s.loops);
    }

    #[test]
    fn tangent_arcs_and_unround_centres() {
        // Like example 25's window: a line, two tangent arcs in an S, lines.
        // The S joins at an unround point, so the joint is rounded once and
        // both arcs use it.
        let r = 2.0;
        let a = (1.2f64).atan2(0.7);
        let c1 = [6.0, -3.0];
        let c2 = [c1[0] + 2.0 * r * a.cos(), c1[1] + 2.0 * r * a.sin()];
        let joint = [c1[0] + r * a.cos(), c1[1] + r * a.sin()];
        let top = c2[1];
        let l = vec![
            line([4.0, -10.0], [4.0, -3.0]),
            arc(c1, r, 180.0, a.to_degrees()),
            arc(c2, r, a.to_degrees() + 180.0, 360.0),
            line([c2[0] + r, top], [c2[0] + r, 3.0]),
            line([c2[0] + r, 3.0], [-4.0, 3.0]),
            line([-4.0, 3.0], [-4.0, -10.0]),
            line([-4.0, -10.0], [4.0, -10.0]),
        ];
        let s = sketch_fit("window", "yz.offset(-1.2mm)", &[l]).unwrap();
        assert_closed(&s.loops);
        let lines: Vec<&str> = s.text.lines().collect();
        assert_eq!(lines[0], "sketch window on: yz.offset(-1.2mm)");
        assert_eq!(lines.len(), 8, "{}", s.text);
        let jr = round_pt(joint);
        // The first arc ends and the second starts at the rounded joint.
        let (_, e1) = ends(&s.loops[0][1]);
        let (s2, _) = ends(&s.loops[0][2]);
        assert_eq!(e1, jr);
        assert_eq!(s2, jr);
        // The joint is unround, so the arcs can't keep their round centres
        // and still meet within 1e-4: they fall back to through points.
        assert!(
            lines[2].starts_with("  arc from: (4, -3) to: ("),
            "{}",
            s.text
        );
        assert!(lines[2].contains(" through: ("), "{}", s.text);
        // Points are on the 0.01 grid.
        for l in &s.loops[0] {
            let (a, b) = ends(l);
            for v in [a[0], a[1], b[0], b[1]] {
                assert!(((v * 100.0).round() - v * 100.0).abs() < 1e-6, "{v}");
            }
        }
    }

    #[test]
    fn sampled_segments_are_refused_with_their_span() {
        let mut l = vec![
            line([0.0, 0.0], [2.0, 0.0]),
            Seg::Line {
                a: [2.0, 0.0],
                b: [3.0, 1.0],
                sampled: true,
            },
            Seg::Line {
                a: [3.0, 1.0],
                b: [4.0, 2.0],
                sampled: true,
            },
            line([4.0, 2.0], [0.0, 2.0]),
            line([0.0, 2.0], [0.0, 0.0]),
        ];
        let e = sketch_fit("s", "xy", &[l.clone()]).unwrap_err();
        assert_eq!(
            e,
            SketchFitError::Sampled {
                loop_index: 1,
                from: [2.0, 0.0],
                to: [4.0, 2.0]
            }
        );
        assert!(
            e.to_string()
                .starts_with("unsupported: loop 1 has a sampled curve")
        );
        // A run wrapping round the end of the loop.
        l.rotate_left(2);
        let e = sketch_fit("s", "xy", &[l]).unwrap_err();
        assert!(
            matches!(e, SketchFitError::Sampled { from, to, .. } if from == [2.0, 0.0] && to == [4.0, 2.0])
        );
    }

    #[test]
    fn rounding_keeps_closure() {
        // An irregular polygon with unround vertices and a short edge that
        // collapses when rounded.
        let pts = [
            [0.0013, 0.0],
            [10.12345, 0.004],
            [10.1249, 0.0041],
            [12.3456, 7.891],
            [3.3333, 9.9999],
            [-1.004999, 4.5551],
        ];
        let n = pts.len();
        let l: Vec<Seg> = (0..n).map(|i| line(pts[i], pts[(i + 1) % n])).collect();
        let s = sketch_fit("p", "xy", &[l]).unwrap();
        assert_closed(&s.loops);
        // The 0.003 mm edge collapsed: one line fewer.
        assert_eq!(s.loops[0].len(), n - 1, "{}", s.text);
        assert!(
            s.text.contains("line from: (0, 0) to: (10.12, 0)\n"),
            "{}",
            s.text
        );
        assert!(s.text.contains("to: (3.33, 10)\n"), "{}", s.text);
        assert!(s.text.contains("to: (-1, 4.56)\n"), "{}", s.text);
    }

    #[test]
    fn errors() {
        assert_eq!(sketch_fit("s", "xy", &[]), Err(SketchFitError::Empty));
        assert!(matches!(
            sketch_fit("2x", "xy", &[vec![line([0.0; 2], [1.0, 0.0])]]),
            Err(SketchFitError::BadName(_))
        ));
        let open = vec![line([0.0, 0.0], [1.0, 0.0]), line([1.0, 0.0], [1.0, 1.0])];
        assert!(matches!(
            sketch_fit("s", "xy", &[open]),
            Err(SketchFitError::Open { loop_index: 1, .. })
        ));
        let tiny = vec![
            line([0.0, 0.0], [0.001, 0.0]),
            line([0.001, 0.0], [0.001, 0.001]),
            line([0.001, 0.001], [0.0, 0.0]),
        ];
        assert!(matches!(
            sketch_fit("s", "xy", &[tiny]),
            Err(SketchFitError::Degenerate { loop_index: 1, .. })
        ));
    }

    #[test]
    fn long_commands_break_one_label_per_line() {
        let c = command(
            "  ",
            "arc",
            &[
                ("from", format!("({}, {})", "1".repeat(40), "2".repeat(40))),
                ("to", "(0, 0)".into()),
            ],
        );
        assert!(c.starts_with("  arc\n      from: ("));
        assert!(c.ends_with("      to: (0, 0)\n"));
        assert_eq!(num(-0.00001), "0");
        assert_eq!(num(2.5), "2.5");
        assert_eq!(round_len(6.7504), 6.75);
        assert_eq!(round_len(1.2345), 1.23);
        assert_eq!(round_deg(29.9996), 30.0);
        assert_eq!(round_deg(1.27412345), 1.2741);
    }

    #[test]
    fn loops_distance_measures_both_ways() {
        let sq = |h: f64| {
            vec![
                Seg::Line {
                    a: [0.0, 0.0],
                    b: [10.0, 0.0],
                    sampled: false,
                },
                Seg::Line {
                    a: [10.0, 0.0],
                    b: [10.0, h],
                    sampled: false,
                },
                Seg::Line {
                    a: [10.0, h],
                    b: [0.0, h],
                    sampled: false,
                },
                Seg::Line {
                    a: [0.0, h],
                    b: [0.0, 0.0],
                    sampled: false,
                },
            ]
        };
        assert_eq!(loops_distance(&[sq(5.0)], &[sq(5.0)]), 0.0);
        assert!((loops_distance(&[sq(5.0)], &[sq(5.01)]) - 0.01).abs() < 1e-9);
        // a half circle against its arc: zero; against a chord: its sagitta
        let arc = vec![Seg::Arc {
            a: [5.0, 0.0],
            m: [0.0, 5.0],
            b: [-5.0, 0.0],
        }];
        assert!(loops_distance(&[arc.clone()], &[arc.clone()]) < 1e-9);
        let chord = vec![Seg::Line {
            a: [5.0, 0.0],
            b: [-5.0, 0.0],
            sampled: false,
        }];
        assert!((loops_distance(&[arc], &[chord]) - 5.0).abs() < 1e-9);
        assert_eq!(loops_distance(&[], &[]), 0.0);
        assert!(loops_distance(&[sq(1.0)], &[]).is_infinite());
    }
}
