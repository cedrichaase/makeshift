//! Syntax errors, source positions, and "did you mean" suggestions.

use rowan::{TextRange, TextSize};

/// A syntax error with a primary span (spec §14).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxError {
    /// Plain-language message, e.g. "label `r:` has no value".
    pub message: String,
    /// Primary span. May be empty (zero-width) at the end of a line or file.
    pub range: TextRange,
    /// Optional text shown under the caret of the primary span.
    pub label: Option<String>,
    /// Optional fix, shown as `help: ...`.
    pub help: Option<String>,
}

impl SyntaxError {
    pub fn new(message: impl Into<String>, range: TextRange) -> Self {
        Self {
            message: message.into(),
            range,
            label: None,
            help: None,
        }
    }

    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn with_help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }
}

impl std::fmt::Display for SyntaxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

/// Maps byte offsets to 1-based line and column numbers.
#[derive(Debug, Clone)]
pub struct LineIndex {
    /// Byte offset of the start of each line.
    starts: Vec<u32>,
}

impl LineIndex {
    pub fn new(text: &str) -> Self {
        let mut starts = vec![0];
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                starts.push(i as u32 + 1);
            }
        }
        Self { starts }
    }

    /// 0-based line of an offset.
    pub fn line(&self, offset: TextSize) -> usize {
        let off = u32::from(offset);
        match self.starts.binary_search(&off) {
            Ok(i) => i,
            Err(i) => i - 1,
        }
    }

    /// Byte offset where a 0-based line starts.
    pub fn line_start(&self, line: usize) -> TextSize {
        TextSize::from(self.starts[line])
    }

    /// 0-based line and 0-based column in characters.
    pub fn line_col(&self, text: &str, offset: TextSize) -> (usize, usize) {
        let line = self.line(offset);
        let start = self.starts[line] as usize;
        let col = text[start..usize::from(offset)].chars().count();
        (line, col)
    }

    pub fn line_count(&self) -> usize {
        self.starts.len()
    }
}

/// Levenshtein edit distance between two short strings.
pub fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// The closest candidate to `word`, if it is close enough to be a likely
/// typo.
pub fn did_you_mean<'a>(
    word: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    let limit = match word.chars().count() {
        0..=2 => 1,
        3..=5 => 2,
        _ => 3,
    };
    candidates
        .into_iter()
        .filter(|c| *c != word)
        .map(|c| (edit_distance(word, c), c))
        .filter(|(d, _)| *d <= limit)
        .min_by_key(|(d, c)| (*d, c.len()))
        .map(|(_, c)| c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distance() {
        assert_eq!(edit_distance("mmm", "mm"), 1);
        assert_eq!(edit_distance("kitten", "sitting"), 3);
        assert_eq!(did_you_mean("mmm", ["mm", "cm", "m"]), Some("mm"));
        assert_eq!(did_you_mean("xyz", ["mm", "deg"]), None);
    }

    #[test]
    fn line_index() {
        let text = "ab\ncd\n";
        let idx = LineIndex::new(text);
        assert_eq!(idx.line_col(text, 4.into()), (1, 1));
        assert_eq!(idx.line_col(text, 6.into()), (2, 0));
    }
}
