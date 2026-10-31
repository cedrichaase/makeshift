//! `makeshift intents` (design doc §1.1, §5.3; ADR 0003): what the author
//! probably meant by the literals the viewport wrote, as ranked one-edit
//! rewrites of the source.
//!
//! The viewport writes literals, never relationships (design doc principle
//! 1): a rect drawn flush with the plate gets coordinates, an octagon drawn
//! on the grid gets eight lines. Those literals coincide in ways chance
//! rarely produces, and each coincidence is a likely intent. A **detector**
//! looks for one kind of coincidence and proposes the source that states it.
//!
//! Every candidate is applied, formatted and evaluated before it is
//! offered:
//! - **exact** candidates must give the same bodies with identical meshes,
//!   so accepting one never changes the model;
//! - **near misses** (an octagon drawn by eye made regular) must evaluate;
//!   they report how far the furthest point moves and the volume change.
//!
//! Candidates that rewrite the same source (alternatives) share a
//! [`Intent::group`]: accepting one makes the others stale.

use std::collections::{BTreeSet, HashMap};
use std::f64::consts::{PI, TAU};

use makeshift_kernel::{Kernel, Vec2, Vec3};
use makeshift_syntax::ast::{AstNode, Expr};
use makeshift_syntax::{TextRange, TextSize};

use crate::eval::trim;
use crate::geom::Frame;
use crate::sketch::Props;
use crate::{Diagnostic, Failure, Options, Outcome, SketchEntity, SketchUse};

/// Whether accepting an intent keeps the model as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// Same bodies, identical meshes: a pure rewrite of the source.
    Exact,
    /// The geometry changes slightly (an approximate drawing made exact).
    NearMiss,
    /// The geometry changes, but every affected body still matches its
    /// `reference` within its `tol:` (`makeshift intents --reference`,
    /// concept §3.14).
    WithinReference,
}

impl Class {
    pub fn as_str(self) -> &'static str {
        match self {
            Class::Exact => "exact",
            Class::NearMiss => "near-miss",
            Class::WithinReference => "within-reference",
        }
    }
}

/// One text change: replace `range` of the source with `insert`.
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub range: TextRange,
    pub insert: String,
}

/// A verified, ranked intent.
#[derive(Clone, Debug, PartialEq)]
pub struct Intent {
    /// `kind@line`, stable while the statement stays where it is
    /// (`makeshift intents --apply`).
    pub id: String,
    /// The detector: `flush-rect`, `corner-rect`, `regular-polygon`,
    /// `closed-polyline`.
    pub kind: &'static str,
    pub class: Class,
    /// Probability-like rank in (0, 1]: evidence × payoff (ADR 0003).
    pub score: f64,
    /// What accepting it does, in a few words.
    pub title: String,
    /// Why it is likely, and what changes.
    pub detail: String,
    /// The main rewritten statement as it will read (formatted, trimmed).
    pub code: String,
    /// The changes, formatted, in source order and non-overlapping.
    pub edits: Vec<Edit>,
    /// The source the intent is about, for highlighting.
    pub covers: Vec<TextRange>,
    /// Alternatives for the same source share a group.
    pub group: Option<String>,
    /// Near misses: how far the furthest drawn point moves, in mm.
    pub moved: Option<f64>,
    /// Near misses: the change of the total volume, in mm³.
    pub volume_change: Option<f64>,
}

/// What [`intents`] looks for.
#[derive(Clone, Copy, Debug)]
pub struct IntentOptions {
    /// Include near misses (they change the geometry).
    pub near_misses: bool,
    /// Verify at most this many candidates (the best first); each one is an
    /// evaluation.
    pub max_candidates: usize,
}

impl Default for IntentOptions {
    fn default() -> Self {
        IntentOptions {
            near_misses: true,
            max_candidates: 24,
        }
    }
}

/// The intents of `src`, best first, each verified by evaluation. Fails
/// only if `src` itself does not evaluate.
pub fn intents(
    k: &mut dyn Kernel,
    src: &str,
    opts: &Options,
    io: &IntentOptions,
) -> Result<Vec<Intent>, Failure> {
    let outcome = crate::evaluate(k, src, opts)?;
    let mut cands = candidates(src, &outcome);
    if !io.near_misses {
        cands.retain(|c| c.class == Class::Exact);
    }
    if cands.is_empty() {
        return Ok(Vec::new());
    }
    let base = signature(k, &outcome).map_err(|e| Failure {
        diagnostics: vec![Diagnostic::error(
            format!("can't compare models: {e}"),
            TextRange::empty(TextSize::from(0)),
        )],
    })?;
    // best first; ties in source order, so the output is deterministic
    cands.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then(a.covers[0].start().cmp(&b.covers[0].start()))
            .then(a.kind.cmp(b.kind))
    });
    cands.truncate(io.max_candidates);
    let mut out = Vec::new();
    for c in cands {
        if let Some(mut i) = verify(k, src, opts, &base, c) {
            // ids are unique: a second variant of a kind on the same line
            // (an octagon centred on an axis) gets a suffix
            let id = i.id.clone();
            let mut n = 1;
            while out.iter().any(|o: &Intent| o.id == i.id) {
                n += 1;
                i.id = format!("{id}-{n}");
            }
            out.push(i);
        }
    }
    Ok(out)
}

/// `src` with an intent's edits applied (they are in source order and do
/// not overlap).
pub fn apply(src: &str, intent: &Intent) -> String {
    apply_edits(src, &intent.edits)
}

// --- candidates ----------------------------------------------------------

/// An unverified rewrite.
struct Candidate {
    kind: &'static str,
    class: Class,
    score: f64,
    title: String,
    detail: String,
    /// Raw edits.
    edits: Vec<Edit>,
    covers: Vec<TextRange>,
    group: Option<String>,
    moved: Option<f64>,
}

fn candidates(src: &str, o: &Outcome) -> Vec<Candidate> {
    let ctx = Ctx::new(src, o);
    let mut out = Vec::new();
    for (si, s) in o.sketches.iter().enumerate() {
        if !ctx.editable(s) {
            continue;
        }
        out.extend(chains(&ctx, si));
        out.extend(flush_rects(&ctx, si));
    }
    out
}

/// What the detectors share.
struct Ctx<'a> {
    src: &'a str,
    o: &'a Outcome,
    /// Statement range → how many entities it made (broadcasts and loops
    /// make several; their literals are not one entity's).
    made: HashMap<TextRange, usize>,
    /// Entity name → the sketches that bind it (for qualifying).
    binders: HashMap<String, Vec<usize>>,
    /// Every identifier of the source, for picking fresh names.
    taken: BTreeSet<String>,
}

impl<'a> Ctx<'a> {
    fn new(src: &'a str, o: &'a Outcome) -> Self {
        let mut made: HashMap<TextRange, usize> = HashMap::new();
        for r in o.entity_stmts.values() {
            *made.entry(*r).or_default() += 1;
        }
        let mut binders: HashMap<String, Vec<usize>> = HashMap::new();
        for (si, s) in o.sketches.iter().enumerate() {
            for e in &s.entities {
                if let Some(n) = &e.name {
                    let v = binders.entry(n.clone()).or_default();
                    if !v.contains(&si) {
                        v.push(si);
                    }
                }
            }
        }
        let taken = src
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect();
        Ctx {
            src,
            o,
            made,
            binders,
            taken,
        }
    }

    /// A sketch whose literals place its entities: evaluated once, and not
    /// solved (with constraints the solver places them; intents there are
    /// constraints, a later detector).
    fn editable(&self, s: &SketchUse) -> bool {
        s.evaluations == 1 && s.constraints.is_empty() && s.solution.is_none()
    }

    /// The statement that made `e`, if it made only `e`.
    fn stmt(&self, e: &SketchEntity) -> Option<TextRange> {
        let r = *self.o.entity_stmts.get(&e.id)?;
        (self.made.get(&r) == Some(&1)).then_some(r)
    }

    /// From the start of `r`'s binding (`l1 = line …`) to its end.
    fn with_binding(&self, r: TextRange) -> TextRange {
        let line_start = self.src[..usize::from(r.start())]
            .rfind('\n')
            .map_or(0, |i| i + 1);
        let indent = self.src[line_start..]
            .find(|c: char| c != ' ' && c != '\t')
            .unwrap_or(0);
        TextRange::new(TextSize::from((line_start + indent) as u32), r.end())
    }

    fn line_of(&self, at: TextSize) -> usize {
        self.src[..usize::from(at)].matches('\n').count() + 1
    }
}

// --- detector: closed chains of lines -------------------------------------

/// A closed chain of `line`s drawn one from the end of the other: written
/// as one closed `polyline` (exact), or as a regular `polygon` when its
/// corners are close to one (near miss).
fn chains(ctx: &Ctx, si: usize) -> Vec<Candidate> {
    let s = &ctx.o.sketches[si];
    let mut out = Vec::new();
    let mut run: Vec<(&SketchEntity, Vec2, Vec2, TextRange)> = Vec::new();
    for e in &s.entities {
        let line = match (&e.props, ctx.stmt(e)) {
            (Props::Line { a, b }, Some(r)) if !e.construction && e.kind == "line" => {
                Some((e, *a, *b, r))
            }
            _ => None,
        };
        let Some(l) = line else {
            run.clear();
            continue;
        };
        if let Some(last) = run.last()
            && !same(last.2, l.1)
        {
            run.clear();
        }
        run.push(l);
        if run.len() >= 3 && same(run[run.len() - 1].2, run[0].1) {
            out.extend(chain_candidates(ctx, &run));
            run.clear();
        }
    }
    out
}

fn chain_candidates(ctx: &Ctx, run: &[(&SketchEntity, Vec2, Vec2, TextRange)]) -> Vec<Candidate> {
    let first = ctx.with_binding(run[0].3);
    let region = TextRange::new(first.start(), run[run.len() - 1].3.end());
    let text = &ctx.src[region];
    if text.contains('#') {
        return Vec::new(); // a comment would be lost
    }
    // Only literals and the chain's own names: anything else (a param, an
    // expression) is a relationship already, and literals would lose it.
    let names: BTreeSet<&str> = run.iter().filter_map(|l| l.0.name.as_deref()).collect();
    let allowed =
        |w: &str| names.contains(w) || matches!(w, "line" | "from" | "to" | "start" | "end" | "mm");
    let words = text
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| w.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_'));
    if words.clone().any(|w| !allowed(w)) {
        return Vec::new();
    }
    // The chain's names must not be used anywhere else.
    let outside = format!(
        "{}\n{}",
        &ctx.src[..usize::from(region.start())],
        &ctx.src[usize::from(region.end())..]
    );
    let used_outside = outside
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .any(|w| names.contains(w));
    if used_outside {
        return Vec::new();
    }
    let pts: Vec<Vec2> = run.iter().map(|l| l.1).collect();
    let n = pts.len();
    let who = if names.len() == n {
        format!(
            "`{}`–`{}`",
            run[0].0.name.as_deref().unwrap_or("?"),
            run[n - 1].0.name.as_deref().unwrap_or("?")
        )
    } else {
        format!("these {n} lines")
    };
    let group = Some(format!("chain@{}", ctx.line_of(region.start())));
    let covers = vec![region];
    let mut out = Vec::new();

    // exact: one closed polyline
    let list = pts.iter().map(|p| pt(*p)).collect::<Vec<_>>().join(", ");
    out.push(Candidate {
        kind: "closed-polyline",
        class: Class::Exact,
        score: 0.4,
        title: format!("Write {who} as one closed polyline"),
        detail: format!("{n} lines that close on themselves, as one statement"),
        edits: vec![Edit {
            range: region,
            insert: format!("polyline points: [{list}] closed: true"),
        }],
        covers: covers.clone(),
        group: group.clone(),
        moved: None,
    });

    // near miss: a regular polygon
    if (3..=12).contains(&n) && n != 4 {
        let anchors = axis_anchors(ctx, run[0].0);
        for fit in regular_fits(&pts, &anchors) {
            let shape = polygon_name(n);
            let across = if fit.flats { " across: flats" } else { "" };
            let angle = if fit.angle_deg.abs() < 1e-9 {
                String::new()
            } else {
                format!(" angle: {}deg", num(fit.angle_deg))
            };
            let class = if fit.dev < 1e-6 {
                Class::Exact
            } else {
                Class::NearMiss
            };
            let measure = if fit.flats {
                "across flats"
            } else {
                "across corners"
            };
            let mut detail = format!(
                "every corner is within {} mm of a regular {shape} {} mm {measure}",
                num2(fit.dev),
                num(fit.d)
            );
            let mut title = format!("Make {who} a regular {shape}");
            if let Some(why) = &fit.centred {
                title.push_str(&format!(", centred {why}"));
                detail.push_str(&format!(", centred {why}"));
            }
            if fit.free_angle {
                detail.push_str(&format!(", turned {}°", num(fit.angle_deg)));
            }
            // Fewer corners are less evidence (three points fit a triangle
            // far more easily than eight an octagon), and a rotation taken
            // from the drawing is one more value fitted to it.
            let evidence = (1.0 - 0.5 * fit.dev / fit.tol)
                * (0.6 + 0.05 * n as f64).min(1.0)
                * if fit.free_angle { 0.9 } else { 1.0 };
            out.push(Candidate {
                kind: "regular-polygon",
                class,
                score: 0.9 * evidence + if fit.centred.is_some() { 0.02 } else { 0.0 },
                title,
                detail,
                edits: vec![Edit {
                    range: region,
                    insert: format!(
                        "polygon sides: {n} at: {} d: {}{across}{angle}",
                        pt(fit.center),
                        num(fit.d)
                    ),
                }],
                covers: covers.clone(),
                group: group.clone(),
                moved: Some(fit.dev),
            });
        }
    }
    out
}

/// One way to write a drawn polygon as a regular one.
#[derive(Clone, Debug)]
struct Fit {
    center: Vec2,
    d: f64,
    flats: bool,
    angle_deg: f64,
    /// The rotation is the drawing's own (to a degree), not a round angle.
    free_angle: bool,
    /// Furthest a drawn corner is from the regular polygon's.
    dev: f64,
    /// The deviation still taken as "drawn by eye".
    tol: f64,
    /// Set when the centre was moved onto an axis something else is on.
    centred: Option<String>,
}

/// A coordinate something in the sketch is centred on, with how to say it.
struct Anchor {
    axis: usize,
    value: f64,
    why: String,
}

/// The coordinates a shape in the sketch of `e` could be centred on: the
/// sketch origin's axes and the centres of rects in its sketch and in the
/// sketches before it.
fn axis_anchors(ctx: &Ctx, e: &SketchEntity) -> Vec<Anchor> {
    let Some(si) = ctx
        .o
        .sketches
        .iter()
        .position(|s| s.entities.iter().any(|x| x.id == e.id))
    else {
        return Vec::new();
    };
    let me = &ctx.o.sketches[si];
    let mut out = vec![
        Anchor {
            axis: 0,
            value: 0.0,
            why: "on x = 0".into(),
        },
        Anchor {
            axis: 1,
            value: 0.0,
            why: "on y = 0".into(),
        },
    ];
    for (sj, s) in ctx.o.sketches.iter().enumerate() {
        if sj > si || !parallel(&s.frame, &me.frame) {
            continue;
        }
        for r in &s.entities {
            if let Props::Rect { center, angle, .. } = r.props
                && angle.abs() < 1e-9
                && !r.construction
            {
                let c = to_frame(&me.frame, from_frame(&s.frame, center));
                let label = r
                    .name
                    .clone()
                    .map_or("the rect".to_string(), |n| format!("`{n}`"));
                for axis in 0..2 {
                    out.push(Anchor {
                        axis,
                        value: c[axis],
                        why: format!("on {label} ({} = {})", ["x", "y"][axis], num(c[axis])),
                    });
                }
            }
        }
    }
    out
}

/// Regular polygons close to the closed outline `pts`, best first: the
/// one snapped to the grid, and one centred on an anchor if that is close.
fn regular_fits(pts: &[Vec2], anchors: &[Anchor]) -> Vec<Fit> {
    let n = pts.len();
    let nf = n as f64;
    // counter-clockwise
    let area: f64 = (0..n)
        .map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum();
    let ccw: Vec<Vec2> = if area < 0.0 {
        pts.iter().rev().copied().collect()
    } else {
        pts.to_vec()
    };
    let c = [
        ccw.iter().map(|p| p[0]).sum::<f64>() / nf,
        ccw.iter().map(|p| p[1]).sum::<f64>() / nf,
    ];
    let r = ccw.iter().map(|p| dist(*p, c)).sum::<f64>() / nf;
    // the rotation: circular mean of each corner's angle less its share
    let (mut sx, mut sy) = (0.0, 0.0);
    for (k, p) in ccw.iter().enumerate() {
        let t = ((p[1] - c[1]).atan2(p[0] - c[0]) - TAU * k as f64 / nf) * nf;
        sx += t.cos();
        sy += t.sin();
    }
    let theta = sy.atan2(sx) / nf;
    // even polygons are measured across flats (nuts, sockets), odd ones
    // across corners
    let flats = n % 2 == 0;
    let d_fit = if flats {
        2.0 * r * (PI / nf).cos()
    } else {
        2.0 * r
    };
    // The grid the corners were drawn on (1 mm at most): a symmetric shape
    // drawn on it has its centre and size on multiples of half a step, and
    // each corner is off by up to half a step.
    let pitch = drawing_grid(pts);
    let step = pitch / 2.0;
    let tol = (0.06 * d_fit).max(0.75 * pitch).clamp(0.25, 1.25);
    // Flats along the axes can be drawn exactly on a grid (the corners
    // between them can't): their distance is what was meant.
    let measured = if flats {
        axis_flat_widths(&ccw)
    } else {
        Vec::new()
    };
    // rotations people mean: multiples of 15° and of half a sector
    let sector = 360.0 / nf;
    let theta_deg = theta.to_degrees().rem_euclid(sector);
    let mut angles: Vec<f64> = (0..48)
        .map(|i| i as f64 * 7.5)
        .filter(|a| a % 15.0 == 0.0)
        .chain((0..2 * n).map(|i| i as f64 * sector / 2.0))
        .map(|a| a.rem_euclid(sector))
        .collect();
    angles.sort_by(|a, b| circ(*a, theta_deg, sector).total_cmp(&circ(*b, theta_deg, sector)));
    angles.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    angles.truncate(2);
    // A shape drawn at a tilt far from any round angle keeps its tilt, to
    // the nearest degree (a triangle turned 53°); one within 2° of a round
    // angle is that angle.
    let nice =
        |a: f64| a.abs() < 1e-9 || (a % 15.0).abs() < 1e-9 || (a % (sector / 2.0)).abs() < 1e-9;
    let free = theta_deg.round().rem_euclid(sector);
    if angles.iter().all(|a| circ(*a, theta_deg, sector) > 2.0) {
        angles.push(free);
    }
    let span = (1.5 / step).ceil() as i32;
    let ds: Vec<f64> = (-span..=span)
        .map(|i| ((d_fit / step).round() + i as f64) * step)
        .filter(|d| *d > 0.0)
        .collect();
    let snap = |v: f64| [(v / step).floor() * step, (v / step).ceil() * step];
    // Drawing on a grid scatters every corner by up to half a step, so fits
    // whose RMS deviation is within 25 % of the best (plus 0.02 mm) are
    // equally likely; of those, the one with the roundest numbers is what
    // was meant. A width measured between flats along the axes is always a
    // candidate and preferred, so a carefully drawn shape keeps its size:
    // 7.5 across flats stays 7.5, not 8.
    let search = |xs: &[f64], ys: &[f64]| -> Option<Fit> {
        let mut fits: Vec<(f64, f64, bool, Fit)> = Vec::new(); // (rms, roundness, measured, fit)
        for &x in xs {
            for &y in ys {
                for &d in &ds {
                    for &a in &angles {
                        let (dev, rms) = deviation(pts, [x, y], d, flats, a.to_radians());
                        if dev > tol {
                            continue;
                        }
                        let is_measured = measured.iter().any(|w| (w - d).abs() < 1e-6);
                        let round = roundness(x)
                            + roundness(y)
                            + roundness(d)
                            + if a == 0.0 {
                                0.0
                            } else if nice(a) {
                                0.01
                            } else {
                                0.03
                            }
                            - if is_measured { 0.05 } else { 0.0 };
                        fits.push((
                            rms,
                            round,
                            is_measured,
                            Fit {
                                center: [x, y],
                                d,
                                flats,
                                angle_deg: a,
                                free_angle: !nice(a),
                                dev,
                                tol,
                                centred: None,
                            },
                        ));
                    }
                }
            }
        }
        let best = fits.iter().map(|f| f.0).fold(f64::INFINITY, f64::min);
        fits.into_iter()
            .filter(|f| f.2 || f.0 <= best * 1.25 + 0.02)
            .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.total_cmp(&b.0)))
            .map(|f| f.3)
    };
    let mut out = Vec::new();
    let Some(grid) = search(&snap(c[0]), &snap(c[1])) else {
        return out;
    };
    out.push(grid.clone());
    // centred on an anchor: the closest one per axis, if it moves the centre
    // less than the tolerance and isn't where the grid fit already is
    for axis in 0..2 {
        let Some(a) = anchors
            .iter()
            .filter(|a| a.axis == axis && (a.value - c[axis]).abs() <= tol)
            .filter(|a| (a.value - grid.center[axis]).abs() > 1e-9)
            .min_by(|x, y| {
                (x.value - c[axis])
                    .abs()
                    .total_cmp(&(y.value - c[axis]).abs())
            })
        else {
            continue;
        };
        let (xs, ys) = if axis == 0 {
            (vec![a.value], snap(c[1]).to_vec())
        } else {
            (snap(c[0]).to_vec(), vec![a.value])
        };
        if let Some(mut f) = search(&xs, &ys) {
            f.centred = Some(a.why.clone());
            out.push(f);
        }
    }
    out
}

/// How unround a value is: 0 for a multiple of 10, then 5, whole and half
/// millimetres.
fn roundness(v: f64) -> f64 {
    let m = |s: f64| (v / s - (v / s).round()).abs() < 1e-9;
    if m(10.0) {
        0.0
    } else if m(5.0) {
        0.01
    } else if m(1.0) {
        0.02
    } else if m(0.5) {
        0.04
    } else {
        0.06
    }
}

/// The distances between opposite edges of a closed outline that both lie
/// along the same axis (both horizontal or both vertical), rounded to
/// 1e-6 mm.
fn axis_flat_widths(pts: &[Vec2]) -> Vec<f64> {
    let n = pts.len();
    let mut out: Vec<f64> = Vec::new();
    for i in 0..n / 2 {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        let (c, d) = (pts[i + n / 2], pts[(i + n / 2 + 1) % n]);
        let w = if (a[1] - b[1]).abs() < EPS && (c[1] - d[1]).abs() < EPS {
            (a[1] - c[1]).abs()
        } else if (a[0] - b[0]).abs() < EPS && (c[0] - d[0]).abs() < EPS {
            (a[0] - c[0]).abs()
        } else {
            continue;
        };
        out.push((w * 1e6).round() / 1e6);
    }
    out
}

/// The coarsest step every coordinate of `pts` is a multiple of, from
/// 1 mm down to 0.01 mm.
fn drawing_grid(pts: &[Vec2]) -> f64 {
    [1.0, 0.5, 0.25, 0.1, 0.05, 0.01]
        .into_iter()
        .find(|s| {
            pts.iter()
                .flatten()
                .all(|v| (v / s - (v / s).round()).abs() < 1e-6)
        })
        .unwrap_or(0.01)
}

/// How far the corners of `pts` are from the nearest corners of the
/// regular polygon: the furthest, and the RMS.
fn deviation(pts: &[Vec2], c: Vec2, d: f64, flats: bool, angle: f64) -> (f64, f64) {
    let n = pts.len() as f64;
    let r = if flats {
        d / 2.0 / (PI / n).cos()
    } else {
        d / 2.0
    };
    let corners: Vec<Vec2> = (0..pts.len())
        .map(|k| {
            let t = angle + TAU * k as f64 / n;
            [c[0] + r * t.cos(), c[1] + r * t.sin()]
        })
        .collect();
    let ds: Vec<f64> = pts
        .iter()
        .map(|p| {
            corners
                .iter()
                .map(|q| dist(*p, *q))
                .fold(f64::INFINITY, f64::min)
        })
        .collect();
    let max = ds.iter().copied().fold(0.0, f64::max);
    let rms = (ds.iter().map(|d| d * d).sum::<f64>() / ds.len() as f64).sqrt();
    (max, rms)
}

fn polygon_name(n: usize) -> String {
    match n {
        3 => "triangle".into(),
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

// --- detector: rects flush with another rect ------------------------------

const SIDES: [&str; 4] = ["bottom", "right", "top", "left"];

/// A rect whose side lies on a side of an earlier rect: placed on that
/// side's `.mid`, and sized by its length when it spans all of it
/// (`flush-rect`); otherwise, if two corners coincide, placed on that
/// corner (`corner-rect`).
fn flush_rects(ctx: &Ctx, si: usize) -> Vec<Candidate> {
    let s2 = &ctx.o.sketches[si];
    let mut out = Vec::new();
    for r2 in &s2.entities {
        let Props::Rect {
            corners: c2,
            angle,
            w: w2,
            h: h2,
            ..
        } = r2.props
        else {
            continue;
        };
        if angle.abs() > 1e-9 || r2.construction {
            continue;
        }
        let Some(stmt2) = ctx.stmt(r2) else { continue };
        let Some(dims) = ctx.o.entity_dims.get(&r2.id) else {
            continue;
        };
        let label = |n: &str| dims.labels.iter().find(|l| l.name == n);
        let (Some(at), Some(size)) = (label("at"), label("size")) else {
            continue;
        };
        // Literals only: an expression is a relationship already.
        if !literal_tuple(&at.lit) || !literal_tuple(&size.lit) {
            continue;
        }
        let Some(size_parts) = tuple_parts(ctx.src, size.range) else {
            continue;
        };
        if let Some(c) = flush_with(ctx, si, r2, c2, (w2, h2), stmt2, &size_parts, dims) {
            out.push(c);
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn flush_with(
    ctx: &Ctx,
    si: usize,
    r2: &SketchEntity,
    c2: [Vec2; 4],
    (w2, h2): (f64, f64),
    stmt2: TextRange,
    size_parts: &[String; 2],
    dims: &crate::provenance::EntityDims,
) -> Option<Candidate> {
    let s2 = &ctx.o.sketches[si];
    let in_scope = |sj: usize| {
        let s1 = &ctx.o.sketches[sj];
        sj <= si && (s1.body.is_none() || s1.body == s2.body) && parallel(&s1.frame, &s2.frame)
    };
    // (score, sj, r1, how)
    let mut best: Option<(f64, usize, &SketchEntity, Placement)> = None;
    for sj in (0..=si).rev().filter(|&sj| in_scope(sj)) {
        let s1 = &ctx.o.sketches[sj];
        for r1 in &s1.entities {
            if r1.id == r2.id || r1.construction || (sj == si && r1.id > r2.id) {
                continue;
            }
            let Props::Rect {
                corners: c1, angle, ..
            } = r1.props
            else {
                continue;
            };
            if angle.abs() > 1e-9 {
                continue;
            }
            let m: Vec<Vec2> = c1
                .iter()
                .map(|p| to_frame(&s2.frame, from_frame(&s1.frame, *p)))
                .collect();
            let Some(how) = placement(&m, &c2, (w2, h2)) else {
                continue;
            };
            let score = how.score() + if r1.name.is_some() { 0.01 } else { 0.0 };
            if best.as_ref().is_none_or(|b| score > b.0) {
                best = Some((score, sj, r1, how));
            }
        }
    }
    let (score, sj, r1, how) = best?;
    // the name to write, and the binding to add for an unnamed rect
    let mut edits = Vec::new();
    let name = match &r1.name {
        Some(n) => {
            let ambiguous = ctx.binders.get(n).is_some_and(|v| v.len() > 1);
            match (&ctx.o.sketches[sj].name, ambiguous) {
                (_, false) => n.clone(),
                (Some(sk), true) => format!("{sk}.{n}"),
                (None, true) => return None,
            }
        }
        None => {
            let r1_stmt = ctx.stmt(r1)?;
            if !ctx.src[r1_stmt].starts_with("rect") {
                return None;
            }
            let fresh = (1..)
                .map(|i| format!("rect{i}"))
                .find(|n| !ctx.taken.contains(n))?;
            edits.push(Edit {
                range: TextRange::empty(r1_stmt.start()),
                insert: format!("{fresh} = "),
            });
            fresh
        }
    };
    let (at, anchor, size, title, detail) = match how {
        Placement::Edge { side1, side2 } => {
            let along = if side1 % 2 == 0 { "w" } else { "h" };
            let size = if side2 % 2 == 0 {
                format!("({name}.{along}, {})", size_parts[1])
            } else {
                format!("({}, {name}.{along})", size_parts[0])
            };
            (
                format!("{name}.{}.mid", SIDES[side1]),
                SIDES[side2].to_string(),
                Some(size),
                format!("Anchor this rect to the {} of `{name}`", SIDES[side1]),
                format!(
                    "it spans the whole {} side of `{name}`; it will follow when `{name}` changes",
                    SIDES[side1]
                ),
            )
        }
        Placement::Corner { corner1, corner2 } => (
            format!("{name}.corners[{corner1}]"),
            CORNERS[corner2].to_string(),
            None,
            format!("Anchor this rect to a corner of `{name}`"),
            format!(
                "its {} corner sits on a corner of `{name}`",
                CORNERS[corner2].replace('_', " ")
            ),
        ),
    };
    let at_label = dims.labels.iter().find(|l| l.name == "at")?;
    let size_label = dims.labels.iter().find(|l| l.name == "size")?;
    edits.push(Edit {
        range: at_label.range,
        insert: at,
    });
    if let Some(size) = size {
        edits.push(Edit {
            range: size_label.range,
            insert: size,
        });
    }
    match dims.labels.iter().find(|l| l.name == "anchor") {
        Some(a) => edits.push(Edit {
            range: a.range,
            insert: anchor,
        }),
        None => edits.push(Edit {
            range: TextRange::empty(stmt2.end()),
            insert: format!(" anchor: {anchor}"),
        }),
    }
    Some(Candidate {
        kind: if matches!(how, Placement::Edge { .. }) {
            "flush-rect"
        } else {
            "corner-rect"
        },
        class: Class::Exact,
        score,
        title,
        detail,
        edits,
        covers: vec![stmt2],
        group: Some(format!("rect@{}", ctx.line_of(stmt2.start()))),
        moved: None,
    })
}

const CORNERS: [&str; 4] = ["bottom_left", "bottom_right", "top_right", "top_left"];

/// How a rect (corners `c2`, axis-aligned in its sketch) sits on another
/// (corners `m`, mapped into the same sketch).
#[derive(Clone, Copy, Debug)]
enum Placement {
    /// Side `side2` of the rect is side `side1` of the other, end to end.
    Edge { side1: usize, side2: usize },
    /// Corner `corner2` of the rect is corner `corner1` of the other.
    Corner { corner1: usize, corner2: usize },
}

impl Placement {
    fn score(self) -> f64 {
        match self {
            // a side and its length: three coordinates coincide
            Placement::Edge { .. } => 0.9,
            // a corner: two coordinates
            Placement::Corner { .. } => 0.6,
        }
    }
}

fn placement(m: &[Vec2], c2: &[Vec2; 4], (w2, h2): (f64, f64)) -> Option<Placement> {
    if w2 <= 0.0 || h2 <= 0.0 {
        return None;
    }
    for side1 in 0..4 {
        let (a, b) = (m[side1], m[(side1 + 1) % 4]);
        for side2 in 0..4 {
            let (p, q) = (c2[side2], c2[(side2 + 1) % 4]);
            if (same(a, p) && same(b, q)) || (same(a, q) && same(b, p)) {
                return Some(Placement::Edge { side1, side2 });
            }
        }
    }
    for corner1 in 0..4 {
        for corner2 in 0..4 {
            if same(m[corner1], c2[corner2]) {
                return Some(Placement::Corner { corner1, corner2 });
            }
        }
    }
    None
}

/// The two element texts of a tuple literal at `range`.
fn tuple_parts(src: &str, range: TextRange) -> Option<[String; 2]> {
    let parse = makeshift_syntax::parse(src);
    let node = parse
        .syntax()
        .descendants()
        .find(|n| trim(n) == range && Expr::cast(n.clone()).is_some())?;
    let Some(Expr::Tuple(t)) = Expr::cast(node) else {
        return None;
    };
    let parts: Vec<String> = t
        .elements()
        .map(|e| src[trim(e.syntax())].to_string())
        .collect();
    match parts.as_slice() {
        [a, b] => Some([a.clone(), b.clone()]),
        _ => None,
    }
}

fn literal_tuple(lit: &Option<crate::Lit>) -> bool {
    match lit {
        Some(crate::Lit::Tuple(parts)) => parts
            .iter()
            .all(|p| matches!(p, Some(crate::Lit::Num { param: None, .. }))),
        _ => false,
    }
}

// --- verification ----------------------------------------------------------

/// What a model is, for comparing two evaluations: per body its name and,
/// if it has material, its volume, bounding box and triangles.
pub struct Signature {
    bodies: Vec<(String, Option<Solid>)>,
}

struct Solid {
    volume: f64,
    bbox: (Vec3, Vec3),
    /// Every triangle's corners, rounded to 1e-6 mm, each sorted, all sorted.
    tris: Vec<[[i64; 3]; 3]>,
}

const MESH_TOLERANCE: f64 = 0.05;

pub fn signature(k: &dyn Kernel, o: &Outcome) -> Result<Signature, String> {
    let mut bodies = Vec::new();
    for b in &o.bodies {
        let solid = match b.shape {
            None => None,
            Some(s) => {
                let m = k.mesh(s, MESH_TOLERANCE).map_err(|e| e.to_string())?;
                let key = |p: Vec3| p.map(|x| (x * 1e6).round() as i64);
                let mut tris: Vec<[[i64; 3]; 3]> = m
                    .triangles
                    .iter()
                    .map(|t| {
                        let mut c = t.map(|i| key(m.positions[i as usize]));
                        c.sort_unstable();
                        c
                    })
                    .collect();
                tris.sort_unstable();
                Some(Solid {
                    volume: k.volume(s).map_err(|e| e.to_string())?,
                    bbox: k.bbox(s).map_err(|e| e.to_string())?,
                    tris,
                })
            }
        };
        bodies.push((b.name.clone(), solid));
    }
    Ok(Signature { bodies })
}

/// Whether two signatures are the same model.
pub fn identical(a: &Signature, b: &Signature) -> bool {
    a.bodies.len() == b.bodies.len()
        && a.bodies
            .iter()
            .zip(&b.bodies)
            .all(|((na, sa), (nb, sb))| na == nb && same_solid(sa, sb))
}

/// The bodies of `b` that differ from `a`'s (by name), or `None` when the
/// two have different bodies.
pub fn changed_bodies(a: &Signature, b: &Signature) -> Option<Vec<String>> {
    if a.bodies.len() != b.bodies.len()
        || a.bodies
            .iter()
            .zip(&b.bodies)
            .any(|((na, _), (nb, _))| na != nb)
    {
        return None;
    }
    Some(
        a.bodies
            .iter()
            .zip(&b.bodies)
            .filter(|((_, sa), (_, sb))| !same_solid(sa, sb))
            .map(|((n, _), _)| n.clone())
            .collect(),
    )
}

fn same_solid(sa: &Option<Solid>, sb: &Option<Solid>) -> bool {
    match (sa, sb) {
        (None, None) => true,
        (Some(x), Some(y)) => {
            close(x.volume, y.volume, 1e-6 * x.volume.abs().max(1.0))
                && (0..3).all(|i| {
                    close(x.bbox.0[i], y.bbox.0[i], 1e-6) && close(x.bbox.1[i], y.bbox.1[i], 1e-6)
                })
                && x.tris == y.tris
        }
        _ => false,
    }
}

fn total_volume(s: &Signature) -> f64 {
    s.bodies
        .iter()
        .filter_map(|(_, b)| b.as_ref())
        .map(|b| b.volume)
        .sum()
}

/// Apply, format and evaluate a candidate: an [`Intent`] if it holds.
fn verify(
    k: &mut dyn Kernel,
    src: &str,
    opts: &Options,
    base: &Signature,
    c: Candidate,
) -> Option<Intent> {
    let mut edits = c.edits.clone();
    edits.sort_by_key(|e| e.range.start());
    let raw = apply_edits(src, &edits);
    // format only the statements the edits touched
    let touched = shifted_ranges(&edits);
    let text = makeshift_fmt::format_ranges_text(&raw, &touched).ok()?;
    let after = crate::evaluate(k, &text, opts).ok()?;
    let sig = signature(k, &after).ok()?;
    let same_model = identical(base, &sig);
    let (class, volume_change) = match c.class {
        Class::Exact if same_model => (Class::Exact, None),
        Class::Exact => return None,
        // the drawing still moves, though no body uses it (yet)
        Class::NearMiss if same_model => (Class::NearMiss, None),
        Class::WithinReference => return None,
        Class::NearMiss => (
            Class::NearMiss,
            Some(total_volume(&sig) - total_volume(base)),
        ),
    };
    let edits = line_hunks(src, &text);
    // the statement the intent is about, as it now reads
    let main = c.covers[0];
    let code = edits
        .iter()
        .find(|e| e.range.start() <= main.end() && main.start() <= e.range.end())
        .or_else(|| edits.iter().max_by_key(|e| e.insert.len()))
        .map(|e| dedent(&e.insert))
        .unwrap_or_default();
    let line = src[..usize::from(c.covers[0].start())]
        .matches('\n')
        .count()
        + 1;
    Some(Intent {
        id: format!("{}@{line}", c.kind),
        kind: c.kind,
        class,
        score: (c.score * 100.0).round() / 100.0,
        title: c.title,
        detail: c.detail,
        code,
        edits,
        covers: c.covers,
        group: c.group,
        moved: if class == Class::NearMiss {
            c.moved
        } else {
            None
        },
        volume_change,
    })
}

pub(crate) fn apply_edits(src: &str, edits: &[Edit]) -> String {
    let mut sorted: Vec<&Edit> = edits.iter().collect();
    sorted.sort_by_key(|e| e.range.start());
    let mut out = String::with_capacity(src.len());
    let mut at = 0usize;
    for e in sorted {
        out.push_str(&src[at..usize::from(e.range.start())]);
        out.push_str(&e.insert);
        at = usize::from(e.range.end());
    }
    out.push_str(&src[at..]);
    out
}

/// Where sorted `edits` land in the edited text.
pub(crate) fn shifted_ranges(edits: &[Edit]) -> Vec<TextRange> {
    let mut delta: i64 = 0;
    edits
        .iter()
        .map(|e| {
            let start = (i64::from(u32::from(e.range.start())) + delta) as u32;
            delta += e.insert.len() as i64 - i64::from(u32::from(e.range.len()));
            TextRange::at(TextSize::from(start), TextSize::from(e.insert.len() as u32))
        })
        .collect()
}

/// The changes from `old` to `new` as whole-line edits (a line diff), so a
/// client can apply them and the untouched lines keep their positions.
pub(crate) fn line_hunks(old: &str, new: &str) -> Vec<Edit> {
    let a: Vec<&str> = old.split_inclusive('\n').collect();
    let b: Vec<&str> = new.split_inclusive('\n').collect();
    let pre = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suf = a[pre..]
        .iter()
        .rev()
        .zip(b[pre..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (am, bm) = (&a[pre..a.len() - suf], &b[pre..b.len() - suf]);
    // longest common subsequence of the middle lines
    let (n, m) = (am.len(), bm.len());
    let mut lcs = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if am[i] == bm[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let offset = |lines: &[&str], upto: usize| lines[..upto].iter().map(|l| l.len()).sum::<usize>();
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    let mut hunk: Option<(usize, usize, String)> = None; // (old start, old end, insert)
    let flush = |h: &mut Option<(usize, usize, String)>, out: &mut Vec<Edit>| {
        if let Some((s, e, ins)) = h.take() {
            out.push(Edit {
                range: TextRange::new(TextSize::from(s as u32), TextSize::from(e as u32)),
                insert: ins,
            });
        }
    };
    let base = offset(&a, pre);
    while i < n || j < m {
        if i < n && j < m && am[i] == bm[j] {
            flush(&mut hunk, &mut out);
            i += 1;
            j += 1;
        } else if j < m && (i == n || lcs[i][j + 1] >= lcs[i + 1][j]) {
            let at = base + offset(am, i);
            hunk.get_or_insert((at, at, String::new()))
                .2
                .push_str(bm[j]);
            j += 1;
        } else {
            let at = base + offset(am, i);
            let h = hunk.get_or_insert((at, at, String::new()));
            h.1 = at + am[i].len();
            i += 1;
        }
    }
    flush(&mut hunk, &mut out);
    out
}

pub(crate) fn dedent(s: &str) -> String {
    let lines: Vec<&str> = s.lines().collect();
    let indent = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .map(|l| l.get(indent..).unwrap_or("").trim_end())
        .collect::<Vec<_>>()
        .join("\n")
}

// --- geometry and printing -------------------------------------------------

const EPS: f64 = 1e-6;

fn same(a: Vec2, b: Vec2) -> bool {
    (a[0] - b[0]).abs() < EPS && (a[1] - b[1]).abs() < EPS
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn dist(a: Vec2, b: Vec2) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Angular distance on a circle of circumference `period`.
fn circ(a: f64, b: f64, period: f64) -> f64 {
    let d = (a - b).rem_euclid(period);
    d.min(period - d)
}

fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Planes with the same orientation: their sketches share u and v, so 2D
/// coordinates compare after projection (§6.2).
fn parallel(a: &Frame, b: &Frame) -> bool {
    dot(a.u, b.u) > 1.0 - 1e-9 && dot(a.v, b.v) > 1.0 - 1e-9
}

fn from_frame(f: &Frame, p: Vec2) -> Vec3 {
    std::array::from_fn(|i| f.origin[i] + p[0] * f.u[i] + p[1] * f.v[i])
}

fn to_frame(f: &Frame, p: Vec3) -> Vec2 {
    let d: Vec3 = std::array::from_fn(|i| p[i] - f.origin[i]);
    [dot(d, f.u), dot(d, f.v)]
}

/// A number as the formatter would write it: shortest, no float noise.
fn num(v: f64) -> String {
    let r = (v * 1e6).round() / 1e6;
    let s = format!("{r}");
    if s == "-0" { "0".into() } else { s }
}

/// A distance for prose: two decimals.
fn num2(v: f64) -> String {
    format!("{v:.2}")
}

fn pt(p: Vec2) -> String {
    format!("({}, {})", num(p[0]), num(p[1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hunks_are_whole_lines() {
        let old = "a\nb\nc\nd\n";
        let new = "a\nB = b\nc\nD\nE\n";
        let h = line_hunks(old, new);
        assert_eq!(apply_edits(old, &h), new);
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].insert, "B = b\n");
    }

    #[test]
    fn a_drawn_octagon_fits_a_regular_one() {
        let pts = [
            [-4.0, 33.0],
            [5.0, 33.0],
            [11.0, 27.0],
            [11.0, 18.0],
            [5.0, 13.0],
            [-3.0, 13.0],
            [-10.0, 18.0],
            [-10.0, 27.0],
        ];
        let fits = regular_fits(&pts, &[]);
        let f = &fits[0];
        assert!(f.flats);
        assert_eq!(f.d, 20.0);
        assert_eq!(f.angle_deg, 22.5);
        assert_eq!(f.center, [0.5, 23.0]);
        assert!(f.dev < 1.0, "{f:?}");
    }

    #[test]
    fn a_square_drawn_chain_is_not_a_hexagon() {
        let pts = [
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 3.0],
            [6.0, 9.0],
            [0.0, 9.0],
            [-2.0, 4.0],
        ];
        assert!(regular_fits(&pts, &[]).is_empty());
    }

    #[test]
    fn a_tilted_triangle_keeps_its_tilt_but_a_lopsided_one_is_not_regular() {
        let tilted = [[-22.0, 3.0], [-12.0, 7.0], [-13.0, -4.0]];
        let f = &regular_fits(&tilted, &[])[0];
        assert!(f.free_angle && f.angle_deg == 53.0, "{f:?}");
        // sides 10, 9.2 and 6.7
        let lopsided = [[0.0, 0.0], [10.0, 0.0], [3.0, 6.0]];
        assert!(regular_fits(&lopsided, &[]).is_empty());
        // within 2° of a round angle: the round angle, not the drawn one
        let near_round = [[0.0, 0.0], [10.0, 0.0], [5.0, 9.0]];
        assert!(regular_fits(&near_round, &[]).iter().all(|f| !f.free_angle));
    }
}
