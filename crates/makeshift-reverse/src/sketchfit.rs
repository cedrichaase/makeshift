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
