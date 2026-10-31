//! Section loops (concept section 3.4): analysis of closed loops of lines and
//! arcs, a deterministic SVG with dimensions on hover, an overlay with the
//! symmetric difference hatched, and a PNG through resvg.

use std::f64::consts::{PI, TAU};

use crate::fmt::{Json, f3, v2c};
use crate::types::{Seg, Vec2};

/// Tangent continuity tolerance, radians.
pub const TANGENT_TOL: f64 = 1e-4;
/// A loop is closed when each segment starts where the last one ended.
pub const CLOSE_TOL: f64 = 1e-6;
/// Widest PNG that will be rendered.
pub const MAX_PNG_WIDTH: u32 = 8192;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegKind {
    Line,
    /// A line that is a piece of a sampled curve (for example a B-spline).
    SampledLine,
    Arc,
}

impl SegKind {
    pub fn name(self) -> &'static str {
        match self {
            SegKind::Line => "line",
            SegKind::SampledLine => "sampled",
            SegKind::Arc => "arc",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopRole {
    Outer,
    Hole,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SegInfo {
    pub kind: SegKind,
    pub a: Vec2,
    pub b: Vec2,
    pub length: f64,
    pub centre: Option<Vec2>,
    pub radius: Option<f64>,
    /// Absolute sweep, degrees (arcs).
    pub sweep_deg: Option<f64>,
    /// Counter-clockwise in (u, v) (arcs).
    pub ccw: Option<bool>,
    /// The tangent at `b` continues into the next segment (within 1e-4 rad).
    pub tangent_to_next: bool,
    /// Direction change at `b` to the next segment, degrees (positive = left).
    pub turn_deg: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LoopInfo {
    /// Index of the loop in the input.
    pub input_index: usize,
    pub role: LoopRole,
    /// Enclosed area of this loop alone, mm2.
    pub area: f64,
    /// The input ran clockwise (outer) or counter-clockwise (hole) and was
    /// reversed so outer loops run counter-clockwise and holes clockwise.
    pub reversed: bool,
    pub closed: bool,
    /// Largest gap between a segment end and the next start.
    pub gap: f64,
    /// Number of other loops that contain this one.
    pub depth: usize,
    /// The loop as normalised (possibly reversed).
    pub segments: Vec<Seg>,
    pub infos: Vec<SegInfo>,
}

// ---------- geometry ----------

fn sub2(a: Vec2, b: Vec2) -> Vec2 {
    [a[0] - b[0], a[1] - b[1]]
}

fn len2(a: Vec2) -> f64 {
    (a[0] * a[0] + a[1] * a[1]).sqrt()
}

fn dist2(a: Vec2, b: Vec2) -> f64 {
    len2(sub2(a, b))
}

fn unit2(a: Vec2) -> Vec2 {
    let n = len2(a);
    if n.is_finite() && n > 1e-300 {
        [a[0] / n, a[1] / n]
    } else {
        [0.0, 0.0]
    }
}

fn ccw_delta(from: f64, to: f64) -> f64 {
    let d = (to - from) % TAU;
    if d < 0.0 { d + TAU } else { d }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ArcGeom {
    pub(crate) c: Vec2,
    pub(crate) r: f64,
    pub(crate) a0: f64,
    /// Signed sweep, radians (counter-clockwise positive).
    pub(crate) sweep: f64,
}

/// Circle through `a`, `m`, `b` and the directed sweep from `a` via `m` to
/// `b`. `None` for collinear or non-finite points.
pub(crate) fn arc_geom(a: Vec2, m: Vec2, b: Vec2) -> Option<ArcGeom> {
    let (bx, by) = (m[0] - a[0], m[1] - a[1]);
    let (cx, cy) = (b[0] - a[0], b[1] - a[1]);
    let d = 2.0 * (bx * cy - by * cx);
    let scale = (bx * bx + by * by).max(cx * cx + cy * cy);
    if !d.is_finite() || !scale.is_finite() {
        return None;
    }
    if dist2(a, b) < 1e-12 {
        // Full circle: the centre is the midpoint of a and m.
        let c = [(a[0] + m[0]) / 2.0, (a[1] + m[1]) / 2.0];
        let r = dist2(a, c);
        if r < 1e-12 {
            return None;
        }
        let a0 = (a[1] - c[1]).atan2(a[0] - c[0]);
        return Some(ArcGeom {
            c,
            r,
            a0,
            sweep: TAU,
        });
    }
    if d.abs() < 1e-12 * scale.max(1e-300) {
        return None;
    }
    let b2 = bx * bx + by * by;
    let c2 = cx * cx + cy * cy;
    let ux = (cy * b2 - by * c2) / d;
    let uy = (bx * c2 - cx * b2) / d;
    let c = [a[0] + ux, a[1] + uy];
    let r = len2([ux, uy]);
    if !r.is_finite() || r < 1e-12 {
        return None;
    }
    let ang = |p: Vec2| (p[1] - c[1]).atan2(p[0] - c[0]);
    let (aa, am, ab) = (ang(a), ang(m), ang(b));
    let d_am = ccw_delta(aa, am);
    let d_ab = ccw_delta(aa, ab);
    let sweep = if d_am <= d_ab { d_ab } else { d_ab - TAU };
    Some(ArcGeom {
        c,
        r,
        a0: aa,
        sweep,
    })
}

fn seg_ends(s: &Seg) -> (Vec2, Vec2) {
    match s {
        Seg::Line { a, b, .. } | Seg::Arc { a, b, .. } => (*a, *b),
    }
}

fn seg_geom(s: &Seg) -> Option<ArcGeom> {
    match s {
        Seg::Arc { a, m, b } => arc_geom(*a, *m, *b),
        Seg::Line { .. } => None,
    }
}

/// Unit tangent (direction of travel) at the start and end of a segment.
fn tangents(s: &Seg) -> (Vec2, Vec2) {
    let (a, b) = seg_ends(s);
    match seg_geom(s) {
        Some(g) => {
            let t = |p: Vec2| {
                let r = unit2(sub2(p, g.c));
                if g.sweep >= 0.0 {
                    [-r[1], r[0]]
                } else {
                    [r[1], -r[0]]
                }
            };
            (t(a), t(b))
        }
        None => {
            let d = unit2(sub2(b, a));
            (d, d)
        }
    }
}

fn seg_length(s: &Seg) -> f64 {
    let (a, b) = seg_ends(s);
    match seg_geom(s) {
        Some(g) => g.r * g.sweep.abs(),
        None => dist2(a, b),
    }
}

/// Points along a segment, start included, end included.
fn polyline(s: &Seg, per_circle: usize) -> Vec<Vec2> {
    let (a, b) = seg_ends(s);
    match seg_geom(s) {
        Some(g) => {
            let steps = (((g.sweep.abs() / TAU) * per_circle as f64).ceil() as usize).max(2);
            let mut v = Vec::with_capacity(steps + 1);
            v.push(a);
            for i in 1..steps {
                let t = g.a0 + g.sweep * (i as f64 / steps as f64);
                v.push([g.c[0] + g.r * t.cos(), g.c[1] + g.r * t.sin()]);
            }
            v.push(b);
            v
        }
        None => vec![a, b],
    }
}

fn loop_points(l: &[Seg], per_circle: usize) -> Vec<Vec2> {
    let mut pts = Vec::new();
    for s in l {
        let p = polyline(s, per_circle);
        pts.extend(&p[..p.len() - 1]);
    }
    pts
}

/// Signed area (counter-clockwise positive), arcs included exactly.
fn signed_area(l: &[Seg]) -> f64 {
    let mut a = 0.0;
    for s in l {
        let (p, q) = seg_ends(s);
        a += 0.5 * (p[0] * q[1] - q[0] * p[1]);
        if let Some(g) = seg_geom(s) {
            a += 0.5 * g.r * g.r * (g.sweep - g.sweep.sin());
        }
    }
    a
}

fn point_in_polygon(p: Vec2, poly: &[Vec2]) -> bool {
    let mut inside = false;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let x = a[0] + (p[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
            if p[0] < x {
                inside = !inside;
            }
        }
    }
    inside
}

fn reverse_seg(s: &Seg) -> Seg {
    match s {
        Seg::Line { a, b, sampled } => Seg::Line {
            a: *b,
            b: *a,
            sampled: *sampled,
        },
        Seg::Arc { a, m, b } => Seg::Arc {
            a: *b,
            m: *m,
            b: *a,
        },
    }
}

/// The same loop run the other way round.
pub fn reverse_loop(l: &[Seg]) -> Vec<Seg> {
    l.iter().rev().map(reverse_seg).collect()
}

fn describe(l: &[Seg]) -> (Vec<SegInfo>, bool, f64) {
    let n = l.len();
    let mut infos = Vec::with_capacity(n);
    let mut gap = 0.0f64;
    for (i, s) in l.iter().enumerate() {
        let next = &l[(i + 1) % n];
        let (a, b) = seg_ends(s);
        gap = gap.max(dist2(b, seg_ends(next).0));
        let (_, t_end) = tangents(s);
        let (t_next, _) = tangents(next);
        let cr = t_end[0] * t_next[1] - t_end[1] * t_next[0];
        let dt = t_end[0] * t_next[0] + t_end[1] * t_next[1];
        let turn = cr.atan2(dt);
        let g = seg_geom(s);
        infos.push(SegInfo {
            kind: match s {
                Seg::Line { sampled: true, .. } => SegKind::SampledLine,
                Seg::Line { .. } => SegKind::Line,
                Seg::Arc { .. } => SegKind::Arc,
            },
            a,
            b,
            length: seg_length(s),
            centre: g.map(|g| g.c),
            radius: g.map(|g| g.r),
            sweep_deg: g.map(|g| g.sweep.abs().to_degrees()),
            ccw: g.map(|g| g.sweep >= 0.0),
            tangent_to_next: turn.abs() <= TANGENT_TOL,
            turn_deg: turn.to_degrees(),
        });
    }
    (infos, gap <= CLOSE_TOL, gap)
}

/// Analyse closed loops: segments with lengths, centres, radii, sweeps and
/// tangency, areas, outer/hole roles. Output order: outer loops by
/// decreasing area, then holes by decreasing area; outer loops run
/// counter-clockwise and holes clockwise (loops are reversed when needed).
/// Empty loops are skipped.
pub fn analyse_loops(loops: &[Vec<Seg>]) -> Vec<LoopInfo> {
    let polys: Vec<Vec<Vec2>> = loops.iter().map(|l| loop_points(l, 64)).collect();
    let mut out = Vec::new();
    for (i, l) in loops.iter().enumerate() {
        if l.is_empty() {
            continue;
        }
        // A point strictly on this loop, away from vertices.
        let probe = {
            let p = polyline(&l[0], 64);
            p[p.len() / 2]
        };
        let depth = polys
            .iter()
            .enumerate()
            .filter(|(j, poly)| *j != i && poly.len() >= 3 && point_in_polygon(probe, poly))
            .count();
        let role = if depth % 2 == 0 {
            LoopRole::Outer
        } else {
            LoopRole::Hole
        };
        let sa = signed_area(l);
        let want_ccw = role == LoopRole::Outer;
        let reversed = (sa >= 0.0) != want_ccw && sa != 0.0;
        let segments = if reversed { reverse_loop(l) } else { l.clone() };
        let (infos, closed, gap) = describe(&segments);
        out.push(LoopInfo {
            input_index: i,
            role,
            area: sa.abs(),
            reversed,
            closed,
            gap,
            depth,
            segments,
            infos,
        });
    }
    out.sort_by(|a, b| {
        let ra = matches!(a.role, LoopRole::Hole) as u8;
        let rb = matches!(b.role, LoopRole::Hole) as u8;
        ra.cmp(&rb)
            .then(b.area.total_cmp(&a.area))
            .then(a.input_index.cmp(&b.input_index))
    });
    out
}

fn seg_text(i: usize, s: &SegInfo) -> String {
    let tan = if s.tangent_to_next {
        "  tangent to next"
    } else {
        ""
    };
    match s.kind {
        SegKind::Arc => match (s.centre, s.radius, s.sweep_deg, s.ccw) {
            (Some(c), Some(r), Some(sw), Some(ccw)) => format!(
                "{i:>3} arc  {} -> {}  centre {} R {}  {} {}deg  length {}{tan}",
                v2c(s.a),
                v2c(s.b),
                v2c(c),
                f3(r),
                if ccw { "ccw" } else { "cw" },
                f3(sw),
                f3(s.length),
            ),
            _ => format!(
                "{i:>3} arc  {} -> {}  (degenerate)  length {}{tan}",
                v2c(s.a),
                v2c(s.b),
                f3(s.length)
            ),
        },
        k => format!(
            "{i:>3} {}  {} -> {}  length {}{tan}",
            if k == SegKind::SampledLine {
                "samp"
            } else {
                "line"
            },
            v2c(s.a),
            v2c(s.b),
            f3(s.length),
        ),
    }
}

/// Text for the analysed loops: outer first, holes after.
pub fn render_text(loops: &[LoopInfo]) -> String {
    let mut out = String::new();
    for (n, l) in loops.iter().enumerate() {
        let role = match l.role {
            LoopRole::Outer => "outer",
            LoopRole::Hole => "hole",
        };
        out.push_str(&format!(
            "loop {} ({role}, {} segments, area {} mm2{}{})\n",
            n + 1,
            l.infos.len(),
            f3(l.area),
            if l.reversed { ", reversed" } else { "" },
            if l.closed {
                String::new()
            } else {
                format!(", NOT CLOSED gap {}", f3(l.gap))
            },
        ));
        for (i, s) in l.infos.iter().enumerate() {
            out.push_str(&format!("  {}\n", seg_text(i + 1, s)));
        }
    }
    if loops.is_empty() {
        out.push_str("no section loops\n");
    }
    out
}

pub fn to_json(loops: &[LoopInfo]) -> Json {
    Json::Arr(
        loops
            .iter()
            .map(|l| {
                Json::obj(vec![
                    (
                        "role",
                        Json::str(match l.role {
                            LoopRole::Outer => "outer",
                            LoopRole::Hole => "hole",
                        }),
                    ),
                    ("input_index", Json::int(l.input_index)),
                    ("area", Json::num(l.area)),
                    ("reversed", Json::Bool(l.reversed)),
                    ("closed", Json::Bool(l.closed)),
                    ("depth", Json::int(l.depth)),
                    (
                        "segments",
                        Json::Arr(
                            l.infos
                                .iter()
                                .map(|s| {
                                    Json::obj(vec![
                                        ("kind", Json::str(s.kind.name())),
                                        ("a", Json::vec2(s.a)),
                                        ("b", Json::vec2(s.b)),
                                        ("length", Json::num(s.length)),
                                        ("centre", Json::opt(s.centre.map(Json::vec2))),
                                        ("radius", Json::opt(s.radius.map(Json::num))),
                                        ("sweep_deg", Json::opt(s.sweep_deg.map(Json::num))),
                                        ("ccw", Json::opt(s.ccw.map(Json::Bool))),
                                        ("tangent_to_next", Json::Bool(s.tangent_to_next)),
                                        ("turn_deg", Json::num(s.turn_deg)),
                                    ])
                                })
                                .collect(),
                        ),
                    ),
                ])
            })
            .collect(),
    )
}

// ---------- SVG ----------

#[derive(Debug, Clone)]
pub struct SvgOptions {
    /// Margin around the drawing, fraction of the larger size.
    pub margin: f64,
    pub fill: String,
    pub stroke: String,
    pub other_fill: String,
    pub other_stroke: String,
    /// Hatch colour for the part only in the first section.
    pub only_first: String,
    /// Hatch colour for the part only in the other section.
    pub only_other: String,
}

impl Default for SvgOptions {
    fn default() -> Self {
        SvgOptions {
            margin: 0.06,
            fill: "#4a7fb5".into(),
            stroke: "#1f4e79".into(),
            other_fill: "#e0a030".into(),
            other_stroke: "#8a5a00".into(),
            only_first: "#c0392b".into(),
            only_other: "#1e8e3e".into(),
        }
    }
}

fn bounds(sets: &[&[Vec<Seg>]]) -> Option<(Vec2, Vec2)> {
    let mut lo = [f64::MAX; 2];
    let mut hi = [f64::MIN; 2];
    let mut any = false;
    for set in sets {
        for l in set.iter() {
            for p in loop_points(l, 256) {
                if p[0].is_finite() && p[1].is_finite() {
                    any = true;
                    for k in 0..2 {
                        lo[k] = lo[k].min(p[k]);
                        hi[k] = hi[k].max(p[k]);
                    }
                }
            }
        }
    }
    any.then_some((lo, hi))
}

/// SVG coordinates: v is flipped so +v is up.
fn pt(p: Vec2) -> String {
    format!("{} {}", f3(p[0]), f3(-p[1]))
}

/// Path commands of a segment after its start point.
fn seg_cmd(s: &Seg) -> String {
    match (s, seg_geom(s)) {
        (Seg::Arc { a, b, .. }, Some(g)) => {
            let r = f3(g.r);
            // v is flipped to screen y, so the picture is the usual v-up plot and
            // counter-clockwise in (u, v) is sweep-flag 0 (SVG 1 = clockwise).
            let sweep = if g.sweep >= 0.0 { 0 } else { 1 };
            if dist2(*a, *b) < 1e-9 {
                let opp = [2.0 * g.c[0] - a[0], 2.0 * g.c[1] - a[1]];
                format!(
                    "A {r} {r} 0 0 {sweep} {} A {r} {r} 0 0 {sweep} {}",
                    pt(opp),
                    pt(*b)
                )
            } else {
                let large = if g.sweep.abs() > PI { 1 } else { 0 };
                format!("A {r} {r} 0 {large} {sweep} {}", pt(*b))
            }
        }
        (_, _) => format!("L {}", pt(seg_ends(s).1)),
    }
}

fn loops_path(loops: &[Vec<Seg>]) -> String {
    let mut d = String::new();
    for l in loops {
        let Some(first) = l.first() else { continue };
        if !d.is_empty() {
            d.push(' ');
        }
        d.push_str(&format!("M {}", pt(seg_ends(first).0)));
        for s in l {
            d.push(' ');
            d.push_str(&seg_cmd(s));
        }
        d.push_str(" Z");
    }
    d
}

fn seg_title(s: &Seg) -> String {
    let (a, b) = seg_ends(s);
    match seg_geom(s) {
        Some(g) => format!(
            "arc R {} mm, {} deg, centre {}, from {} to {}, length {} mm",
            f3(g.r),
            f3(g.sweep.abs().to_degrees()),
            v2c(g.c),
            v2c(a),
            v2c(b),
            f3(seg_length(s))
        ),
        None => format!(
            "line {} mm, from {} to {}",
            f3(seg_length(s)),
            v2c(a),
            v2c(b)
        ),
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn stroke_group(loops: &[Vec<Seg>], stroke: &str, width: f64) -> String {
    let mut g = format!(
        "<g fill=\"none\" stroke=\"{stroke}\" stroke-width=\"{}\" stroke-linecap=\"round\" stroke-linejoin=\"round\">\n",
        f3(width)
    );
    for l in loops {
        for s in l {
            g.push_str(&format!(
                "<path d=\"M {} {}\"><title>{}</title></path>\n",
                pt(seg_ends(s).0),
                seg_cmd(s),
                esc(&seg_title(s))
            ));
        }
    }
    g.push_str("</g>\n");
    g
}

/// Deterministic SVG of the section, +v up, filled (even-odd, so holes are
/// holes), with each segment's dimensions in a `<title>`. With `other`, both
/// sections are drawn in two colours and the symmetric difference is hatched
/// (masks: first minus other, other minus first).
pub fn section_svg(loops: &[Vec<Seg>], other: Option<&[Vec<Seg>]>, opts: &SvgOptions) -> String {
    let empty: &[Vec<Seg>] = &[];
    let (lo, hi) = bounds(&[loops, other.unwrap_or(empty)]).unwrap_or(([0.0, 0.0], [1.0, 1.0]));
    let size = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(1e-6);
    let m = size * opts.margin.max(0.0);
    let (x0, y0) = (lo[0] - m, -hi[1] - m);
    let (w, h) = (hi[0] - lo[0] + 2.0 * m, hi[1] - lo[1] + 2.0 * m);
    let sw = size / 250.0;
    let mut s = String::new();
    s.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{} {} {} {}\">\n",
        f3(x0),
        f3(y0),
        f3(w),
        f3(h)
    ));
    s.push_str(&format!(
        "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"#ffffff\"/>\n",
        f3(x0),
        f3(y0),
        f3(w),
        f3(h)
    ));
    let da = loops_path(loops);
    match other {
        None => {
            s.push_str(&format!(
                "<path d=\"{da}\" fill=\"{}\" fill-opacity=\"0.35\" fill-rule=\"evenodd\" stroke=\"none\"/>\n",
                opts.fill
            ));
            s.push_str(&stroke_group(loops, &opts.stroke, sw));
        }
        Some(other) => {
            let db = loops_path(other);
            let gap = size / 40.0;
            let (mx, my, mw, mh) = (f3(x0), f3(y0), f3(w), f3(h));
            s.push_str("<defs>\n");
            for (id, color) in [("hatch_a", &opts.only_first), ("hatch_b", &opts.only_other)] {
                s.push_str(&format!(
                    "<pattern id=\"{id}\" patternUnits=\"userSpaceOnUse\" width=\"{}\" height=\"{}\" patternTransform=\"rotate(45)\"><line x1=\"0\" y1=\"0\" x2=\"0\" y2=\"{}\" stroke=\"{color}\" stroke-width=\"{}\"/></pattern>\n",
                    f3(gap),
                    f3(gap),
                    f3(gap),
                    f3(sw * 1.5)
                ));
            }
            for (id, keep, cut) in [("only_a", &da, &db), ("only_b", &db, &da)] {
                s.push_str(&format!(
                    "<mask id=\"{id}\" maskUnits=\"userSpaceOnUse\" x=\"{mx}\" y=\"{my}\" width=\"{mw}\" height=\"{mh}\"><rect x=\"{mx}\" y=\"{my}\" width=\"{mw}\" height=\"{mh}\" fill=\"#000000\"/><path d=\"{keep}\" fill=\"#ffffff\" fill-rule=\"evenodd\"/><path d=\"{cut}\" fill=\"#000000\" fill-rule=\"evenodd\"/></mask>\n"
                ));
            }
            s.push_str("</defs>\n");
            s.push_str(&format!(
                "<path d=\"{da}\" fill=\"{}\" fill-opacity=\"0.30\" fill-rule=\"evenodd\" stroke=\"none\"/>\n",
                opts.fill
            ));
            s.push_str(&format!(
                "<path d=\"{db}\" fill=\"{}\" fill-opacity=\"0.30\" fill-rule=\"evenodd\" stroke=\"none\"/>\n",
                opts.other_fill
            ));
            s.push_str(&format!(
                "<rect x=\"{mx}\" y=\"{my}\" width=\"{mw}\" height=\"{mh}\" fill=\"url(#hatch_a)\" mask=\"url(#only_a)\"/>\n"
            ));
            s.push_str(&format!(
                "<rect x=\"{mx}\" y=\"{my}\" width=\"{mw}\" height=\"{mh}\" fill=\"url(#hatch_b)\" mask=\"url(#only_b)\"/>\n"
            ));
            s.push_str(&stroke_group(loops, &opts.stroke, sw));
            s.push_str(&stroke_group(other, &opts.other_stroke, sw));
        }
    }
    s.push_str("</svg>\n");
    s
}

/// Render an SVG (as made by [`section_svg`]) to PNG bytes, `width_px` wide.
/// Deterministic: the same SVG gives the same bytes.
pub fn section_png(svg: &str, width_px: u32) -> Result<Vec<u8>, String> {
    use resvg::{tiny_skia, usvg};
    if width_px == 0 || width_px > MAX_PNG_WIDTH {
        return Err(format!(
            "PNG width must be 1..={MAX_PNG_WIDTH} pixels, got {width_px}"
        ));
    }
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default())
        .map_err(|e| format!("cannot parse the section SVG: {e}"))?;
    let size = tree.size();
    let (sw, sh) = (size.width(), size.height());
    if !(sw.is_finite() && sh.is_finite() && sw > 0.0 && sh > 0.0) {
        return Err("the section SVG has no size".into());
    }
    let scale = width_px as f32 / sw;
    let height = ((sh * scale).ceil() as u32).clamp(1, MAX_PNG_WIDTH);
    let mut pixmap = tiny_skia::Pixmap::new(width_px, height)
        .ok_or_else(|| "cannot allocate the PNG canvas".to_string())?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap
        .encode_png()
        .map_err(|e| format!("cannot encode the PNG: {e}"))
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

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Seg> {
        vec![
            line([x0, y0], [x1, y0]),
            line([x1, y0], [x1, y1]),
            line([x1, y1], [x0, y1]),
            line([x0, y1], [x0, y0]),
        ]
    }

    /// Stadium: two lines and two semicircles, counter-clockwise.
    fn stadium() -> Vec<Seg> {
        vec![
            line([0.0, 0.0], [10.0, 0.0]),
            Seg::Arc {
                a: [10.0, 0.0],
                m: [12.0, 2.0],
                b: [10.0, 4.0],
            },
            line([10.0, 4.0], [0.0, 4.0]),
            Seg::Arc {
                a: [0.0, 4.0],
                m: [-2.0, 2.0],
                b: [0.0, 0.0],
            },
        ]
    }

    #[test]
    fn rectangle_with_hole() {
        let loops = vec![rect(2.0, 2.0, 4.0, 4.0), rect(0.0, 0.0, 10.0, 10.0)];
        let a = analyse_loops(&loops);
        assert_eq!(a.len(), 2);
        assert_eq!(a[0].role, LoopRole::Outer);
        assert_eq!(a[0].input_index, 1);
        assert!((a[0].area - 100.0).abs() < 1e-9);
        assert!(!a[0].reversed);
        assert_eq!(a[1].role, LoopRole::Hole);
        // The hole was counter-clockwise in the input: reversed to clockwise.
        assert!(a[1].reversed);
        assert!(a[1].closed);
        assert!((a[1].area - 4.0).abs() < 1e-9);
        assert!(a[0].infos.iter().all(|s| !s.tangent_to_next));
        let t = render_text(&a);
        assert!(t.starts_with("loop 1 (outer, 4 segments, area 100.000 mm2)"));
        assert!(t.contains("loop 2 (hole"));
    }

    #[test]
    fn stadium_arcs_and_tangency() {
        let a = analyse_loops(&[stadium()]);
        let l = &a[0];
        let area = 40.0 + std::f64::consts::PI * 4.0;
        assert!((l.area - area).abs() < 1e-9, "{}", l.area);
        let arc = &l.infos[1];
        assert_eq!(arc.kind, SegKind::Arc);
        assert!((arc.radius.unwrap() - 2.0).abs() < 1e-9);
        assert!((arc.sweep_deg.unwrap() - 180.0).abs() < 1e-9);
        assert_eq!(arc.ccw, Some(true));
        let c = arc.centre.unwrap();
        assert!((c[0] - 10.0).abs() < 1e-9 && (c[1] - 2.0).abs() < 1e-9);
        assert!((arc.length - 2.0 * PI).abs() < 1e-9);
        // Lines and arcs meet tangentially all round.
        assert!(l.infos.iter().all(|s| s.tangent_to_next), "{:?}", l.infos);
    }

    #[test]
    fn clockwise_input_is_reversed_and_full_circle_works() {
        let cw = reverse_loop(&stadium());
        let a = analyse_loops(&[cw]);
        assert!(a[0].reversed);
        assert!(a[0].infos.iter().all(|s| s.tangent_to_next));
        let circle = vec![Seg::Arc {
            a: [1.0, 0.0],
            m: [-1.0, 0.0],
            b: [1.0, 0.0],
        }];
        let c = analyse_loops(&[circle]);
        assert!((c[0].area - PI).abs() < 1e-9);
        assert!((c[0].infos[0].sweep_deg.unwrap() - 360.0).abs() < 1e-9);
        assert!(c[0].closed);
    }

    #[test]
    fn open_and_degenerate_loops_do_not_panic() {
        let open = vec![line([0.0, 0.0], [1.0, 0.0]), line([1.0, 1.0], [0.0, 1.0])];
        let a = analyse_loops(&[open, vec![]]);
        assert_eq!(a.len(), 1);
        assert!(!a[0].closed);
        assert!(render_text(&a).contains("NOT CLOSED"));
        let collinear = vec![Seg::Arc {
            a: [0.0, 0.0],
            m: [1.0, 0.0],
            b: [2.0, 0.0],
        }];
        let a = analyse_loops(&[collinear]);
        assert_eq!(a[0].infos[0].radius, None);
        let nan = vec![line([f64::NAN, 0.0], [1.0, 1.0])];
        let _ = analyse_loops(&[nan.clone()]);
        let _ = section_svg(&[nan], None, &SvgOptions::default());
        assert!(analyse_loops(&[]).is_empty());
        assert_eq!(render_text(&[]), "no section loops\n");
    }

    #[test]
    fn svg_is_deterministic_with_titles_and_flipped_y() {
        let loops = vec![rect(0.0, 0.0, 10.0, 5.0)];
        let a = section_svg(&loops, None, &SvgOptions::default());
        let b = section_svg(&loops, None, &SvgOptions::default());
        assert_eq!(a, b);
        assert!(
            a.contains("<title>line 10.000 mm, from (0.000, 0.000) to (10.000, 0.000)</title>")
        );
        // +v is up: the top edge (v = 5) has the more negative svg y.
        assert!(a.contains("M 10.000 -5.000"), "{a}");
        assert!(a.contains("fill-rule=\"evenodd\""));
        assert!(!a.contains("-0.000"));
        assert!(!a.contains("<mask"));
    }

    #[test]
    fn overlay_has_masks_and_hatches() {
        let a = vec![rect(0.0, 0.0, 10.0, 5.0)];
        let b = vec![rect(1.0, 0.0, 11.0, 5.0)];
        let s = section_svg(&a, Some(&b), &SvgOptions::default());
        assert_eq!(s.matches("<mask").count(), 2);
        assert_eq!(s.matches("<pattern").count(), 2);
        assert!(s.contains("fill=\"url(#hatch_a)\" mask=\"url(#only_a)\""));
        assert_eq!(s, section_svg(&a, Some(&b), &SvgOptions::default()));
    }

    #[test]
    fn arc_path_uses_flipped_sweep_flags() {
        let s = section_svg(&[stadium()], None, &SvgOptions::default());
        // Counter-clockwise arcs in (u, v) are sweep-flag 0 (SVG 1 = clockwise).
        assert!(s.contains("A 2.000 2.000 0 0 0"), "{s}");
        // A full circle is split into two arcs.
        let circle = vec![Seg::Arc {
            a: [1.0, 0.0],
            m: [-1.0, 0.0],
            b: [1.0, 0.0],
        }];
        let s = section_svg(&[circle], None, &SvgOptions::default());
        assert!(
            s.contains("A 1.000 1.000 0 0 0 -1.000 0.000 A 1.000 1.000 0 0 0 1.000 0.000"),
            "{s}"
        );
    }

    #[test]
    fn png_is_valid_and_deterministic() {
        let svg = section_svg(
            &[stadium(), rect(2.0, 1.0, 4.0, 3.0)],
            None,
            &SvgOptions::default(),
        );
        let p1 = section_png(&svg, 400).unwrap();
        let p2 = section_png(&svg, 400).unwrap();
        assert_eq!(p1, p2);
        assert_eq!(&p1[..8], &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
        let ov = section_svg(
            &[stadium()],
            Some(&[rect(0.0, 0.0, 12.0, 4.0)]),
            &SvgOptions::default(),
        );
        let o1 = section_png(&ov, 300).unwrap();
        assert_eq!(o1, section_png(&ov, 300).unwrap());
        assert!(section_png(&svg, 0).is_err());
        assert!(section_png("not svg", 100).is_err());
        assert!(section_png(&svg, MAX_PNG_WIDTH + 1).is_err());
    }

    #[test]
    fn json_is_stable() {
        let a = analyse_loops(&[stadium()]);
        let j = to_json(&a).render();
        assert_eq!(j, to_json(&analyse_loops(&[stadium()])).render());
        assert!(j.contains("\"kind\": \"arc\""));
        assert!(j.contains("\"tangent_to_next\": true"));
        assert!(!j.contains("-0.000"));
    }
}
