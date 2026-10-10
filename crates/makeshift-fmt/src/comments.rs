//! Comment placement (spec §12.8).
//!
//! Every comment is either *trailing* (code precedes it on its line; it is
//! anchored to the last significant token before it) or *own-line*. Own-line
//! comments are handed out in source order to whatever the formatter emits
//! next: a statement, a continuation label, a list element, or the end of a
//! block. Each comment is consumed exactly once.

use std::collections::{HashMap, VecDeque};

use makeshift_syntax::{LineIndex, SyntaxKind, SyntaxNode, TextRange, TextSize};

#[derive(Debug, Clone)]
pub struct Comment {
    pub range: TextRange,
    /// 0-based source line.
    pub line: usize,
    /// 0-based source column.
    pub col: usize,
    /// Normalised text.
    pub text: String,
}

pub struct Comments {
    own_line: VecDeque<Comment>,
    trailing: HashMap<TextSize, Vec<Comment>>,
    /// Start offsets of all significant tokens, sorted.
    token_starts: Vec<TextSize>,
}

/// `#text` → `# text`, trailing whitespace removed. Doc comments (`##`)
/// keep both hashes.
pub fn normalize_comment(raw: &str) -> String {
    let raw = raw.trim_end();
    let hashes = raw.len() - raw.trim_start_matches('#').len();
    let (marks, rest) = raw.split_at(hashes);
    if rest.is_empty() || rest.starts_with(' ') {
        raw.to_string()
    } else {
        format!("{marks} {rest}")
    }
}

impl Comments {
    pub fn new(root: &SyntaxNode, src: &str, lines: &LineIndex) -> Self {
        let mut own_line = VecDeque::new();
        let mut trailing: HashMap<TextSize, Vec<Comment>> = HashMap::new();
        let mut token_starts = Vec::new();
        let mut last_sig_end: Option<TextSize> = None;
        let mut line_has_code = false;
        for tok in root
            .descendants_with_tokens()
            .filter_map(|e| e.into_token())
        {
            match tok.kind() {
                SyntaxKind::COMMENT => {
                    let (line, col) = lines.line_col(src, tok.text_range().start());
                    let c = Comment {
                        range: tok.text_range(),
                        line,
                        col,
                        text: normalize_comment(tok.text()),
                    };
                    match last_sig_end {
                        Some(anchor) if line_has_code => {
                            trailing.entry(anchor).or_default().push(c)
                        }
                        _ => own_line.push_back(c),
                    }
                }
                SyntaxKind::NEWLINE => line_has_code = false,
                SyntaxKind::WHITESPACE => {
                    if tok.text().contains('\n') {
                        line_has_code = false;
                    }
                }
                _ => {
                    token_starts.push(tok.text_range().start());
                    last_sig_end = Some(tok.text_range().end());
                    line_has_code = true;
                }
            }
        }
        Self {
            own_line,
            trailing,
            token_starts,
        }
    }

    /// Own-line comments that come before `offset`.
    pub fn take_leading(&mut self, offset: TextSize) -> Vec<Comment> {
        let mut out = Vec::new();
        while self
            .own_line
            .front()
            .is_some_and(|c| c.range.start() < offset)
        {
            out.push(self.own_line.pop_front().unwrap());
        }
        out
    }

    /// Own-line comments after the end of a block: those before the next
    /// token that are indented at least `min_col`.
    pub fn take_block_trailing(&mut self, block_end: TextSize, min_col: usize) -> Vec<Comment> {
        let next = self.next_token_start(block_end);
        let mut out = Vec::new();
        while let Some(c) = self.own_line.front() {
            if next.is_some_and(|n| c.range.start() >= n) || c.col < min_col {
                break;
            }
            out.push(self.own_line.pop_front().unwrap());
        }
        out
    }

    /// All remaining own-line comments.
    pub fn take_rest(&mut self) -> Vec<Comment> {
        self.own_line.drain(..).collect()
    }

    pub fn has_trailing(&self, anchor_end: TextSize) -> bool {
        self.trailing.contains_key(&anchor_end)
    }

    pub fn take_trailing(&mut self, anchor_end: TextSize) -> Vec<Comment> {
        self.trailing.remove(&anchor_end).unwrap_or_default()
    }

    pub fn is_empty(&self) -> bool {
        self.own_line.is_empty() && self.trailing.is_empty()
    }

    fn next_token_start(&self, after: TextSize) -> Option<TextSize> {
        let i = self.token_starts.partition_point(|&s| s < after);
        self.token_starts.get(i).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize() {
        assert_eq!(normalize_comment("#x"), "# x");
        assert_eq!(normalize_comment("## doc"), "## doc");
        assert_eq!(normalize_comment("##doc  "), "## doc");
        assert_eq!(normalize_comment("#"), "#");
        assert_eq!(normalize_comment("#   indented"), "#   indented");
    }
}
