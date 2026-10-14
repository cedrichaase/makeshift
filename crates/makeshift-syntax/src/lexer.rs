//! The lexer (spec §2).
//!
//! Produces a flat token stream that covers every byte of the input
//! (trivia included), plus zero-width `INDENT` / `DEDENT` tokens and
//! `NEWLINE` tokens at the end of each logical line.
//!
//! Layout rules:
//! - Blank and comment-only lines are trivia and never change indentation.
//! - Inside `()` and `[]`, line breaks are trivia (implicit line joining).
//! - A line that starts with `IDENT :` and is indented deeper than the
//!   current block is a *continuation line* (§3.3): it produces no
//!   `INDENT`, so the parser sees `NEWLINE label...` directly.
//! - Inside brackets, a line that can only be a statement (it starts with a
//!   statement keyword or with `name =`) means a bracket was left open. The
//!   lexer closes the logical line there so the parser can report the
//!   unclosed bracket and keep going.

use rowan::{TextRange, TextSize};

use crate::SyntaxKind::{self, *};
use crate::diagnostic::{SyntaxError, did_you_mean};

/// Unit suffixes allowed on numbers (spec §2).
pub const UNITS: &[&str] = &[
    "mm", "cm", "m", "in", "deg", "rad", "turn", "N", "kN", "Nm", "g", "kg", "degC",
];

/// A lexed token: its kind and its byte range in the source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token {
    pub kind: SyntaxKind,
    pub range: TextRange,
}

/// Tokenises `src`. Never fails: problems are reported as errors and the
/// offending text is still covered by some token.
pub fn lex(src: &str) -> (Vec<Token>, Vec<SyntaxError>) {
    let mut lx = Lexer {
        src,
        bytes: src.as_bytes(),
        pos: 0,
        tokens: Vec::new(),
        errors: Vec::new(),
        indents: vec![0],
        brackets: 0,
        line_has_code: false,
    };
    lx.run();
    (lx.tokens, lx.errors)
}

struct Lexer<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    tokens: Vec<Token>,
    errors: Vec<SyntaxError>,
    /// Indentation widths of the open blocks.
    indents: Vec<usize>,
    /// Number of open brackets.
    brackets: usize,
    /// Whether the current logical line has produced a significant token.
    line_has_code: bool,
}

fn range(start: usize, end: usize) -> TextRange {
    TextRange::new(TextSize::from(start as u32), TextSize::from(end as u32))
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

impl Lexer<'_> {
    fn peek(&self, k: usize) -> u8 {
        self.bytes.get(self.pos + k).copied().unwrap_or(0)
    }

    fn push(&mut self, kind: SyntaxKind, start: usize, end: usize) {
        if !kind.is_trivia() && kind != NEWLINE {
            self.line_has_code = true;
        }
        self.tokens.push(Token {
            kind,
            range: range(start, end),
        });
    }

    fn error(&mut self, err: SyntaxError) {
        self.errors.push(err);
    }

    fn run(&mut self) {
        while self.pos < self.bytes.len() {
            self.line_start();
            self.line_rest();
        }
        let end = self.bytes.len();
        if self.line_has_code {
            self.push(NEWLINE, end, end);
            self.line_has_code = false;
        }
        while self.indents.len() > 1 {
            self.indents.pop();
            self.push(DEDENT, end, end);
        }
    }

    /// Leading whitespace of a physical line, and the indentation tokens.
    fn line_start(&mut self) {
        let start = self.pos;
        let mut width = 0;
        let mut tab_at = None;
        while matches!(self.peek(0), b' ' | b'\t') {
            if self.peek(0) == b'\t' {
                tab_at.get_or_insert(self.pos);
                width += 2;
            } else {
                width += 1;
            }
            self.pos += 1;
        }
        if self.pos > start {
            self.push(WHITESPACE, start, self.pos);
        }

        if self.brackets > 0 {
            if !self.looks_like_statement() {
                return; // implicit line joining
            }
            self.close_logical_line();
        }

        // Blank and comment-only lines do not affect indentation.
        let c = self.peek(0);
        if self.pos >= self.bytes.len()
            || c == b'\n'
            || c == b'#'
            || (c == b'\r' && self.peek(1) == b'\n')
        {
            return;
        }

        if let Some(tab) = tab_at {
            self.error(
                SyntaxError::new("tab in indentation", range(tab, tab + 1))
                    .with_label("indent with spaces")
                    .with_help("makeshift uses 2 spaces per block level"),
            );
        }

        let top = *self.indents.last().unwrap();
        if width > top && self.is_continuation_line() {
            return;
        }
        if width > top {
            self.indents.push(width);
            self.push(INDENT, self.pos, self.pos);
        } else if width < top {
            while *self.indents.last().unwrap() > width {
                self.indents.pop();
                self.push(DEDENT, self.pos, self.pos);
            }
            if *self.indents.last().unwrap() < width {
                self.error(
                    SyntaxError::new(
                        "indentation does not match any enclosing block",
                        range(start, self.pos),
                    )
                    .with_help("indent blocks by 2 spaces per level"),
                );
            }
        }
    }

    /// `IDENT :` at the current position (a label line). Keywords count:
    /// they are valid label names (`through:`).
    fn is_continuation_line(&self) -> bool {
        let mut i = self.pos;
        if !is_ident_start(self.bytes[i]) {
            return false;
        }
        while i < self.bytes.len() && is_ident_continue(self.bytes[i]) {
            i += 1;
        }
        while i < self.bytes.len() && self.bytes[i] == b' ' {
            i += 1;
        }
        i < self.bytes.len() && self.bytes[i] == b':'
    }

    /// Inside brackets: does this line start something that can only be a
    /// statement?
    fn looks_like_statement(&self) -> bool {
        let mut i = self.pos;
        if i >= self.bytes.len() || !is_ident_start(self.bytes[i]) {
            return false;
        }
        while i < self.bytes.len() && is_ident_continue(self.bytes[i]) {
            i += 1;
        }
        if let Some(kw) = SyntaxKind::from_keyword(&self.src[self.pos..i]) {
            return kw.is_statement_keyword();
        }
        while i < self.bytes.len() && self.bytes[i] == b' ' {
            i += 1;
        }
        i < self.bytes.len() && self.bytes[i] == b'=' && self.bytes.get(i + 1) != Some(&b'=')
    }

    /// Ends the logical line at the line break after the last significant
    /// token (used when a bracket was left open). The parser reports the
    /// unclosed bracket.
    fn close_logical_line(&mut self) {
        self.brackets = 0;
        let last_sig = self.tokens.iter().rposition(|t| !t.kind.is_trivia());
        let from = last_sig.map_or(0, |i| i + 1);
        if let Some(t) = self.tokens[from..]
            .iter_mut()
            .find(|t| t.kind == WHITESPACE && self.src[t.range].contains('\n'))
        {
            t.kind = NEWLINE;
        }
        self.line_has_code = false;
    }

    /// The tokens of a physical line, up to and including its line break.
    fn line_rest(&mut self) {
        while self.pos < self.bytes.len() {
            let start = self.pos;
            let c = self.peek(0);
            match c {
                b'\n' => {
                    self.pos += 1;
                    self.newline(start);
                    return;
                }
                b'\r' if self.peek(1) == b'\n' => {
                    self.pos += 2;
                    self.newline(start);
                    return;
                }
                b' ' | b'\t' | b'\r' => {
                    while matches!(self.peek(0), b' ' | b'\t')
                        || (self.peek(0) == b'\r' && self.peek(1) != b'\n')
                    {
                        self.pos += 1;
                    }
                    self.push(WHITESPACE, start, self.pos);
                }
                b'#' => {
                    while self.pos < self.bytes.len()
                        && self.peek(0) != b'\n'
                        && !(self.peek(0) == b'\r' && self.peek(1) == b'\n')
                    {
                        self.pos += 1;
                    }
                    self.push(COMMENT, start, self.pos);
                }
                b'"' => self.string(),
                b'0'..=b'9' => self.number(),
                b'.' if self.peek(1).is_ascii_digit() && !self.prev_allows_member() => {
                    self.pos += 1;
                    self.number_from(start);
                    self.error(
                        SyntaxError::new("a number cannot start with `.`", range(start, self.pos))
                            .with_help(format!("write `0{}`", &self.src[start..self.pos])),
                    );
                }
                _ if is_ident_start(c) => {
                    while is_ident_continue(self.peek(0)) {
                        self.pos += 1;
                    }
                    let kind =
                        SyntaxKind::from_keyword(&self.src[start..self.pos]).unwrap_or(IDENT);
                    self.push(kind, start, self.pos);
                }
                _ => self.punct(),
            }
        }
    }

    fn newline(&mut self, start: usize) {
        if self.brackets == 0 && self.line_has_code {
            self.push(NEWLINE, start, self.pos);
            self.line_has_code = false;
        } else {
            self.push(WHITESPACE, start, self.pos);
        }
    }

    fn prev_allows_member(&self) -> bool {
        matches!(
            self.tokens
                .iter()
                .rev()
                .find(|t| !t.kind.is_trivia())
                .map(|t| t.kind),
            Some(IDENT | R_PAREN | R_BRACK | NUMBER | STRING)
        )
    }

    fn punct(&mut self) {
        let start = self.pos;
        let two = [self.peek(0), self.peek(1)];
        let (kind, len) = match (two[0], two[1], self.peek(2)) {
            (b'.', b'.', b'=') => (DOT2EQ, 3),
            (b'.', b'.', _) => (DOT2, 2),
            (b'=', b'=', _) => (EQ2, 2),
            (b'!', b'=', _) => (NEQ, 2),
            (b'<', b'=', _) => (LE, 2),
            (b'>', b'=', _) => (GE, 2),
            (b'+', ..) => (PLUS, 1),
            (b'-', ..) => (MINUS, 1),
            (b'*', ..) => (STAR, 1),
            (b'/', ..) => (SLASH, 1),
            (b'%', ..) => (PERCENT, 1),
            (b'^', ..) => (CARET, 1),
            (b'<', ..) => (LT, 1),
            (b'>', ..) => (GT, 1),
            (b'=', ..) => (EQ, 1),
            (b':', ..) => (COLON, 1),
            (b',', ..) => (COMMA, 1),
            (b'.', ..) => (DOT, 1),
            (b'~', ..) => (TILDE, 1),
            (b'(', ..) => (L_PAREN, 1),
            (b')', ..) => (R_PAREN, 1),
            (b'[', ..) => (L_BRACK, 1),
            (b']', ..) => (R_BRACK, 1),
            _ => {
                let ch = self.src[start..].chars().next().unwrap();
                self.pos += ch.len_utf8();
                let help = match ch {
                    '!' => Some("use `not` for negation"),
                    '&' => Some("use `and`"),
                    '|' => Some("use `or`"),
                    '\'' => Some("strings use double quotes"),
                    '{' | '}' => Some("braces only appear inside strings, for interpolation"),
                    ';' => Some("write one statement per line"),
                    _ => None,
                };
                let mut err = SyntaxError::new(
                    format!("unexpected character `{ch}`"),
                    range(start, self.pos),
                );
                if let Some(help) = help {
                    err = err.with_help(help);
                }
                self.error(err);
                self.push(ERROR_TOKEN, start, self.pos);
                return;
            }
        };
        match kind {
            L_PAREN | L_BRACK => self.brackets += 1,
            R_PAREN | R_BRACK => self.brackets = self.brackets.saturating_sub(1),
            _ => {}
        }
        self.pos += len;
        self.push(kind, start, self.pos);
    }

    fn number(&mut self) {
        let start = self.pos;
        while self.peek(0).is_ascii_digit() {
            self.pos += 1;
        }
        if self.peek(0) == b'.' && self.peek(1).is_ascii_digit() {
            self.pos += 1;
        }
        self.number_from(start);
    }

    /// Fraction digits, exponent and unit suffix, then the token.
    fn number_from(&mut self, start: usize) {
        while self.peek(0).is_ascii_digit() {
            self.pos += 1;
        }
        if matches!(self.peek(0), b'e' | b'E') {
            let digits_at = if matches!(self.peek(1), b'+' | b'-') {
                2
            } else {
                1
            };
            if self.peek(digits_at).is_ascii_digit() {
                self.pos += digits_at;
                while self.peek(0).is_ascii_digit() {
                    self.pos += 1;
                }
            }
        }
        if is_ident_start(self.peek(0)) {
            let unit_start = self.pos;
            while is_ident_continue(self.peek(0)) {
                self.pos += 1;
            }
            let unit = &self.src[unit_start..self.pos];
            if !UNITS.contains(&unit) {
                let help = match did_you_mean(unit, UNITS.iter().copied()) {
                    Some(s) => format!(
                        "did you mean `{s}`? units are mm cm m in deg rad turn N kN Nm g kg degC"
                    ),
                    None => "units are mm cm m in deg rad turn N kN Nm g kg degC".to_string(),
                };
                self.error(
                    SyntaxError::new(
                        format!("unknown unit `{unit}`"),
                        range(unit_start, self.pos),
                    )
                    .with_help(help),
                );
            }
        }
        self.push(NUMBER, start, self.pos);
    }

    fn string(&mut self) {
        let start = self.pos;
        self.pos += 1;
        loop {
            let c = self.peek(0);
            if self.pos >= self.bytes.len() || c == b'\n' || (c == b'\r' && self.peek(1) == b'\n') {
                self.error(
                    SyntaxError::new("unterminated string", range(start, self.pos))
                        .with_help("close the string with `\"` on the same line"),
                );
                break;
            }
            match c {
                b'"' => {
                    self.pos += 1;
                    break;
                }
                b'\\' => self.escape(),
                b'{' if self.peek(1) == b'{' => self.pos += 2,
                b'{' => self.interpolation(),
                b'}' if self.peek(1) == b'}' => self.pos += 2,
                b'}' => {
                    self.error(
                        SyntaxError::new("unmatched `}` in string", range(self.pos, self.pos + 1))
                            .with_help("write `}}` for a literal brace"),
                    );
                    self.pos += 1;
                }
                _ => self.pos += self.src[self.pos..].chars().next().unwrap().len_utf8(),
            }
        }
        self.push(STRING, start, self.pos);
    }

    fn escape(&mut self) {
        let start = self.pos;
        match self.peek(1) {
            b'"' | b'\\' | b'n' | b't' => self.pos += 2,
            b'u' => {
                self.pos += 2;
                let mut ok = false;
                if self.peek(0) == b'{' {
                    let hex_start = self.pos + 1;
                    let mut i = hex_start;
                    while i < self.bytes.len() && self.bytes[i].is_ascii_hexdigit() {
                        i += 1;
                    }
                    if i < self.bytes.len()
                        && self.bytes[i] == b'}'
                        && (1..=6).contains(&(i - hex_start))
                    {
                        ok = u32::from_str_radix(&self.src[hex_start..i], 16)
                            .ok()
                            .and_then(char::from_u32)
                            .is_some();
                        self.pos = i + 1;
                    }
                }
                if !ok {
                    self.error(
                        SyntaxError::new("invalid unicode escape", range(start, self.pos))
                            .with_help(
                                "write `\\u{...}` with 1 to 6 hex digits of a valid code point",
                            ),
                    );
                }
            }
            b'\n' | 0 => {
                self.pos += 1;
                self.error(SyntaxError::new(
                    "unknown escape `\\`",
                    range(start, self.pos),
                ));
            }
            _ => {
                let ch = self.src[self.pos + 1..].chars().next().unwrap();
                self.pos += 1 + ch.len_utf8();
                self.error(
                    SyntaxError::new(format!("unknown escape `\\{ch}`"), range(start, self.pos))
                        .with_help("valid escapes are \\\" \\\\ \\n \\t and \\u{...}"),
                );
            }
        }
    }

    /// `{expr}` inside a string. The expression text stays part of the
    /// string token for now.
    fn interpolation(&mut self) {
        let start = self.pos;
        let mut i = self.pos + 1;
        while i < self.bytes.len() && !matches!(self.bytes[i], b'}' | b'"' | b'\n') {
            i += 1;
        }
        if i < self.bytes.len() && self.bytes[i] == b'}' {
            if self.src[start + 1..i].trim().is_empty() {
                self.error(
                    SyntaxError::new("empty interpolation `{}` in string", range(start, i + 1))
                        .with_help("write `{{}}` for literal braces"),
                );
            }
            self.pos = i + 1;
        } else {
            self.error(
                SyntaxError::new("unclosed `{` in string", range(start, start + 1)).with_help(
                    "close the interpolation with `}`, or write `{{` for a literal brace",
                ),
            );
            self.pos = i;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<SyntaxKind> {
        lex(src)
            .0
            .into_iter()
            .map(|t| t.kind)
            .filter(|k| !k.is_trivia())
            .collect()
    }

    #[test]
    fn covers_every_byte() {
        let src = "body b  # c\n  x = (1,\n    2)\n\n  # x\ny = \"a{b}\"\n";
        let (toks, errs) = lex(src);
        assert!(errs.is_empty(), "{errs:?}");
        let mut at = 0;
        for t in &toks {
            assert_eq!(u32::from(t.range.start()), at);
            at = u32::from(t.range.end());
        }
        assert_eq!(at as usize, src.len());
    }

    #[test]
    fn indentation() {
        assert_eq!(
            kinds("body b\n  x = 1\n\n  # c\ny = 2\n"),
            vec![
                BODY_KW, IDENT, NEWLINE, INDENT, IDENT, EQ, NUMBER, NEWLINE, DEDENT, IDENT, EQ,
                NUMBER, NEWLINE
            ]
        );
    }

    #[test]
    fn continuation_lines_do_not_indent() {
        assert_eq!(
            kinds("hole m3\n    at: 1\n  x\n"),
            vec![
                IDENT, IDENT, NEWLINE, IDENT, COLON, NUMBER, NEWLINE, INDENT, IDENT, NEWLINE,
                DEDENT
            ]
        );
    }

    #[test]
    fn brackets_join_lines() {
        assert_eq!(
            kinds("x = [\n  1,\n]\n"),
            vec![IDENT, EQ, L_BRACK, NUMBER, COMMA, R_BRACK, NEWLINE]
        );
    }

    #[test]
    fn numbers() {
        assert_eq!(
            kinds("2mm 0.5in 1e-3 45deg 0..4"),
            vec![
                NUMBER, NUMBER, NUMBER, NUMBER, NUMBER, DOT2, NUMBER, NEWLINE
            ]
        );
        let (_, errs) = lex("3mmm");
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0].range, range(1, 4));
        assert!(errs[0].help.as_deref().unwrap().contains("`mm`"));
    }

    #[test]
    fn tabs() {
        let (_, errs) = lex("body b\n\tx = 1\n");
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0].message, "tab in indentation");
        assert_eq!(errs[0].range, range(7, 8));
    }

    #[test]
    fn strings() {
        assert!(lex(r#""a \"b\" {x} {{y}} \u{41}""#).1.is_empty());
        assert_eq!(lex("\"abc\n").1[0].message, "unterminated string");
        assert_eq!(lex(r#""\q""#).1[0].message, "unknown escape `\\q`");
        assert_eq!(lex(r#""{x""#).1[0].message, "unclosed `{` in string");
    }

    #[test]
    fn unclosed_bracket_recovery() {
        let k = kinds("x = (1, 2\nparam y = 3\n");
        assert_eq!(
            k,
            vec![
                IDENT, EQ, L_PAREN, NUMBER, COMMA, NUMBER, NEWLINE, PARAM_KW, IDENT, EQ, NUMBER,
                NEWLINE
            ]
        );
    }
}
