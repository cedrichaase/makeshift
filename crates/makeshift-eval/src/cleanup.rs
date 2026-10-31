//! Cleanup detectors for reverse-engineered text (concept
//! `docs/design/reverse-engineering.md` §3.14, T17): `makeshift intents
//! --reference`.
//!
//! A draft written from a reference (`propose`, `section --sketch`, or by
//! hand from `inspect`) is all literals. These detectors propose the
//! rewrites that turn it into a parametric model, each as raw edits of the
//! source; the caller verifies them (the CLI against the file's
//! `reference` statements, the class "within-reference" of ADR 0003's
//! scheme):
//!
//! | kind | rewrite | geometry |
//! |---|---|---|
//! | `repeated-literal` | a value used in two or more places → a `param` with a `##` line naming them | identical |
//! | `feature-size` | a round value used once as a feature's size (`extrude by:`, `cylinder d:`, a radius as a diameter, …) → a `param` | identical |
//! | `derived` | a literal equal (within 1e-3) to a param, half or twice one, or the sum or difference of two → that expression | identical within 1e-6, else within the reference |
//! | `round-within-tol` | an unround value (not a multiple of 0.05 mm or 0.5°) → the nearest 0.05 mm step | within the reference |
//! | `measured` | an unround value kept → a `param` with `## … Measured from the reference.` | identical |
//! | `rect`, `circle` | a closed run of `line`s and `arc`s of a sketch that is an axis-aligned (rounded) rectangle, or arcs of one circle → `rect at: size: round:` / `circle at: d:` | within the reference (the faces may split differently) |
//! | `symmetric` | a body whose leading extrudes come in pairs mirrored about their sketch plane (or are symmetric about it) → the first of each pair and `mirror plane:` | within the reference |
//!
//! Only literals of sketches and body statements are rewritten (never a
//! `reference`, `export`, `make` or `def`), all occurrences of a value at
//! once, so outlines stay closed. Rewrites only write source the language
//! already has (ADR 0003).

use std::collections::{BTreeMap, BTreeSet};

use makeshift_syntax::ast::{self, AstNode};
use makeshift_syntax::params::{params_of, split_number, unit};
use makeshift_syntax::{SyntaxKind, SyntaxNode, TextRange, TextSize};

use crate::Outcome;
use crate::intent::{Class, Edit, Intent, apply_edits, dedent, line_hunks};

/// The step a value is round to, in mm.
pub const ROUND_MM: f64 = 0.05;
/// The step an angle is round to, in degrees.
pub const ROUND_DEG: f64 = 0.5;
/// Values within this are the same (mm or degrees).
const SAME: f64 = 1e-9;
/// A literal is derived from params when it is this close to the
/// expression (mm or degrees).
pub const DERIVED_TOL: f64 = 1e-3;

/// An unverified cleanup rewrite.
#[derive(Clone, Debug)]
pub struct Candidate {
    pub kind: &'static str,
    pub score: f64,
    pub title: String,
    pub detail: String,
    /// Raw edits, sorted and non-overlapping.
    pub edits: Vec<Edit>,
    /// The source it is about; the first is the id's line.
    pub covers: Vec<TextRange>,
    pub group: Option<String>,
    /// The rewrite must keep the geometry identical (a refactor); otherwise
    /// it may change it within the reference's tolerance.
    pub exact_only: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Dim {
    Length,
    Angle,
}

/// One numeric literal the detectors may rewrite.
#[derive(Clone, Debug)]
struct Lit {
    /// The NUMBER token (no sign).
    range: TextRange,
    /// In mm or degrees.
    value: f64,
    dim: Dim,
    /// The unit as written (`""` for a bare sketch number).
    suffix: String,
    /// The place (a sketch, or a statement of a body) it is in, as an
    /// index, and its description.
    place: usize,
    /// The label it is the value of (directly or in a tuple), if any.
    label: Option<String>,
    /// The command it belongs to.
    head: Option<String>,
    /// The literal's node is the label's value itself (not in a tuple or
    /// an expression).
    direct: bool,
    /// Its parent node kind, for parenthesising an expression.
    parent: Option<SyntaxKind>,
}

/// A top-level param with a number value.
#[derive(Clone, Debug)]
struct Param {
    name: String,
    value: f64,
    dim: Dim,
    /// The value's NUMBER token and its unit.
    lit: TextRange,
    suffix: String,
    stmt: TextRange,
    doc: Option<String>,
}

/// Labels whose bare numbers are counts, not lengths.
const COUNT_LABELS: &[&str] = &["sides", "n", "count", "copies", "rows", "cols", "grid"];
/// Commands whose literals are never rewritten.
const SKIP_HEADS: &[&str] = &["reference", "make", "export", "require", "bear", "load"];

struct Ctx<'a> {
    src: &'a str,
    root: SyntaxNode,
    lits: Vec<Lit>,
    places: Vec<String>,
    params: Vec<Param>,
    taken: BTreeSet<String>,
    /// Where a new param goes, and whether it needs a blank line after it.
    param_at: (TextSize, bool),
    /// The file has a `reference` statement.
    has_reference: bool,
}

/// The cleanup candidates of `src` (evaluated as `o`), in a deterministic
/// order (best first, ties in source order). At most `cap`.
pub fn candidates(src: &str, o: &Outcome, cap: usize) -> Vec<Candidate> {
    let parse = makeshift_syntax::parse(src);
    if !parse.errors().is_empty() {
        return Vec::new();
    }
    let ctx = Ctx::new(src, parse.syntax(), !o.references.is_empty());
    let mut out = Vec::new();
    out.extend(outlines(&ctx, o));
    out.extend(values(&ctx));
    out.extend(symmetric(&ctx));
    out.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then(a.covers[0].start().cmp(&b.covers[0].start()))
            .then(a.kind.cmp(b.kind))
            .then(a.title.cmp(&b.title))
    });
    out.truncate(cap);
    out
}

/// A candidate applied and formatted, or `None` if the result doesn't
/// format (it would not parse).
pub fn prepare(src: &str, c: &Candidate) -> Option<String> {
    let raw = apply_edits(src, &c.edits);
    makeshift_fmt::format(&raw).ok()
}

/// The verified intent of a candidate whose formatted text is `text`.
pub fn finish(src: &str, text: &str, c: &Candidate, class: Class) -> Intent {
    let edits = line_hunks(src, text);
    let main = c.covers[0];
    let code = edits
        .iter()
        .find(|e| e.range.start() <= main.end() && main.start() <= e.range.end())
        .or_else(|| edits.iter().max_by_key(|e| e.insert.len()))
        .map(|e| dedent(&e.insert))
        .unwrap_or_default();
    let line = src[..usize::from(main.start())].matches('\n').count() + 1;
    Intent {
        id: format!("{}@{line}", c.kind),
        kind: c.kind,
        class,
        score: (c.score * 100.0).round() / 100.0,
        title: c.title.clone(),
        detail: c.detail.clone(),
        code,
        edits,
        covers: c.covers.clone(),
        group: c.group.clone(),
        moved: None,
        volume_change: None,
    }
}

impl<'a> Ctx<'a> {
    fn new(src: &'a str, root: SyntaxNode, has_reference: bool) -> Self {
        let file = ast::SourceFile::cast(root.clone());
        // top-level params with a number value
        let mut params = Vec::new();
        for p in params_of(src) {
            let Some(n) = &p.value.num else { continue };
            let dim = match n.dim {
                "length" => Dim::Length,
                "angle" => Dim::Angle,
                _ => continue,
            };
            // the NUMBER token: NumLit's range includes a sign
            let text = &src[usize::from(n.range.start())..usize::from(n.range.end())];
            let lit = if text.starts_with('-') {
                continue;
            } else {
                TextRange::at(
                    n.range.start(),
                    TextSize::from((text.len() + n.unit.len()) as u32),
                )
            };
            params.push(Param {
                name: p.name.clone(),
                value: n.value * n.base,
                dim,
                lit,
                suffix: n.unit.clone(),
                stmt: p.stmt,
                doc: p.doc.clone(),
            });
        }
        // where new params go: after the last top-level param, else before
        // the first statement after the header
        let mut last_param = None;
        let mut first_stmt = None;
        if let Some(f) = &file {
            for s in f.syntax().children() {
                match s.kind() {
                    SyntaxKind::PARAM_STMT => last_param = Some(s.text_range()),
                    SyntaxKind::HEADER_STMT => {}
                    _ if first_stmt.is_none() => first_stmt = Some(stmt_start(src, &s)),
                    _ => {}
                }
            }
        }
        let param_at = match (last_param, first_stmt) {
            (Some(r), _) => (line_end(src, r.end()), false),
            (None, Some(at)) => (at, true),
            (None, None) => (TextSize::from(src.len() as u32), false),
        };
        let taken = src
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect();
        let mut ctx = Ctx {
            src,
            root,
            lits: Vec::new(),
            places: Vec::new(),
            params,
            taken,
            param_at,
            has_reference,
        };
        ctx.collect();
        ctx
    }

    fn collect(&mut self) {
        let mut place_of: BTreeMap<TextSize, usize> = BTreeMap::new();
        let nodes: Vec<SyntaxNode> = self
            .root
            .descendants()
            .filter(|n| n.kind() == SyntaxKind::LITERAL)
            .collect();
        for lit in nodes {
            let Some(tok) = lit.first_token() else {
                continue;
            };
            if tok.kind() != SyntaxKind::NUMBER {
                continue;
            }
            let mut sketch = None;
            let mut body_stmt = None;
            let mut skip = false;
            let mut label = None;
            let mut head = None;
            let mut prev: SyntaxNode = lit.clone();
            for a in lit.ancestors().skip(1) {
                match a.kind() {
                    SyntaxKind::DEF_STMT
                    | SyntaxKind::HEADER_STMT
                    | SyntaxKind::EXPORT_STMT
                    | SyntaxKind::PARAM_STMT
                    | SyntaxKind::CONSTRAIN_STMT
                    | SyntaxKind::ASSERT_STMT => skip = true,
                    SyntaxKind::LABEL if label.is_none() => {
                        label = ast::Label::cast(a.clone())
                            .and_then(|l| l.name())
                            .map(|n| n.text().to_string());
                    }
                    SyntaxKind::COMMAND if head.is_none() => {
                        head = ast::Command::cast(a.clone())
                            .and_then(|c| c.head())
                            .map(|h| h.text().to_string());
                    }
                    SyntaxKind::SKETCH_STMT if sketch.is_none() => sketch = Some(a.clone()),
                    SyntaxKind::BLOCK => {
                        if a.parent()
                            .is_some_and(|p| p.kind() == SyntaxKind::BODY_STMT)
                            && body_stmt.is_none()
                            && sketch.is_none()
                        {
                            body_stmt = Some((prev.clone(), a.parent()));
                        }
                    }
                    _ => {}
                }
                prev = a;
            }
            if skip || head.as_deref().is_some_and(|h| SKIP_HEADS.contains(&h)) {
                continue;
            }
            let (key, desc) = if let Some(s) = &sketch {
                let name = ast::Sketch::cast(s.clone())
                    .and_then(|s| s.name())
                    .map(|n| n.text().to_string())
                    .unwrap_or_default();
                (s.text_range().start(), format!("sketch `{name}`"))
            } else if let Some((stmt, body)) = &body_stmt {
                let bname = body
                    .as_ref()
                    .and_then(|b| ast::Body::cast(b.clone()))
                    .and_then(|b| b.name())
                    .map(|n| n.text().to_string())
                    .unwrap_or_default();
                let what = if let Some(b) = ast::Binding::cast(stmt.clone()) {
                    b.name().map(|n| n.text().to_string()).unwrap_or_default()
                } else if let Some(c) = ast::Command::cast(stmt.clone()) {
                    c.head().map(|h| h.text().to_string()).unwrap_or_default()
                } else {
                    continue;
                };
                if let Some(c) = ast::Command::cast(stmt.clone())
                    && c.head().is_some_and(|h| SKIP_HEADS.contains(&h.text()))
                {
                    continue;
                }
                (
                    stmt.text_range().start(),
                    format!("`{what}` in body `{bname}`"),
                )
            } else {
                continue;
            };
            let text = tok.text();
            let (num, suffix) = split_number(text);
            let Ok(v) = num.parse::<f64>() else { continue };
            let Some((base, dim)) = unit(suffix) else {
                continue;
            };
            let dim = match (dim, sketch.is_some()) {
                ("length", _) => Dim::Length,
                ("angle", _) if suffix == "deg" => Dim::Angle,
                ("number", true)
                    if !label.as_deref().is_some_and(|l| COUNT_LABELS.contains(&l)) =>
                {
                    Dim::Length
                }
                _ => continue,
            };
            // arcs' angles follow from their ends
            if dim == Dim::Angle && matches!(label.as_deref(), Some("start" | "end")) {
                continue;
            }
            let value = v * base;
            if !value.is_finite() || value.abs() < SAME {
                continue;
            }
            let n = place_of.len();
            let place = *place_of.entry(key).or_insert(n);
            if place == self.places.len() {
                self.places.push(desc);
            }
            let parent = lit.parent().map(|p| p.kind());
            // a literal in an expression (`d1 / 2`) is part of a relation already
            let mut up = lit.parent();
            while let Some(p) = &up
                && p.kind() == SyntaxKind::PREFIX_EXPR
            {
                up = p.parent();
            }
            if !up.is_some_and(|p| {
                matches!(
                    p.kind(),
                    SyntaxKind::LABEL
                        | SyntaxKind::TUPLE_EXPR
                        | SyntaxKind::LIST_EXPR
                        | SyntaxKind::ARG_LIST
                        | SyntaxKind::SUBJECT
                )
            }) {
                continue;
            }
            self.lits.push(Lit {
                range: tok.text_range(),
                value,
                dim,
                suffix: suffix.to_string(),
                place,
                label,
                head,
                direct: parent == Some(SyntaxKind::LABEL),
                parent,
            });
        }
    }

    /// Literals grouped by value (and dimension), in order of first
    /// appearance.
    fn groups(&self) -> Vec<Vec<&Lit>> {
        let mut out: Vec<Vec<&Lit>> = Vec::new();
        for l in &self.lits {
            match out
                .iter_mut()
                .find(|g| g[0].dim == l.dim && (g[0].value - l.value).abs() < SAME)
            {
                Some(g) => g.push(l),
                None => out.push(vec![l]),
            }
        }
        out
    }

    fn param_with(&self, dim: Dim, v: f64) -> Option<&Param> {
        self.params
            .iter()
            .find(|p| p.dim == dim && (p.value - v).abs() < SAME)
    }

    /// A fresh name: `stem` (or `stem2`, …), or `p1`, `p2`, … for `None`.
    fn fresh(&self, stem: Option<&str>) -> String {
        match stem {
            Some(s) if !self.taken.contains(s) => s.to_string(),
            Some(s) => (2..)
                .map(|i| format!("{s}{i}"))
                .find(|n| !self.taken.contains(n))
                .unwrap_or_default(),
            None => (1..)
                .map(|i| format!("p{i}"))
                .find(|n| !self.taken.contains(n))
                .unwrap_or_default(),
        }
    }

    /// The edit that declares a param.
    fn declare(&self, name: &str, value: &str, doc: &str) -> Edit {
        let mut insert = format!("## {doc}\nparam {name} = {value}\n");
        if self.param_at.1 {
            insert.push('\n');
        }
        Edit {
            range: TextRange::empty(self.param_at.0),
            insert,
        }
    }

    fn line(&self, at: TextSize) -> usize {
        self.src[..usize::from(at)].matches('\n').count() + 1
    }

    /// Where the literals of a group are, in words.
    fn where_found(&self, g: &[&Lit]) -> String {
        let mut places: Vec<usize> = g.iter().map(|l| l.place).collect();
        places.dedup();
        let mut seen = BTreeSet::new();
        places.retain(|p| seen.insert(*p));
        let mut all: Vec<String> = Vec::new();
        for p in &places {
            if !all.contains(&self.places[*p]) {
                all.push(self.places[*p].clone());
            }
        }
        let mut names: Vec<String> = all.iter().take(4).cloned().collect();
        if all.len() > 4 {
            names.push(format!("{} more", all.len() - 4));
        }
        join_and(&names)
    }
}

/// The start of the line `node` starts on (with its leading comments).
fn stmt_start(src: &str, node: &SyntaxNode) -> TextSize {
    let at = usize::from(node.text_range().start());
    let ls = src[..at].rfind('\n').map_or(0, |i| i + 1);
    // leading `#` comment lines belong to the statement
    let mut start = ls;
    while start > 0 {
        let prev_end = start - 1;
        let prev_start = src[..prev_end].rfind('\n').map_or(0, |i| i + 1);
        if src[prev_start..prev_end].trim_start().starts_with('#') {
            start = prev_start;
        } else {
            break;
        }
    }
    TextSize::from(start as u32)
}

/// The end of `node`'s text without trailing whitespace and newlines.
fn trimmed_end(node: &SyntaxNode) -> TextSize {
    let t = node.text().to_string();
    node.text_range().start() + TextSize::from(t.trim_end().len() as u32)
}

/// After the line break that ends the line containing `at`.
fn line_end(src: &str, at: TextSize) -> TextSize {
    let at = usize::from(at);
    TextSize::from(src[at..].find('\n').map_or(src.len(), |i| at + i + 1) as u32)
}

fn join_and(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [a] => a.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// A number as the formatter writes it.
fn num(v: f64) -> String {
    let r = (v * 1e6).round() / 1e6;
    let s = format!("{r}");
    if s == "-0" { "0".into() } else { s }
}

fn quantity(v: f64, dim: Dim) -> String {
    match dim {
        Dim::Length => format!("{}mm", num(v)),
        Dim::Angle => format!("{}deg", num(v)),
    }
}

fn step(dim: Dim) -> f64 {
    match dim {
        Dim::Length => ROUND_MM,
        Dim::Angle => ROUND_DEG,
    }
}

/// Whether a value is a multiple of its round step.
pub fn is_round_mm(v: f64) -> bool {
    ((v / ROUND_MM).round() * ROUND_MM - v).abs() <= 1e-6
}

fn is_round(v: f64, dim: Dim) -> bool {
    let s = step(dim);
    ((v / s).round() * s - v).abs() <= 1e-6
}

/// `insert` in place of a literal, parenthesised where it is an operand.
fn replace(l: &Lit, expr: &str, compound: bool) -> Edit {
    let needs = compound
        && !matches!(
            l.parent,
            Some(
                SyntaxKind::LABEL
                    | SyntaxKind::TUPLE_EXPR
                    | SyntaxKind::LIST_EXPR
                    | SyntaxKind::ARG_LIST
            )
        )
        && !l.direct;
    Edit {
        range: l.range,
        insert: if needs {
            format!("({expr})")
        } else {
            expr.to_string()
        },
    }
}

/// Labels whose value is a size (or a plane's offset), not a coordinate.
const SIZE_LABELS: &[&str] = &[
    "round",
    "by",
    "d",
    "r",
    "h",
    "size",
    "depth",
    "on",
    "t",
    "thickness",
    "width",
    "height",
    "length",
];

fn is_size(l: &Lit) -> bool {
    l.label.as_deref().is_some_and(|n| SIZE_LABELS.contains(&n))
}

/// The role a feature size has, as a param stem, and whether the value is
/// a radius (the param is then the diameter).
fn role(l: &Lit, extrudes: usize) -> Option<(Option<&'static str>, bool)> {
    let head = l.head.as_deref()?;
    let label = l.label.as_deref()?;
    Some(match (head, label) {
        ("extrude", "by") => ((extrudes == 1).then_some("width"), false),
        ("cylinder", "d") | ("hole", "d") => (Some("hole_d"), false),
        ("cylinder", "r") => (Some("hole_d"), true),
        ("cylinder", "h") | ("hole", "depth") => (None, false),
        ("box" | "rect", "size") => (None, false),
        ("circle", "d") => (None, false),
        ("circle" | "arc", "r") => (None, true),
        ("fillet", "r") => (Some("fillet_r"), false),
        ("rect", "round") => (Some("corner_r"), false),
        ("chamfer", "d") => (Some("chamfer_d"), false),
        _ => return None,
    })
}

// --- value detectors ------------------------------------------------------

fn values(ctx: &Ctx) -> Vec<Candidate> {
    let extrudes = ctx
        .root
        .descendants()
        .filter_map(ast::Command::cast)
        .filter(|c| c.head().is_some_and(|h| h.text() == "extrude"))
        .count();
    let mut out = Vec::new();
    for g in ctx.groups() {
        let v = g[0].value;
        let dim = g[0].dim;
        let mut places: BTreeSet<usize> = BTreeSet::new();
        for l in &g {
            places.insert(l.place);
        }
        let group = Some(format!("value {}", quantity(v, dim)));
        let covers: Vec<TextRange> = g.iter().map(|l| l.range).collect();
        let first_line = ctx.line(g[0].range.start());
        let found = ctx.where_found(&g);
        let existing = ctx.param_with(dim, v);
        let round = is_round(v, dim);
        // a value that is already a param: use it (derived handles it)
        // an unround coordinate repeats because the outline does (slabs of
        // one profile); only sizes are worth a param then
        let sizes = g.iter().all(|l| is_size(l));
        if existing.is_none() && places.len() >= 2 && (round || sizes) {
            let stem = g.iter().find_map(|l| role(l, extrudes).and_then(|r| r.0));
            let name = ctx.fresh(stem);
            let mut doc = format!("Found in {found}.");
            if !round && ctx.has_reference {
                doc.push_str(" Measured from the reference.");
            }
            let mut edits = vec![ctx.declare(&name, &quantity(v, dim), &doc)];
            edits.extend(g.iter().map(|l| replace(l, &name, false)));
            out.push(Candidate {
                kind: "repeated-literal",
                score: 0.8,
                title: format!("`param {name} = {}`", quantity(v, dim)),
                detail: format!(
                    "{} is written {} times (first on line {first_line}), in {found}",
                    quantity(v, dim),
                    g.len()
                ),
                edits,
                covers: covers.clone(),
                group: group.clone(),
                exact_only: true,
            });
        }
        if existing.is_none() && places.len() == 1 && round {
            let sized: Vec<(&Lit, Option<&'static str>, bool)> = g
                .iter()
                .filter_map(|l| role(l, extrudes).map(|(s, r)| (*l, s, r)))
                .collect();
            if let Some(&(_, stem, radius)) = sized.first() {
                // a radius becomes a diameter; only literals of the same role
                let mine: Vec<&Lit> = sized
                    .iter()
                    .filter(|(_, _, r)| *r == radius)
                    .map(|(l, _, _)| *l)
                    .collect();
                let name = if radius && stem.is_none() {
                    (1..)
                        .map(|i| format!("d{i}"))
                        .find(|n| !ctx.taken.contains(n))
                        .unwrap_or_default()
                } else {
                    ctx.fresh(stem)
                };
                let (pv, expr) = if radius {
                    (2.0 * v, format!("{name} / 2"))
                } else {
                    (v, name.clone())
                };
                let what = mine[0].label.clone().unwrap_or_default();
                let head = mine[0].head.clone().unwrap_or_default();
                let mut edits = vec![ctx.declare(
                    &name,
                    &quantity(pv, dim),
                    &format!(
                        "{} of `{head}` in {found}.",
                        if radius { "Diameter" } else { "Size" }
                    ),
                )];
                edits.extend(mine.iter().map(|l| replace(l, &expr, radius)));
                out.push(Candidate {
                    kind: "feature-size",
                    score: 0.6,
                    title: format!("`param {name} = {}`", quantity(pv, dim)),
                    detail: format!(
                        "`{head} {what}: {}` is a feature's size; as a param it can be changed{}",
                        quantity(v, dim),
                        if radius { " (as a diameter)" } else { "" }
                    ),
                    edits,
                    covers: mine.iter().map(|l| l.range).collect(),
                    group: group.clone(),
                    exact_only: true,
                });
            }
        }
        if let Some((expr, value, compound)) = derive(ctx, dim, v) {
            let exact = (value - v).abs() < 1e-6;
            // an expression only for sizes, not for coordinates
            let mine: Vec<&&Lit> = g.iter().filter(|l| !compound || is_size(l)).collect();
            if mine.is_empty() {
                continue;
            }
            let covers: Vec<TextRange> = mine.iter().map(|l| l.range).collect();
            let mut edits: Vec<Edit> = mine.iter().map(|l| replace(l, &expr, compound)).collect();
            edits.sort_by_key(|e| e.range.start());
            out.push(Candidate {
                kind: "derived",
                score: if compound { 0.5 } else { 0.75 },
                title: format!("{} → `{expr}`", quantity(v, dim)),
                detail: format!(
                    "{} (first on line {first_line}, {} times) is `{expr}` = {}{}",
                    quantity(v, dim),
                    mine.len(),
                    quantity(value, dim),
                    if exact {
                        String::new()
                    } else {
                        format!(", {} off", quantity((value - v).abs(), dim))
                    }
                ),
                edits,
                covers: covers.clone(),
                group: group.clone(),
                exact_only: false,
            });
        }
        if !round && ctx.has_reference {
            let r = (v / step(dim)).round() * step(dim);
            // only as written in mm (or bare) or degrees
            let rewritable = g
                .iter()
                .all(|l| matches!(l.suffix.as_str(), "mm" | "" | "deg"));
            if r.abs() > SAME && rewritable {
                let text = num(r);
                let edits: Vec<Edit> = g
                    .iter()
                    .map(|l| Edit {
                        range: l.range,
                        insert: format!("{text}{}", l.suffix),
                    })
                    .collect();
                out.push(Candidate {
                    kind: "round-within-tol",
                    score: 0.55,
                    title: format!("{} → {}", quantity(v, dim), quantity(r, dim)),
                    detail: format!(
                        "{} (first on line {first_line}, {} times) is not round; {} if the reference still matches",
                        quantity(v, dim),
                        g.len(),
                        quantity(r, dim)
                    ),
                    edits,
                    covers: covers.clone(),
                    group: group.clone(),
                    exact_only: false,
                });
            }
            if existing.is_none() && places.len() == 1 && sizes {
                let stem = g.iter().find_map(|l| role(l, extrudes).and_then(|r| r.0));
                let name = ctx.fresh(stem);
                let mut edits = vec![ctx.declare(
                    &name,
                    &quantity(v, dim),
                    &format!("Found in {found}. Measured from the reference."),
                )];
                edits.extend(g.iter().map(|l| replace(l, &name, false)));
                out.push(Candidate {
                    kind: "measured",
                    score: 0.4,
                    title: format!("`param {name} = {}`, measured", quantity(v, dim)),
                    detail: format!(
                        "{} (line {first_line}) is not round: kept as a param marked as measured from the reference",
                        quantity(v, dim)
                    ),
                    edits,
                    covers,
                    group,
                    exact_only: true,
                });
            }
        }
    }
    // params with an unround value
    for p in &ctx.params {
        if is_round(p.value, p.dim) || !ctx.has_reference {
            continue;
        }
        let group = Some(format!("param {}", p.name));
        if matches!(p.suffix.as_str(), "mm" | "deg") {
            let r = (p.value / step(p.dim)).round() * step(p.dim);
            if r.abs() > SAME {
                out.push(Candidate {
                    kind: "round-within-tol",
                    score: 0.55,
                    title: format!(
                        "`{}` {} → {}",
                        p.name,
                        quantity(p.value, p.dim),
                        quantity(r, p.dim)
                    ),
                    detail: format!(
                        "param `{}` is not round; {} if the reference still matches",
                        p.name,
                        quantity(r, p.dim)
                    ),
                    edits: vec![Edit {
                        range: p.lit,
                        insert: quantity(r, p.dim),
                    }],
                    covers: vec![p.stmt],
                    group: group.clone(),
                    exact_only: false,
                });
            }
        }
        let doc = p.doc.as_deref().unwrap_or("");
        if !doc.contains("Measured from the reference") {
            // as the last doc line, right above the param
            let at = usize::from(p.stmt.start());
            let start = TextSize::from(ctx.src[..at].rfind('\n').map_or(0, |i| i + 1) as u32);
            let insert = "## Measured from the reference.\n".to_string();
            out.push(Candidate {
                kind: "measured",
                score: 0.4,
                title: format!("mark `{}` as measured", p.name),
                detail: format!(
                    "param `{}` = {} is not round: its doc line says it was measured from the reference",
                    p.name,
                    quantity(p.value, p.dim)
                ),
                edits: vec![Edit {
                    range: TextRange::empty(start),
                    insert,
                }],
                covers: vec![p.stmt],
                group,
                exact_only: true,
            });
        }
    }
    out
}

fn node_at(ctx: &Ctx, r: TextRange) -> SyntaxNode {
    ctx.root
        .descendants()
        .find(|n| n.text_range() == r)
        .unwrap_or_else(|| ctx.root.clone())
}

/// The simplest expression of params equal to `v` (within
/// [`DERIVED_TOL`]): a param, half or twice one, the sum or difference of
/// two. Returns the expression, its value and whether it is compound.
fn derive(ctx: &Ctx, dim: Dim, v: f64) -> Option<(String, f64, bool)> {
    if v < 0.1 {
        return None;
    }
    let ps: Vec<&Param> = ctx.params.iter().filter(|p| p.dim == dim).collect();
    let near = |x: f64| (x - v).abs() <= DERIVED_TOL;
    if let Some(p) = ps.iter().find(|p| near(p.value)) {
        return Some((p.name.clone(), p.value, false));
    }
    if dim == Dim::Angle {
        return None;
    }
    for p in &ps {
        if near(p.value / 2.0) {
            return Some((format!("{} / 2", p.name), p.value / 2.0, true));
        }
        if near(p.value * 2.0) {
            return Some((format!("2 * {}", p.name), p.value * 2.0, true));
        }
    }
    for (i, a) in ps.iter().enumerate() {
        for b in &ps[i..] {
            if near(a.value + b.value) {
                let e = if a.name == b.name {
                    format!("2 * {}", a.name)
                } else {
                    format!("{} + {}", a.name, b.name)
                };
                return Some((e, a.value + b.value, true));
            }
        }
    }
    for a in &ps {
        for b in &ps {
            if a.name != b.name && a.value > b.value && near(a.value - b.value) {
                return Some((format!("{} - {}", a.name, b.name), a.value - b.value, true));
            }
        }
    }
    None
}

// --- outlines ---------------------------------------------------------------

/// A sketch entity of a run: (statement, start, end), arcs with centre and
/// radius.
#[derive(Clone, Copy)]
struct Seg {
    stmt: TextRange,
    a: [f64; 2],
    b: [f64; 2],
    arc: Option<([f64; 2], f64)>,
}

fn same2(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6
}

/// Closed runs of lines and arcs written as plain literals, as a rect or
/// a circle.
fn outlines(ctx: &Ctx, o: &Outcome) -> Vec<Candidate> {
    let mut made: std::collections::HashMap<TextRange, usize> = std::collections::HashMap::new();
    for r in o.entity_stmts.values() {
        *made.entry(*r).or_default() += 1;
    }
    let mut out = Vec::new();
    for s in &o.sketches {
        if s.evaluations != 1 || !s.constraints.is_empty() || s.solution.is_some() {
            continue;
        }
        let mut run: Vec<Seg> = Vec::new();
        for e in &s.entities {
            let stmt = o
                .entity_stmts
                .get(&e.id)
                .copied()
                .filter(|r| made.get(r) == Some(&1));
            let seg = match (&e.props, stmt) {
                (crate::sketch::Props::Line { a, b }, Some(st))
                    if !e.construction && e.kind == "line" && e.name.is_none() =>
                {
                    Some(Seg {
                        stmt: st,
                        a: *a,
                        b: *b,
                        arc: None,
                    })
                }
                (crate::sketch::Props::Arc { a, b, c, r }, Some(st))
                    if !e.construction && e.kind == "arc" && e.name.is_none() =>
                {
                    Some(Seg {
                        stmt: st,
                        a: *a,
                        b: *b,
                        arc: Some((*c, *r)),
                    })
                }
                _ => None,
            };
            let Some(mut seg) = seg else {
                run.clear();
                continue;
            };
            if let Some(last) = run.last() {
                if same2(last.b, seg.b) && seg.arc.is_some() {
                    std::mem::swap(&mut seg.a, &mut seg.b);
                }
                if !same2(last.b, seg.a) {
                    run.clear();
                }
            } else if seg.arc.is_some() {
                // an arc may start the run either way round
            }
            run.push(seg);
            let closed = run.len() >= 2 && same2(run[run.len() - 1].b, run[0].a)
                || run.len() >= 2 && run[0].arc.is_some() && same2(run[run.len() - 1].b, run[0].b);
            if closed {
                if let Some(c) = outline(ctx, &run) {
                    out.push(c);
                }
                run.clear();
            }
        }
    }
    out
}

/// A closed run as a rect or a circle.
fn outline(ctx: &Ctx, run: &[Seg]) -> Option<Candidate> {
    let first = run[0].stmt;
    let last = run[run.len() - 1].stmt;
    let start = {
        let at = usize::from(first.start());
        let ls = ctx.src[..at].rfind('\n').map_or(0, |i| i + 1);
        TextSize::from(ls as u32)
    };
    let region = TextRange::new(start, line_end(ctx.src, last.end()));
    let text = &ctx.src[region];
    if text.contains('#') {
        return None;
    }
    // literals and params only: another name is a relationship already (a
    // param in a drafted coordinate is a coincidence of values; the outline
    // is written with the values)
    let allowed = |w: &str| {
        matches!(
            w,
            "line"
                | "arc"
                | "from"
                | "to"
                | "through"
                | "r"
                | "at"
                | "start"
                | "end"
                | "mm"
                | "deg"
        ) || ctx.params.iter().any(|p| p.name == w)
    };
    if text
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| w.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_'))
        .any(|w| !allowed(w))
    {
        return None;
    }
    let indent = {
        let at = usize::from(first.start());
        ctx.src[usize::from(start)..at].to_string()
    };
    let p2 = |p: [f64; 2]| format!("({}, {})", num(p[0]), num(p[1]));
    let (kind, code, title) = if run.iter().all(|s| s.arc.is_some()) {
        let (c, r) = run[0].arc?;
        if run.iter().any(|s| {
            !s.arc
                .is_some_and(|(c2, r2)| same2(c, c2) && (r - r2).abs() < 1e-6)
        }) {
            return None;
        }
        (
            "circle",
            format!("{indent}circle at: {} d: {}\n", p2(c), num(2.0 * r)),
            format!("{} arcs → `circle d: {}`", run.len(), num(2.0 * r)),
        )
    } else {
        let lines: Vec<&Seg> = run.iter().filter(|s| s.arc.is_none()).collect();
        let arcs: Vec<&Seg> = run.iter().filter(|s| s.arc.is_some()).collect();
        if lines.len() != 4 || !(arcs.is_empty() || arcs.len() == 4) {
            return None;
        }
        let xs: Vec<f64> = lines.iter().flat_map(|l| [l.a[0], l.b[0]]).collect();
        let ys: Vec<f64> = lines.iter().flat_map(|l| [l.a[1], l.b[1]]).collect();
        let lo = [
            xs.iter().copied().fold(f64::INFINITY, f64::min),
            ys.iter().copied().fold(f64::INFINITY, f64::min),
        ];
        let hi = [
            xs.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            ys.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        ];
        let r = arcs.first().map_or(0.0, |a| a.arc.map_or(0.0, |x| x.1));
        let (w, h) = (hi[0] - lo[0], hi[1] - lo[1]);
        if w < 1e-6 || h < 1e-6 || 2.0 * r > w.min(h) + 1e-9 {
            return None;
        }
        // the expected sides (either way round) and corner centres
        let sides = [
            ([lo[0] + r, lo[1]], [hi[0] - r, lo[1]]),
            ([hi[0], lo[1] + r], [hi[0], hi[1] - r]),
            ([hi[0] - r, hi[1]], [lo[0] + r, hi[1]]),
            ([lo[0], hi[1] - r], [lo[0], lo[1] + r]),
        ];
        let mut used = [false; 4];
        for l in &lines {
            let i = sides.iter().enumerate().position(|(i, (a, b))| {
                !used[i]
                    && ((same2(l.a, *a) && same2(l.b, *b)) || (same2(l.a, *b) && same2(l.b, *a)))
            })?;
            used[i] = true;
        }
        if !arcs.is_empty() {
            let centres = [
                [lo[0] + r, lo[1] + r],
                [hi[0] - r, lo[1] + r],
                [hi[0] - r, hi[1] - r],
                [lo[0] + r, hi[1] - r],
            ];
            let mut used = [false; 4];
            for a in &arcs {
                let (c, ra) = a.arc?;
                if (ra - r).abs() > 1e-6 {
                    return None;
                }
                let i = centres
                    .iter()
                    .enumerate()
                    .position(|(i, x)| !used[i] && same2(*x, c))?;
                used[i] = true;
            }
        }
        let centre = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
        let round = if r > 0.0 {
            format!(" round: {}", num(r))
        } else {
            String::new()
        };
        (
            "rect",
            format!(
                "{indent}rect at: {} size: ({}, {}){round}\n",
                p2(centre),
                num(w),
                num(h)
            ),
            format!(
                "{} entities → `rect size: ({}, {}){round}`",
                run.len(),
                num(w),
                num(h)
            ),
        )
    };
    Some(Candidate {
        kind,
        score: 0.85,
        title,
        detail: format!(
            "the {} lines and arcs from line {} are one closed {kind}",
            run.len(),
            ctx.line(first.start())
        ),
        edits: vec![Edit {
            range: region,
            insert: code,
        }],
        covers: vec![first],
        group: Some(format!("outline {}", ctx.line(first.start()))),
        exact_only: false,
    })
}

// --- symmetric ------------------------------------------------------------

/// A sketch's plane: the base plane and its offset along the normal.
struct SketchInfo {
    base: String,
    offset: f64,
    /// The entities, whitespace-normalised.
    body: String,
    range: TextRange,
}

/// A length written as a literal, a param's name, or minus one of them.
fn length_of(ctx: &Ctx, e: &ast::Expr) -> Option<f64> {
    match e {
        ast::Expr::Literal(l) => {
            let tok = l.syntax().first_token()?;
            if tok.kind() != SyntaxKind::NUMBER {
                return None;
            }
            let (n, s) = split_number(tok.text());
            let (base, dim) = unit(s)?;
            matches!(dim, "length" | "number")
                .then(|| n.parse::<f64>().ok().map(|v| v * base))
                .flatten()
        }
        ast::Expr::NameRef(n) => {
            let t = n.ident()?;
            ctx.params
                .iter()
                .find(|p| p.name == t.text() && p.dim == Dim::Length)
                .map(|p| p.value)
        }
        ast::Expr::Prefix(p) if p.op().is_some_and(|o| o.kind() == SyntaxKind::MINUS) => {
            length_of(ctx, &p.operand()?).map(|v| -v)
        }
        ast::Expr::Paren(p) => length_of(ctx, &p.expr()?),
        _ => None,
    }
}

fn sketches(ctx: &Ctx) -> BTreeMap<String, SketchInfo> {
    let mut out = BTreeMap::new();
    for sk in ctx.root.children().filter_map(ast::Sketch::cast) {
        let Some(name) = sk.name().map(|n| n.text().to_string()) else {
            continue;
        };
        let Some(on) = sk
            .labels()
            .find(|l| l.name().is_some_and(|n| n.text() == "on"))
            .and_then(|l| l.value())
        else {
            continue;
        };
        let (base, offset) = match &on {
            ast::Expr::NameRef(n) => match n.ident() {
                Some(t) => (t.text().to_string(), 0.0),
                None => continue,
            },
            ast::Expr::Call(c) => {
                let Some(ast::Expr::Member(m)) = c.callee() else {
                    continue;
                };
                let (Some(ast::Expr::NameRef(b)), Some(f)) = (m.receiver(), m.name()) else {
                    continue;
                };
                if f.text() != "offset" {
                    continue;
                }
                let args: Vec<ast::Arg> =
                    c.arg_list().map(|a| a.args().collect()).unwrap_or_default();
                let [ast::Arg::Positional(e)] = args.as_slice() else {
                    continue;
                };
                let Some(off) = length_of(ctx, e) else {
                    continue;
                };
                (
                    b.ident().map(|t| t.text().to_string()).unwrap_or_default(),
                    off,
                )
            }
            _ => continue,
        };
        if !matches!(base.as_str(), "xy" | "xz" | "yz") {
            continue;
        }
        let body = sk
            .block()
            .map(|b| {
                b.syntax()
                    .text()
                    .to_string()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();
        out.insert(
            name,
            SketchInfo {
                base,
                offset,
                body,
                range: sk.syntax().text_range(),
            },
        );
    }
    out
}

/// An extrude of a body: its statement, binding name, sketch and interval
/// along the sketch normal.
struct Slab {
    stmt: SyntaxNode,
    name: Option<String>,
    sketch: String,
    lo: f64,
    hi: f64,
}

fn symmetric(ctx: &Ctx) -> Vec<Candidate> {
    let sks = sketches(ctx);
    let mut out = Vec::new();
    for body in ctx.root.children().filter_map(ast::Body::cast) {
        let Some(block) = body.block() else { continue };
        let bname = body
            .name()
            .map(|n| n.text().to_string())
            .unwrap_or_default();
        let mut run: Vec<Slab> = Vec::new();
        for st in block.syntax().children() {
            let (name, cmd) = if let Some(b) = ast::Binding::cast(st.clone()) {
                match b.command() {
                    Some(c) => (b.name().map(|n| n.text().to_string()), c),
                    None => break,
                }
            } else if let Some(c) = ast::Command::cast(st.clone()) {
                (None, c)
            } else {
                break;
            };
            if !cmd.head().is_some_and(|h| h.text() == "extrude") {
                break;
            }
            let Some(ast::Expr::NameRef(s)) = cmd.subject() else {
                break;
            };
            let Some(sname) = s.ident().map(|t| t.text().to_string()) else {
                break;
            };
            let Some(sk) = sks.get(&sname) else { break };
            let mut by = None;
            let mut sym = false;
            let mut other = false;
            for l in cmd.labels() {
                match l.name().map(|n| n.text().to_string()).as_deref() {
                    Some("by") => by = l.value().and_then(|v| length_of(ctx, &v)),
                    Some("symmetric") => {
                        sym = l
                            .value()
                            .and_then(|v| v.syntax().first_token())
                            .is_some_and(|t| t.kind() == SyntaxKind::TRUE_KW)
                    }
                    _ => other = true,
                }
            }
            let Some(by) = by else { break };
            if other {
                break;
            }
            let (lo, hi) = if sym {
                (sk.offset - by.abs() / 2.0, sk.offset + by.abs() / 2.0)
            } else {
                (sk.offset.min(sk.offset + by), sk.offset.max(sk.offset + by))
            };
            run.push(Slab {
                stmt: st.clone(),
                name,
                sketch: sname,
                lo,
                hi,
            });
        }
        if run.len() < 2 {
            continue;
        }
        let base = &sks[&run[0].sketch].base;
        if run.iter().any(|s| &sks[&s.sketch].base != base) {
            continue;
        }
        let eq = |a: f64, b: f64| (a - b).abs() < 1e-6;
        let mut partner: Vec<Option<usize>> = vec![None; run.len()];
        let mut ok = true;
        for i in 0..run.len() {
            if partner[i].is_some() {
                continue;
            }
            let a = &run[i];
            if eq(a.lo, -a.hi) {
                continue;
            }
            let j = (i + 1..run.len()).find(|&j| {
                partner[j].is_none()
                    && eq(run[j].lo, -a.hi)
                    && eq(run[j].hi, -a.lo)
                    && sks[&run[j].sketch].body == sks[&a.sketch].body
            });
            match j {
                Some(j) => {
                    partner[i] = Some(j);
                    partner[j] = Some(i);
                }
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok || partner.iter().all(Option::is_none) {
            continue;
        }
        // the second of each pair goes; its name must be unused
        let gone: Vec<usize> = (0..run.len())
            .filter(|&j| partner[j].is_some_and(|i| i < j))
            .collect();
        let uses = |n: &str| {
            ctx.src
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .filter(|w| *w == n)
                .count()
        };
        if gone
            .iter()
            .any(|&j| run[j].name.as_deref().is_some_and(|n| uses(n) > 1))
        {
            continue;
        }
        let mut edits = Vec::new();
        for &j in &gone {
            let s = stmt_start(ctx.src, &run[j].stmt);
            edits.push(Edit {
                range: TextRange::new(s, line_end(ctx.src, trimmed_end(&run[j].stmt))),
                insert: String::new(),
            });
            // its sketch, when nothing else uses it (its own header and this
            // statement name it)
            let sk = &run[j].sketch;
            if uses(sk) == 2 {
                let node = node_at(ctx, sks[sk].range);
                let s = stmt_start(ctx.src, &node);
                let mut e = usize::from(line_end(ctx.src, trimmed_end(&node)));
                // the blank line after it
                if ctx.src[e..].starts_with('\n') {
                    e += 1;
                }
                edits.push(Edit {
                    range: TextRange::new(s, TextSize::from(e as u32)),
                    insert: String::new(),
                });
            }
        }
        let last = trimmed_end(&run[run.len() - 1].stmt);
        let indent = {
            let at = usize::from(run[0].stmt.text_range().start());
            let ls = ctx.src[..at].rfind('\n').map_or(0, |i| i + 1);
            ctx.src[ls..at].to_string()
        };
        edits.push(Edit {
            range: TextRange::empty(line_end(ctx.src, last)),
            insert: format!("{indent}mirror plane: {base}\n"),
        });
        edits.sort_by_key(|e| e.range.start());
        if edits
            .windows(2)
            .any(|w| w[0].range.end() > w[1].range.start())
        {
            continue;
        }
        let names: Vec<String> = gone
            .iter()
            .map(|&j| match &run[j].name {
                Some(n) => format!("`{n}`"),
                None => format!("the extrude of `{}`", run[j].sketch),
            })
            .collect();
        out.push(Candidate {
            kind: "symmetric",
            score: 0.7,
            title: format!("`mirror plane: {base}` in body `{bname}`"),
            detail: format!(
                "the extrudes of `{bname}` are mirror images about {base} in pairs or symmetric about it: {} replaced by `mirror plane: {base}`",
                join_and(&names)
            ),
            edits,
            covers: vec![run[0].stmt.text_range()],
            group: Some(format!("symmetric {bname}")),
            exact_only: false,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_values() {
        assert!(is_round_mm(5.3));
        assert!(is_round_mm(40.25));
        assert!(!is_round_mm(5.325));
        assert!(!is_round_mm(31.26));
    }

    #[test]
    fn names_and_numbers() {
        assert_eq!(num(5.30000000001), "5.3");
        assert_eq!(
            join_and(&["a".into(), "b".into(), "c".into()]),
            "a, b and c"
        );
    }
}
