//! Range formatting: format only the statements an edit touched (spec §13
//! "Minimal edits: change only the tokens that need to change, then run the
//! formatter on the touched statements only").
//!
//! The unit is a statement's *head*: its first token to the end of the line
//! of its last token outside any block (continuation lines included,
//! trailing comment included), or an `else` / `else if` line. A touched
//! head is replaced by the same head of the canonical formatting of the
//! whole file, re-indented to where it stands. Everything else stays
//! byte-identical: other statements, blank lines, comments on their own
//! lines, the indentation of untouched lines.

use makeshift_syntax::ast::{AstNode, Stmt, first_token};
use makeshift_syntax::{SyntaxKind, SyntaxNode, TextRange, TextSize};

use crate::{FormatError, Options, format_with, header_last_token};

/// One replacement in the source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RangeEdit {
    pub range: TextRange,
    pub text: String,
}

/// A statement head (or `else` line) of a tree.
struct Unit {
    kind: SyntaxKind,
    range: TextRange,
}

fn units(root: &SyntaxNode, src: &str) -> Vec<Unit> {
    root.descendants()
        .filter(|n| {
            (Stmt::can_cast(n.kind()) && n.kind() != SyntaxKind::HEADER_STMT
                // a binding's command is part of the binding's head
                && !(n.kind() == SyntaxKind::COMMAND
                    && n.parent().is_some_and(|p| p.kind() == SyntaxKind::BINDING_STMT)))
                || n.kind() == SyntaxKind::ELSE_CLAUSE
        })
        .filter_map(|n| {
            let first = first_token(&n)?;
            let last = header_last_token(&n)?;
            let end = usize::from(last.text_range().end());
            let line_end = src[end..].find(['\n', '\r']).map_or(src.len(), |i| end + i);
            Some(Unit {
                kind: n.kind(),
                range: TextRange::new(first.text_range().start(), TextSize::from(line_end as u32)),
            })
        })
        .collect()
}

fn column(src: &str, at: TextSize) -> usize {
    let at = usize::from(at);
    at - src[..at].rfind('\n').map_or(0, |i| i + 1)
}

/// `text`'s lines after the first moved from column `from` to `to`.
fn reindent(text: &str, from: usize, to: usize) -> String {
    let mut out = String::with_capacity(text.len());
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
            let spaces = line.len() - line.trim_start_matches(' ').len();
            let keep = spaces.saturating_sub(from);
            if !line.trim().is_empty() {
                out.extend(std::iter::repeat_n(' ', to + keep));
            }
            out.push_str(line.trim_start_matches(' '));
        } else {
            out.push_str(line);
        }
    }
    out
}

/// The edits that format the statements overlapping `ranges` (a range
/// touching a statement's head counts, an empty range too). Refuses files
/// with syntax errors, like [`crate::format`].
pub fn format_ranges(src: &str, ranges: &[TextRange]) -> Result<Vec<RangeEdit>, FormatError> {
    format_ranges_with(src, ranges, &Options::default())
}

pub fn format_ranges_with(
    src: &str,
    ranges: &[TextRange],
    opts: &Options,
) -> Result<Vec<RangeEdit>, FormatError> {
    let formatted = format_with(src, opts)?;
    let before = units(&makeshift_syntax::parse(src).syntax(), src);
    let after = units(&makeshift_syntax::parse(&formatted).syntax(), &formatted);
    if before.len() != after.len() || before.iter().zip(&after).any(|(a, b)| a.kind != b.kind) {
        return Err(FormatError::Internal(
            "range formatting: the statements of the formatted file do not line up".into(),
        ));
    }
    let touched = |u: &Unit| {
        ranges
            .iter()
            .any(|r| r.start() <= u.range.end() && r.end() >= u.range.start())
    };
    let mut edits = Vec::new();
    for (a, b) in before.iter().zip(&after) {
        if !touched(a) {
            continue;
        }
        let text = reindent(
            &formatted[b.range],
            column(&formatted, b.range.start()),
            column(src, a.range.start()),
        );
        if text != src[a.range] {
            edits.push(RangeEdit {
                range: a.range,
                text,
            });
        }
    }
    // Heads never overlap (a block starts on a later line), but nested
    // units are visited parent first: keep them in source order.
    edits.sort_by_key(|e| e.range.start());
    let out = apply(src, &edits);
    // The splice must mean the same as the original: both format the same.
    match format_with(&out, opts) {
        Ok(f) if f == formatted => Ok(edits),
        _ => Err(FormatError::Internal(
            "range formatting would change the file's meaning".into(),
        )),
    }
}

/// Apply sorted, disjoint edits.
pub fn apply(src: &str, edits: &[RangeEdit]) -> String {
    let mut out = String::with_capacity(src.len());
    let mut last = 0usize;
    for e in edits {
        out.push_str(&src[last..usize::from(e.range.start())]);
        out.push_str(&e.text);
        last = usize::from(e.range.end());
    }
    out.push_str(&src[last..]);
    out
}

/// [`format_ranges`] applied to the source.
pub fn format_ranges_text(src: &str, ranges: &[TextRange]) -> Result<String, FormatError> {
    Ok(apply(src, &format_ranges(src, ranges)?))
}
