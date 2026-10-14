//! Canonical formatter for the makeshift language (spec §12).
//!
//! ```
//! let out = makeshift_fmt::format("body b\n  c = circle d:3 at:(0,0)\n").unwrap();
//! assert_eq!(out, "makeshift 0.1\n\nbody b\n  c = circle at: (0, 0) d: 3\n");
//! ```
//!
//! The formatter re-prints the syntax tree: statements, labels (sorted into
//! signature order), expressions with canonical spacing, normalised
//! literals, and every comment. Its output is a fixed point. Files with
//! syntax errors are refused.

mod comments;
mod doc;
mod literals;
mod range;

pub use range::{RangeEdit, format_ranges, format_ranges_text, format_ranges_with};

use std::collections::HashMap;

use makeshift_syntax::ast::{self, AstNode, Expr, Label, Stmt, first_token, last_token};
use makeshift_syntax::signatures::{canonical_order, signature};
use makeshift_syntax::{LineIndex, SyntaxError, SyntaxKind, SyntaxNode, SyntaxToken, TextSize};

use comments::{Comment, Comments};
use doc::{Doc, concat, group, indent, text};

pub use comments::normalize_comment;
pub use literals::{normalize_number, normalize_string};

/// Formatter settings. The defaults are the canonical ones; changing them
/// produces non-canonical output.
#[derive(Debug, Clone)]
pub struct Options {
    /// Maximum line width (spec §12.6).
    pub width: usize,
    /// Version written into a missing header (spec §12.2).
    pub version: String,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            width: 100,
            version: makeshift_syntax::LANGUAGE_VERSION.to_string(),
        }
    }
}

/// Why a file could not be formatted.
#[derive(Debug, Clone)]
pub enum FormatError {
    /// The input has syntax errors; it is never formatted.
    Syntax(Vec<SyntaxError>),
    /// A formatter bug: the output would have lost a comment or failed to
    /// parse. The input is left alone.
    Internal(String),
}

impl std::fmt::Display for FormatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FormatError::Syntax(errs) => write!(f, "{} syntax error(s)", errs.len()),
            FormatError::Internal(msg) => write!(f, "internal formatter error: {msg}"),
        }
    }
}

impl std::error::Error for FormatError {}

/// Formats a source file with the canonical options.
pub fn format(src: &str) -> Result<String, FormatError> {
    format_with(src, &Options::default())
}

/// Formats a source file.
pub fn format_with(src: &str, opts: &Options) -> Result<String, FormatError> {
    let parse = makeshift_syntax::parse(src);
    if !parse.errors().is_empty() {
        return Err(FormatError::Syntax(parse.errors().to_vec()));
    }
    let root = parse.syntax();
    let lines = LineIndex::new(src);
    let mut f = Formatter {
        src,
        comments: Comments::new(&root, src, &lines),
        lines,
        defs: collect_defs(&root),
        opts,
        out: String::new(),
        last_line: None,
        comments_after_header: false,
    };
    f.file(&parse.tree());
    if !f.comments.is_empty() {
        return Err(FormatError::Internal(
            "a comment could not be placed".into(),
        ));
    }
    let out = f.out;
    let reparsed = makeshift_syntax::parse(&out);
    if let Some(e) = reparsed.errors().first() {
        let mut msg = format!("output does not parse: {}", e.message);
        if std::env::var_os("MAKESHIFT_FMT_DEBUG").is_some() {
            msg.push_str(&format!("\n--- output ---\n{out}--- end ---"));
        }
        return Err(FormatError::Internal(msg));
    }
    Ok(out)
}

/// Parameter order of every `def` in the file (they are hoisted, §5), used
/// as the signature of calls to it (§12.5).
fn collect_defs(root: &SyntaxNode) -> HashMap<String, Vec<String>> {
    root.descendants()
        .filter_map(ast::Def::cast)
        .filter_map(|d| {
            let name = d.name()?.text().to_string();
            let params = d
                .params()
                .filter_map(|p| Some(p.name()?.text().to_string()))
                .collect();
            Some((name, params))
        })
        .collect()
}

fn child_token(node: &SyntaxNode, kind: SyntaxKind) -> Option<SyntaxToken> {
    node.children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == kind)
}

/// The last significant token of a statement's first line(s), excluding
/// any block or `else` clause.
fn header_last_token(node: &SyntaxNode) -> Option<SyntaxToken> {
    node.descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| !t.kind().is_trivia() && t.kind() != SyntaxKind::NEWLINE)
        .filter(|t| {
            !t.parent_ancestors()
                .take_while(|a| a != node)
                .any(|a| matches!(a.kind(), SyntaxKind::BLOCK | SyntaxKind::ELSE_CLAUSE))
        })
        .last()
}

/// Statements that get a blank line before and after at top level (§12.3).
fn is_spaced_block(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Sketch(_) | Stmt::Body(_) => true,
        Stmt::Def(d) => !d.is_function(),
        _ => false,
    }
}

/// A list/tuple/argument item being assembled.
struct Item {
    label: Option<String>,
    leading: Vec<Comment>,
    doc: Doc,
    /// Trailing comments after the item's comma (line suffixes only).
    comma: Option<Doc>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SeqKind {
    List,
    Tuple,
    Args,
}

struct Formatter<'a> {
    src: &'a str,
    lines: LineIndex,
    comments: Comments,
    defs: HashMap<String, Vec<String>>,
    opts: &'a Options,
    out: String,
    /// Last source line emitted (for blank-line preservation).
    last_line: Option<usize>,
    /// Comments from above the header were emitted right after it.
    comments_after_header: bool,
}

impl Formatter<'_> {
    // ------------------------------------------------------------ output --

    fn line_of(&self, offset: TextSize) -> usize {
        self.lines.line(offset)
    }

    fn col_of(&self, offset: TextSize) -> usize {
        self.lines.line_col(self.src, offset).1
    }

    /// 1 if there was at least one blank line in the source between the
    /// last emitted line and `line`, else 0.
    fn gap(&self, line: usize) -> usize {
        match self.last_line {
            Some(last) if line > last + 1 => 1,
            _ => 0,
        }
    }

    fn blank_lines(&mut self, n: usize) {
        for _ in 0..n {
            self.out.push('\n');
        }
    }

    fn emit_line(&mut self, ind: usize, s: &str) {
        self.out.extend(std::iter::repeat_n(' ', ind));
        self.out.push_str(s);
        self.out.push('\n');
    }

    fn emit_doc(&mut self, d: &Doc, ind: usize) {
        let printed = doc::print(d, ind, self.opts.width);
        self.emit_line(ind, &printed);
    }

    /// Own-line comments, keeping single blank lines between them.
    fn emit_comments(&mut self, cs: &[Comment], ind: usize) {
        for (i, c) in cs.iter().enumerate() {
            if i > 0 {
                let gap = self.gap(c.line);
                self.blank_lines(gap);
            }
            self.emit_line(ind, &c.text);
            self.last_line = Some(c.line);
        }
    }

    // ------------------------------------------------------------ tokens --

    /// A token printed as `text`, with any comments around it as line
    /// suffixes.
    fn token(&mut self, tok: &SyntaxToken, s: impl Into<String>) -> Doc {
        let mut parts = Vec::new();
        for c in self.comments.take_leading(tok.text_range().start()) {
            parts.push(Doc::LineSuffix(c.text));
        }
        parts.push(text(s));
        for c in self.comments.take_trailing(tok.text_range().end()) {
            parts.push(Doc::LineSuffix(c.text));
        }
        if parts.len() == 1 {
            parts.pop().unwrap()
        } else {
            concat(parts)
        }
    }

    /// A token printed as written.
    fn tok(&mut self, tok: &SyntaxToken) -> Doc {
        let s = tok.text().to_string();
        self.token(tok, s)
    }

    /// The first child token of `kind`, printed as written.
    fn tok_of(&mut self, node: &SyntaxNode, kind: SyntaxKind) -> Doc {
        match child_token(node, kind) {
            Some(t) => self.tok(&t),
            None => text(""),
        }
    }

    fn has_trailing(&self, tok: Option<SyntaxToken>) -> bool {
        tok.is_some_and(|t| self.comments.has_trailing(t.text_range().end()))
    }

    // -------------------------------------------------------- statements --

    fn file(&mut self, file: &ast::SourceFile) {
        let stmts: Vec<Stmt> = file.stmts().collect();
        let (header, rest) = match stmts.first() {
            Some(Stmt::Header(h)) => (Some(h.clone()), &stmts[1..]),
            _ => (None, &stmts[..]),
        };
        match header {
            Some(h) => {
                let start = first_token(h.syntax()).unwrap().text_range().start();
                let before = self.comments.take_leading(start);
                let d = self.header_doc(&h);
                self.emit_doc(&d, 0);
                let end = header_last_token(h.syntax()).unwrap().text_range().end();
                self.last_line = Some(self.line_of(end));
                if !before.is_empty() {
                    // The header must be the first line; comments above it
                    // move below it.
                    self.blank_lines(1);
                    self.emit_comments(&before, 0);
                    self.last_line = Some(self.line_of(end));
                    self.comments_after_header = true;
                }
            }
            None => {
                let line = format!("makeshift {}", self.opts.version);
                self.emit_line(0, &line);
            }
        }
        let prev_spaced = self.stmts(rest, 0, true);
        let rest = self.comments.take_rest();
        if !rest.is_empty() {
            let blanks = if prev_spaced || self.last_line.is_none() || rest_is_first(&stmts) {
                1
            } else {
                self.gap(rest[0].line)
            };
            self.blank_lines(blanks);
            self.emit_comments(&rest, 0);
        }

        fn rest_is_first(stmts: &[Stmt]) -> bool {
            stmts.iter().all(|s| matches!(s, Stmt::Header(_)))
        }
    }

    /// Formats a sequence of statements at indentation `ind`. Returns
    /// whether the last one was a spaced block (sketch/body/def).
    fn stmts(&mut self, stmts: &[Stmt], ind: usize, top: bool) -> bool {
        let block_col = stmts
            .first()
            .and_then(|s| first_token(s.syntax()))
            .map_or(0, |t| self.col_of(t.text_range().start()));
        let mut prev_spaced = false;
        for (i, s) in stmts.iter().enumerate() {
            let first = first_token(s.syntax()).unwrap();
            let leading = self.comments.take_leading(first.text_range().start());
            let stmt_line = self.line_of(first.text_range().start());
            let start_line = leading.first().map_or(stmt_line, |c| c.line);
            let spaced = top && is_spaced_block(s);
            let blanks = if i == 0 && top && self.comments_after_header {
                self.gap(start_line)
            } else if i == 0 {
                usize::from(top)
            } else if spaced || (top && prev_spaced) {
                1
            } else {
                self.gap(start_line)
            };
            self.blank_lines(blanks);
            if !leading.is_empty() {
                self.emit_comments(&leading, ind);
                let gap = self.gap(stmt_line);
                self.blank_lines(gap);
            }
            self.stmt(s, ind);
            prev_spaced = spaced;
        }
        if !top && let Some(last) = stmts.last() {
            let end = last.syntax().text_range().end();
            let trailing = self.comments.take_block_trailing(end, block_col);
            if !trailing.is_empty() {
                let gap = self.gap(trailing[0].line);
                self.blank_lines(gap);
                self.emit_comments(&trailing, ind);
            }
        }
        prev_spaced
    }

    fn stmt(&mut self, s: &Stmt, ind: usize) {
        if let Stmt::If(i) = s {
            self.if_stmt(i, ind);
            return;
        }
        let d = self.header_doc_of(s);
        self.emit_doc(&d, ind);
        if let Some(t) = header_last_token(s.syntax()) {
            self.last_line = Some(self.line_of(t.text_range().end()));
        }
        if let Some(block) = s.block() {
            self.block(&block, ind + 2);
        }
    }

    fn block(&mut self, block: &ast::Block, ind: usize) {
        let stmts: Vec<Stmt> = block.stmts().collect();
        self.stmts(&stmts, ind, false);
    }

    fn if_stmt(&mut self, i: &ast::If, ind: usize) {
        let node = i.syntax().clone();
        let kw = self.tok_of(&node, SyntaxKind::IF_KW);
        let cond = i.condition().map(|c| self.expr(&c)).unwrap_or(text(""));
        self.emit_doc(&concat(vec![kw, text(" "), cond]), ind);
        if let Some(t) = header_last_token(&node) {
            self.last_line = Some(self.line_of(t.text_range().end()));
        }
        if let Some(b) = i.block() {
            self.block(&b, ind + 2);
        }
        for clause in i.else_clauses() {
            let cn = clause.syntax().clone();
            let else_kw = child_token(&cn, SyntaxKind::ELSE_KW).unwrap();
            let leading = self.comments.take_leading(else_kw.text_range().start());
            self.emit_comments(&leading, ind);
            let mut parts = vec![self.tok(&else_kw)];
            if let Some(c) = clause.condition() {
                parts.push(text(" "));
                parts.push(self.tok_of(&cn, SyntaxKind::IF_KW));
                parts.push(text(" "));
                parts.push(self.expr(&c));
            }
            self.emit_doc(&concat(parts), ind);
            if let Some(t) = header_last_token(&cn) {
                self.last_line = Some(self.line_of(t.text_range().end()));
            }
            if let Some(b) = clause.block() {
                self.block(&b, ind + 2);
            }
        }
    }

    fn header_doc(&mut self, h: &ast::Header) -> Doc {
        let node = h.syntax().clone();
        let kw = self.tok_of(&node, SyntaxKind::MAKESHIFT_KW);
        // The version is kept as written: `0.10` is not `0.1`.
        let version = self.tok_of(&node, SyntaxKind::NUMBER);
        concat(vec![kw, text(" "), version])
    }

    /// The first line(s) of a statement: everything except its block.
    fn header_doc_of(&mut self, s: &Stmt) -> Doc {
        let node = s.syntax().clone();
        match s {
            Stmt::Header(h) => self.header_doc(h),
            Stmt::Param(p) => {
                let kw = self.tok_of(&node, SyntaxKind::PARAM_KW);
                let name = self.tok_of(&node, SyntaxKind::IDENT);
                let eq = self.tok_of(&node, SyntaxKind::EQ);
                let value = p.value();
                let head_comment =
                    self.has_trailing(value.as_ref().and_then(|v| last_token(v.syntax())));
                let v = value.map(|v| self.expr(&v)).unwrap_or(text(""));
                let head = vec![kw, text(" "), name, text(" "), eq, text(" "), v];
                self.with_labels(
                    head,
                    head_comment,
                    p.labels().collect(),
                    self.builtin_order("param"),
                    true,
                )
            }
            Stmt::Binding(b) => {
                let name = self.tok_of(&node, SyntaxKind::IDENT);
                let eq = self.tok_of(&node, SyntaxKind::EQ);
                let prefix = vec![name, text(" "), eq, text(" ")];
                if let Some(c) = b.command() {
                    self.command_doc(&c, prefix)
                } else {
                    let value = b.value();
                    let head_comment =
                        self.has_trailing(value.as_ref().and_then(|v| last_token(v.syntax())));
                    let v = value.map(|v| self.expr(&v)).unwrap_or(text(""));
                    let mut parts = prefix;
                    parts.push(v);
                    self.with_labels(parts, head_comment, b.labels().collect(), None, true)
                }
            }
            Stmt::Command(c) => self.command_doc(c, Vec::new()),
            Stmt::Sketch(sk) => {
                let kw = self.tok_of(&node, SyntaxKind::SKETCH_KW);
                let mut head = vec![kw];
                let name = sk.name();
                if let Some(n) = &name {
                    head.push(text(" "));
                    head.push(self.tok(n));
                }
                let head_comment =
                    self.has_trailing(name.or_else(|| child_token(&node, SyntaxKind::SKETCH_KW)));
                self.with_labels(
                    head,
                    head_comment,
                    sk.labels().collect(),
                    self.builtin_order("sketch"),
                    true,
                )
            }
            Stmt::Body(b) => {
                let kw = self.tok_of(&node, SyntaxKind::BODY_KW);
                let name_tok = b.name();
                let head_comment = self.has_trailing(name_tok.clone());
                let name = name_tok.map(|n| self.tok(&n)).unwrap_or(text(""));
                self.with_labels(
                    vec![kw, text(" "), name],
                    head_comment,
                    b.labels().collect(),
                    None,
                    true,
                )
            }
            Stmt::Def(d) => {
                let kw = self.tok_of(&node, SyntaxKind::DEF_KW);
                let name_tok = d.name();
                let head_comment = self.has_trailing(name_tok.clone());
                let name = name_tok.map(|n| self.tok(&n)).unwrap_or(text(""));
                let head = vec![kw, text(" "), name];
                // Parameter declarations define the order; never sorted.
                let params: Vec<Label> = d.params().collect();
                if d.is_function() {
                    let decls = self.with_labels(head, head_comment, params, None, false);
                    let eq = self.tok_of(&node, SyntaxKind::EQ);
                    let body = d.expr().map(|e| self.expr(&e)).unwrap_or(text(""));
                    concat(vec![decls, text(" "), eq, text(" "), body])
                } else {
                    self.with_labels(head, head_comment, params, None, true)
                }
            }
            Stmt::For(f) => {
                let kw = self.tok_of(&node, SyntaxKind::FOR_KW);
                let var = self.tok_of(&node, SyntaxKind::IDENT);
                let in_kw = self.tok_of(&node, SyntaxKind::IN_KW);
                let iter = f.iterable().map(|e| self.expr(&e)).unwrap_or(text(""));
                concat(vec![kw, text(" "), var, text(" "), in_kw, text(" "), iter])
            }
            Stmt::If(_) => unreachable!("handled by if_stmt"),
            Stmt::Constrain(c) => {
                let kw = self.tok_of(&node, SyntaxKind::CONSTRAIN_KW);
                let e = c.expr().map(|e| self.expr(&e)).unwrap_or(text(""));
                concat(vec![kw, text(" "), e])
            }
            Stmt::Assert(a) => {
                let kw = self.tok_of(&node, SyntaxKind::ASSERT_KW);
                let e = a.expr();
                let head_comment =
                    self.has_trailing(e.as_ref().and_then(|e| last_token(e.syntax())));
                let e = e.map(|e| self.expr(&e)).unwrap_or(text(""));
                self.with_labels(
                    vec![kw, text(" "), e],
                    head_comment,
                    a.labels().collect(),
                    self.builtin_order("assert"),
                    true,
                )
            }
            Stmt::Export(x) => {
                let kw = self.tok_of(&node, SyntaxKind::EXPORT_KW);
                let e = x.expr();
                let head_comment =
                    self.has_trailing(e.as_ref().and_then(|e| last_token(e.syntax())));
                let e = e.map(|e| self.expr(&e)).unwrap_or(text(""));
                self.with_labels(
                    vec![kw, text(" "), e],
                    head_comment,
                    x.labels().collect(),
                    self.builtin_order("export"),
                    true,
                )
            }
        }
    }

    fn builtin_order(&self, name: &str) -> Option<Vec<String>> {
        signature(name).map(|s| s.labels.iter().map(|l| l.to_string()).collect())
    }

    /// Label order for a command or call: a `def` in this file, else a
    /// built-in signature.
    fn order_for(&self, name: &str) -> Option<Vec<String>> {
        self.defs
            .get(name)
            .cloned()
            .or_else(|| self.builtin_order(name))
    }

    fn command_doc(&mut self, c: &ast::Command, prefix: Vec<Doc>) -> Doc {
        let Some(head) = c.head() else {
            return concat(prefix);
        };
        let subject = c.subject();
        let head_last = subject
            .as_ref()
            .and_then(|s| last_token(s.syntax()))
            .unwrap_or(head.clone());
        let head_comment = self.has_trailing(Some(head_last));
        let mut parts = prefix;
        parts.push(self.tok(&head));
        if let Some(s) = subject {
            parts.push(text(" "));
            parts.push(self.expr(&s));
        }
        let order = self.order_for(head.text());
        self.with_labels(parts, head_comment, c.labels().collect(), order, true)
    }

    /// `head label: value ...`. When the line is too long (or a comment
    /// forces it), each label goes on its own continuation line, +4.
    fn with_labels(
        &mut self,
        head: Vec<Doc>,
        head_comment: bool,
        labels: Vec<Label>,
        order: Option<Vec<String>>,
        breakable: bool,
    ) -> Doc {
        if labels.is_empty() {
            return concat(head);
        }
        // A comment after the statement's last token stays at the end of the
        // statement, wherever its label moves to.
        let mut stmt_comment = Vec::new();
        if let Some(last) = labels.last().and_then(|l| last_token(l.syntax()))
            && let Some(parent) = labels.last().and_then(|l| l.syntax().parent())
            && header_last_token(&parent).as_ref() == Some(&last)
        {
            stmt_comment = self.comments.take_trailing(last.text_range().end());
        }
        let mut items = Vec::new();
        for l in &labels {
            let name = l.name().map(|n| n.text().to_string()).unwrap_or_default();
            let leading = match l.name() {
                Some(n) => self.comments.take_leading(n.text_range().start()),
                None => Vec::new(),
            };
            let trailing = self.has_trailing(last_token(l.syntax()));
            let doc = self.label_doc(l);
            items.push(Some((name, leading, doc, trailing)));
        }
        let names: Vec<String> = items
            .iter()
            .map(|i| i.as_ref().unwrap().0.clone())
            .collect();
        let idx = match &order {
            Some(order) => {
                let order: Vec<&str> = order.iter().map(String::as_str).collect();
                canonical_order(&names, &order)
            }
            None => canonical_order(&names, &[]),
        };
        let n = idx.len();
        let mut parts = Vec::new();
        for (pos, &i) in idx.iter().enumerate() {
            let (_, leading, doc, trailing) = items[i].take().unwrap();
            parts.push(Doc::Line);
            for c in leading {
                parts.push(text(c.text));
                parts.push(Doc::HardLine);
            }
            parts.push(doc);
            if trailing && pos + 1 < n {
                parts.push(Doc::BreakParent);
            }
        }
        if head_comment {
            parts.push(Doc::BreakParent);
        }
        parts.extend(stmt_comment.into_iter().map(|c| Doc::LineSuffix(c.text)));
        if !breakable {
            // `def f a: 1 = expr`: labels must stay on the first line, since
            // continuation lines cannot be followed by `= expr`. Only the
            // lists inside them may break.
            let parts = parts
                .into_iter()
                .map(|d| match d {
                    Doc::Line => text(" "),
                    Doc::BreakParent => text(""),
                    d => d,
                })
                .collect();
            return concat(vec![concat(head), concat(parts)]);
        }
        group(
            concat(vec![concat(head), indent(4, concat(parts))]),
            breakable,
        )
    }

    fn label_doc(&mut self, l: &Label) -> Doc {
        let node = l.syntax().clone();
        let name = self.tok_of(&node, SyntaxKind::IDENT);
        let colon = self.tok_of(&node, SyntaxKind::COLON);
        let value = l.value().map(|v| self.expr(&v)).unwrap_or(text(""));
        concat(vec![name, colon, text(" "), value])
    }

    // ------------------------------------------------------- expressions --

    fn expr(&mut self, e: &Expr) -> Doc {
        let node = e.syntax().clone();
        match e {
            Expr::Literal(l) => {
                let Some(t) = l.token() else { return text("") };
                let s = match t.kind() {
                    SyntaxKind::NUMBER => normalize_number(t.text()),
                    SyntaxKind::STRING => normalize_string(t.text()),
                    _ => t.text().to_string(),
                };
                self.token(&t, s)
            }
            Expr::NameRef(_) => self.tok_of(&node, SyntaxKind::IDENT),
            Expr::Paren(p) => {
                let open = self.tok_of(&node, SyntaxKind::L_PAREN);
                let inner = p.expr().map(|e| self.expr(&e)).unwrap_or(text(""));
                let close = self.tok_of(&node, SyntaxKind::R_PAREN);
                concat(vec![open, inner, close])
            }
            Expr::Tuple(t) => {
                let items: Vec<SyntaxNode> = t.elements().map(|e| e.syntax().clone()).collect();
                self.seq(&node, items, SeqKind::Tuple, None)
            }
            Expr::List(l) => {
                let items: Vec<SyntaxNode> = l.elements().map(|e| e.syntax().clone()).collect();
                self.seq(&node, items, SeqKind::List, None)
            }
            Expr::Bin(b) => {
                let lhs = b.lhs().map(|e| self.expr(&e)).unwrap_or(text(""));
                let op_tok = b.op().unwrap();
                let tight = matches!(
                    op_tok.kind(),
                    SyntaxKind::CARET | SyntaxKind::DOT2 | SyntaxKind::DOT2EQ
                );
                let op = self.tok(&op_tok);
                let rhs = b.rhs().map(|e| self.expr(&e)).unwrap_or(text(""));
                if tight {
                    concat(vec![lhs, op, rhs])
                } else {
                    concat(vec![lhs, text(" "), op, text(" "), rhs])
                }
            }
            Expr::Prefix(p) => {
                let op_tok = p.op().unwrap();
                let sep = if op_tok.kind() == SyntaxKind::NOT_KW {
                    " "
                } else {
                    ""
                };
                let op = self.tok(&op_tok);
                let operand = p.operand().map(|e| self.expr(&e)).unwrap_or(text(""));
                concat(vec![op, text(sep), operand])
            }
            Expr::If(i) => {
                let if_kw = self.tok_of(&node, SyntaxKind::IF_KW);
                let c = i.condition().map(|e| self.expr(&e)).unwrap_or(text(""));
                let then_kw = self.tok_of(&node, SyntaxKind::THEN_KW);
                let a = i.then_branch().map(|e| self.expr(&e)).unwrap_or(text(""));
                let else_kw = self.tok_of(&node, SyntaxKind::ELSE_KW);
                let b = i.else_branch().map(|e| self.expr(&e)).unwrap_or(text(""));
                concat(vec![
                    if_kw,
                    text(" "),
                    c,
                    text(" "),
                    then_kw,
                    text(" "),
                    a,
                    text(" "),
                    else_kw,
                    text(" "),
                    b,
                ])
            }
            Expr::Call(c) => {
                let callee = c.callee();
                let name = match &callee {
                    Some(Expr::NameRef(n)) => n.ident().map(|t| t.text().to_string()),
                    _ => None,
                };
                let callee = callee.map(|e| self.expr(&e)).unwrap_or(text(""));
                let args = match c.arg_list() {
                    Some(al) => {
                        let items: Vec<SyntaxNode> =
                            al.args().map(|a| a.syntax().clone()).collect();
                        let order = name.and_then(|n| self.order_for(&n));
                        self.seq(al.syntax(), items, SeqKind::Args, order)
                    }
                    None => text(""),
                };
                concat(vec![callee, args])
            }
            Expr::Member(m) => {
                let recv = m.receiver().map(|e| self.expr(&e)).unwrap_or(text(""));
                let dot = self.tok_of(&node, SyntaxKind::DOT);
                let name = self.tok_of(&node, SyntaxKind::IDENT);
                concat(vec![recv, dot, name])
            }
            Expr::Index(i) => {
                let base = i.base().map(|e| self.expr(&e)).unwrap_or(text(""));
                let open = self.tok_of(&node, SyntaxKind::L_BRACK);
                let idx = i.index().map(|e| self.expr(&e)).unwrap_or(text(""));
                let close = self.tok_of(&node, SyntaxKind::R_BRACK);
                concat(vec![base, open, idx, close])
            }
        }
    }

    /// A bracketed, comma-separated sequence: a list, a tuple, or call
    /// arguments. Lists and tuples break one element per line (+2, with a
    /// trailing comma) when too long; argument lists only break when a
    /// comment forces them to.
    fn seq(
        &mut self,
        node: &SyntaxNode,
        items: Vec<SyntaxNode>,
        kind: SeqKind,
        order: Option<Vec<String>>,
    ) -> Doc {
        let open = node
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| matches!(t.kind(), SyntaxKind::L_PAREN | SyntaxKind::L_BRACK))
            .unwrap();
        let close = last_token(node).unwrap();
        let mut force = self.has_trailing(Some(open.clone()));
        let open_doc = self.tok(&open);

        let mut built = Vec::new();
        for item in &items {
            let first = first_token(item).unwrap();
            let leading = self.comments.take_leading(first.text_range().start());
            force |= !leading.is_empty();
            let comma = next_significant_sibling(item).filter(|t| t.kind() == SyntaxKind::COMMA);
            force |= self.has_trailing(last_token(item)) || self.has_trailing(comma.clone());
            let (label, doc) = match Label::cast(item.clone()) {
                Some(l) => (l.name().map(|n| n.text().to_string()), self.label_doc(&l)),
                None => (
                    None,
                    Expr::cast(item.clone())
                        .map(|e| self.expr(&e))
                        .unwrap_or(text("")),
                ),
            };
            let comma = comma.map(|c| self.token(&c, ""));
            built.push(Some(Item {
                label,
                leading,
                doc,
                comma,
            }));
        }

        // Labelled call arguments are sorted like command labels, as long as
        // they all come after the positional ones.
        let mut idx: Vec<usize> = (0..built.len()).collect();
        if let Some(order) = order {
            let first_labelled = built
                .iter()
                .position(|b| b.as_ref().unwrap().label.is_some());
            if let Some(start) = first_labelled
                && built[start..]
                    .iter()
                    .all(|b| b.as_ref().unwrap().label.is_some())
            {
                let names: Vec<String> = built[start..]
                    .iter()
                    .map(|b| b.as_ref().unwrap().label.clone().unwrap())
                    .collect();
                let order: Vec<&str> = order.iter().map(String::as_str).collect();
                let tail = canonical_order(&names, &order);
                idx.truncate(start);
                idx.extend(tail.into_iter().map(|i| i + start));
            }
        }

        let dangling = self.comments.take_leading(close.text_range().start());
        force |= !dangling.is_empty();
        let close_doc = self.tok(&close);

        if built.is_empty() && dangling.is_empty() {
            return concat(vec![open_doc, close_doc]);
        }
        let single_tuple = kind == SeqKind::Tuple && built.len() == 1;
        let mut inner = Vec::new();
        for (k, &i) in idx.iter().enumerate() {
            let item = built[i].take().unwrap();
            if k > 0 {
                inner.push(text(","));
                inner.push(Doc::Line);
            } else {
                inner.push(Doc::SoftLine);
            }
            for c in item.leading {
                inner.push(text(c.text));
                inner.push(Doc::HardLine);
            }
            inner.push(item.doc);
            if let Some(c) = item.comma {
                inner.push(c);
            }
        }
        if !idx.is_empty() {
            inner.push(Doc::IfBreak {
                broken: ",",
                flat: if single_tuple { "," } else { "" },
            });
        }
        for c in dangling {
            inner.push(Doc::HardLine);
            inner.push(text(c.text));
        }
        if force {
            inner.push(Doc::BreakParent);
        }
        group(
            concat(vec![
                open_doc,
                indent(2, concat(inner)),
                Doc::SoftLine,
                close_doc,
            ]),
            kind != SeqKind::Args,
        )
    }
}

fn next_significant_sibling(node: &SyntaxNode) -> Option<SyntaxToken> {
    let mut el = node.next_sibling_or_token();
    while let Some(e) = el {
        match e {
            makeshift_syntax::NodeOrToken::Token(t) if t.kind().is_trivia() => {
                el = t.next_sibling_or_token()
            }
            makeshift_syntax::NodeOrToken::Token(t) => return Some(t),
            makeshift_syntax::NodeOrToken::Node(_) => return None,
        }
    }
    None
}
