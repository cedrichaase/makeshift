//! `makeshift explain` (concept `docs/design/reverse-engineering.md` §3.8,
//! T7): what a face or edge reference resolves to where it is used.
//!
//! As for `fmt --suggest-refs` ([`crate::suggest`]), an expression is
//! evaluated in a copy of the source cut off just before its statement in
//! the body block: the end of that body is then its point of use (a
//! fillet's subject sees the body before the fillet). For each face or edge
//! the result gives its type, centre and size, and the reference writer
//! ([`crate::refwriter`]) gives the most stable name of the whole selection
//! and of each element, so a pick, or a selector that only resolves by
//! coincidence, shows as differing from what is written.

use makeshift_kernel::{Kernel, ShapeId, Surface};
use makeshift_syntax::ast::{self, AstNode, Expr};
use makeshift_syntax::{LineIndex, SyntaxNode, TextRange, TextSize};

use crate::eval::trim;
use crate::refwriter::{self, Stability};
use crate::suggest::body_statement;
use crate::{Failure, Options, Probe, ProbeValue};

/// Elements named one by one at most (each set of names is one verifying
/// evaluation for all of them).
pub const MAX_NAMED: usize = 24;

/// What a selection is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Faces,
    Edges,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Faces => "faces",
            Kind::Edges => "edges",
        }
    }
}

/// One face or edge of a selection.
#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    /// Index in the body's shape at the point of use.
    pub index: u32,
    /// `plane`, `cylinder`, … for a face; `line`, `circle`, … for an edge.
    pub kind: &'static str,
    /// Radius of a cylinder, sphere, circle (torus: the minor radius).
    pub radius: Option<f64>,
    /// Face: centroid; edge: the midpoint.
    pub centre: [f64; 3],
    /// Face: area (mm²); edge: length (mm).
    pub size: f64,
    /// The writer's most stable name for this element alone, if it has
    /// one better than a pick (`None` also when not named: over
    /// [`MAX_NAMED`]).
    pub name: Option<String>,
    pub stability: Option<Stability>,
}

/// A reference that resolved to faces or edges.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub kind: Kind,
    pub elements: Vec<Element>,
    /// The body's shape at the point of use (for drawing it).
    pub shape: ShapeId,
    /// The writer's most stable name for the whole selection, or why there
    /// is none.
    pub name: Result<(String, Stability), String>,
    /// Lazy bindings the name needs (spec §13): (1-based line, text to
    /// insert at the start of that statement).
    pub needs: Vec<(u32, String)>,
    /// The name is what is written (whitespace aside).
    pub same: bool,
    /// What is written uses a pick (`face_near`, `edge_near`, `.near(…)`).
    pub pick: bool,
}

/// One reference expression and what it gave.
#[derive(Clone, Debug, PartialEq)]
pub struct Explained {
    pub expr: String,
    pub range: TextRange,
    /// 1-based line of the expression.
    pub line: u32,
    pub body: String,
    /// The statement it is evaluated before (1-based line).
    pub before_line: u32,
    pub result: Result<Resolved, String>,
}

impl Explained {
    /// A short verdict on the written reference.
    pub fn verdict(&self) -> String {
        let Ok(r) = &self.result else {
            return String::new();
        };
        let written = written_stability(&self.expr);
        match &r.name {
            Ok((_, st)) if r.same => {
                format!("the most stable name ({}), as written", st.as_str())
            }
            Ok((n, Stability::Pick)) if written == Stability::Pick => {
                format!("only a pick names it (`{n}`): it breaks when the model moves")
            }
            Ok((_, Stability::Pick)) => {
                "the writer finds only a pick for it; what is written is more stable".into()
            }
            Ok((n, st)) if written == Stability::Pick => format!(
                "written as a pick; `{n}` ({}) names the same and stays when the model changes",
                st.as_str()
            ),
            Ok((n, Stability::Generator)) if written == Stability::Selector => format!(
                "a selector: a query on the current shape, which names these only as long as nothing else matches; the generator name `{n}` names the same"
            ),
            Ok((n, st)) => format!(
                "another name, `{n}` ({}), names the same (they coincide here)",
                st.as_str()
            ),
            Err(e) => format!("no other name: {e}"),
        }
    }
}

/// How stable what is written looks, by its form: a pick (`face_near`,
/// `edge_near`), a selector (a query such as `.where(…)`, `.max(…)`,
/// `.edges`) or a generator name.
pub fn written_stability(text: &str) -> Stability {
    if text.contains("face_near") || text.contains("edge_near") || text.contains(".near(") {
        return Stability::Pick;
    }
    const QUERIES: &[&str] = &[
        ".where(",
        ".max(",
        ".min(",
        ".parallel(",
        ".perpendicular(",
        ".except(",
        ".edges",
        ".faces",
    ];
    if QUERIES.iter().any(|q| text.contains(q)) {
        Stability::Selector
    } else {
        Stability::Generator
    }
}

/// Every face or edge reference on `line` (1-based): the subjects and
/// label values of the statements there that resolve to faces or edges.
pub fn explain_line(
    k: &mut dyn Kernel,
    src: &str,
    opts: &Options,
    line: u32,
) -> Result<Vec<Explained>, String> {
    let parse = makeshift_syntax::parse(src);
    if !parse.errors().is_empty() {
        return Err("the file has syntax errors".into());
    }
    let lines = LineIndex::new(src);
    let range = line_range(src, &lines, line).ok_or_else(|| format!("there is no line {line}"))?;
    let mut exprs: Vec<Expr> = Vec::new();
    for node in parse.syntax().descendants() {
        let (subject, labels): (Option<Expr>, Vec<ast::Label>) =
            if let Some(c) = ast::Command::cast(node.clone()) {
                (c.subject(), c.labels().collect())
            } else if let Some(s) = ast::Sketch::cast(node.clone()) {
                (None, s.labels().collect())
            } else {
                continue;
            };
        let mut cands: Vec<Expr> = subject.into_iter().collect();
        cands.extend(labels.iter().filter_map(|l| l.value()));
        for e in cands {
            if trim(e.syntax())
                .intersect(range)
                .is_none_or(|r| r.is_empty())
            {
                continue;
            }
            if let Expr::List(l) = &e {
                exprs.extend(l.elements());
            }
            exprs.push(e);
        }
    }
    exprs.sort_by_key(|e| trim(e.syntax()).start());
    exprs.dedup_by_key(|e| trim(e.syntax()));
    // one probe per statement (they share the point of use)
    let mut out = Vec::new();
    let mut groups: Vec<(String, TextRange, Vec<Expr>)> = Vec::new();
    for e in exprs {
        let Some((body, stmt)) = body_statement(e.syntax()) else {
            continue;
        };
        match groups.iter_mut().find(|g| g.0 == body && g.1 == stmt) {
            Some(g) => g.2.push(e),
            None => groups.push((body, stmt, vec![e])),
        }
    }
    for (body, stmt, es) in groups {
        let texts: Vec<(String, TextRange)> = es
            .iter()
            .map(|e| {
                let r = trim(e.syntax());
                (src[r].to_string(), r)
            })
            .collect();
        let res = resolve(k, src, opts, &body, stmt, &texts)?;
        out.extend(res);
    }
    Ok(out)
}

/// `expr` evaluated at the point of use of line `at` (1-based): before the
/// statement of the body block that line belongs to.
pub fn explain_expr(
    k: &mut dyn Kernel,
    src: &str,
    opts: &Options,
    expr: &str,
    at: u32,
) -> Result<Explained, String> {
    let parse = makeshift_syntax::parse(src);
    if !parse.errors().is_empty() {
        return Err("the file has syntax errors".into());
    }
    let lines = LineIndex::new(src);
    let range = line_range(src, &lines, at).ok_or_else(|| format!("there is no line {at}"))?;
    // the first token on the line, inside a body block
    let node =
        first_node(&parse.syntax(), range).ok_or_else(|| format!("line {at} has no statement"))?;
    let (body, stmt) = body_statement(&node)
        .ok_or_else(|| format!("line {at} is not a statement of a body block"))?;
    let at_range = TextRange::empty(range.start());
    let mut res = resolve(
        k,
        src,
        opts,
        &body,
        stmt,
        &[(expr.trim().to_string(), at_range)],
    )?;
    let mut one = res.pop().ok_or("nothing evaluated")?;
    one.line = at;
    match &one.result {
        Ok(_) => Ok(one),
        Err(e) => Err(format!("`{}`: {e}", expr.trim())),
    }
}

/// [`explain_expr`] at the end of body `body` (its final state, after its
/// last statement), for drawing a reference on the finished body
/// (`render --png --highlight`). The source after the body is not
/// evaluated.
pub fn explain_final(
    k: &mut dyn Kernel,
    src: &str,
    opts: &Options,
    body: &str,
    expr: &str,
) -> Result<Explained, String> {
    let parse = makeshift_syntax::parse(src);
    if !parse.errors().is_empty() {
        return Err("the file has syntax errors".into());
    }
    let node = parse
        .syntax()
        .descendants()
        .filter_map(ast::Body::cast)
        .find(|b| b.name().is_some_and(|n| n.text() == body))
        .ok_or_else(|| format!("no body `{body}`"))?;
    let end = usize::from(trim(node.syntax()).end());
    // the line after the body's last one: the probe sees the whole body
    let (src, pos) = match src.get(end..).and_then(|t| t.find('\n')) {
        Some(i) => (src.to_string(), end + i + 1),
        None => (format!("{src}\n"), src.len() + 1),
    };
    let at = TextRange::empty(TextSize::from(pos as u32));
    let mut res = resolve(k, &src, opts, body, at, &[(expr.trim().to_string(), at)])?;
    let one = res.pop().ok_or("nothing evaluated")?;
    match &one.result {
        Ok(_) => Ok(one),
        Err(e) => Err(format!("`{}`: {e}", expr.trim())),
    }
}

fn line_range(src: &str, lines: &LineIndex, line: u32) -> Option<TextRange> {
    if line == 0 {
        return None;
    }
    let total = src.lines().count().max(1);
    if line as usize > total {
        return None;
    }
    let start = lines.line_start(line as usize - 1);
    let s = usize::from(start);
    let end = src[s..].find('\n').map_or(src.len(), |i| s + i);
    Some(TextRange::new(start, TextSize::from(end as u32)))
}

/// The innermost node starting at the first non-blank token of `range`.
fn first_node(root: &SyntaxNode, range: TextRange) -> Option<SyntaxNode> {
    let tok = root
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| {
            range.contains_range(t.text_range())
                && !t.text().trim().is_empty()
                && t.kind() != makeshift_syntax::SyntaxKind::COMMENT
        })?;
    tok.parent()
}

/// Evaluate `exprs` at the end of `body` in the source cut before `stmt`,
/// and describe and name what they resolve to. Expressions that are not
/// faces or edges are left out (errors are kept).
fn resolve(
    k: &mut dyn Kernel,
    src: &str,
    opts: &Options,
    body: &str,
    stmt: TextRange,
    exprs: &[(String, TextRange)],
) -> Result<Vec<Explained>, String> {
    let lines = LineIndex::new(src);
    let start = usize::from(stmt.start());
    let cut = src[..start].rfind('\n').map_or(0, |i| i + 1);
    let prefix = &src[..cut];
    let before_line = lines.line(stmt.start()) as u32 + 1;
    let probe = Probe {
        body: body.to_string(),
        bindings: Vec::new(),
        exprs: exprs.iter().map(|(t, _)| t.clone()).collect(),
    };
    let (outcome, results) =
        crate::evaluate_probe(k, prefix, opts, probe).map_err(|f: Failure| {
            format!("the source before line {before_line} does not evaluate: {f}")
        })?;
    let bi = outcome
        .bodies
        .iter()
        .position(|b| b.name == body)
        .ok_or_else(|| format!("body `{body}` was not evaluated"))?;
    let shape = outcome.bodies[bi]
        .shape
        .ok_or_else(|| format!("body `{body}` has no material before line {before_line}"))?;
    let mut out = Vec::new();
    for ((text, range), res) in exprs.iter().zip(
        results
            .into_iter()
            .chain(std::iter::repeat(Err("not evaluated".to_string()))),
    ) {
        let line = lines.line(range.start()) as u32 + 1;
        let mut ex = Explained {
            expr: text.clone(),
            range: *range,
            line,
            body: body.to_string(),
            before_line,
            result: Err(String::new()),
        };
        let pick = written_stability(text) == Stability::Pick;
        let (kind, set) = match res {
            Ok(ProbeValue::Faces(f)) => (Kind::Faces, f),
            Ok(ProbeValue::Edges(e)) => (Kind::Edges, e),
            Ok(ProbeValue::Other(_)) => continue,
            Err(e) => {
                ex.result = Err(e);
                out.push(ex);
                continue;
            }
        };
        let mut set = set;
        set.sort_unstable();
        set.dedup();
        let mut elements = describe(&*k, shape, kind, &set)?;
        let (name, bindings) = match kind {
            Kind::Faces => match refwriter::write_face_reference(k, prefix, &outcome, bi, &set) {
                Ok(w) => (Ok((w.reference, w.stability)), w.bindings),
                Err(e) => (Err(e), Vec::new()),
            },
            Kind::Edges => match refwriter::write_reference(k, prefix, &outcome, bi, &set, None) {
                Ok(w) => (Ok((w.reference, w.stability)), w.bindings),
                Err(e) => (Err(e), Vec::new()),
            },
        };
        let needs = bindings
            .iter()
            .map(|b| (lines.line(b.at) as u32 + 1, b.text.clone()))
            .collect();
        if set.len() > 1 && set.len() <= MAX_NAMED {
            let sets: Vec<Vec<u32>> = set.iter().map(|&i| vec![i]).collect();
            let names: Vec<Option<(String, Stability)>> = match kind {
                Kind::Faces => refwriter::write_face_references(k, prefix, &outcome, bi, &sets)
                    .map(|v| {
                        v.into_iter()
                            .map(|r| r.ok().map(|w| (w.reference, w.stability)))
                            .collect()
                    }),
                Kind::Edges => {
                    refwriter::write_references(k, prefix, &outcome, bi, &sets).map(|v| {
                        v.into_iter()
                            .map(|r| r.ok().map(|w| (w.reference, w.stability)))
                            .collect()
                    })
                }
            }
            .unwrap_or_default();
            for (e, n) in elements.iter_mut().zip(names) {
                if let Some((n, st)) = n {
                    e.name = Some(n);
                    e.stability = Some(st);
                }
            }
        } else if set.len() == 1
            && let (Some(e), Ok((n, st))) = (elements.first_mut(), &name)
        {
            e.name = Some(n.clone());
            e.stability = Some(*st);
        }
        let squash = |s: &str| s.split_whitespace().collect::<String>();
        let same = name.as_ref().is_ok_and(|(n, _)| squash(n) == squash(text));
        ex.result = Ok(Resolved {
            kind,
            elements,
            shape,
            name,
            needs,
            same,
            pick,
        });
        out.push(ex);
    }
    Ok(out)
}

fn describe(
    k: &dyn Kernel,
    shape: ShapeId,
    kind: Kind,
    set: &[u32],
) -> Result<Vec<Element>, String> {
    let kerr = |e: makeshift_kernel::KernelError| e.to_string();
    let mut out = Vec::new();
    match kind {
        Kind::Faces => {
            let infos = k.faces(shape).map_err(kerr)?;
            let surfaces = k.surfaces(shape).unwrap_or_default();
            for &i in set {
                let Some(f) = infos.get(i as usize) else {
                    continue;
                };
                let (kind, radius) = match surfaces.get(i as usize) {
                    Some(Surface::Plane { .. }) => ("plane", None),
                    Some(Surface::Cylinder { radius, .. }) => ("cylinder", Some(*radius)),
                    Some(Surface::Cone { .. }) => ("cone", None),
                    Some(Surface::Sphere { radius, .. }) => ("sphere", Some(*radius)),
                    Some(Surface::Torus { minor, .. }) => ("torus", Some(*minor)),
                    _ => ("other", None),
                };
                out.push(Element {
                    index: i,
                    kind,
                    radius,
                    centre: f.centroid,
                    size: f.area,
                    name: None,
                    stability: None,
                });
            }
        }
        Kind::Edges => {
            let infos = k.edges(shape).map_err(kerr)?;
            let curves = k.curves(shape).unwrap_or_default();
            for &i in set {
                let Some(e) = infos.get(i as usize) else {
                    continue;
                };
                let (kind, radius) = match curves.get(i as usize) {
                    Some(makeshift_kernel::Curve::Line { .. }) => ("line", None),
                    Some(makeshift_kernel::Curve::Circle { radius, sweep, .. }) => (
                        if *sweep >= std::f64::consts::TAU - 1e-9 {
                            "circle"
                        } else {
                            "arc"
                        },
                        Some(*radius),
                    ),
                    _ => ("curve", None),
                };
                out.push(Element {
                    index: i,
                    kind,
                    radius,
                    centre: e.mid,
                    size: e.length,
                    name: None,
                    stability: None,
                });
            }
        }
    }
    Ok(out)
}

/// Fillet and chamfer subjects written with picks (`face_near`,
/// `edge_near`) in the statements of a body block, by range: the
/// candidates of [`pick_only_subjects`]. Syntax only, so a caller can skip
/// evaluating a file that has none.
pub fn picked_subjects(src: &str) -> Vec<TextRange> {
    let parse = makeshift_syntax::parse(src);
    parse
        .syntax()
        .descendants()
        .filter_map(ast::Command::cast)
        .filter(|c| {
            c.head()
                .is_some_and(|h| h.text() == "fillet" || h.text() == "chamfer")
        })
        .filter_map(|c| c.subject())
        .map(|e| trim(e.syntax()))
        .filter(|r| {
            let t = &src[*r];
            t.contains("face_near") || t.contains("edge_near") || t.contains(".near(")
        })
        .collect()
}

/// `check`'s lint (concept §3.10, T9): a fillet or chamfer subject that
/// can only be named by picks, the reference writer finding no generator
/// name or selector for its edges where it is used. One warning at each
/// such subject. Fails only if `src` itself does not evaluate.
pub fn pick_only_subjects(
    k: &mut dyn Kernel,
    src: &str,
    opts: &Options,
) -> Result<Vec<crate::Diagnostic>, Failure> {
    let ranges = picked_subjects(src);
    if ranges.is_empty() {
        return Ok(Vec::new());
    }
    crate::evaluate(k, src, opts)?;
    let parse = makeshift_syntax::parse(src);
    let mut out = Vec::new();
    for r in ranges {
        let Some(node) = parse
            .syntax()
            .descendants()
            .find(|n| Expr::can_cast(n.kind()) && trim(n) == r)
        else {
            continue;
        };
        let Some((body, stmt)) = body_statement(&node) else {
            continue;
        };
        let Ok(mut res) = resolve(k, src, opts, &body, stmt, &[(src[r].to_string(), r)]) else {
            continue;
        };
        let Some(Explained { result: Ok(rs), .. }) = res.pop() else {
            continue;
        };
        let pick_only = match &rs.name {
            Ok((_, st)) => *st == Stability::Pick,
            Err(_) => true,
        };
        if pick_only {
            out.push(
                crate::Diagnostic::warning(
                    format!(
                        "this subject can only be named by picks: `{}`; build the faces in this body, or name the feature",
                        &src[r]
                    ),
                    r,
                )
                .with_label("no generator name or selector names these edges")
                .with_help(
                    "a pick names edges by position, so it breaks when the model moves; `makeshift explain` shows what it resolves to",
                ),
            );
        }
    }
    Ok(out)
}
