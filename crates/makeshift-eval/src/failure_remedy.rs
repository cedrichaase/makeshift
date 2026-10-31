//! Remedies for evaluation failures (concept
//! `docs/design/reverse-engineering.md` §3.9, T14): when a fillet or
//! chamfer fails (the kernel rejects it, or the body check finds the result
//! invalid), `makeshift remedies` offers rewrites that make the file
//! evaluate, each verified by evaluating the rewritten source:
//!
//! - `fillet-earlier`: move the statement before the latest boolean of its
//!   body (`subtract`, `cut`, `join`, …) where it still works, with the
//!   value bindings it uses (the fix of log 2.1: round the top before
//!   `subtract channel`). Offered first.
//! - `fillet-split`: one statement per term of the subject (`a + b`), or
//!   per face pair of its edges as the reference writer names them, merging
//!   neighbours back while the file still evaluates.
//! - `fillet-smaller`: the largest radius in 0.1 mm steps below `r:` that
//!   works (bisection), flagged as changing geometry.
//!
//! For a chamfer the kinds are `chamfer-earlier`, `chamfer-split` and
//! `chamfer-smaller`. The work is bounded ([`MAX_EVALS`] evaluations in
//! all, without the edge-by-edge diagnosis) and deterministic.

use makeshift_kernel::Kernel;
use makeshift_syntax::ast::{self, AstNode};
use makeshift_syntax::{SyntaxKind, SyntaxNode, TextRange};

use crate::eval::trim;
use crate::intent::{Edit, apply_edits, dedent, line_hunks};
use crate::refwriter::{self, Stability};
use crate::remedy::Remedy;
use crate::{Failure, Options, Probe, ProbeValue};

/// Evaluations [`failure_remedies`] runs at most, over all failures.
pub const MAX_EVALS: usize = 40;
/// Earlier positions tried per statement.
const MAX_POSITIONS: usize = 3;
/// Terms or face pairs a statement is split into at most.
const MAX_TERMS: usize = 8;
/// Radii tried per statement at most.
const MAX_SMALLER: usize = 20;

/// The `rule` of these remedies.
pub const RULE: &str = "evaluation";

/// The verified remedies for the failed fillets and chamfers of `failure`
/// (the result of evaluating `src`), in source order of the failures, the
/// gentlest first for each: `*-earlier`, `*-split`, `*-smaller`.
pub fn failure_remedies(
    k: &mut dyn Kernel,
    src: &str,
    opts: &Options,
    failure: &Failure,
) -> Vec<Remedy> {
    let errors = failure.diagnostics.iter().filter(|d| d.is_error()).count();
    let parse = makeshift_syntax::parse(src);
    if !parse.errors().is_empty() || errors == 0 {
        return Vec::new();
    }
    let root = parse.syntax();
    let mut cx = Cx {
        k,
        src,
        opts,
        errors,
        left: MAX_EVALS,
    };
    let mut out: Vec<Remedy> = Vec::new();
    let mut done: Vec<TextRange> = Vec::new();
    for d in failure.diagnostics.iter().filter(|d| d.is_error()) {
        let Some(f) = failing(&root, d.range) else {
            continue;
        };
        if done.contains(&f.stmt_range) {
            continue;
        }
        done.push(f.stmt_range);
        let mut found = Vec::new();
        if let Some(r) = earlier(&mut cx, &f) {
            found.push(r);
        }
        if let Some(r) = split(&mut cx, &f) {
            found.push(r);
        }
        if let Some(r) = smaller(&mut cx, &f) {
            found.push(r);
        }
        out.extend(found);
    }
    out
}

/// The evaluation budget and what "works" means.
struct Cx<'a> {
    k: &'a mut dyn Kernel,
    src: &'a str,
    opts: &'a Options,
    /// Errors of the original evaluation.
    errors: usize,
    left: usize,
}

impl Cx<'_> {
    /// Whether `text` parses and evaluates with fewer errors than the
    /// original (none, when it had one). `None` once the budget is spent.
    fn works(&mut self, text: &str) -> Option<bool> {
        if self.left == 0 {
            return None;
        }
        if !makeshift_syntax::parse(text).errors().is_empty() {
            return Some(false);
        }
        self.left -= 1;
        Some(
            match crate::run_with(self.k, text, self.opts, None, false) {
                Ok(_) => true,
                Err(f) => {
                    self.errors > 1
                        && f.diagnostics.iter().filter(|d| d.is_error()).count() < self.errors
                }
            },
        )
    }
}

/// A failed fillet or chamfer statement, directly in its body's block.
struct Failing {
    op: &'static str,
    /// The size label: `r` or `d`.
    label: &'static str,
    body: String,
    /// The statement in the block (the command, or the binding around it).
    stmt: SyntaxNode,
    stmt_range: TextRange,
    cmd: ast::Command,
    /// The block's statements, in order.
    stmts: Vec<SyntaxNode>,
    index: usize,
}

fn failing(root: &SyntaxNode, range: TextRange) -> Option<Failing> {
    let cmd = root
        .descendants()
        .filter_map(ast::Command::cast)
        .find(|c| trim(c.syntax()) == range)?;
    let (op, label) = match cmd.head()?.text() {
        "fillet" => ("fillet", "r"),
        "chamfer" => ("chamfer", "d"),
        _ => return None,
    };
    let mut stmt = cmd.syntax().clone();
    if let Some(p) = stmt.parent()
        && p.kind() == SyntaxKind::BINDING_STMT
    {
        stmt = p;
    }
    let block = stmt.parent().filter(|p| p.kind() == SyntaxKind::BLOCK)?;
    let body = ast::Body::cast(block.parent()?)?;
    let body = body.name()?.text().to_string();
    let stmts: Vec<SyntaxNode> = block.children().filter(is_statement).collect();
    let index = stmts.iter().position(|s| *s == stmt)?;
    Some(Failing {
        op,
        label,
        body,
        stmt_range: trim(&stmt),
        stmt,
        cmd,
        stmts,
        index,
    })
}

fn is_statement(n: &SyntaxNode) -> bool {
    ast::Stmt::can_cast(n.kind())
}

/// The whole lines of `r`, with the newline after it.
fn line_span(src: &str, r: TextRange) -> (usize, usize) {
    let (s, e) = (usize::from(r.start()), usize::from(r.end()));
    let ls = src[..s].rfind('\n').map_or(0, |i| i + 1);
    let le = src[e..].find('\n').map_or(src.len(), |i| e + i + 1);
    (ls, le)
}

fn lines_of(src: &str, n: &SyntaxNode) -> String {
    let (a, b) = line_span(src, trim(n));
    let mut s = src[a..b].to_string();
    if !s.ends_with('\n') {
        s.push('\n');
    }
    s
}

fn line_no(src: &str, at: usize) -> usize {
    src[..at].matches('\n').count() + 1
}

fn edit(from: usize, to: usize, insert: String) -> Edit {
    Edit {
        range: TextRange::new((from as u32).into(), (to as u32).into()),
        insert,
    }
}

/// Names a statement refers to.
fn names_used(n: &SyntaxNode) -> Vec<String> {
    let mut v: Vec<String> = n
        .descendants()
        .filter(|d| d.kind() == SyntaxKind::NAME_REF)
        .map(|d| d.text().to_string().trim().to_string())
        .collect();
    v.sort();
    v.dedup();
    v
}

/// The name a binding statement binds, and whether its value is a plain
/// expression (a query), not a command that changes the body.
fn binding(n: &SyntaxNode) -> Option<(String, bool)> {
    let b = ast::Binding::cast(n.clone())?;
    let name = b.name()?.text().to_string();
    Some((name, b.command().is_none()))
}

/// A statement whose command is a boolean or a cut.
fn boolean(n: &SyntaxNode) -> Option<String> {
    let cmd = ast::Command::cast(n.clone())
        .or_else(|| ast::Binding::cast(n.clone()).and_then(|b| b.command()))?;
    let head = cmd.head()?.text().to_string();
    matches!(
        head.as_str(),
        "subtract" | "cut" | "join" | "intersect" | "hole" | "pocket"
    )
    .then_some(head)
}

fn kind(op: &str, what: &str) -> &'static str {
    match (op, what) {
        ("fillet", "earlier") => "fillet-earlier",
        ("fillet", "split") => "fillet-split",
        ("fillet", _) => "fillet-smaller",
        (_, "earlier") => "chamfer-earlier",
        (_, "split") => "chamfer-split",
        _ => "chamfer-smaller",
    }
}

/// A verified rewrite as a [`Remedy`].
fn remedy(
    src: &str,
    text: &str,
    f: &Failing,
    what: &str,
    title: String,
    detail: String,
    geometry: bool,
) -> Remedy {
    let edits = line_hunks(src, text);
    let kind = kind(f.op, what);
    let line = line_no(src, usize::from(f.stmt_range.start()));
    let code = edits
        .iter()
        .max_by_key(|e| e.insert.len())
        .map(|e| dedent(&e.insert))
        .unwrap_or_default();
    Remedy {
        id: format!("{kind}@{line}"),
        rule: RULE,
        kind,
        body: f.body.clone(),
        title,
        detail,
        code,
        edits,
        covers: vec![f.stmt_range],
        geometry,
    }
}

/// `fillet-earlier`: the statement (and the value bindings it uses) moved
/// before the latest boolean of the body where the file then evaluates.
fn earlier(cx: &mut Cx<'_>, f: &Failing) -> Option<Remedy> {
    let src = cx.src;
    let positions: Vec<usize> = (0..f.index)
        .rev()
        .filter(|&j| boolean(&f.stmts[j]).is_some())
        .take(MAX_POSITIONS)
        .collect();
    for j in positions {
        // the statements to move: the failing one and, transitively, the
        // value bindings between j and it that it uses
        let mut moved = vec![f.index];
        let mut need = names_used(&f.stmt);
        let mut ok = true;
        loop {
            let mut grew = false;
            for m in j..f.index {
                if moved.contains(&m) {
                    continue;
                }
                let Some((name, query)) = binding(&f.stmts[m]) else {
                    continue;
                };
                if !need.contains(&name) {
                    continue;
                }
                if !query {
                    ok = false;
                    break;
                }
                moved.push(m);
                need.extend(names_used(&f.stmts[m]));
                grew = true;
            }
            if !ok || !grew {
                break;
            }
        }
        if !ok {
            continue;
        }
        moved.sort();
        let (at, _) = line_span(src, trim(&f.stmts[j]));
        let block: String = moved.iter().map(|&m| lines_of(src, &f.stmts[m])).collect();
        let mut edits = vec![edit(at, at, block)];
        for &m in &moved {
            let (a, b) = line_span(src, trim(&f.stmts[m]));
            edits.push(edit(a, b, String::new()));
        }
        let text = apply_edits(src, &edits);
        match cx.works(&text) {
            Some(true) => {}
            Some(false) => continue,
            None => return None,
        }
        let head = boolean(&f.stmts[j]).unwrap_or_default();
        let target = src
            [usize::from(trim(&f.stmts[j]).start())..usize::from(trim(&f.stmts[j]).end())]
            .lines()
            .next()
            .unwrap_or("")
            .to_string();
        let jline = line_no(src, usize::from(trim(&f.stmts[j]).start()));
        let along: Vec<String> = moved
            .iter()
            .filter(|&&m| m != f.index)
            .filter_map(|&m| binding(&f.stmts[m]).map(|(n, _)| format!("`{n}`")))
            .collect();
        let detail = format!(
            "moves the `{}` before `{target}` (line {jline}){}, so it rounds the edges before the `{head}` cuts them; verified: the file evaluates",
            f.op,
            if along.is_empty() {
                String::new()
            } else {
                format!(" with {}", along.join(", "))
            }
        );
        return Some(remedy(
            src,
            &text,
            f,
            "earlier",
            format!("{} before `{target}`", f.op),
            detail,
            false,
        ));
    }
    None
}

/// The operands of a top-level `a + b + c`.
fn plus_terms(e: &ast::Expr, out: &mut Vec<String>) {
    if let ast::Expr::Bin(b) = e
        && b.op().is_some_and(|t| t.text() == "+")
        && let (Some(l), Some(r)) = (b.lhs(), b.rhs())
    {
        plus_terms(&l, out);
        plus_terms(&r, out);
        return;
    }
    out.push(e.syntax().text().to_string().trim().to_string());
}

/// `fillet-split`: one statement per term or face pair, neighbours merged
/// back while the file evaluates.
fn split(cx: &mut Cx<'_>, f: &Failing) -> Option<Remedy> {
    let src = cx.src;
    // a binding names the result: splitting would change what it names
    if f.stmt.kind() == SyntaxKind::BINDING_STMT {
        return None;
    }
    let subject = f.cmd.subject()?;
    let mut terms = Vec::new();
    plus_terms(&subject, &mut terms);
    let mut by = "the terms of its subject";
    if terms.len() < 2 {
        terms = face_pairs(cx, f, &subject)?;
        by = "face pair";
    }
    if terms.len() < 2 || terms.len() > MAX_TERMS {
        return None;
    }
    let cmd_range = trim(f.cmd.syntax());
    let subj_end = usize::from(trim(subject.syntax()).end());
    let tail = &src[subj_end..usize::from(cmd_range.end())];
    let (ls, le) = line_span(src, f.stmt_range);
    let line = &src[ls..le];
    let indent: String = line
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect();
    let render = |groups: &[Vec<String>]| -> String {
        let mut s = String::new();
        for g in groups {
            s.push_str(&format!("{indent}{} {}{tail}\n", f.op, g.join(" + ")));
        }
        apply_edits(src, &[edit(ls, le, s)])
    };
    let mut groups: Vec<Vec<String>> = terms.iter().map(|t| vec![t.clone()]).collect();
    if cx.works(&render(&groups)) != Some(true) {
        return None;
    }
    // merge neighbours back while it still works
    let mut merged: Vec<Vec<String>> = vec![groups.remove(0)];
    for g in groups {
        let mut trial = merged.clone();
        if let Some(last) = trial.last_mut() {
            last.extend(g.iter().cloned());
        }
        let rest: Vec<Vec<String>> = trial.clone();
        // the groups not yet merged stay one statement each
        let pending: Vec<Vec<String>> = terms
            .iter()
            .skip(rest.iter().map(|r| r.len()).sum())
            .map(|t| vec![t.clone()])
            .collect();
        let mut all = rest;
        all.extend(pending);
        match cx.works(&render(&all)) {
            Some(true) => merged = trial,
            _ => merged.push(g),
        }
    }
    if merged.len() < 2 {
        return None;
    }
    let text = render(&merged);
    let detail = format!(
        "splits the `{}` by {by} into {} statements, each verified in order; verified: the file evaluates",
        f.op,
        merged.len()
    );
    Some(remedy(
        src,
        &text,
        f,
        "split",
        format!("split the {} into {} statements", f.op, merged.len()),
        detail,
        false,
    ))
}

/// The subject's edges grouped by the pair of faces they bound, each group
/// named by the reference writer on the source before the statement.
fn face_pairs(cx: &mut Cx<'_>, f: &Failing, subject: &ast::Expr) -> Option<Vec<String>> {
    let src = cx.src;
    if cx.left == 0 {
        return None;
    }
    cx.left -= 1;
    let (cut, _) = line_span(src, f.stmt_range);
    let prefix = &src[..cut];
    let probe = Probe {
        body: f.body.clone(),
        bindings: Vec::new(),
        exprs: vec![subject.syntax().text().to_string().trim().to_string()],
    };
    let (outcome, res) = crate::evaluate_probe(cx.k, prefix, cx.opts, probe).ok()?;
    let Some(Ok(ProbeValue::Edges(edges))) = res.into_iter().next() else {
        return None;
    };
    let bi = outcome.bodies.iter().position(|b| b.name == f.body)?;
    let shape = outcome.bodies[bi].shape?;
    let nf = cx.k.faces(shape).ok()?.len() as u32;
    let face_edges: Vec<Vec<u32>> = (0..nf)
        .map(|fi| cx.k.face_edges(shape, fi).unwrap_or_default())
        .collect();
    let mut keys: Vec<Vec<u32>> = Vec::new();
    let mut groups: Vec<Vec<u32>> = Vec::new();
    for &e in &edges {
        let key: Vec<u32> = (0..nf)
            .filter(|&fi| face_edges[fi as usize].contains(&e))
            .collect();
        match keys.iter().position(|k| *k == key) {
            Some(i) => groups[i].push(e),
            None => {
                keys.push(key);
                groups.push(vec![e]);
            }
        }
    }
    if groups.len() < 2 || groups.len() > MAX_TERMS {
        return None;
    }
    let written = refwriter::write_references(cx.k, prefix, &outcome, bi, &groups).ok()?;
    written
        .into_iter()
        .map(|w| {
            w.ok()
                .filter(|w| w.stability != Stability::Pick && w.bindings.is_empty())
                .map(|w| w.reference)
        })
        .collect()
}

/// A size written as a literal: `2`, `2mm`, `0.5 mm`, `1cm`.
fn literal_mm(text: &str) -> Option<f64> {
    let t = text.trim();
    let (num, scale) = if let Some(n) = t.strip_suffix("mm") {
        (n, 1.0)
    } else if let Some(n) = t.strip_suffix("cm") {
        (n, 10.0)
    } else {
        (t, 1.0)
    };
    let v: f64 = num.trim().parse().ok()?;
    (v.is_finite() && v > 0.0).then_some(v * scale)
}

/// `fillet-smaller`: the largest size in 0.1 mm steps below the written
/// one that works, by bisection (assuming smaller sizes keep working).
fn smaller(cx: &mut Cx<'_>, f: &Failing) -> Option<Remedy> {
    let src = cx.src;
    let label = f
        .cmd
        .labels()
        .find(|l| l.name().is_some_and(|n| n.text() == f.label))?;
    let value = label.value()?;
    let vr = trim(value.syntax());
    let (vs, ve) = (usize::from(vr.start()), usize::from(vr.end()));
    let size = literal_mm(&src[vs..ve])?;
    // steps of 0.1mm strictly below the size
    let top = ((size - 1e-9) / 0.1).floor() as i64;
    if top < 1 {
        return None;
    }
    let with = |k: i64| -> String {
        let v = crate::value::fmt_num((k as f64) * 0.1);
        apply_edits(src, &[edit(vs, ve, format!("{v}mm"))])
    };
    let (mut lo, mut hi) = (0i64, top + 1);
    let mut tries = 0;
    while hi - lo > 1 && tries < MAX_SMALLER {
        let mid = (lo + hi) / 2;
        tries += 1;
        match cx.works(&with(mid)) {
            Some(true) => lo = mid,
            Some(false) => hi = mid,
            None => break,
        }
    }
    if lo < 1 {
        return None;
    }
    let v = crate::value::fmt_num((lo as f64) * 0.1);
    let text = with(lo);
    let detail = format!(
        "{} {}: {}mm instead of {}, the largest size in 0.1mm steps that works ({tries} sizes tried); verified: the file evaluates",
        f.op,
        f.label,
        v,
        &src[vs..ve]
    );
    Some(remedy(
        src,
        &text,
        f,
        "smaller",
        format!("{} {}: {v}mm", f.op, f.label),
        detail,
        true,
    ))
}
