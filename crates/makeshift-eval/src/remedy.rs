//! `makeshift remedies` (spec §16.6, ADR 0006): what would fix the design
//! rules' findings, as rewrites of the source.
//!
//! A process rule that fails says what kind of change could fix it
//! ([`Fix`]): thicken a wall, turn the body for making, match the plate to
//! the stock. Each kind proposes candidate rewrites, and every candidate is
//! applied, formatted and evaluated before it is offered: it must
//! evaluate, the rule it was offered for must now pass for that body, and
//! no other rule may fail that passed before (the same verified-rewrite
//! pipeline as `intents`, ADR 0003).
//!
//! A rewrite that changes geometry links what it changed to the target
//! with `for:`, so the code says why the value is what it is (P2). Turning
//! the body (`make … rotate:`) changes no geometry.

use std::collections::BTreeSet;

use makeshift_kernel::Kernel;
use makeshift_make::{Derivation, Fix, ReqKind};
use makeshift_syntax::ast::{self, AstNode};
use makeshift_syntax::signatures::FOR_LABEL;
use makeshift_syntax::{SyntaxKind, SyntaxNode, TextRange};

use crate::eval::trim;
use crate::intent::{Edit, apply_edits, dedent, line_hunks, shifted_ranges};
use crate::{Failure, Options, Outcome};

/// A verified remedy.
#[derive(Clone, Debug, PartialEq)]
pub struct Remedy {
    /// `kind@line`: `thicken@16`, `orient@42`, `thickness@9`.
    pub id: String,
    /// The rule it fixes: `fdm/overhang`.
    pub rule: &'static str,
    /// `thicken`, `orient`, `thickness`.
    pub kind: &'static str,
    pub body: String,
    pub title: String,
    /// What it changes and what the check now says.
    pub detail: String,
    /// The main rewritten statement as it will read.
    pub code: String,
    /// The changes, formatted, in source order and non-overlapping.
    pub edits: Vec<Edit>,
    /// The source it is about, for highlighting.
    pub covers: Vec<TextRange>,
    /// Whether accepting it changes the geometry (it then links the change
    /// with `for:`).
    pub geometry: bool,
}

/// How many candidates [`remedies`] evaluates per finding at most.
const MAX_CANDIDATES: usize = 12;

/// The remedies for `src`'s findings, in the order of the findings, the
/// best of each first. Fails only if `src` itself doesn't evaluate.
pub fn remedies(k: &mut dyn Kernel, src: &str, opts: &Options) -> Result<Vec<Remedy>, Failure> {
    let outcome = crate::evaluate(k, src, opts)?;
    let parse = makeshift_syntax::parse(src);
    let root = parse.tree();
    let tree = root.syntax();
    let mut out: Vec<Remedy> = Vec::new();
    for (mi, m) in outcome.makes.iter().enumerate() {
        let body = outcome.bodies[m.body].name.clone();
        let Some(d) = derivation(&outcome, &body) else {
            continue;
        };
        let mut seen: BTreeSet<(&'static str, String)> = BTreeSet::new();
        for f in d.findings() {
            let Some(fix) = &f.fix else { continue };
            // one rewrite fixes every inner corner of the body
            let key = match fix {
                Fix::Radius { .. } => (f.rule, "radius".to_string()),
                _ => (f.rule, format!("{fix:?}")),
            };
            if !seen.insert(key) {
                continue;
            }
            let cands = match fix {
                Fix::Thicken { measured, needed } => {
                    thicken(src, tree, *measured, *needed, m.target.as_deref())
                }
                Fix::Orient if f.rule == "fdm/overhang" => {
                    // a hole printed on its side: a teardrop first, it
                    // keeps the orientation the loads were written for
                    let faces: Vec<u32> = d
                        .findings()
                        .filter(|g| g.rule == "fdm/overhang")
                        .flat_map(|g| g.faces.iter().copied())
                        .collect();
                    let mut c = teardrop(k, src, tree, &outcome, mi, &faces);
                    c.extend(orient(tree, &outcome, mi));
                    c
                }
                Fix::Orient => orient(tree, &outcome, mi),
                Fix::Thickness {
                    measured,
                    stock,
                    value,
                } => thickness(src, tree, *measured, *stock, *value, m.target.as_deref()),
                Fix::Radius { needed, value, .. } => {
                    let corners: Vec<(f64, [u32; 2])> = d
                        .findings()
                        .filter_map(|g| match (&g.fix, &g.faces[..]) {
                            (Some(Fix::Radius { measured, .. }), [a, b, ..]) => {
                                Some((*measured, [*a, *b]))
                            }
                            _ => None,
                        })
                        .collect();
                    radius(
                        k,
                        src,
                        tree,
                        &outcome,
                        m.body,
                        &corners,
                        *needed,
                        *value,
                        m.target.as_deref(),
                    )
                }
            };
            let mut found: Vec<(f64, Remedy)> = Vec::new();
            for c in cands.into_iter().take(MAX_CANDIDATES) {
                if let Some(r) = verify(k, src, opts, d, &body, f.rule, c) {
                    found.push(r);
                }
            }
            found.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, mut r) in found {
                let id = r.id.clone();
                let mut n = 1;
                while out.iter().any(|o| o.id == r.id) {
                    n += 1;
                    r.id = format!("{id}-{n}");
                }
                out.push(r);
            }
        }
    }
    Ok(out)
}

/// `src` with a remedy's edits applied.
pub fn apply(src: &str, r: &Remedy) -> String {
    apply_edits(src, &r.edits)
}

fn derivation<'o>(o: &'o Outcome, body: &str) -> Option<&'o Derivation> {
    o.intent
        .bodies
        .iter()
        .find(|b| b.body == body)
        .and_then(|b| b.derivation.as_ref())
}

/// A rewrite to try.
struct Candidate {
    kind: &'static str,
    edits: Vec<Edit>,
    /// The statement it is about.
    covers: TextRange,
    title: String,
    detail: String,
    geometry: bool,
    /// Lower ranks first.
    rank: f64,
    /// For orientation: the turn, to describe what it does to the loads.
    rotate: Option<[f64; 3]>,
}

fn verify(
    k: &mut dyn Kernel,
    src: &str,
    opts: &Options,
    before: &Derivation,
    body: &str,
    rule: &'static str,
    c: Candidate,
) -> Option<(f64, Remedy)> {
    let mut edits = c.edits;
    edits.sort_by_key(|e| e.range.start());
    let raw = apply_edits(src, &edits);
    let touched = shifted_ranges(&edits);
    let text = makeshift_fmt::format_ranges_text(&raw, &touched).ok()?;
    let after = crate::evaluate(k, &text, opts).ok()?;
    let d = derivation(&after, body)?;
    if d.findings().any(|f| f.rule == rule) {
        return None;
    }
    // nothing that passed before may fail now
    let failing = |d: &Derivation| -> BTreeSet<&'static str> {
        d.checks
            .iter()
            .filter(|c| c.outcome == makeshift_make::CheckOutcome::Fail)
            .map(|c| c.rule)
            .collect()
    };
    if !failing(d).is_subset(&failing(before)) {
        return None;
    }
    let mut detail = c.detail;
    if let Some(ch) = d.checks.iter().find(|ch| ch.rule == rule) {
        detail.push_str(&format!(
            "; verified: {}{}",
            ch.title,
            ch.note
                .as_ref()
                .map(|n| format!(", {n}"))
                .unwrap_or_default()
        ));
    }
    if let Some(r) = c.rotate {
        detail.push_str(&load_notes(before, d, r));
    }
    let edits = line_hunks(src, &text);
    let code = edits
        .iter()
        .find(|e| e.range.start() <= c.covers.end() && c.covers.start() <= e.range.end())
        .or_else(|| edits.iter().max_by_key(|e| e.insert.len()))
        .map(|e| dedent(&e.insert))
        .unwrap_or_default();
    let line = src[..usize::from(c.covers.start())].matches('\n').count() + 1;
    Some((
        c.rank,
        Remedy {
            id: format!("{}@{line}", c.kind),
            rule,
            kind: c.kind,
            body: body.to_string(),
            title: c.title,
            detail,
            code,
            edits,
            covers: vec![c.covers],
            geometry: c.geometry,
        },
    ))
}

/// What a turn does to the loads, from the report's orientation notes.
fn load_notes(before: &Derivation, after: &Derivation, _r: [f64; 3]) -> String {
    let mut out = String::new();
    for (a, b) in before.statuses.iter().zip(&after.statuses) {
        let o = |s: &makeshift_make::ReqStatus| {
            s.notes.iter().find_map(|n| {
                n.strip_prefix("orientation: as printed it runs ")
                    .map(str::to_string)
            })
        };
        if let (Some(x), Some(y)) = (o(a), o(b))
            && x != y
        {
            out.push_str(&format!(
                "; `{}` then runs {} (it ran {}); strength isn't checked",
                a.name,
                y.trim_end_matches(", where the layer bonds carry it"),
                x.trim_end_matches(", where the layer bonds carry it")
            ));
        }
    }
    out
}

// --- candidates ------------------------------------------------------------

/// A length literal of the source: `5mm`, or a bare number (mm).
struct Literal {
    range: TextRange,
    value: f64,
    /// `mm`, or empty for a bare number.
    unit: &'static str,
    /// The statement it is in (the innermost one).
    stmt: SyntaxNode,
    /// It is the default of a `param`.
    param: Option<String>,
    /// It is the whole value of a binding or `param`: its name.
    name: Option<String>,
}

fn literals(tree: &SyntaxNode) -> Vec<Literal> {
    let mut out = Vec::new();
    for t in tree
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| t.kind() == SyntaxKind::NUMBER)
    {
        let text = t.text();
        let (num, unit) = match text.strip_suffix("mm") {
            Some(n) => (n, "mm"),
            None if text.chars().all(|c| c.is_ascii_digit() || c == '.') => (text, ""),
            None => continue,
        };
        let Ok(value) = num.parse::<f64>() else {
            continue;
        };
        // a negative literal is `-` before it; leave those alone
        if t.prev_token()
            .map(|p| p.kind() == SyntaxKind::MINUS)
            .unwrap_or(false)
        {
            continue;
        }
        let Some(stmt) = t.parent_ancestors().find(is_statement) else {
            continue;
        };
        // a `for:` value or a header is no geometry
        if stmt.kind() == SyntaxKind::HEADER_STMT
            || t.parent_ancestors().take_while(|n| n != &stmt).any(|n| {
                n.kind() == SyntaxKind::LABEL && label_name(&n).as_deref() == Some(FOR_LABEL)
            })
        {
            continue;
        }
        let param = (stmt.kind() == SyntaxKind::PARAM_STMT)
            .then(|| ast::Param::cast(stmt.clone()))
            .flatten()
            .filter(|p| {
                p.value()
                    .is_some_and(|v| trim(v.syntax()) == t.text_range())
            })
            .and_then(|p| p.name())
            .map(|n| n.text().to_string());
        let name = param.clone().or_else(|| {
            ast::Binding::cast(stmt.clone())
                .filter(|b| {
                    b.value()
                        .is_some_and(|v| trim(v.syntax()) == t.text_range())
                })
                .and_then(|b| b.name())
                .map(|n| n.text().to_string())
        });
        out.push(Literal {
            range: t.text_range(),
            value,
            unit,
            stmt,
            param,
            name,
        });
    }
    out
}

fn is_statement(n: &SyntaxNode) -> bool {
    use SyntaxKind::*;
    matches!(
        n.kind(),
        PARAM_STMT | BINDING_STMT | COMMAND | SKETCH_STMT | EXPORT_STMT | HEADER_STMT
    ) && n
        .parent()
        .is_some_and(|p| matches!(p.kind(), BLOCK | SOURCE_FILE) || p.kind() == BINDING_STMT)
}

fn label_name(l: &SyntaxNode) -> Option<String> {
    ast::first_token(l).map(|t| t.text().to_string())
}

/// The statement's own labels (not those of nested expressions).
fn labels(stmt: &SyntaxNode) -> Vec<SyntaxNode> {
    let mut out: Vec<SyntaxNode> = stmt
        .children()
        .filter(|c| c.kind() == SyntaxKind::LABEL)
        .collect();
    // a binding's labels are on its command
    for c in stmt.children().filter(|c| c.kind() == SyntaxKind::COMMAND) {
        out.extend(c.children().filter(|c| c.kind() == SyntaxKind::LABEL));
    }
    out
}

/// The edit that links `stmt` to `to` with `for:`: a new label, or `to`
/// added to the one it has. `None` when it already links to it.
fn link(src: &str, stmt: &SyntaxNode, to: &str) -> Option<Edit> {
    let existing = labels(stmt)
        .into_iter()
        .find(|l| label_name(l).as_deref() == Some(FOR_LABEL));
    match existing {
        None => {
            let end = trim(stmt).end();
            Some(Edit {
                range: TextRange::empty(end),
                insert: format!(" for: {to}"),
            })
        }
        Some(l) => {
            let value = l.children().last()?;
            let r = trim(&value);
            let text = &src[r];
            let items: Vec<&str> = text
                .trim_start_matches('[')
                .trim_end_matches(']')
                .split(',')
                .map(str::trim)
                .collect();
            if items.contains(&to) {
                return None;
            }
            Some(Edit {
                range: r,
                insert: if text.starts_with('[') {
                    format!("{}, {to}]", text.trim_end_matches(']'))
                } else {
                    format!("[{text}, {to}]")
                },
            })
        }
    }
}

fn ceil1(v: f64) -> f64 {
    (v * 10.0 - 1e-9).ceil() / 10.0
}

fn what(src: &str, l: &Literal) -> String {
    match &l.name {
        Some(p) => format!("`{p}`"),
        None => format!("`{}`", &src[l.range]),
    }
}

/// A thin wall: raise a literal that measures the wall, or a `param` that
/// drives it, by what is missing, and link it to the target.
fn thicken(
    src: &str,
    tree: &SyntaxNode,
    measured: f64,
    needed: f64,
    target: Option<&str>,
) -> Vec<Candidate> {
    let lits = literals(tree);
    let mut out = Vec::new();
    // literals that are the wall, then params that may drive it
    let equal = lits
        .iter()
        .filter(|l| (l.value - measured).abs() < 0.02 && l.value > 0.0);
    let params = lits
        .iter()
        .filter(|l| l.param.is_some() && (l.value - measured).abs() >= 0.02 && l.value > 0.0);
    for (rank, l) in equal.chain(params).enumerate() {
        let mut tried = Vec::new();
        for v in [
            ceil1(l.value + (needed - measured)),
            ceil1(l.value * needed / measured),
        ] {
            if v <= l.value || tried.contains(&v) {
                continue;
            }
            tried.push(v);
            let mut edits = vec![Edit {
                range: l.range,
                insert: format!("{}{}", makeshift_make::num(v), l.unit),
            }];
            edits.extend(target.and_then(|t| link(src, &l.stmt, t)));
            out.push(Candidate {
                kind: "thicken",
                edits,
                covers: trim(&l.stmt),
                title: format!(
                    "raise {} from {} to {}{}",
                    what(src, l),
                    &src[l.range],
                    makeshift_make::num(v),
                    l.unit
                ),
                detail: format!(
                    "the wall measured {}mm; the printer needs {}mm",
                    makeshift_make::num((measured * 100.0).round() / 100.0),
                    makeshift_make::num(needed)
                ),
                geometry: true,
                rank: rank as f64 + (v - l.value) / l.value.max(1e-9) * 0.01,
                rotate: None,
            });
        }
    }
    out
}

/// Turns that put a different side on the bed.
const TURNS: &[[f64; 3]] = &[
    [-90.0, 0.0, 0.0],
    [90.0, 0.0, 0.0],
    [0.0, 90.0, 0.0],
    [0.0, -90.0, 0.0],
    [180.0, 0.0, 0.0],
];

/// An overhang (or a body too big for the bed): print it turned. Ranks
/// first the turns that keep each load's relation to the layers, then the
/// lower ones.
/// Inner corners a router's tool can't make (§16.6): sharp ones get one
/// `fillet` of the tool's radius, after the body's last statement, on a
/// verified reference to their edges; a fillet that is too small gets the
/// tool's radius.
#[allow(clippy::too_many_arguments)]
fn radius(
    k: &mut dyn Kernel,
    src: &str,
    tree: &SyntaxNode,
    o: &Outcome,
    body: usize,
    corners: &[(f64, [u32; 2])],
    needed: f64,
    value: Option<&str>,
    target: Option<&str>,
) -> Vec<Candidate> {
    let r_text = match (target, value) {
        (Some(t), Some(v)) => format!("{t}.{v}"),
        _ => format!("{}mm", makeshift_make::num(ceil1(needed))),
    };
    let mut out = Vec::new();
    // fillets that are there but too small: their radius literal
    let curved: Vec<f64> = corners
        .iter()
        .map(|(m, _)| *m)
        .filter(|m| *m > 0.0)
        .collect();
    for l in literals(tree) {
        let in_fillet = ast::Command::cast(l.stmt.clone())
            .or_else(|| l.stmt.children().find_map(ast::Command::cast))
            .and_then(|c| c.head())
            .is_some_and(|h| h.text() == "fillet");
        if in_fillet
            && l.value < needed
            && curved
                .iter()
                .any(|m| (l.value - m).abs() <= 0.15 * l.value.max(*m) + 0.05)
        {
            let mut edits = vec![Edit {
                range: l.range,
                insert: r_text.clone(),
            }];
            edits.extend(target.and_then(|t| link(src, &l.stmt, t)));
            out.push(Candidate {
                kind: "radius",
                edits,
                covers: trim(&l.stmt),
                title: format!("raise the fillet radius {} to {r_text}", &src[l.range]),
                detail: format!(
                    "the tool is {}mm across, so inner corners need r ≥ {}mm",
                    makeshift_make::num(needed * 2.0),
                    makeshift_make::num(needed)
                ),
                geometry: true,
                rank: 0.0,
                rotate: None,
            });
        }
    }
    let sharp: Vec<[u32; 2]> = corners
        .iter()
        .filter(|(m, _)| *m == 0.0)
        .map(|(_, f)| *f)
        .collect();
    if sharp.is_empty() {
        return out;
    }
    let Ok(w) = crate::refwriter::Writer::new(&*k, src, o, body, true) else {
        return out;
    };
    let mut edges = Vec::new();
    for pair in &sharp {
        match w.shared_edges(pair) {
            Ok(e) => edges.extend(e),
            Err(_) => return out,
        }
    }
    drop(w);
    let Ok(written) = crate::refwriter::write_reference(k, src, o, body, &edges, None) else {
        return out;
    };
    // after the body's last statement, at its indentation
    let name = &o.bodies[body].name;
    let Some(block) = tree
        .descendants()
        .filter_map(ast::Body::cast)
        .find(|b| b.name().is_some_and(|n| n.text() == name))
        .and_then(|b| b.block())
    else {
        return out;
    };
    let Some(last) = block.syntax().children().last() else {
        return out;
    };
    let at = trim(&last);
    let line_start = src[..usize::from(at.start())]
        .rfind('\n')
        .map_or(0, |i| i + 1);
    let indent: String = src[line_start..usize::from(at.start())]
        .chars()
        .take_while(|c| c.is_whitespace())
        .collect();
    let link = target.map(|t| format!(" for: {t}")).unwrap_or_default();
    let stmt = format!("fillet {} r: {r_text}{link}", written.reference);
    let mut edits: Vec<Edit> = written
        .bindings
        .iter()
        .map(|b| Edit {
            range: TextRange::empty(b.at),
            insert: b.text.clone(),
        })
        .collect();
    edits.push(Edit {
        range: TextRange::empty(at.end()),
        insert: format!("\n{indent}{stmt}"),
    });
    out.push(Candidate {
        kind: "radius",
        edits,
        covers: at,
        title: format!(
            "round {} inner corner{} to the tool's radius",
            sharp.len(),
            if sharp.len() == 1 { "" } else { "s" }
        ),
        detail: format!(
            "adds `{stmt}`: a {}mm tool leaves r = {}mm in inner corners anyway; a square corner for a mating part needs a dogbone instead",
            makeshift_make::num(needed * 2.0),
            makeshift_make::num(needed)
        ),
        geometry: true,
        rank: 1.0,
        rotate: None,
    });
    // where a square part must fit: dogbones instead of rounded corners
    if let Some(t) = target {
        let stmt = format!("dogbone {} d: {t}.tool for: {t}", written.reference);
        let mut edits: Vec<Edit> = written
            .bindings
            .iter()
            .map(|b| Edit {
                range: TextRange::empty(b.at),
                insert: b.text.clone(),
            })
            .collect();
        edits.push(Edit {
            range: TextRange::empty(at.end()),
            insert: format!("\n{indent}{stmt}"),
        });
        out.push(Candidate {
            kind: "dogbone",
            edits,
            covers: at,
            title: format!(
                "relieve {} inner corner{} with dogbones",
                sharp.len(),
                if sharp.len() == 1 { "" } else { "s" }
            ),
            detail: format!(
                "adds `{stmt}`: the tool cuts past each corner, so a square part fits in it"
            ),
            geometry: true,
            rank: 2.0,
            rotate: None,
        });
    }
    out
}

/// Holes printed on their side whose tops overhang (§16.6, phase 5): each
/// `circle` that swept one of `faces` becomes a `teardrop` pointing up as
/// made, all in one rewrite.
fn teardrop(
    k: &dyn Kernel,
    src: &str,
    tree: &SyntaxNode,
    o: &Outcome,
    mi: usize,
    faces: &[u32],
) -> Vec<Candidate> {
    let m = &o.makes[mi];
    let up = crate::manufacture::up_of(m.overrides.rotate.unwrap_or([0.0; 3]));
    let Ok(origins) = o.bodies[m.body].timeline.face_origins(k) else {
        return Vec::new();
    };
    let mut stmts: Vec<(TextRange, f64)> = Vec::new();
    for &f in faces {
        for origin in origins.get(f as usize).into_iter().flatten() {
            let Some((id, "circle")) = origin
                .key
                .split_once('.')
                .and_then(|(id, part)| Some((id.parse::<u32>().ok()?, part)))
            else {
                continue;
            };
            let Some(dims) = o.entity_dims.get(&id).filter(|d| d.kind == "circle") else {
                continue;
            };
            // up, seen in the sketch: where the point goes
            let (u, v) = (
                crate::geom::dot(up, dims.frame.u),
                crate::geom::dot(up, dims.frame.v),
            );
            if (u * u + v * v).sqrt() < 0.5 || stmts.iter().any(|(s, _)| *s == dims.stmt) {
                continue;
            }
            stmts.push((dims.stmt, v.atan2(u).to_degrees()));
        }
    }
    if stmts.is_empty() {
        return Vec::new();
    }
    let mut edits = Vec::new();
    for (stmt, tip) in &stmts {
        let Some(node) = tree.descendants().find(|n| trim(n) == *stmt) else {
            return Vec::new();
        };
        let Some(head) = node
            .descendants()
            .filter_map(ast::Command::cast)
            .next()
            .and_then(|c| c.head())
            .filter(|h| h.text() == "circle")
        else {
            return Vec::new();
        };
        edits.push(Edit {
            range: head.text_range(),
            insert: "teardrop".into(),
        });
        let tip = (tip * 1e6).round() / 1e6;
        if (tip - 90.0).abs() > 1e-9 {
            edits.push(Edit {
                range: TextRange::empty(stmt.end()),
                insert: format!(" tip: {}deg", makeshift_make::num(tip)),
            });
        }
        if let Some(t) = m.target.as_deref()
            && let Some(l) = link(src, &node, t)
        {
            edits.push(l);
        }
    }
    let first = stmts[0].0;
    vec![Candidate {
        kind: "teardrop",
        edits,
        covers: first,
        title: format!(
            "make {} a teardrop pointing up as printed",
            if stmts.len() == 1 {
                "the hole".to_string()
            } else {
                format!("{} holes", stmts.len())
            }
        ),
        detail: "its top rises at 45deg instead of bridging, so it prints without support; the circle's size stays".into(),
        geometry: true,
        rank: 0.0,
        rotate: None,
    }]
}

fn orient(tree: &SyntaxNode, o: &Outcome, mi: usize) -> Vec<Candidate> {
    let m = &o.makes[mi];
    let Some(stmt) = tree
        .descendants()
        .find(|n| n.kind() == SyntaxKind::COMMAND && trim(n) == m.range)
    else {
        return Vec::new();
    };
    let current = m.overrides.rotate.map(|r| r.map(f64::to_degrees));
    let rotate = labels(&stmt)
        .into_iter()
        .find(|l| label_name(l).as_deref() == Some("rotate"));
    let size = m.size;
    let loads: Vec<[f64; 3]> = m
        .requirements
        .iter()
        .filter_map(|r| match r.kind {
            ReqKind::Load { dir: Some(d), .. } => Some(d),
            _ => None,
        })
        .collect();
    let class = |d: [f64; 3], up: [f64; 3]| {
        let c = (d[0] * up[0] + d[1] * up[1] + d[2] * up[2]).abs();
        if c > 0.9 {
            0
        } else if c < 0.1 {
            1
        } else {
            2
        }
    };
    let up0 = up(current.unwrap_or([0.0; 3]));
    let mut out = Vec::new();
    for t in TURNS {
        if current.is_some_and(|c| c.iter().zip(t).all(|(a, b)| (a - b).abs() < 1e-9)) {
            continue;
        }
        let text = format!(
            "({}, {}, {})",
            makeshift_make::num(t[0]),
            makeshift_make::num(t[1]),
            makeshift_make::num(t[2])
        );
        let edit = match &rotate {
            Some(l) => match l.children().last() {
                Some(v) => Edit {
                    range: trim(&v),
                    insert: text.clone(),
                },
                None => continue,
            },
            None => Edit {
                range: TextRange::empty(trim(&stmt).end()),
                insert: format!(" rotate: {text}"),
            },
        };
        let u = up(*t);
        let changed = loads
            .iter()
            .filter(|d| class(**d, u) != class(**d, up0))
            .count();
        let height = size.map_or(0.0, |s| {
            (s[0] * u[0]).abs() + (s[1] * u[1]).abs() + (s[2] * u[2]).abs()
        });
        out.push(Candidate {
            kind: "orient",
            edits: vec![edit],
            covers: m.range,
            title: format!("make `{}` turned {text}", o.bodies[m.body].name),
            detail: format!(
                "no geometry change: the body is printed turned, {}mm tall",
                makeshift_make::num((height * 10.0).round() / 10.0)
            ),
            geometry: false,
            rank: changed as f64 * 1000.0 + height,
            rotate: Some(*t),
        });
    }
    out
}

/// The model direction that is up after turning by `deg` (degrees).
fn up(deg: [f64; 3]) -> [f64; 3] {
    crate::manufacture::up_of(deg.map(f64::to_radians))
}

/// A plate thicker or thinner than the stock: literals equal to its
/// thickness become the target's `thickness` (or the stock's value, in a
/// `param` default or when the target has several stocks), linked to the
/// target.
fn thickness(
    src: &str,
    tree: &SyntaxNode,
    measured: f64,
    stock: f64,
    value: Option<&'static str>,
    target: Option<&str>,
) -> Vec<Candidate> {
    let mut out = Vec::new();
    for (rank, l) in literals(tree)
        .into_iter()
        .filter(|l| (l.value - measured).abs() < 1e-6)
        .enumerate()
    {
        let by_name = match (value, target, &l.param) {
            (Some(v), Some(t), None) => Some(format!("{t}.{v}")),
            _ => None,
        };
        let insert = by_name
            .clone()
            .unwrap_or_else(|| format!("{}{}", makeshift_make::num(stock), l.unit));
        let mut edits = vec![Edit {
            range: l.range,
            insert: insert.clone(),
        }];
        edits.extend(target.and_then(|t| link(src, &l.stmt, t)));
        out.push(Candidate {
            kind: "thickness",
            edits,
            covers: trim(&l.stmt),
            title: format!("make {} the stock's thickness: {insert}", what(src, &l)),
            detail: format!(
                "the plate is {}mm; the stock is {}mm",
                makeshift_make::num(measured),
                makeshift_make::num(stock)
            ),
            geometry: true,
            rank: rank as f64 + if by_name.is_some() { 0.0 } else { 0.5 },
            rotate: None,
        });
    }
    out
}
