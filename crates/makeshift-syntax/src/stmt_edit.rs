//! Whole-statement edits for the GUI (spec §13): delete a feature, and
//! "delete dependants", which removes every statement that (transitively)
//! uses a deleted binding. Both work on whole lines and leave the rest of
//! the file byte-identical.

use std::collections::BTreeSet;

use crate::ast::{self, AstNode, Stmt, first_token, last_token};
use crate::names::{NameIndex, index};
use crate::{SyntaxKind, SyntaxNode, TextRange, TextSize};

/// A planned removal of whole lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removal {
    /// Line ranges to delete, sorted and disjoint.
    pub ranges: Vec<TextRange>,
    /// Names bound by the removed statements, which uses elsewhere lose.
    pub names: Vec<String>,
    /// The first line of each removed statement, for messages.
    pub statements: Vec<String>,
}

impl Removal {
    pub fn apply(&self, src: &str) -> String {
        let mut out = String::with_capacity(src.len());
        let mut last = 0usize;
        for r in &self.ranges {
            out.push_str(&src[last..usize::from(r.start())]);
            last = usize::from(r.end());
        }
        out.push_str(&src[last..]);
        out
    }
}

/// A statement node (a binding's command is part of its binding).
fn is_stmt(n: &SyntaxNode) -> bool {
    Stmt::can_cast(n.kind())
        && !(n.kind() == SyntaxKind::COMMAND
            && n.parent()
                .is_some_and(|p| p.kind() == SyntaxKind::BINDING_STMT))
}

/// The innermost statement whose text contains `offset`.
pub fn statement_at(root: &SyntaxNode, offset: TextSize) -> Option<SyntaxNode> {
    let mut best: Option<SyntaxNode> = None;
    for n in root.descendants().filter(is_stmt) {
        let (Some(a), Some(b)) = (first_token(&n), last_token(&n)) else {
            continue;
        };
        let r = TextRange::new(a.text_range().start(), b.text_range().end());
        if r.contains_inclusive(offset) {
            best = Some(n); // descendants() is preorder: later is deeper
        }
    }
    best
}

/// The statement containing a range (innermost).
fn statement_of(root: &SyntaxNode, r: TextRange) -> Option<SyntaxNode> {
    statement_at(root, r.start())
}

/// The statement owning the block a statement is in, if any.
fn parent_stmt(n: &SyntaxNode) -> Option<SyntaxNode> {
    n.ancestors().skip(1).find(is_stmt)
}

/// The statements of the block `n` is directly in.
fn siblings(n: &SyntaxNode) -> Vec<SyntaxNode> {
    match n.parent() {
        Some(p) if p.kind() == SyntaxKind::BLOCK => p.children().filter(is_stmt).collect(),
        _ => Vec::new(),
    }
}

fn line_start(src: &str, at: usize) -> usize {
    src[..at].rfind('\n').map_or(0, |i| i + 1)
}

fn line_end_incl(src: &str, at: usize) -> usize {
    src[at..].find('\n').map_or(src.len(), |i| at + i + 1)
}

fn is_blank(line: &str) -> bool {
    line.trim().is_empty()
}

/// The whole lines of a statement: its `##` doc comment lines above it, its
/// own lines and its block.
fn stmt_lines(src: &str, n: &SyntaxNode) -> Option<TextRange> {
    let first = first_token(n)?;
    let last = last_token(n)?;
    let mut start = line_start(src, usize::from(first.text_range().start()));
    while start > 0 {
        let prev = line_start(src, start - 1);
        if src[prev..start].trim_start().starts_with("##") {
            start = prev;
        } else {
            break;
        }
    }
    let end = line_end_incl(src, usize::from(last.text_range().end()));
    Some(TextRange::new((start as u32).into(), (end as u32).into()))
}

/// First line of a statement, trimmed, for messages.
fn first_line(src: &str, n: &SyntaxNode) -> String {
    let Some(t) = first_token(n) else {
        return String::new();
    };
    let s = usize::from(t.text_range().start());
    let e = src[s..].find('\n').map_or(src.len(), |i| s + i);
    src[s..e].trim_end().to_string()
}

/// Names bound inside `r` whose every binding is inside the removed ranges.
fn names_bound(idx: &NameIndex, removed: &[TextRange]) -> Vec<String> {
    let inside = |r: &TextRange| removed.iter().any(|x| x.contains_range(*r));
    let mut out: Vec<String> = Vec::new();
    for s in &idx.symbols {
        if !s.defs.is_empty() && s.defs.iter().all(inside) && !out.contains(&s.name) {
            out.push(s.name.clone());
        }
    }
    out
}

/// Turn a set of statements into line ranges: nested ones are dropped,
/// blank lines left doubled by a removal are collapsed.
fn plan(src: &str, root: &SyntaxNode, stmts: &[SyntaxNode]) -> Removal {
    let ranges: Vec<TextRange> = stmts.iter().filter_map(|n| stmt_lines(src, n)).collect();
    let mut merged = merge(ranges);
    // a removal between two blank lines (or after one at the end) takes
    // one of them along
    for r in merged.iter_mut() {
        let s = usize::from(r.start());
        let e = usize::from(r.end());
        let before_blank = s == 0 || is_blank(&src[line_start(src, s - 1)..s]);
        let after = &src[e..line_end_incl(src, e)];
        if before_blank && e < src.len() && is_blank(after) {
            *r = TextRange::new(r.start(), ((e + after.len()) as u32).into());
        } else if before_blank && e == src.len() && s > 0 {
            *r = TextRange::new((line_start(src, s - 1) as u32).into(), r.end());
        }
    }
    let merged = merge(merged);
    let idx = index(&ast::SourceFile::cast(root.clone()).expect("root"));
    let names = names_bound(&idx, &merged);
    let mut statements: Vec<(TextSize, String)> = stmts
        .iter()
        .filter(|n| {
            !stmts
                .iter()
                .any(|o| o != *n && o.text_range().contains_range(n.text_range()))
        })
        .map(|n| (n.text_range().start(), first_line(src, n)))
        .collect();
    statements.sort();
    Removal {
        ranges: merged,
        names,
        statements: statements.into_iter().map(|(_, s)| s).collect(),
    }
}

/// Sort and join overlapping or touching ranges.
fn merge(mut ranges: Vec<TextRange>) -> Vec<TextRange> {
    ranges.sort_by_key(|r| (r.start(), std::cmp::Reverse(r.end())));
    let mut merged: Vec<TextRange> = Vec::new();
    for r in ranges {
        match merged.last_mut() {
            Some(m) if r.start() <= m.end() => {
                if r.end() > m.end() {
                    *m = TextRange::new(m.start(), r.end());
                }
            }
            _ => merged.push(r),
        }
    }
    merged
}

/// Add the statements whose blocks would be left empty, until none is.
fn close_empty_blocks(set: &mut Vec<SyntaxNode>) -> bool {
    let mut grew = false;
    loop {
        let mut added = false;
        let current = set.clone();
        for n in &current {
            let sib = siblings(n);
            if sib.is_empty() {
                continue;
            }
            let all_gone = sib.iter().all(|s| {
                current
                    .iter()
                    .any(|c| c.text_range().contains_range(s.text_range()))
            });
            if all_gone
                && let Some(p) = parent_stmt(n)
                && !set.contains(&p)
            {
                set.push(p);
                added = true;
            }
        }
        if !added {
            return grew;
        }
        grew = true;
    }
}

/// Delete the statement at `offset` (spec §13 "Delete a feature"): its
/// lines, its block and its `##` doc comment. A statement that is the
/// only one of its block takes the block's owner along (a block cannot be
/// empty). Uses of the names it binds are left alone: they become errors
/// that the user fixes or resolves with [`dependants`].
pub fn delete_statement(src: &str, offset: TextSize) -> Result<Removal, String> {
    let parse = crate::parse(src);
    let root = parse.syntax();
    let Some(stmt) = statement_at(&root, offset) else {
        return Err("no statement here to delete".into());
    };
    if stmt.kind() == SyntaxKind::HEADER_STMT {
        return Err("the `makeshift` header cannot be deleted".into());
    }
    let mut set = vec![stmt];
    close_empty_blocks(&mut set);
    Ok(plan(src, &root, &set))
}

/// Every statement that uses `name` where it is not bound (because its
/// binding was deleted), and transitively every statement that uses a name
/// bound by one of those, and the owners of blocks this leaves empty.
pub fn dependants(src: &str, name: &str) -> Result<Removal, String> {
    let parse = crate::parse(src);
    if let Some(e) = parse.errors().first() {
        return Err(format!("fix the syntax error first: {}", e.message));
    }
    let root = parse.syntax();
    let idx = index(&parse.tree());
    let mut set: Vec<SyntaxNode> = Vec::new();
    for (n, r) in &idx.unresolved {
        if n == name
            && let Some(s) = statement_of(&root, *r)
            && !set.contains(&s)
        {
            set.push(s);
        }
    }
    if set.is_empty() {
        return Err(format!("nothing uses `{name}` any more"));
    }
    // transitive closure over the symbols the removed statements bind
    loop {
        let removed: Vec<TextRange> = set.iter().map(|n| n.text_range()).collect();
        let inside = |r: TextRange| removed.iter().any(|x| x.contains_range(r));
        let lost: BTreeSet<usize> = idx
            .occurrences
            .iter()
            .filter(|o| o.def && inside(o.range))
            .map(|o| o.symbol)
            .collect();
        let mut added = false;
        for o in &idx.occurrences {
            if o.def || !lost.contains(&o.symbol) || inside(o.range) {
                continue;
            }
            // a symbol bound in several branches survives if one binding does
            let defs = &idx.symbols[o.symbol].defs;
            if !defs.iter().all(|d| inside(*d)) {
                continue;
            }
            if let Some(s) = statement_of(&root, o.range)
                && !set.contains(&s)
            {
                set.push(s);
                added = true;
            }
        }
        added |= close_empty_blocks(&mut set);
        if !added {
            break;
        }
    }
    Ok(plan(src, &root, &set))
}

/// Uses of any of `names` that resolve to nothing, as (name, range).
pub fn unresolved_uses(src: &str, names: &[String]) -> Vec<(String, TextRange)> {
    let idx = index(&crate::parse(src).tree());
    idx.unresolved
        .into_iter()
        .filter(|(n, _)| names.contains(n))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "\
makeshift 0.1

param w = 4mm

sketch s on: xy
  r = rect size: (10, w)
  c = circle d: 2

body b
  l = extrude s by: 5
  ## the pocket
  cut1 = cut c depth: 2
  fillet cut1.edges r: 0.5
  chamfer edge(l.side(r.top), cut1.floor) d: 0.2
  extrude s by: 1

export b
";

    fn at(src: &str, needle: &str) -> TextSize {
        TextSize::from(src.find(needle).expect(needle) as u32)
    }

    #[test]
    fn deletes_a_feature_line_with_its_doc_comment() {
        let d = delete_statement(SRC, at(SRC, "cut c depth")).unwrap();
        let out = d.apply(SRC);
        assert!(!out.contains("cut1 = cut"), "{out}");
        assert!(!out.contains("## the pocket"));
        assert!(out.contains("fillet cut1.edges"));
        assert_eq!(d.names, vec!["cut1".to_string()]);
        assert_eq!(d.statements, vec!["cut1 = cut c depth: 2".to_string()]);
        // the rest is byte-identical
        assert_eq!(
            out,
            SRC.replace("  ## the pocket\n  cut1 = cut c depth: 2\n", "")
        );
    }

    #[test]
    fn dependants_are_removed_transitively() {
        let deleted = delete_statement(SRC, at(SRC, "cut1 =")).unwrap().apply(SRC);
        let unresolved = unresolved_uses(&deleted, &["cut1".into()]);
        assert_eq!(unresolved.len(), 2);
        let d = dependants(&deleted, "cut1").unwrap();
        let out = d.apply(&deleted);
        assert!(!out.contains("fillet"), "{out}");
        assert!(!out.contains("chamfer"), "{out}");
        assert!(out.contains("extrude s by: 1"));
        assert!(crate::parse(&out).errors().is_empty());
        assert!(unresolved_uses(&out, &["cut1".into()]).is_empty());
    }

    #[test]
    fn deleting_a_sketch_entity_and_its_users() {
        let deleted = delete_statement(SRC, at(SRC, "r = rect"))
            .unwrap()
            .apply(SRC);
        let d = dependants(&deleted, "r").unwrap();
        assert_eq!(
            d.statements,
            vec!["chamfer edge(l.side(r.top), cut1.floor) d: 0.2".to_string()]
        );
    }

    #[test]
    fn deleting_a_body_takes_its_export_as_dependant() {
        let d = delete_statement(SRC, at(SRC, "body b")).unwrap();
        let out = d.apply(SRC);
        assert!(!out.contains("extrude"));
        assert_eq!(d.names.iter().filter(|n| *n == "b").count(), 1);
        let dd = dependants(&out, "b").unwrap();
        let out = dd.apply(&out);
        assert!(!out.contains("export"), "{out}");
        assert!(crate::parse(&out).errors().is_empty(), "{out}");
    }

    #[test]
    fn transitive_through_bindings_and_empty_blocks() {
        let src = "\
sketch s on: xy
  c = circle d: 2

body a
  e = extrude s by: 1

export a
";
        let deleted = delete_statement(src, at(src, "c = circle")).unwrap();
        // the only entity: the sketch goes with it
        assert_eq!(deleted.statements, vec!["sketch s on: xy".to_string()]);
        let out = deleted.apply(src);
        let d = dependants(&out, "s").unwrap();
        // `e` uses s; body a is then empty; `export a` uses a
        let out2 = d.apply(&out);
        assert_eq!(out2.trim(), "", "{out2:?}");
    }

    #[test]
    fn delete_refuses_header_and_nothing() {
        assert!(delete_statement(SRC, 2.into()).is_err());
        assert!(dependants(SRC, "nope").is_err());
    }

    #[test]
    fn corpus_every_statement_deletes_cleanly() {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_none_or(|e| e != "shift") {
                continue;
            }
            let src = std::fs::read_to_string(&p).unwrap();
            let root = crate::parse(&src).syntax();
            for n in root.descendants().filter(is_stmt) {
                if n.kind() == SyntaxKind::HEADER_STMT {
                    continue;
                }
                let at = first_token(&n).unwrap().text_range().start();
                let d = delete_statement(&src, at).unwrap();
                let out = d.apply(&src);
                let parsed = crate::parse(&out);
                assert!(
                    parsed.errors().is_empty(),
                    "{}: deleting `{}`: {:?}\n{out}",
                    p.display(),
                    first_line(&src, &n),
                    parsed.errors()
                );
                for name in &d.names {
                    if let Ok(dd) = dependants(&out, name) {
                        let out2 = dd.apply(&out);
                        assert!(crate::parse(&out2).errors().is_empty(), "{}", p.display());
                        assert!(unresolved_uses(&out2, std::slice::from_ref(name)).is_empty());
                    }
                }
            }
        }
    }
}
