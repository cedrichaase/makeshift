//! Sketch entities and profiles (spec §6). Kernel-independent: entities are
//! 2D loops with generator tags; [`assemble`] classifies loops by
//! containment depth (§6.4) and turns them, plus explicit region
//! arithmetic, into a kernel [`Region`] program.

use std::cell::Cell;
use std::f64::consts::{PI, TAU};
use std::rc::Rc;

use makeshift_kernel::{Region, RegionLoop, RegionOp, Seg, Vec2};
use makeshift_syntax::{TextRange, TextSize};

use crate::geom::{Frame, circle3, rot2};

/// One segment of an entity's geometry, in sketch coordinates.
#[derive(Clone, Debug, PartialEq)]
pub enum PSeg {
    Line {
        a: Vec2,
        b: Vec2,
        tag: String,
    },
    Arc {
        a: Vec2,
        m: Vec2,
        b: Vec2,
        tag: String,
    },
    /// Cubic Bézier (glyph outlines).
    Bezier {
        a: Vec2,
        c1: Vec2,
        c2: Vec2,
        b: Vec2,
        tag: String,
    },
}

impl PSeg {
    pub fn start(&self) -> Vec2 {
        match self {
            PSeg::Line { a, .. } | PSeg::Arc { a, .. } | PSeg::Bezier { a, .. } => *a,
        }
    }
    pub fn end(&self) -> Vec2 {
        match self {
            PSeg::Line { b, .. } | PSeg::Arc { b, .. } | PSeg::Bezier { b, .. } => *b,
        }
    }
    pub fn tag(&self) -> &str {
        match self {
            PSeg::Line { tag, .. } | PSeg::Arc { tag, .. } | PSeg::Bezier { tag, .. } => tag,
        }
    }
    fn reversed(&self) -> PSeg {
        match self {
            PSeg::Line { a, b, tag } => PSeg::Line {
                a: *b,
                b: *a,
                tag: tag.clone(),
            },
            PSeg::Arc { a, m, b, tag } => PSeg::Arc {
                a: *b,
                m: *m,
                b: *a,
                tag: tag.clone(),
            },
            PSeg::Bezier { a, c1, c2, b, tag } => PSeg::Bezier {
                a: *b,
                c1: *c2,
                c2: *c1,
                b: *a,
                tag: tag.clone(),
            },
        }
    }
    /// Sample points from the start (excluding the end).
    fn samples(&self, out: &mut Vec<Vec2>) {
        match self {
            PSeg::Line { a, .. } => out.push(*a),
            PSeg::Bezier { a, c1, c2, b, .. } => {
                let n = 8;
                for i in 0..n {
                    let t = i as f64 / n as f64;
                    let u = 1.0 - t;
                    let (k0, k1, k2, k3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                    out.push([
                        k0 * a[0] + k1 * c1[0] + k2 * c2[0] + k3 * b[0],
                        k0 * a[1] + k1 * c1[1] + k2 * c2[1] + k3 * b[1],
                    ]);
                }
            }
            PSeg::Arc { a, m, b, .. } => {
                let Some((c, r)) = circle3(*a, *m, *b) else {
                    out.push(*a);
                    out.push(*m);
                    return;
                };
                let ang = |p: Vec2| (p[1] - c[1]).atan2(p[0] - c[0]);
                let (ta, tm, tb) = (ang(*a), ang(*m), ang(*b));
                let ccw = |from: f64, to: f64| (to - from).rem_euclid(TAU);
                let mut sweep = ccw(ta, tb);
                if ccw(ta, tm) > sweep {
                    sweep -= TAU;
                }
                let n = 12;
                for i in 0..n {
                    let t = ta + sweep * (i as f64) / (n as f64);
                    out.push([c[0] + r * t.cos(), c[1] + r * t.sin()]);
                }
            }
        }
    }
}

/// A closed loop.
#[derive(Clone, Debug, PartialEq)]
pub enum Loop {
    Path(Vec<PSeg>),
    Circle { c: Vec2, r: f64, tag: String },
}

impl Loop {
    pub fn samples(&self) -> Vec<Vec2> {
        let mut out = Vec::new();
        match self {
            Loop::Path(segs) => segs.iter().for_each(|s| s.samples(&mut out)),
            Loop::Circle { c, r, .. } => {
                let n = 48;
                for i in 0..n {
                    let t = TAU * i as f64 / n as f64;
                    out.push([c[0] + r * t.cos(), c[1] + r * t.sin()]);
                }
            }
        }
        out
    }

    pub fn tags(&self) -> Vec<String> {
        match self {
            Loop::Path(segs) => segs.iter().map(|s| s.tag().to_string()).collect(),
            Loop::Circle { tag, .. } => vec![tag.clone()],
        }
    }

    /// The same loop, counter-clockwise.
    pub(crate) fn ccw(&self) -> Loop {
        match self {
            Loop::Circle { .. } => self.clone(),
            Loop::Path(segs) => {
                if signed_area(&self.samples()) >= 0.0 {
                    self.clone()
                } else {
                    Loop::Path(segs.iter().rev().map(PSeg::reversed).collect())
                }
            }
        }
    }

    fn to_kernel(&self) -> RegionLoop {
        match self.ccw() {
            Loop::Circle { c, r, tag } => RegionLoop::Circle {
                center: c,
                radius: r,
                tag,
            },
            Loop::Path(segs) => RegionLoop::Path(
                segs.into_iter()
                    .map(|s| match s {
                        PSeg::Line { a, b, tag } => Seg::Line { a, b, tag },
                        PSeg::Arc { a, m, b, tag } => Seg::Arc { a, m, b, tag },
                        PSeg::Bezier { a, c1, c2, b, tag } => Seg::Bezier { a, c1, c2, b, tag },
                    })
                    .collect(),
            ),
        }
    }
}

pub fn signed_area(p: &[Vec2]) -> f64 {
    let n = p.len();
    (0..n)
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum::<f64>()
        / 2.0
}

/// Even-odd point in polygon; points within `eps` of the boundary count as
/// inside.
pub(crate) fn point_in(poly: &[Vec2], p: Vec2) -> bool {
    let n = poly.len();
    let eps = 1e-7;
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let l2 = dx * dx + dy * dy;
        let t = if l2 > 0.0 {
            (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (qx, qy) = (a[0] + t * dx - p[0], a[1] + t * dy - p[1]);
        if qx * qx + qy * qy < eps * eps {
            return true;
        }
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (poly[i], poly[j]);
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let x = (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0];
            if p[0] < x {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

/// Per-kind data for members (`r.corners`, `c.center`, ...).
#[derive(Clone, Debug, PartialEq)]
pub enum Props {
    Point {
        p: Vec2,
    },
    Line {
        a: Vec2,
        b: Vec2,
    },
    Arc {
        a: Vec2,
        b: Vec2,
        c: Vec2,
        r: f64,
    },
    Circle {
        c: Vec2,
        r: f64,
    },
    Rect {
        corners: [Vec2; 4],
        center: Vec2,
        w: f64,
        h: f64,
        angle: f64,
    },
    Slot {
        a: Vec2,
        b: Vec2,
        w: f64,
    },
    /// A circle with a point (§6.3): `tip` is the point's direction, radians.
    Teardrop {
        c: Vec2,
        r: f64,
        tip: f64,
    },
    Polygon {
        corners: Vec<Vec2>,
    },
    Polyline {
        points: Vec<Vec2>,
    },
    Text {
        /// Ink bounds of the laid-out string.
        bounds: (Vec2, Vec2),
        /// Its string, anchor (`at:`), cap height (`size:`) and bundled font.
        string: String,
        at: Vec2,
        size: f64,
        font: &'static str,
    },
    /// An imported drawing (`svg`, §6.3).
    Svg {
        /// Bounds of its shapes as placed.
        bounds: (Vec2, Vec2),
    },
    /// `offset`: no members of its own (§6.3).
    Offset,
}

#[derive(Debug)]
pub struct Entity {
    pub id: u32,
    pub kind: &'static str,
    pub frame: Frame,
    pub construction: bool,
    /// Set when the entity is an operand of region arithmetic (§6.4).
    pub consumed: Cell<bool>,
    /// Drawn in a sketch on a face (see [`SketchVal::on_face`]).
    pub on_face: Cell<bool>,
    pub closed: Option<Loop>,
    pub open: Vec<PSeg>,
    /// The closed contours of a `text` entity; they take part in the
    /// containment classification one by one, like separate loops (§6.4).
    /// For an `svg`, every contour of every shape.
    pub glyphs: Vec<Loop>,
    /// An `svg`'s area: the union of its shapes, each classified on its
    /// own. It joins the containment classification as one piece.
    pub area: Option<Rc<RegionNode>>,
    pub props: Props,
    /// Where the entity's position is written, for moving its sketch from
    /// the viewport (design doc §5.4): `None` when no entity statement
    /// made it.
    pub place: Option<Result<Vec<PointLit>, String>>,
    /// Where a rectangle's or circle's size is written, for typing it from
    /// the viewport (design doc §6.1): `None` for other entities.
    pub size: Option<Result<SizeLit, String>>,
    /// How each point label (`at:`, `from:`, `to:`, `through:`) is
    /// written, for dragging points and rotating lines (design doc §5.4,
    /// §5.5). Empty when no entity statement made it.
    pub points: Vec<PointCtl>,
    /// A rectangle's `angle:`, for rotating it (design doc §5.5).
    pub rot: Option<Result<RotLit, String>>,
    /// What turning or scaling the whole sketch rewrites besides the
    /// points (design doc §5.4): `None` when no entity statement made it.
    pub xform: Option<XformLits>,
    /// A `text`'s string, font, size and anchor (design doc §5.8): `None`
    /// for other entities.
    pub text: Option<Result<TextLits, String>>,
}

/// The angle and length literals of an entity statement that turning or
/// scaling its whole sketch rewrites (design doc §5.4). Its points are
/// [`Entity::place`].
#[derive(Clone, Debug, PartialEq)]
pub struct XformLits {
    /// The angles that turn with the sketch, or why it can't turn.
    pub angles: Result<Vec<AngleLit>, String>,
    /// The lengths that scale with it, or why it can't scale.
    pub lengths: Result<Vec<LenLit>, String>,
}

/// An angle label that turns with the sketch.
#[derive(Clone, Debug, PartialEq)]
pub enum AngleLit {
    /// The digits' range, the value in degrees and degrees per unit.
    Lit(NumLit),
    /// None written (0°): ` <label>: …` is inserted here.
    Missing { label: &'static str, at: TextSize },
}

/// A length label that scales with the sketch.
#[derive(Clone, Debug, PartialEq)]
pub enum LenLit {
    Lit(NumLit),
    /// None written: ` <label>: …` is inserted here, `mm` being its
    /// current value (an `svg`'s own width).
    Missing {
        label: &'static str,
        at: TextSize,
        mm: f64,
    },
}

/// One point label of an entity statement (design doc §5.4).
#[derive(Clone, Debug, PartialEq)]
pub struct PointCtl {
    /// `from`, `to`, `at` or `through`.
    pub label: String,
    /// The value expression, `~` included (`l1.end`, `~(30, 0)`).
    pub range: TextRange,
    /// Its two literal lengths, when it is `(x, y)` or `~(x, y)` of plain
    /// literals.
    pub lit: Option<(NumLit, NumLit)>,
    /// Written as a `~` hint (§6.5).
    pub hint: bool,
}

/// What rotating a rectangle rewrites: its `angle:` literal, or where to
/// insert one.
#[derive(Clone, Debug, PartialEq)]
pub struct RotLit {
    /// The digits' range (sign included, unit not), the value in degrees
    /// and degrees per unit; `None`: no `angle:` yet.
    pub angle: Option<(TextRange, f64, f64)>,
    /// Where ` angle: …` goes when there is none (after the last of `at:`
    /// `size:` `anchor:` `round:`).
    pub insert_at: TextSize,
    /// The rotation's pivot: the rectangle's `at:` point.
    pub pivot: Vec2,
}

/// A point label of an entity statement that a move shifts (§13).
#[derive(Clone, Debug, PartialEq)]
pub enum PointLit {
    /// `(x, y)` with two literal lengths: each the digits' range (sign
    /// included, unit not), value in mm and mm per unit.
    Tuple {
        x: (TextRange, f64, f64),
        y: (TextRange, f64, f64),
    },
    /// No `at:`: the entity sits at the origin, and `at:` is inserted here.
    Missing { at: TextSize },
}

/// A plain literal length: the digits' range (sign included, unit not),
/// value in mm and mm per unit.
pub type NumLit = (TextRange, f64, f64);

/// How a `text` statement writes its own values, for editing it from the
/// viewport (design doc §5.8). Each is `Err` with the reason when it is
/// computed, so it is changed in code.
#[derive(Clone, Debug, PartialEq)]
pub struct TextLits {
    /// The string literal, quotes included, when it is one literal
    /// without interpolation.
    pub string: Result<TextRange, String>,
    /// The `font:` string literal, quotes included; `None`: not written.
    pub font: Result<Option<TextRange>, String>,
    /// `size:`, a plain literal length.
    pub size: Result<NumLit, String>,
    /// `at:`, two plain literal lengths; `None`: not written (the origin).
    pub at: Result<Option<(NumLit, NumLit)>, String>,
    /// Where a label that is not written goes (` font: …`, ` at: …`).
    pub insert_at: TextSize,
}

/// The size literals of an entity statement that typing a dimension
/// rewrites (design doc §6.1).
#[derive(Clone, Debug, PartialEq)]
pub enum SizeLit {
    /// `size: (w, h)`.
    Rect { w: NumLit, h: NumLit },
    /// `d:`, or `r:` when `radius` is set.
    Circle { n: NumLit, radius: bool },
}

impl Entity {
    pub fn tag(id: u32, part: &str) -> String {
        format!("{id}.{part}")
    }

    /// Every generator tag of this entity.
    pub fn tags(&self) -> Vec<String> {
        let mut t = self.closed.as_ref().map(Loop::tags).unwrap_or_default();
        t.extend(self.open.iter().map(|s| s.tag().to_string()));
        for g in &self.glyphs {
            for tag in g.tags() {
                if !t.contains(&tag) {
                    t.push(tag);
                }
            }
        }
        t
    }

    pub fn samples(&self) -> Vec<Vec2> {
        match &self.closed {
            Some(l) => l.samples(),
            None if !self.glyphs.is_empty() => self.glyphs.iter().flat_map(Loop::samples).collect(),
            None => {
                let mut out = Vec::new();
                for s in &self.open {
                    s.samples(&mut out);
                    out.push(s.end());
                }
                if let Props::Point { p } = self.props {
                    out.push(p);
                }
                out
            }
        }
    }

    pub fn bounds(&self) -> (Vec2, Vec2) {
        if let Props::Text { bounds, .. } | Props::Svg { bounds } = self.props {
            return bounds;
        }
        bounds_of(&self.samples())
    }

    /// A closed region: one loop, or text.
    pub fn is_region(&self) -> bool {
        self.closed.is_some() || !self.glyphs.is_empty()
    }

    /// Even-odd containment over the entity's loops.
    fn contains(&self, p: Vec2) -> bool {
        if let Some(a) = &self.area {
            return a.contains(p);
        }
        match &self.closed {
            Some(l) => point_in(&l.samples(), p),
            None => {
                self.glyphs
                    .iter()
                    .filter(|g| point_in(&g.samples(), p))
                    .count()
                    % 2
                    == 1
            }
        }
    }
}

pub fn bounds_of(pts: &[Vec2]) -> (Vec2, Vec2) {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for p in pts {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    (lo, hi)
}

/// `r.left`, `foot.top`: one edge of an entity, or a whole entity used as
/// a generator (`boss.side(c)`).
#[derive(Debug)]
pub struct EdgeRef {
    pub entity: Rc<Entity>,
    pub part: String,
}

impl EdgeRef {
    pub fn tags(&self) -> Vec<String> {
        vec![Entity::tag(self.entity.id, &self.part)]
    }

    /// The straight edge from start to end, in sketch coordinates (the
    /// frame of `.corners`), running the way the entity's loop runs. A
    /// rect side goes corner to corner and a polyline segment point to
    /// point, ignoring any `round:` (§6.3). `None` for anything else.
    pub fn line(&self) -> Option<(Vec2, Vec2)> {
        let idx = |prefix: &str| self.part.strip_prefix(prefix)?.parse::<usize>().ok();
        match &self.entity.props {
            Props::Rect { corners, .. } => {
                let k = match self.part.as_str() {
                    "bottom" => 0,
                    "right" => 1,
                    "top" => 2,
                    "left" => 3,
                    _ => return None,
                };
                Some((corners[k], corners[(k + 1) % 4]))
            }
            Props::Polygon { corners } => {
                let k = idx("edge")?;
                let n = corners.len();
                (k < n).then(|| (corners[k], corners[(k + 1) % n]))
            }
            Props::Polyline { points } => {
                let k = idx("segment")?;
                let n = points.len();
                let count = if self.entity.closed.is_some() {
                    n
                } else {
                    n - 1
                };
                (k < count).then(|| (points[k], points[(k + 1) % n]))
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionKind {
    Union,
    Difference,
    Intersection,
}

#[derive(Debug)]
pub enum RegionNode {
    Leaf(Rc<Entity>),
    Op(RegionKind, Rc<RegionNode>, Rc<RegionNode>),
    /// Loops classified by containment among themselves (§6.4): the
    /// result of `s.only(...)` and `s.region_near(p)`.
    Profile(Classified),
    /// The union of profiles each classified on its own: the shapes of an
    /// `svg` (§6.3).
    Layers(Vec<Classified>),
}

/// Pieces of a profile with their containment depth among each other.
#[derive(Debug, Clone)]
pub struct Classified {
    pieces: Vec<Piece>,
    depth: Vec<usize>,
}

impl Classified {
    fn new(pieces: Vec<Piece>) -> Classified {
        let depth = depths(&pieces);
        Classified { pieces, depth }
    }

    fn positive_samples(&self, out: &mut Vec<Vec2>) {
        for (i, pc) in self.pieces.iter().enumerate() {
            if self.depth[i].is_multiple_of(2) {
                out.extend(pc.samples());
            }
        }
    }

    /// Material where the deepest loop around `p` has even depth.
    fn contains(&self, p: Vec2) -> bool {
        (0..self.pieces.len())
            .filter(|&i| self.pieces[i].contains(p))
            .map(|i| self.depth[i])
            .max()
            .is_some_and(|d| d % 2 == 0)
    }

    /// Distance from `p` to the nearest boundary of these pieces.
    fn distance(&self, p: Vec2) -> f64 {
        self.pieces
            .iter()
            .map(|pc| polygon_distance(&pc.samples(), p))
            .fold(f64::INFINITY, f64::min)
    }
}

/// Distance from `p` to the edges of a closed polygon.
fn polygon_distance(poly: &[Vec2], p: Vec2) -> f64 {
    let n = poly.len();
    (0..n)
        .map(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % n]);
            let ab = sub2(b, a);
            let l2 = ab[0] * ab[0] + ab[1] * ab[1];
            let t = if l2 > 0.0 {
                (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / l2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            len2(sub2(p, add2(a, mul2(ab, t))))
        })
        .fold(f64::INFINITY, f64::min)
}

impl RegionNode {
    fn contains(&self, p: Vec2) -> bool {
        match self {
            RegionNode::Leaf(e) => e.contains(p),
            RegionNode::Op(k, a, b) => match k {
                RegionKind::Union => a.contains(p) || b.contains(p),
                RegionKind::Difference => a.contains(p) && !b.contains(p),
                RegionKind::Intersection => a.contains(p) && b.contains(p),
            },
            RegionNode::Profile(c) => c.contains(p),
            RegionNode::Layers(cs) => cs.iter().any(|c| c.contains(p)),
        }
    }

    fn positive_samples(&self, out: &mut Vec<Vec2>) {
        match self {
            RegionNode::Leaf(e) => out.extend(e.samples()),
            RegionNode::Op(RegionKind::Difference, a, _) => a.positive_samples(out),
            RegionNode::Op(_, a, b) => {
                a.positive_samples(out);
                b.positive_samples(out);
            }
            RegionNode::Profile(c) => c.positive_samples(out),
            RegionNode::Layers(cs) => cs.iter().for_each(|c| c.positive_samples(out)),
        }
    }
}

/// `s.only(a, b, …)` (§6.4): the profile of just these items, classified
/// by containment among themselves.
pub fn only(items: &[Item]) -> Result<RegionNode, String> {
    let pieces = pieces_of(items)?;
    if pieces.is_empty() {
        return Err("the profile has no closed region".into());
    }
    Ok(RegionNode::Profile(Classified::new(pieces)))
}

/// `s.region_near(p)` (§6.4): the material region of the profile that
/// contains `p`, or else the one whose boundary is nearest to it (ties go
/// to the first). A region is a group of overlapping material loops at
/// one depth, minus the hole loops directly inside them; islands in those
/// holes are regions of their own.
pub fn region_near(items: &[Item], p: Vec2) -> Result<RegionNode, String> {
    let pieces = pieces_of(items)?;
    let n = pieces.len();
    let depth = depths(&pieces);
    let samples: Vec<Vec<Vec2>> = pieces.iter().map(Piece::samples).collect();
    let areas: Vec<f64> = pieces.iter().map(Piece::area).collect();
    // overlapping material loops at the same depth form one region
    let mut group: Vec<usize> = (0..n).collect();
    fn root(g: &mut [usize], mut i: usize) -> usize {
        while g[i] != i {
            g[i] = g[g[i]];
            i = g[i];
        }
        i
    }
    for i in 0..n {
        for j in i + 1..n {
            if depth[i] == depth[j]
                && depth[i].is_multiple_of(2)
                && polygons_overlap(&samples[i], &samples[j])
            {
                let (a, b) = (root(&mut group, i), root(&mut group, j));
                group[a.max(b)] = a.min(b);
            }
        }
    }
    let inside = |i: usize, j: usize| {
        areas[j] > areas[i] + 1e-9 && samples[i].iter().all(|&q| pieces[j].contains(q))
    };
    let mut best: Option<(bool, f64, Classified)> = None;
    for r in 0..n {
        if depth[r] % 2 == 1 || root(&mut group, r) != r {
            continue;
        }
        let members: Vec<usize> = (0..n).filter(|&i| root(&mut group, i) == r).collect();
        let holes =
            (0..n).filter(|&h| depth[h] == depth[r] + 1 && members.iter().any(|&m| inside(h, m)));
        let region = Classified::new(
            members
                .iter()
                .copied()
                .chain(holes)
                .map(|i| pieces[i].clone())
                .collect(),
        );
        let hit = region.contains(p);
        let dist = if hit { 0.0 } else { region.distance(p) };
        let better = match &best {
            None => true,
            Some((bh, bd, _)) => (hit && !bh) || (hit == *bh && dist < *bd - 1e-12),
        };
        if better {
            best = Some((hit, dist, region));
        }
    }
    best.map(|(_, _, c)| RegionNode::Profile(c))
        .ok_or_else(|| "the profile has no closed region".into())
}

/// Whether two closed polygons share any area or boundary point.
fn polygons_overlap(a: &[Vec2], b: &[Vec2]) -> bool {
    let (ba, bb) = (bounds_of(a), bounds_of(b));
    if (0..2).any(|k| ba.1[k] < bb.0[k] - 1e-9 || bb.1[k] < ba.0[k] - 1e-9) {
        return false;
    }
    if a.iter().any(|&p| point_in(b, p)) || b.iter().any(|&p| point_in(a, p)) {
        return true;
    }
    let cross =
        |o: Vec2, p: Vec2, q: Vec2| (p[0] - o[0]) * (q[1] - o[1]) - (p[1] - o[1]) * (q[0] - o[0]);
    for i in 0..a.len() {
        let (p1, p2) = (a[i], a[(i + 1) % a.len()]);
        for j in 0..b.len() {
            let (q1, q2) = (b[j], b[(j + 1) % b.len()]);
            if cross(p1, p2, q1) * cross(p1, p2, q2) < 0.0
                && cross(q1, q2, p1) * cross(q1, q2, p2) < 0.0
            {
                return true;
            }
        }
    }
    false
}

/// The result of region arithmetic in a sketch.
#[derive(Debug)]
pub struct RegionVal {
    pub node: Rc<RegionNode>,
    pub frame: Frame,
    pub on_face: bool,
    pub consumed: Cell<bool>,
}

/// Something that contributes to a sketch's profile.
#[derive(Debug, Clone)]
pub enum Item {
    Entity(Rc<Entity>),
    Region(Rc<RegionVal>),
}

#[derive(Debug)]
pub struct SketchVal {
    pub name: Option<String>,
    pub frame: Frame,
    /// Drawn on a face (cuts there go one way; on a datum plane `through`
    /// goes both ways, §7.1).
    pub on_face: bool,
    pub items: Vec<Item>,
    pub names: Vec<(String, crate::value::Value)>,
}

impl SketchVal {
    /// Items that make up the profile: non-construction, not consumed.
    pub fn profile_items(&self) -> Vec<Item> {
        self.items
            .iter()
            .filter(|i| match i {
                Item::Entity(e) => !e.construction && !e.consumed.get(),
                Item::Region(r) => !r.consumed.get(),
            })
            .cloned()
            .collect()
    }
}

// ------------------------------------------------------------ entities --

pub struct Ids(pub u32);

impl Ids {
    pub fn fresh(&mut self) -> u32 {
        self.0 += 1;
        self.0
    }
}

fn entity(
    id: u32,
    kind: &'static str,
    frame: Frame,
    closed: Option<Loop>,
    open: Vec<PSeg>,
    props: Props,
) -> Entity {
    Entity {
        id,
        kind,
        frame,
        construction: false,
        consumed: Cell::new(false),
        on_face: Cell::new(false),
        closed,
        open,
        glyphs: Vec::new(),
        area: None,
        props,
        place: None,
        size: None,
        points: Vec::new(),
        rot: None,
        xform: None,
        text: None,
    }
}

/// A `text` entity from glyph contours already placed in sketch
/// coordinates. `props` is [`Props::Text`].
pub fn text(id: u32, frame: Frame, glyphs: Vec<Loop>, props: Props) -> Entity {
    let mut e = entity(id, "text", frame, None, vec![], props);
    e.glyphs = glyphs;
    e
}

/// An `svg` entity from shapes already placed in sketch coordinates: each
/// shape's contours are classified by containment among themselves, and
/// the shapes are unioned (§6.3).
pub fn svg(id: u32, frame: Frame, shapes: Vec<Vec<Loop>>, bounds: (Vec2, Vec2)) -> Entity {
    let mut e = entity(id, "svg", frame, None, vec![], Props::Svg { bounds });
    e.glyphs = shapes.iter().flatten().cloned().collect();
    let layers = shapes
        .into_iter()
        .map(|s| Classified::new(s.into_iter().map(Piece::Loop).collect()))
        .collect();
    e.area = Some(Rc::new(RegionNode::Layers(layers)));
    e
}

fn add2(a: Vec2, b: Vec2) -> Vec2 {
    [a[0] + b[0], a[1] + b[1]]
}
fn sub2(a: Vec2, b: Vec2) -> Vec2 {
    [a[0] - b[0], a[1] - b[1]]
}
fn mul2(a: Vec2, s: f64) -> Vec2 {
    [a[0] * s, a[1] * s]
}
fn len2(a: Vec2) -> f64 {
    (a[0] * a[0] + a[1] * a[1]).sqrt()
}

pub fn point(id: u32, frame: Frame, p: Vec2) -> Entity {
    entity(id, "point", frame, None, vec![], Props::Point { p })
}

pub fn line(id: u32, frame: Frame, a: Vec2, b: Vec2) -> Result<Entity, String> {
    if len2(sub2(b, a)) < 1e-9 {
        return Err("line has zero length".into());
    }
    let seg = PSeg::Line {
        a,
        b,
        tag: Entity::tag(id, "line"),
    };
    Ok(entity(
        id,
        "line",
        frame,
        None,
        vec![seg],
        Props::Line { a, b },
    ))
}

/// Arc from `a` to `b` through `m`.
pub fn arc3(id: u32, frame: Frame, a: Vec2, m: Vec2, b: Vec2) -> Result<Entity, String> {
    let (c, r) = circle3(a, m, b).ok_or("arc points are collinear")?;
    let seg = PSeg::Arc {
        a,
        m,
        b,
        tag: Entity::tag(id, "arc"),
    };
    Ok(entity(
        id,
        "arc",
        frame,
        None,
        vec![seg],
        Props::Arc { a, b, c, r },
    ))
}

/// Arc by centre, radius and start/end angles (counter-clockwise).
pub fn arc_center(
    id: u32,
    frame: Frame,
    c: Vec2,
    r: f64,
    start: f64,
    end: f64,
) -> Result<Entity, String> {
    if r <= 0.0 {
        return Err("arc radius must be positive".into());
    }
    let mut sweep = end - start;
    if sweep.abs() < 1e-12 {
        return Err("arc has zero sweep".into());
    }
    if sweep.abs() > TAU {
        sweep = sweep.signum() * TAU;
    }
    let at = |t: f64| [c[0] + r * t.cos(), c[1] + r * t.sin()];
    arc3(
        id,
        frame,
        at(start),
        at(start + sweep / 2.0),
        at(start + sweep),
    )
}

/// Arc from `a` to `b` with radius `r`; the centre is to the left of a→b
/// for positive `r` (the shorter arc, counter-clockwise).
pub fn arc_radius(id: u32, frame: Frame, a: Vec2, b: Vec2, r: f64) -> Result<Entity, String> {
    let d = sub2(b, a);
    let l = len2(d);
    if l < 1e-9 || r.abs() < l / 2.0 - 1e-9 {
        return Err(format!("no arc of radius {r} joins these points"));
    }
    let h = (r * r - l * l / 4.0).max(0.0).sqrt();
    let mid = mul2(add2(a, b), 0.5);
    let left = [-d[1] / l, d[0] / l];
    let c = add2(mid, mul2(left, h * r.signum()));
    // the arc's midpoint is on the far side of the chord from the centre
    let m = sub2(mid, mul2(left, (r.abs() - h) * r.signum()));
    let _ = c;
    arc3(id, frame, a, m, b)
}

pub fn circle(id: u32, frame: Frame, c: Vec2, r: f64) -> Result<Entity, String> {
    if r <= 0.0 {
        return Err("circle diameter must be positive".into());
    }
    let l = Loop::Circle {
        c,
        r,
        tag: Entity::tag(id, "circle"),
    };
    Ok(entity(
        id,
        "circle",
        frame,
        Some(l),
        vec![],
        Props::Circle { c, r },
    ))
}

/// `teardrop` (§6.3, 2026-10-14): a circle of radius `r` at `c` drawn out
/// to a point in direction `tip` (radians), its two sides tangent to the
/// circle at `angle` (radians) from the tip's axis, so a printer bridges
/// nothing at the top of a horizontal hole. `cap`, a distance from the
/// centre of at least `r`, cuts the point off flat.
pub fn teardrop(
    id: u32,
    frame: Frame,
    c: Vec2,
    r: f64,
    tip: f64,
    angle: f64,
    cap: Option<f64>,
) -> Result<Entity, String> {
    if r <= 0.0 {
        return Err("teardrop diameter must be positive".into());
    }
    if !(angle > 1e-6 && angle < std::f64::consts::FRAC_PI_2 - 1e-6) {
        return Err("teardrop angle: between 0 and 90deg".into());
    }
    let reach = r / angle.sin();
    let dir = |a: f64| [a.cos(), a.sin()];
    let at = |a: f64, d: f64| add2(c, mul2(dir(a), d));
    // the sides touch the circle where their normal points at the centre
    let side = std::f64::consts::FRAC_PI_2 - angle;
    let (t1, t2) = (at(tip + side, r), at(tip - side, r));
    let t = |p: &str| Entity::tag(id, p);
    let mut segs = vec![PSeg::Arc {
        a: t1,
        m: at(tip + std::f64::consts::PI, r),
        b: t2,
        tag: t("arc"),
    }];
    let point = at(tip, reach);
    match cap {
        Some(k) if k < r - 1e-9 => {
            return Err(format!(
                "teardrop cap: {} is inside the circle; it must be at least r ({})",
                crate::value::fmt_num(k),
                crate::value::fmt_num(r)
            ));
        }
        Some(k) if k < reach - 1e-9 => {
            // where the sides cross the cap line, `k` from the centre
            let along = |p: Vec2| {
                let d = sub2(p, c);
                d[0] * tip.cos() + d[1] * tip.sin()
            };
            let cut = |a: Vec2| {
                let s = (k - along(a)) / (reach - along(a));
                add2(a, mul2(sub2(point, a), s))
            };
            let (c2, c1) = (cut(t2), cut(t1));
            if len2(sub2(c2, t2)) > 1e-9 {
                segs.push(PSeg::Line {
                    a: t2,
                    b: c2,
                    tag: t("right"),
                });
            }
            segs.push(PSeg::Line {
                a: c2,
                b: c1,
                tag: t("cap"),
            });
            if len2(sub2(t1, c1)) > 1e-9 {
                segs.push(PSeg::Line {
                    a: c1,
                    b: t1,
                    tag: t("left"),
                });
            }
        }
        _ => {
            segs.push(PSeg::Line {
                a: t2,
                b: point,
                tag: t("right"),
            });
            segs.push(PSeg::Line {
                a: point,
                b: t1,
                tag: t("left"),
            });
        }
    }
    Ok(entity(
        id,
        "teardrop",
        frame,
        Some(Loop::Path(segs)),
        vec![],
        Props::Teardrop { c, r, tip },
    ))
}

/// `anchor` is the compass position of `at` within the rect, each in −1..1.
pub fn rect(
    id: u32,
    frame: Frame,
    at: Vec2,
    size: Vec2,
    anchor: Vec2,
    round: f64,
    angle: f64,
) -> Result<Entity, String> {
    let (w, h) = (size[0], size[1]);
    if w <= 0.0 || h <= 0.0 {
        return Err(format!("rect size must be positive, got ({w}, {h})"));
    }
    if round < 0.0 || round > w.min(h) / 2.0 + 1e-9 {
        return Err(format!(
            "rect round: {round} is larger than half the smaller side ({})",
            w.min(h) / 2.0
        ));
    }
    let local_center = [-anchor[0] * w / 2.0, -anchor[1] * h / 2.0];
    let place = |p: Vec2| add2(at, rot2(add2(local_center, p), angle));
    let (hw, hh) = (w / 2.0, h / 2.0);
    let corners = [
        place([-hw, -hh]),
        place([hw, -hh]),
        place([hw, hh]),
        place([-hw, hh]),
    ];
    let center = place([0.0, 0.0]);
    let t = |p: &str| Entity::tag(id, p);
    let segs = if round <= 1e-12 {
        vec![
            PSeg::Line {
                a: corners[0],
                b: corners[1],
                tag: t("bottom"),
            },
            PSeg::Line {
                a: corners[1],
                b: corners[2],
                tag: t("right"),
            },
            PSeg::Line {
                a: corners[2],
                b: corners[3],
                tag: t("top"),
            },
            PSeg::Line {
                a: corners[3],
                b: corners[0],
                tag: t("left"),
            },
        ]
    } else {
        let r = round;
        let k = r * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
        // (edge name, start, end) in local coords, then the corner arc after it
        let edges = [
            (
                "bottom",
                [-hw + r, -hh],
                [hw - r, -hh],
                "corner_br",
                [hw - k, -hh + k],
                [hw, -hh + r],
            ),
            (
                "right",
                [hw, -hh + r],
                [hw, hh - r],
                "corner_tr",
                [hw - k, hh - k],
                [hw - r, hh],
            ),
            (
                "top",
                [hw - r, hh],
                [-hw + r, hh],
                "corner_tl",
                [-hw + k, hh - k],
                [-hw, hh - r],
            ),
            (
                "left",
                [-hw, hh - r],
                [-hw, -hh + r],
                "corner_bl",
                [-hw + k, -hh + k],
                [-hw + r, -hh],
            ),
        ];
        let mut segs = Vec::new();
        for (name, a, b, cname, m, c_end) in edges {
            if len2(sub2(b, a)) > 1e-9 {
                segs.push(PSeg::Line {
                    a: place(a),
                    b: place(b),
                    tag: t(name),
                });
            }
            segs.push(PSeg::Arc {
                a: place(b),
                m: place(m),
                b: place(c_end),
                tag: t(cname),
            });
        }
        segs
    };
    Ok(entity(
        id,
        "rect",
        frame,
        Some(Loop::Path(segs)),
        vec![],
        Props::Rect {
            corners,
            center,
            w,
            h,
            angle,
        },
    ))
}

pub fn slot(id: u32, frame: Frame, a: Vec2, b: Vec2, w: f64) -> Result<Entity, String> {
    if w <= 0.0 {
        return Err("slot width must be positive".into());
    }
    let r = w / 2.0;
    let d = sub2(b, a);
    let l = len2(d);
    let props = Props::Slot { a, b, w };
    if l < 1e-9 {
        let mut e = circle(id, frame, a, r)?;
        e.kind = "slot";
        e.props = props;
        return Ok(e);
    }
    let dir = mul2(d, 1.0 / l);
    let left = [-dir[1], dir[0]];
    let t = |p: &str| Entity::tag(id, p);
    let p = |base: Vec2, s: f64, v: Vec2| add2(base, mul2(v, s));
    let segs = vec![
        PSeg::Line {
            a: p(a, -r, left),
            b: p(b, -r, left),
            tag: t("right"),
        },
        PSeg::Arc {
            a: p(b, -r, left),
            m: p(b, r, dir),
            b: p(b, r, left),
            tag: t("end"),
        },
        PSeg::Line {
            a: p(b, r, left),
            b: p(a, r, left),
            tag: t("left"),
        },
        PSeg::Arc {
            a: p(a, r, left),
            m: p(a, -r, dir),
            b: p(a, -r, left),
            tag: t("start"),
        },
    ];
    Ok(entity(
        id,
        "slot",
        frame,
        Some(Loop::Path(segs)),
        vec![],
        props,
    ))
}

pub fn polygon(
    id: u32,
    frame: Frame,
    sides: usize,
    at: Vec2,
    d: f64,
    flats: bool,
    angle: f64,
) -> Result<Entity, String> {
    if sides < 3 {
        return Err(format!("a polygon needs at least 3 sides, got {sides}"));
    }
    if d <= 0.0 {
        return Err("polygon size must be positive".into());
    }
    let n = sides as f64;
    let r = if flats {
        d / 2.0 / (PI / n).cos()
    } else {
        d / 2.0
    };
    let corners: Vec<Vec2> = (0..sides)
        .map(|k| {
            let t = angle + TAU * k as f64 / n;
            [at[0] + r * t.cos(), at[1] + r * t.sin()]
        })
        .collect();
    let segs = (0..sides)
        .map(|k| PSeg::Line {
            a: corners[k],
            b: corners[(k + 1) % sides],
            tag: Entity::tag(id, &format!("edge{k}")),
        })
        .collect();
    Ok(entity(
        id,
        "polygon",
        frame,
        Some(Loop::Path(segs)),
        vec![],
        Props::Polygon { corners },
    ))
}

/// A polyline through `points`. With `round > 0`, every corner (every
/// point of a closed polyline, the interior points of an open one) is
/// filleted with that radius (§6.3).
pub fn polyline(
    id: u32,
    frame: Frame,
    points: Vec<Vec2>,
    closed: bool,
    round: f64,
) -> Result<Entity, String> {
    if points.len() < 2 || (closed && points.len() < 3) {
        return Err("polyline needs at least 2 points (3 when closed)".into());
    }
    let n = points.len();
    let count = if closed { n } else { n - 1 };
    for k in 0..count {
        if len2(sub2(points[(k + 1) % n], points[k])) < 1e-9 {
            return Err(format!("polyline segment {k} has zero length"));
        }
    }
    let segs = if round > 1e-12 {
        round_polyline(id, &points, closed, round)?
    } else {
        (0..count)
            .map(|k| PSeg::Line {
                a: points[k],
                b: points[(k + 1) % n],
                tag: Entity::tag(id, &format!("segment{k}")),
            })
            .collect()
    };
    let props = Props::Polyline { points };
    Ok(if closed {
        entity(id, "polyline", frame, Some(Loop::Path(segs)), vec![], props)
    } else {
        entity(id, "polyline", frame, None, segs, props)
    })
}

/// `offset <subject> by: d` (§6.3): the subject's closed outline moved
/// outward by `d` (inward when negative). See [`crate::offset`].
pub fn offset(id: u32, frame: Frame, subject: &Entity, d: f64) -> Result<Entity, String> {
    let Some(l) = &subject.closed else {
        return Err(if subject.glyphs.is_empty() {
            let a = if subject.kind.starts_with(['a', 'e', 'i', 'o', 'u']) {
                "an"
            } else {
                "a"
            };
            format!(
                "`offset` needs a closed entity (circle, rect, slot, polygon, closed polyline), but {a} {} is open",
                subject.kind
            )
        } else {
            format!("unsupported: `offset` of {}", subject.kind)
        });
    };
    let l = crate::offset::offset_loop(l, d, id)?;
    Ok(entity(id, "offset", frame, Some(l), vec![], Props::Offset))
}

/// `polyline round: r`: each segment trimmed back from its corners by the
/// fillet's tangent length, with an arc `corner{k}` at point k. An error
/// names the segment too short for its two fillets.
fn round_polyline(id: u32, pts: &[Vec2], closed: bool, r: f64) -> Result<Vec<PSeg>, String> {
    let n = pts.len();
    let count = if closed { n } else { n - 1 };
    let unit = |a: Vec2, b: Vec2| mul2(sub2(b, a), 1.0 / len2(sub2(b, a)));
    let prev = |k: usize| pts[(k + n - 1) % n];
    let next = |k: usize| pts[(k + 1) % n];
    // per point: (tangent length per unit radius, signed turning angle);
    // none at the ends of an open polyline or where it runs straight on
    let mut corner: Vec<Option<(f64, f64)>> = vec![None; n];
    for (k, c) in corner.iter_mut().enumerate() {
        if !closed && (k == 0 || k == n - 1) {
            continue;
        }
        let (u1, u2) = (unit(prev(k), pts[k]), unit(pts[k], next(k)));
        let turn = (u1[0] * u2[1] - u1[1] * u2[0]).atan2(u1[0] * u2[0] + u1[1] * u2[1]);
        if turn.abs() < 1e-9 {
            continue;
        }
        if PI - turn.abs() < 1e-6 {
            return Err(format!(
                "polyline round: the polyline doubles back at point {k}, which cannot be rounded"
            ));
        }
        *c = Some(((turn.abs() / 2.0).tan(), turn));
    }
    // every segment must hold the tangent lengths of both its corners
    let fmt = crate::value::fmt_num;
    for k in 0..count {
        let j = (k + 1) % n;
        let need = corner[k].map_or(0.0, |c| c.0) + corner[j].map_or(0.0, |c| c.0);
        let len = len2(sub2(pts[j], pts[k]));
        if need * r > len * (1.0 + 1e-9) {
            return Err(format!(
                "polyline round: {}mm is too large: segment {k} ({}mm long) fits at most {}mm",
                fmt(r),
                fmt((len * 1e4).round() / 1e4),
                fmt((len / need * 1e4).floor() / 1e4),
            ));
        }
    }
    let trim = |k: usize| corner[k].map_or(0.0, |c| c.0 * r);
    // where the fillet at point k starts and ends
    let before = |k: usize| add2(pts[k], mul2(unit(pts[k], prev(k)), trim(k)));
    let after = |k: usize| add2(pts[k], mul2(unit(pts[k], next(k)), trim(k)));
    let arc_at = |k: usize| -> Option<PSeg> {
        let (_, turn) = corner[k]?;
        let a = before(k);
        let u1 = unit(prev(k), pts[k]);
        let c = add2(a, mul2([-u1[1], u1[0]], r * turn.signum()));
        Some(PSeg::Arc {
            a,
            m: add2(c, mul2(unit(c, pts[k]), r)),
            b: after(k),
            tag: Entity::tag(id, &format!("corner{k}")),
        })
    };
    let mut segs = Vec::new();
    for k in 0..count {
        let j = (k + 1) % n;
        let (a, b) = (after(k), before(j));
        // a segment used up by its two fillets leaves no line
        if len2(sub2(b, a)) > 1e-9 {
            segs.push(PSeg::Line {
                a,
                b,
                tag: Entity::tag(id, &format!("segment{k}")),
            });
        }
        segs.extend(arc_at(j));
    }
    // share the joints exactly
    let m = segs.len();
    let joints = if closed { m } else { m - 1 };
    for i in 0..joints {
        let e = segs[i].end();
        match &mut segs[(i + 1) % m] {
            PSeg::Line { a, .. } | PSeg::Arc { a, .. } | PSeg::Bezier { a, .. } => *a = e,
        }
    }
    Ok(segs)
}

// ------------------------------------------------------------- profile --

/// Chains open segments (lines, arcs, open polylines) into closed loops.
fn chain(mut segs: Vec<PSeg>) -> Result<Vec<Loop>, String> {
    let close = |a: Vec2, b: Vec2| len2(sub2(a, b)) < 1e-6;
    let mut loops = Vec::new();
    while !segs.is_empty() {
        let first = segs.remove(0);
        let start = first.start();
        let mut path = vec![first];
        loop {
            let end = path.last().expect("non-empty").end();
            if close(end, start) {
                break;
            }
            let Some(i) = segs
                .iter()
                .position(|s| close(s.start(), end) || close(s.end(), end))
            else {
                return Err(format!(
                    "open outline: the chain of lines ends at ({:.3}, {:.3}) without closing",
                    end[0], end[1]
                ));
            };
            let s = segs.remove(i);
            path.push(if close(s.start(), end) {
                s
            } else {
                s.reversed()
            });
        }
        // snap the joints exactly, so the kernel sees shared vertices
        let n = path.len();
        for i in 0..n {
            let e = path[i].end();
            match &mut path[(i + 1) % n] {
                PSeg::Line { a, .. } | PSeg::Arc { a, .. } | PSeg::Bezier { a, .. } => *a = e,
            }
        }
        loops.push(Loop::Path(path));
    }
    Ok(loops)
}

#[derive(Debug, Clone)]
enum Piece {
    Loop(Loop),
    Region(Rc<RegionNode>),
}

impl Piece {
    fn samples(&self) -> Vec<Vec2> {
        match self {
            Piece::Loop(l) => l.samples(),
            Piece::Region(r) => {
                let mut out = Vec::new();
                r.positive_samples(&mut out);
                out
            }
        }
    }
    fn contains(&self, p: Vec2) -> bool {
        match self {
            Piece::Loop(l) => point_in(&l.samples(), p),
            Piece::Region(r) => r.contains(p),
        }
    }
    fn area(&self) -> f64 {
        signed_area(&self.samples()).abs()
    }
}

fn emit(
    node: &RegionNode,
    loops: &mut Vec<RegionLoop>,
    prog: &mut Vec<RegionOp>,
) -> Result<(), String> {
    match node {
        RegionNode::Leaf(e) if e.area.is_some() => {
            emit(e.area.as_ref().expect("area"), loops, prog)?;
        }
        RegionNode::Leaf(e) if e.closed.is_none() && !e.glyphs.is_empty() => {
            // text: its own contours, classified by containment, as one operand
            let pieces = e.glyphs.iter().cloned().map(Piece::Loop).collect();
            let sub = classify(pieces)?;
            let base = loops.len() as u32;
            loops.extend(sub.loops);
            prog.extend(sub.program.into_iter().map(|op| match op {
                RegionOp::Loop(i) => RegionOp::Loop(i + base),
                op => op,
            }));
        }
        RegionNode::Leaf(e) => {
            let l = e
                .closed
                .as_ref()
                .ok_or_else(|| format!("a {} is not a closed region", e.kind))?;
            loops.push(l.to_kernel());
            prog.push(RegionOp::Loop(loops.len() as u32 - 1));
        }
        RegionNode::Profile(c) => {
            // classified on its own, then used as one operand
            let sub = classify(c.pieces.clone())?;
            let base = loops.len() as u32;
            loops.extend(sub.loops);
            prog.extend(sub.program.into_iter().map(|op| match op {
                RegionOp::Loop(i) => RegionOp::Loop(i + base),
                op => op,
            }));
        }
        RegionNode::Layers(cs) => {
            // each classified on its own; shapes apart from every earlier
            // one need no boolean
            let mut boxes: Vec<(Vec2, Vec2)> = Vec::new();
            for c in cs {
                let mut pts = Vec::new();
                c.positive_samples(&mut pts);
                let b = bounds_of(&pts);
                let apart = boxes
                    .iter()
                    .all(|q| (0..2).any(|k| b.1[k] < q.0[k] - 1e-9 || q.1[k] < b.0[k] - 1e-9));
                emit(&RegionNode::Profile(c.clone()), loops, prog)?;
                if !boxes.is_empty() {
                    prog.push(if apart {
                        RegionOp::Disjoint
                    } else {
                        RegionOp::Union
                    });
                }
                boxes.push(b);
            }
        }
        RegionNode::Op(k, a, b) => {
            emit(a, loops, prog)?;
            emit(b, loops, prog)?;
            prog.push(match k {
                RegionKind::Union => RegionOp::Union,
                RegionKind::Difference => RegionOp::Difference,
                RegionKind::Intersection => RegionOp::Intersection,
            });
        }
    }
    Ok(())
}

/// Builds the kernel region for a set of profile items (§6.4): loops at
/// even containment depth are material, odd depth are holes, same-depth
/// overlaps are unioned.
pub fn assemble(items: &[Item]) -> Result<Region, String> {
    classify(pieces_of(items)?)
}

/// The loops of profile items; open lines and arcs are chained into loops.
fn pieces_of(items: &[Item]) -> Result<Vec<Piece>, String> {
    let mut pieces = Vec::new();
    let mut open = Vec::new();
    for it in items {
        match it {
            Item::Entity(e) => {
                if let Some(a) = &e.area {
                    pieces.push(Piece::Region(a.clone()));
                } else if let Some(l) = &e.closed {
                    pieces.push(Piece::Loop(l.clone()));
                } else if !e.glyphs.is_empty() {
                    pieces.extend(e.glyphs.iter().cloned().map(Piece::Loop));
                } else {
                    open.extend(e.open.iter().cloned());
                }
            }
            Item::Region(r) => pieces.push(Piece::Region(r.node.clone())),
        }
    }
    for l in chain(open)? {
        pieces.push(Piece::Loop(l));
    }
    Ok(pieces)
}

/// A piece's depth: the number of larger pieces that contain it (§6.4).
fn depths(pieces: &[Piece]) -> Vec<usize> {
    let samples: Vec<Vec<Vec2>> = pieces.iter().map(Piece::samples).collect();
    let areas: Vec<f64> = pieces.iter().map(Piece::area).collect();
    (0..pieces.len())
        .map(|i| {
            (0..pieces.len())
                .filter(|&j| {
                    j != i
                        && areas[j] > areas[i] + 1e-9
                        && samples[i].iter().all(|&p| pieces[j].contains(p))
                })
                .count()
        })
        .collect()
}

/// Even-depth pieces are material, odd-depth are holes (§6.4).
fn classify(pieces: Vec<Piece>) -> Result<Region, String> {
    if pieces.is_empty() {
        return Err("the profile has no closed region".into());
    }
    let samples: Vec<Vec<Vec2>> = pieces.iter().map(Piece::samples).collect();
    let depth = depths(&pieces);
    let mut region = Region::default();
    let max_depth = depth.iter().copied().max().unwrap_or(0);
    let mut have_acc = false;
    let boxes: Vec<(Vec2, Vec2)> = samples.iter().map(|s| bounds_of(s)).collect();
    let apart = |a: usize, b: usize| {
        let (p, q) = (boxes[a], boxes[b]);
        (0..2).any(|k| p.1[k] < q.0[k] - 1e-9 || q.1[k] < p.0[k] - 1e-9)
    };
    for d in 0..=max_depth {
        let mut level = false;
        let mut seen: Vec<usize> = Vec::new();
        for (i, p) in pieces.iter().enumerate().filter(|(i, _)| depth[*i] == d) {
            // pieces whose bounds are apart from every earlier one at this
            // depth need no boolean (a big speed-up for patterns)
            let disjoint = seen.iter().all(|&j| apart(i, j));
            seen.push(i);
            match p {
                Piece::Loop(l) => {
                    region.loops.push(l.to_kernel());
                    region
                        .program
                        .push(RegionOp::Loop(region.loops.len() as u32 - 1));
                }
                Piece::Region(n) => emit(n, &mut region.loops, &mut region.program)?,
            }
            if level {
                region.program.push(if disjoint {
                    RegionOp::Disjoint
                } else {
                    RegionOp::Union
                });
            }
            level = true;
        }
        if level && have_acc {
            region.program.push(if d % 2 == 1 {
                RegionOp::Difference
            } else {
                RegionOp::Union
            });
        }
        have_acc |= level;
    }
    Ok(region)
}

// ------------------------------------------------------------ outlines --

/// One material region of a profile as polygons in sketch coordinates:
/// the outer boundary counter-clockwise, holes clockwise, no repeated
/// closing point.
#[derive(Clone, Debug, PartialEq)]
pub struct Outline {
    pub outer: Vec<Vec2>,
    pub holes: Vec<Vec<Vec2>>,
}

/// Outline sampling: chordal deflection (mm) and angle per sample.
pub const OUTLINE_LINEAR_MM: f64 = 0.1;
pub const OUTLINE_ANGULAR_RAD: f64 = 10.0 * PI / 180.0;

/// The material regions of `region` on `frame` as polygons (for the GUI to
/// shade and pick, §13). The kernel builds the region exactly as `extrude`
/// does (a 1 mm slab), and the slab's `start` faces are read back, so
/// containment and region arithmetic are the real ones. Deterministic.
pub fn outlines(
    k: &mut dyn makeshift_kernel::Kernel,
    frame: &Frame,
    region: &Region,
) -> Result<Vec<Outline>, String> {
    let r = k
        .extrude_region(&frame.plane(), region, 1.0, 0.0)
        .map_err(|e| e.message)?;
    let shape = r.shape;
    let out = (|| {
        let polys = k
            .edge_polylines(shape, OUTLINE_LINEAR_MM, OUTLINE_ANGULAR_RAD)
            .map_err(|e| e.message)?;
        let mut out = Vec::new();
        for &f in r.named("start").unwrap_or(&[]) {
            let edges = k.face_edges(shape, f).map_err(|e| e.message)?;
            let pieces: Vec<Vec<Vec2>> = edges
                .iter()
                .map(|&e| {
                    polys[e as usize]
                        .iter()
                        .map(|&p| frame.project(p))
                        .collect::<Vec<Vec2>>()
                })
                .filter(|p| p.len() >= 2)
                .collect();
            let mut loops = chain_polylines(pieces)?;
            if loops.is_empty() {
                continue;
            }
            // the largest loop is the outer boundary, the rest are holes
            let outer_i = (0..loops.len())
                .max_by(|&a, &b| {
                    signed_area(&loops[a])
                        .abs()
                        .total_cmp(&signed_area(&loops[b]).abs())
                })
                .expect("non-empty");
            let mut outer = loops.remove(outer_i);
            if signed_area(&outer) < 0.0 {
                outer.reverse();
            }
            for h in &mut loops {
                if signed_area(h) > 0.0 {
                    h.reverse();
                }
            }
            out.push(Outline {
                outer,
                holes: loops,
            });
        }
        Ok(out)
    })();
    k.release(shape);
    out
}

/// Joins edge polylines that share end points into closed loops (without
/// the repeated closing point).
fn chain_polylines(mut pieces: Vec<Vec<Vec2>>) -> Result<Vec<Vec<Vec2>>, String> {
    const TOL: f64 = 1e-4;
    let close = |a: Vec2, b: Vec2| len2(sub2(a, b)) < TOL;
    let mut loops = Vec::new();
    while !pieces.is_empty() {
        let mut path = pieces.remove(0);
        let start = path[0];
        while !close(*path.last().expect("non-empty"), start) {
            let end = *path.last().expect("non-empty");
            let Some(i) = pieces
                .iter()
                .position(|p| close(p[0], end) || close(p[p.len() - 1], end))
            else {
                return Err("a profile boundary does not close".into());
            };
            let mut p = pieces.remove(i);
            if !close(p[0], end) {
                p.reverse();
            }
            path.extend_from_slice(&p[1..]);
        }
        path.pop();
        if path.len() >= 3 {
            loops.push(path);
        }
    }
    Ok(loops)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f() -> Frame {
        Frame::XY
    }

    #[test]
    fn nested_loops_become_holes() {
        let outer = Rc::new(rect(1, f(), [0.0, 0.0], [20.0, 10.0], [0.0, 0.0], 0.0, 0.0).unwrap());
        let hole = Rc::new(circle(2, f(), [0.0, 0.0], 2.0).unwrap());
        let island = Rc::new(circle(3, f(), [0.0, 0.0], 1.0).unwrap());
        let r = assemble(&[
            Item::Entity(outer),
            Item::Entity(hole),
            Item::Entity(island),
        ])
        .unwrap();
        assert_eq!(
            r.program,
            vec![
                RegionOp::Loop(0),
                RegionOp::Loop(1),
                RegionOp::Difference,
                RegionOp::Loop(2),
                RegionOp::Union
            ]
        );
    }

    #[test]
    fn overlapping_rects_union() {
        let a = Rc::new(rect(1, f(), [0.0, 0.0], [40.0, 4.0], [-1.0, -1.0], 0.0, 0.0).unwrap());
        let b = Rc::new(rect(2, f(), [0.0, 0.0], [4.0, 40.0], [-1.0, -1.0], 0.0, 0.0).unwrap());
        let r = assemble(&[Item::Entity(a), Item::Entity(b)]).unwrap();
        assert_eq!(
            r.program,
            vec![RegionOp::Loop(0), RegionOp::Loop(1), RegionOp::Union]
        );
    }

    #[test]
    fn rounded_rect_is_closed_and_ccw() {
        let e = rect(1, f(), [0.0, 0.0], [10.0, 6.0], [0.0, 0.0], 1.0, 0.0).unwrap();
        let Some(Loop::Path(segs)) = &e.closed else {
            panic!()
        };
        assert_eq!(segs.len(), 8);
        for i in 0..segs.len() {
            let (a, b) = (segs[i].end(), segs[(i + 1) % segs.len()].start());
            assert!(len2(sub2(a, b)) < 1e-12);
        }
        assert!(signed_area(&e.closed.as_ref().unwrap().samples()) > 0.0);
    }

    #[test]
    fn lines_chain_into_a_loop() {
        let l1 = Rc::new(line(1, f(), [0.0, 0.0], [10.0, 0.0]).unwrap());
        let l2 = Rc::new(line(2, f(), [10.0, 0.0], [0.0, 5.0]).unwrap());
        let l3 = Rc::new(line(3, f(), [0.0, 0.0], [0.0, 5.0]).unwrap());
        let r = assemble(&[Item::Entity(l1), Item::Entity(l2), Item::Entity(l3)]).unwrap();
        assert_eq!(r.loops.len(), 1);
    }
}
