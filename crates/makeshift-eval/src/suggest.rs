//! `makeshift fmt --suggest-refs` (spec §8): for every fragile pick
//! (`body.face_near(p)`, `body.edge_near(p)`), the most stable reference
//! that names the same faces or edges at the pick's point of use.
//!
//! A pick resolves against the body's state where it is used, and later
//! features may consume what it picked (a fillet replaces its edge). So
//! each pick is resolved in a copy of the source cut off just before its
//! statement in the body block: the end of that body is then the point of
//! use, and [`crate::refwriter`] finds and verifies a reference there. The
//! cut-off text is a prefix of the source, so offsets (lazy bindings) are
//! valid in the original.

use makeshift_kernel::Kernel;
use makeshift_syntax::ast::{self, AstNode, Expr};
use makeshift_syntax::{SyntaxKind, SyntaxNode, TextRange, TextSize};

use crate::eval::trim;
use crate::refwriter::{self, BindingInsert, Stability};
use crate::{Failure, Options, Probe, ProbeValue};

/// A more stable reference for one pick.
#[derive(Clone, Debug, PartialEq)]
pub struct Replacement {
    pub reference: String,
    pub stability: Stability,
    /// Lazy bindings to insert first (spec §13), e.g. `cut1 = `.
    pub bindings: Vec<BindingInsert>,
}

/// One pick in the source and what could replace it.
#[derive(Clone, Debug, PartialEq)]
pub struct RefSuggestion {
    /// The pick expression, `b.edge_near((10, 0, 5))`.
    pub range: TextRange,
    pub pick: String,
    /// The replacement, or why there is none.
    pub replacement: Result<Replacement, String>,
}

const PICKS: &[&str] = &["face_near", "edge_near"];

/// Suggestions for every pick in `src`, in source order. Fails only if
/// `src` itself does not evaluate.
pub fn suggest_refs(
    k: &mut dyn Kernel,
    src: &str,
    opts: &Options,
) -> Result<Vec<RefSuggestion>, Failure> {
    crate::evaluate(k, src, opts)?;
    let parse = makeshift_syntax::parse(src);
    let mut out = Vec::new();
    for node in parse.syntax().descendants() {
        let Some(Expr::Call(call)) = Expr::cast(node.clone()) else {
            continue;
        };
        let Some(Expr::Member(m)) = call.callee() else {
            continue;
        };
        if !m.name().is_some_and(|n| PICKS.contains(&n.text())) {
            continue;
        }
        let range = trim(call.syntax());
        out.push(RefSuggestion {
            range,
            pick: src[range].to_string(),
            replacement: suggest_one(k, src, opts, call.syntax(), range),
        });
    }
    Ok(out)
}

fn suggest_one(
    k: &mut dyn Kernel,
    src: &str,
    opts: &Options,
    pick: &SyntaxNode,
    range: TextRange,
) -> Result<Replacement, String> {
    let (body, stmt) = body_statement(pick)
        .ok_or("the pick is not in a statement of a body block (a `def` or top level)")?;
    // the source up to the start of the pick's statement's line
    let start = usize::from(stmt.start());
    let cut = src[..start].rfind('\n').map_or(0, |i| i + 1);
    let prefix = &src[..cut];
    let probe = Probe {
        body: body.clone(),
        bindings: Vec::new(),
        exprs: vec![src[range].to_string()],
    };
    let (outcome, results) = crate::evaluate_probe(k, prefix, opts, probe)
        .map_err(|f| format!("the source before the pick does not evaluate: {f}"))?;
    let bi = outcome
        .bodies
        .iter()
        .position(|b| b.name == body)
        .ok_or_else(|| format!("body `{body}` was not evaluated"))?;
    let found = results
        .into_iter()
        .next()
        .ok_or("the pick's body was never reached")?
        .map_err(|e| format!("the pick does not resolve on its own: {e}"))?;
    let r = match found {
        ProbeValue::Edges(edges) => {
            let w = refwriter::write_reference(k, prefix, &outcome, bi, &edges, None)?;
            Replacement {
                reference: w.reference,
                stability: w.stability,
                bindings: w.bindings,
            }
        }
        ProbeValue::Faces(faces) => {
            let w = refwriter::write_face_reference(k, prefix, &outcome, bi, &faces)?;
            Replacement {
                reference: w.reference,
                stability: w.stability,
                bindings: w.bindings,
            }
        }
        ProbeValue::Other(t) => return Err(format!("the pick is {t}, not faces or edges")),
    };
    if r.stability == Stability::Pick {
        return Err("only a pick names it".into());
    }
    Ok(r)
}

/// The body (by name) and the range of the statement directly in its
/// block that contains `node`, if `node` is inside a body.
pub(crate) fn body_statement(node: &SyntaxNode) -> Option<(String, TextRange)> {
    let mut cur = node.clone();
    while let Some(parent) = cur.parent() {
        if parent.kind() == SyntaxKind::BLOCK
            && let Some(owner) = parent.parent()
        {
            if let Some(b) = ast::Body::cast(owner.clone()) {
                let name = b.name()?.text().to_string();
                return Some((name, trim(&cur)));
            }
            if owner.kind() == SyntaxKind::DEF_STMT {
                return None;
            }
        }
        cur = parent;
    }
    None
}

/// The text with every suggestion applied (bindings first, deduplicated).
/// Suggestions whose binding would clash with another one's are skipped.
pub fn apply(src: &str, suggestions: &[RefSuggestion]) -> String {
    let mut edits: Vec<(TextSize, TextSize, String)> = Vec::new();
    let mut inserts: Vec<&BindingInsert> = Vec::new();
    for s in suggestions {
        let Ok(r) = &s.replacement else { continue };
        let clash = r
            .bindings
            .iter()
            .any(|b| inserts.iter().any(|i| (i.at == b.at) != (i.text == b.text)));
        if clash {
            continue;
        }
        for b in &r.bindings {
            if !inserts.contains(&b) {
                inserts.push(b);
            }
        }
        edits.push((s.range.start(), s.range.end(), r.reference.clone()));
    }
    for b in inserts {
        edits.push((b.at, b.at, b.text.clone()));
    }
    // back to front, so earlier offsets stay valid
    edits.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    let mut out = src.to_string();
    for (a, b, t) in edits {
        out.replace_range(usize::from(a)..usize::from(b), &t);
    }
    out
}
