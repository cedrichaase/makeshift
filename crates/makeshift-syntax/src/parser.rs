//! Recursive-descent parser producing a lossless rowan tree (spec §3).
//!
//! Trivia (whitespace, comments) is attached to whichever node is open when
//! the next significant token is consumed; new nodes flush pending trivia
//! first, so comments between statements belong to the enclosing block.
//!
//! Error recovery: an error inside a line skips to the end of the line
//! (wrapped in an `ERROR` node) and parsing resumes with the next
//! statement. Brackets left open are closed at the end of the logical line.

use std::collections::HashSet;

use rowan::{Checkpoint, GreenNode, GreenNodeBuilder, TextRange, TextSize};

use crate::SyntaxKind::{self, *};
use crate::diagnostic::SyntaxError;
use crate::lexer::{Token, lex};

pub(crate) fn parse_source(src: &str) -> (GreenNode, Vec<SyntaxError>) {
    let (tokens, mut errors) = lex(src);
    let sig = tokens
        .iter()
        .enumerate()
        .filter(|(_, t)| !t.kind.is_trivia())
        .map(|(i, _)| i)
        .collect();
    let mut p = Parser {
        src,
        tokens,
        sig,
        sig_pos: 0,
        pos: 0,
        builder: GreenNodeBuilder::new(),
        errors: Vec::new(),
        line_has_error: false,
        stmt_indent: 0,
        in_def_head: false,
    };
    p.source_file();
    errors.append(&mut p.errors);
    errors.sort_by_key(|e| (e.range.start(), e.range.end()));
    errors.dedup_by(|a, b| a.range == b.range && a.message == b.message);
    (p.builder.finish(), errors)
}

struct Parser<'a> {
    src: &'a str,
    tokens: Vec<Token>,
    /// Indices of the significant (non-trivia) tokens.
    sig: Vec<usize>,
    /// Index into `sig` of the current token.
    sig_pos: usize,
    /// Index into `tokens` of the next token to add to the tree.
    pos: usize,
    builder: GreenNodeBuilder<'static>,
    errors: Vec<SyntaxError>,
    /// Suppresses cascading errors until the next line break.
    line_has_error: bool,
    /// Indentation of the statement being parsed.
    stmt_indent: usize,
    /// Parsing a `def` head, whose labels declare parameter names.
    in_def_head: bool,
}

/// Tokens that may start a command subject (spec §3.2).
fn starts_subject(kind: SyntaxKind) -> bool {
    matches!(kind, IDENT | NUMBER | STRING) || kind.is_literal_keyword()
}

/// Tokens that may name a label. Keywords are allowed because `:` is never
/// an operator, so `through:` can only be a label (`arc through: p`); the
/// name is stored as an `IDENT` token in the tree.
fn names_label(kind: SyntaxKind) -> bool {
    kind == IDENT || kind.is_keyword()
}

impl Parser<'_> {
    // ------------------------------------------------------------ tokens --

    fn nth_token(&self, n: usize) -> Option<&Token> {
        self.sig.get(self.sig_pos + n).map(|&i| &self.tokens[i])
    }

    fn nth(&self, n: usize) -> SyntaxKind {
        self.nth_token(n).map_or(SyntaxKind::__LAST, |t| t.kind)
    }

    fn current(&self) -> SyntaxKind {
        self.nth(0)
    }

    fn at(&self, kind: SyntaxKind) -> bool {
        self.current() == kind
    }

    fn at_eof(&self) -> bool {
        self.sig_pos >= self.sig.len()
    }

    /// At a `NEWLINE` or the end of input.
    fn at_line_end(&self) -> bool {
        self.at(NEWLINE) || self.at_eof()
    }

    /// At `IDENT :`, or a keyword used as a label name (`through:`).
    fn at_label(&self) -> bool {
        names_label(self.current()) && self.nth(1) == COLON
    }

    fn current_range(&self) -> TextRange {
        match self.nth_token(0) {
            Some(t) => t.range,
            None => TextRange::empty(TextSize::of(self.src)),
        }
    }

    fn current_text(&self) -> &str {
        &self.src[self.current_range()]
    }

    fn prev_range(&self) -> TextRange {
        if self.sig_pos == 0 {
            return TextRange::empty(0.into());
        }
        self.tokens[self.sig[self.sig_pos - 1]].range
    }

    fn eat_trivia(&mut self) {
        let until = self
            .sig
            .get(self.sig_pos)
            .copied()
            .unwrap_or(self.tokens.len());
        while self.pos < until {
            let t = self.tokens[self.pos];
            self.builder.token(t.kind.into(), &self.src[t.range]);
            self.pos += 1;
        }
    }

    fn bump(&mut self) {
        self.eat_trivia();
        if let Some(&i) = self.sig.get(self.sig_pos) {
            let t = self.tokens[i];
            if t.kind == NEWLINE {
                self.line_has_error = false;
            }
            if !t.kind.is_virtual() && !t.range.is_empty() {
                self.builder.token(t.kind.into(), &self.src[t.range]);
            }
            self.pos = i + 1;
            self.sig_pos += 1;
        }
    }

    /// Like [`Self::bump`], but stores the token as `kind` (a keyword used
    /// as a label name becomes an `IDENT`).
    fn bump_as(&mut self, kind: SyntaxKind) {
        self.eat_trivia();
        if let Some(&i) = self.sig.get(self.sig_pos) {
            let t = self.tokens[i];
            self.builder.token(kind.into(), &self.src[t.range]);
            self.pos = i + 1;
            self.sig_pos += 1;
        }
    }

    fn eat(&mut self, kind: SyntaxKind) -> bool {
        if self.at(kind) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn start(&mut self, kind: SyntaxKind) {
        self.eat_trivia();
        self.builder.start_node(kind.into());
    }

    fn finish(&mut self) {
        self.builder.finish_node();
    }

    fn checkpoint(&mut self) -> Checkpoint {
        self.eat_trivia();
        self.builder.checkpoint()
    }

    fn wrap(&mut self, cp: Checkpoint, kind: SyntaxKind) {
        self.builder.start_node_at(cp, kind.into());
    }

    // ------------------------------------------------------------ errors --

    fn push_error(&mut self, err: SyntaxError) {
        // The lexer already reported invalid characters.
        if !self.line_has_error && !self.at(ERROR_TOKEN) {
            self.errors.push(err);
        }
        self.line_has_error = true;
    }

    fn error_here(&mut self, message: impl Into<String>) {
        let range = self.current_range();
        self.push_error(SyntaxError::new(message, range));
    }

    fn error_here_help(&mut self, message: impl Into<String>, help: &str) {
        let range = self.current_range();
        self.push_error(SyntaxError::new(message, range).with_help(help));
    }

    fn found(&self) -> String {
        if self.at_line_end() {
            "end of line".to_string()
        } else if matches!(self.current(), IDENT | NUMBER | STRING) {
            format!("`{}`", self.current_text())
        } else {
            self.current().describe().to_string()
        }
    }

    /// Skips the rest of the logical line into an `ERROR` node.
    fn skip_to_line_end(&mut self) {
        if self.at_line_end() || self.at(INDENT) || self.at(DEDENT) {
            return;
        }
        self.start(ERROR);
        while !self.at_line_end() && !self.at(INDENT) && !self.at(DEDENT) {
            self.bump();
        }
        self.finish();
    }

    /// Expects the end of a logical line; reports and skips anything else.
    fn expect_newline(&mut self) {
        if !self.at_line_end() {
            let msg = if self.at(IDENT) && !self.at_label() {
                format!("unexpected {}", self.found())
            } else {
                format!("unexpected {} at the end of the statement", self.found())
            };
            let range = self.current_range();
            let mut err = SyntaxError::new(msg, range);
            if self.at(IDENT) {
                err = err.with_help("commands take at most one positional argument (the subject); write the others as `label: value`");
            } else if self.at(COLON) {
                err = err.with_help("only plain names can be labels: `name: value`");
            }
            self.push_error(err);
            self.skip_to_line_end();
        }
        self.eat(NEWLINE);
    }

    // -------------------------------------------------------- statements --

    fn source_file(&mut self) {
        self.builder.start_node(SOURCE_FILE.into());
        let mut first = true;
        while !self.at_eof() {
            match self.current() {
                INDENT => self.unexpected_block(),
                DEDENT | NEWLINE => self.bump(),
                MAKESHIFT_KW if !first => {
                    let range = self.current_range();
                    self.push_error(
                        SyntaxError::new(
                            "the `makeshift` version header must be the first statement",
                            range,
                        )
                        .with_help("move it to the top of the file"),
                    );
                    self.header();
                }
                _ => self.statement(),
            }
            first = false;
        }
        self.eat_trivia();
        self.finish();
    }

    /// An indented block where none is allowed: report it, but still parse
    /// its statements so later errors are found.
    fn unexpected_block(&mut self) {
        let range = self.current_range();
        let line_start = self.src[..usize::from(range.start())]
            .rfind('\n')
            .map_or(0, |i| i + 1);
        let range = TextRange::new(TextSize::from(line_start as u32), range.start());
        self.errors.push(
            SyntaxError::new("unexpected indentation", range)
                .with_help("only `sketch`, `body`, `def`, `for`, `if`, `else` and block-taking commands open an indented block"),
        );
        self.start(ERROR);
        self.block_inner();
        self.finish();
    }

    /// Byte column of an offset (indentation is ASCII spaces).
    fn column(&self, offset: TextSize) -> usize {
        let off = usize::from(offset);
        off - self.src[..off].rfind('\n').map_or(0, |i| i + 1)
    }

    fn statement(&mut self) {
        self.stmt_indent = self.column(self.current_range().start());
        match self.current() {
            MAKESHIFT_KW => self.header(),
            PARAM_KW => self.param(),
            SKETCH_KW => self.named_block(SKETCH_STMT, false),
            BODY_KW => self.named_block(BODY_STMT, true),
            DEF_KW => self.def(),
            FOR_KW => self.for_stmt(),
            IF_KW => self.if_stmt(),
            ELSE_KW => {
                self.error_here("`else` without a matching `if`");
                self.start(ERROR);
                self.else_clause();
                self.finish();
            }
            CONSTRAIN_KW => self.simple_kw(CONSTRAIN_STMT, false),
            ASSERT_KW => self.simple_kw(ASSERT_STMT, true),
            EXPORT_KW => self.simple_kw(EXPORT_STMT, true),
            IDENT if self.nth(1) == COLON => {
                let range = self.current_range();
                self.push_error(
                    SyntaxError::new("a line cannot start with a label", range)
                        .with_help("continuation lines go directly after their command, indented 4 spaces deeper"),
                );
                self.start(ERROR);
                self.labels(&mut HashSet::new());
                self.finish();
                self.expect_newline();
            }
            IDENT if self.nth(1) == EQ => self.binding(),
            IDENT => self.command(),
            _ => {
                let msg = format!("expected a statement, found {}", self.found());
                self.error_here(msg);
                self.start(ERROR);
                if !self.at_line_end() {
                    self.bump();
                }
                self.finish();
                self.skip_to_line_end();
                self.eat(NEWLINE);
            }
        }
    }

    fn header(&mut self) {
        self.start(HEADER_STMT);
        self.bump();
        if self.at(NUMBER) {
            self.bump();
        } else {
            let msg = format!(
                "expected a language version such as `0.1`, found {}",
                self.found()
            );
            self.error_here(msg);
        }
        self.expect_newline();
        self.no_block();
        self.finish();
    }

    fn param(&mut self) {
        self.start(PARAM_STMT);
        self.bump();
        self.expect_name("a parameter name");
        if !self.eat(EQ) {
            let msg = format!(
                "expected `=` after the parameter name, found {}",
                self.found()
            );
            self.error_here_help(msg, "parameters need a default value: `param wall = 2mm`");
        } else {
            self.expr();
        }
        let mut seen = HashSet::new();
        self.labels(&mut seen);
        self.expect_newline();
        self.continuation(&mut seen);
        self.no_block();
        self.finish();
    }

    /// `sketch [name] {label}` and `body name {label}`, each with a block.
    fn named_block(&mut self, kind: SyntaxKind, name_required: bool) {
        let head = self.current_range();
        self.start(kind);
        self.bump();
        if self.at(IDENT) && !self.at_label() {
            self.bump();
        } else if name_required {
            let msg = format!(
                "expected a name after {}, found {}",
                kind_keyword(kind),
                self.found()
            );
            self.error_here(msg);
        }
        let mut seen = HashSet::new();
        self.labels(&mut seen);
        self.expect_newline();
        self.continuation(&mut seen);
        self.block(true, head);
        self.finish();
    }

    fn def(&mut self) {
        let head = self.current_range();
        self.start(DEF_STMT);
        self.bump();
        self.expect_name("a definition name");
        let mut seen = HashSet::new();
        self.in_def_head = true;
        self.labels(&mut seen);
        if self.eat(EQ) {
            self.in_def_head = false;
            self.expr();
            self.expect_newline();
            if self.at(INDENT) {
                let range = self.current_range();
                self.push_error(
                    SyntaxError::new(
                        "a `def ... = expr` function cannot also have a block",
                        range,
                    )
                    .with_help("remove the `= expr` to make it a macro, or remove the block"),
                );
                self.unexpected_block_quiet();
            }
        } else {
            self.expect_newline();
            self.continuation(&mut seen);
            self.in_def_head = false;
            self.block(true, head);
        }
        self.finish();
    }

    fn for_stmt(&mut self) {
        let head = self.current_range();
        self.start(FOR_STMT);
        self.bump();
        self.expect_name("a loop variable");
        if !self.eat(IN_KW) {
            let msg = format!("expected `in`, found {}", self.found());
            self.error_here(msg);
        } else {
            self.expr();
        }
        self.expect_newline();
        self.block(true, head);
        self.finish();
    }

    fn if_stmt(&mut self) {
        let head = self.current_range();
        self.start(IF_STMT);
        self.bump();
        self.expr();
        self.expect_newline();
        self.block(true, head);
        while self.at(ELSE_KW) {
            let is_final = self.nth(1) != IF_KW;
            self.else_clause();
            if is_final {
                if self.at(ELSE_KW) {
                    self.error_here("`else` after the final `else` of this `if`");
                }
                break;
            }
        }
        self.finish();
    }

    fn else_clause(&mut self) {
        let head = self.current_range();
        self.start(ELSE_CLAUSE);
        self.bump();
        if self.eat(IF_KW) {
            self.expr();
        }
        self.expect_newline();
        self.block(true, head);
        self.finish();
    }

    /// `constrain expr`, `assert expr {label}`, `export expr {label}`.
    fn simple_kw(&mut self, kind: SyntaxKind, labels: bool) {
        self.start(kind);
        self.bump();
        self.expr();
        let mut seen = HashSet::new();
        if labels {
            self.labels(&mut seen);
        }
        self.expect_newline();
        if labels {
            self.continuation(&mut seen);
        }
        self.no_block();
        self.finish();
    }

    fn binding(&mut self) {
        self.start(BINDING_STMT);
        self.bump(); // name
        self.bump(); // =
        // `x = cmd` followed by continuation lines is a command too.
        let continued = self.nth(1) == NEWLINE && names_label(self.nth(2)) && self.nth(3) == COLON;
        if self.at(IDENT) && (starts_subject(self.nth(1)) || continued) {
            self.command();
        } else {
            self.expr();
            // a value binding takes `for:` only (§16.2): `t = 6mm for: cutter`
            if self.at(FOR_KW) && self.nth(1) == COLON {
                self.label(&mut HashSet::new());
            }
            self.expect_newline();
            self.no_block();
        }
        self.finish();
    }

    /// `head [subject] {label}`, continuation lines, optional block.
    fn command(&mut self) {
        let head = self.current_range();
        self.start(COMMAND);
        self.bump();
        let k = self.current();
        if starts_subject(k) && !self.at_label() {
            self.start(SUBJECT);
            self.expr();
            self.finish();
        } else if matches!(k, MINUS | PLUS | TILDE | L_PAREN | L_BRACK) {
            let start = self.current_range();
            let adjacent = start.start() == head.end();
            let n_errors = self.errors.len();
            self.start(SUBJECT);
            self.expr();
            self.finish();
            // This error explains the problem better than whatever the
            // subject expression itself reported.
            self.errors.truncate(n_errors);
            self.line_has_error = false;
            let range = TextRange::new(start.start(), self.prev_range().end().max(start.end()));
            let head_text = &self.src[head];
            let err = if k == L_PAREN && adjacent {
                SyntaxError::new(format!("`{head_text}(...)` is call syntax, which only works inside expressions"), range)
                    .with_help(format!("as a statement, write the command without parentheses: `{head_text} label: value`"))
            } else {
                let what = k.describe();
                SyntaxError::new(format!("a command subject cannot start with {what}"), range)
                    .with_label("ambiguous: this reads as an expression")
                    .with_help(format!(
                        "pass the value with a label instead, for example `{head_text} by: {}`",
                        &self.src[range]
                    ))
            };
            self.push_error(err);
        }
        let mut seen = HashSet::new();
        self.labels(&mut seen);
        self.expect_newline();
        self.continuation(&mut seen);
        self.block(false, head);
        self.finish();
    }

    fn expect_name(&mut self, what: &str) {
        if self.at(IDENT) && !self.at_label() {
            self.bump();
        } else {
            let msg = if self.current().is_keyword() {
                format!("expected {what}, found the keyword {}", self.found())
            } else {
                format!("expected {what}, found {}", self.found())
            };
            self.error_here(msg);
        }
    }

    /// Zero or more `name: value` labels on the current line.
    fn labels(&mut self, seen: &mut HashSet<String>) {
        while self.at_label() {
            self.label(seen);
        }
    }

    fn label(&mut self, seen: &mut HashSet<String>) {
        let name_range = self.current_range();
        let name = self.current_text().to_string();
        if self.in_def_head && self.current().is_keyword() {
            self.push_error(
                SyntaxError::new(
                    format!("a parameter cannot be named `{name}`: it is a keyword"),
                    name_range,
                )
                .with_help("choose another name; the body could not refer to this one"),
            );
        }
        self.start(LABEL);
        self.bump_as(IDENT);
        let colon = self.current_range();
        self.bump();
        if !seen.insert(name.clone()) {
            self.push_error(
                SyntaxError::new(format!("duplicate label `{name}:`"), name_range)
                    .with_help("each label can be given only once"),
            );
        }
        if self.at_line_end()
            || self.at_label()
            || matches!(self.current(), COMMA | R_PAREN | R_BRACK)
        {
            self.push_error(
                SyntaxError::new(
                    format!("label `{name}:` has no value"),
                    name_range.cover(colon),
                )
                .with_help(format!("write a value after the colon: `{name}: value`")),
            );
            // Allow the next label on this line to be reported too.
            self.line_has_error = false;
        } else {
            self.expr();
        }
        self.finish();
    }

    /// Continuation lines (§3.3): lines starting with `IDENT :` right after
    /// the statement's first line.
    fn continuation(&mut self, seen: &mut HashSet<String>) {
        while self.at_label() {
            if self.column(self.current_range().start()) <= self.stmt_indent {
                let range = self.current_range();
                self.push_error(
                    SyntaxError::new("continuation line is not indented", range)
                        .with_help("indent continuation lines 4 spaces deeper than their command"),
                );
            }
            self.labels(seen);
            self.expect_newline();
        }
    }

    /// An optional or required indented block.
    fn block(&mut self, required: bool, head: TextRange) {
        if self.at(INDENT) {
            self.start(BLOCK);
            self.block_inner();
            self.finish();
        } else if required {
            let line_end = self.src[usize::from(head.start())..]
                .find(['\n', '\r'])
                .map_or(self.src.len(), |i| usize::from(head.start()) + i);
            let range = TextRange::new(head.start(), TextSize::from(line_end as u32));
            let what = &self.src[head];
            self.errors.push(
                SyntaxError::new(format!("expected an indented block after `{what}`"), range)
                    .with_help("indent the statements of the block by 2 spaces"),
            );
        }
    }

    /// `INDENT statement* DEDENT`
    fn block_inner(&mut self) {
        self.bump(); // INDENT
        while !self.at_eof() && !self.at(DEDENT) {
            match self.current() {
                INDENT => self.unexpected_block(),
                NEWLINE => self.bump(),
                _ => self.statement(),
            }
        }
        self.bump(); // DEDENT
    }

    /// Statements that cannot take a block.
    fn no_block(&mut self) {
        if self.at(INDENT) {
            self.unexpected_block();
        }
    }

    fn unexpected_block_quiet(&mut self) {
        self.start(ERROR);
        self.block_inner();
        self.finish();
    }

    // ------------------------------------------------------- expressions --

    /// Level 1: `if c then a else b`, otherwise `or`.
    fn expr(&mut self) {
        if self.at(IF_KW) {
            self.start(IF_EXPR);
            self.bump();
            self.expr();
            if self.eat(THEN_KW) {
                self.expr();
                if self.eat(ELSE_KW) {
                    self.expr();
                } else {
                    let msg = format!(
                        "expected `else` in the `if` expression, found {}",
                        self.found()
                    );
                    self.error_here_help(
                        msg,
                        "an `if` expression needs both branches: `if c then a else b`",
                    );
                }
            } else {
                let msg = format!(
                    "expected `then` in the `if` expression, found {}",
                    self.found()
                );
                self.error_here_help(msg, "write `if c then a else b`");
            }
            self.finish();
        } else {
            self.or_expr();
        }
    }

    fn binary_left(&mut self, ops: &[SyntaxKind], next: fn(&mut Self)) {
        let cp = self.checkpoint();
        next(self);
        while ops.contains(&self.current()) {
            self.wrap(cp, BIN_EXPR);
            self.bump();
            next(self);
            self.finish();
        }
    }

    fn or_expr(&mut self) {
        self.binary_left(&[OR_KW], Self::and_expr);
    }

    fn and_expr(&mut self) {
        self.binary_left(&[AND_KW], Self::not_expr);
    }

    fn not_expr(&mut self) {
        if self.at(NOT_KW) {
            self.start(PREFIX_EXPR);
            self.bump();
            self.not_expr();
            self.finish();
        } else {
            self.cmp_expr();
        }
    }

    fn cmp_expr(&mut self) {
        const CMP: [SyntaxKind; 6] = [EQ2, NEQ, LT, LE, GT, GE];
        let cp = self.checkpoint();
        self.range_expr();
        let mut count = 0;
        while CMP.contains(&self.current()) {
            if count == 1 {
                let range = self.current_range();
                self.push_error(
                    SyntaxError::new("comparisons cannot be chained", range)
                        .with_label("second comparison")
                        .with_help("combine two comparisons with `and`: `a < b and b < c`"),
                );
            }
            count += 1;
            self.wrap(cp, BIN_EXPR);
            self.bump();
            self.range_expr();
            self.finish();
        }
    }

    fn range_expr(&mut self) {
        let cp = self.checkpoint();
        self.add_expr();
        let mut count = 0;
        while matches!(self.current(), DOT2 | DOT2EQ) {
            if count == 1 {
                let range = self.current_range();
                self.push_error(SyntaxError::new("ranges cannot be chained", range));
            }
            count += 1;
            self.wrap(cp, BIN_EXPR);
            self.bump();
            self.add_expr();
            self.finish();
        }
    }

    fn add_expr(&mut self) {
        self.binary_left(&[PLUS, MINUS], Self::mul_expr);
    }

    fn mul_expr(&mut self) {
        self.binary_left(&[STAR, SLASH, PERCENT], Self::unary_expr);
    }

    fn unary_expr(&mut self) {
        if matches!(self.current(), MINUS | PLUS | TILDE) {
            self.start(PREFIX_EXPR);
            self.bump();
            self.unary_expr();
            self.finish();
        } else {
            self.power_expr();
        }
    }

    fn power_expr(&mut self) {
        let cp = self.checkpoint();
        self.postfix_expr();
        if self.at(CARET) {
            self.wrap(cp, BIN_EXPR);
            self.bump();
            self.unary_expr(); // right-associative, allows `2^-1`
            self.finish();
        }
    }

    fn postfix_expr(&mut self) {
        let cp = self.checkpoint();
        self.primary();
        loop {
            match self.current() {
                L_PAREN => {
                    self.wrap(cp, CALL_EXPR);
                    self.arg_list();
                    self.finish();
                }
                DOT => {
                    self.wrap(cp, MEMBER_EXPR);
                    self.bump();
                    if self.at(IDENT) {
                        self.bump();
                    } else {
                        let msg =
                            format!("expected a member name after `.`, found {}", self.found());
                        self.error_here(msg);
                    }
                    self.finish();
                }
                L_BRACK => {
                    let open = self.current_range();
                    self.wrap(cp, INDEX_EXPR);
                    self.bump();
                    self.expr();
                    self.close(R_BRACK, open);
                    self.finish();
                }
                _ => break,
            }
        }
    }

    fn primary(&mut self) {
        match self.current() {
            _ if self.at_label() => {
                let range = self.current_range().cover(self.nth_token(1).unwrap().range);
                let name = self.current_text().to_string();
                self.push_error(
                    SyntaxError::new(
                        format!("expected a value, found the label `{name}:`"),
                        range,
                    )
                    .with_help("a label needs a value before the next label"),
                );
            }
            NUMBER | STRING | TRUE_KW | FALSE_KW | NONE_KW | THROUGH_KW => {
                self.start(LITERAL);
                self.bump();
                self.finish();
            }
            IDENT => {
                self.start(NAME_REF);
                self.bump();
                self.finish();
            }
            L_PAREN => self.paren_or_tuple(),
            L_BRACK => self.list(),
            _ => {
                let msg = format!("expected an expression, found {}", self.found());
                self.error_here(msg);
                if !self.at_line_end()
                    && !matches!(self.current(), R_PAREN | R_BRACK | COMMA | INDENT | DEDENT)
                    && !self.at_label()
                {
                    self.start(ERROR);
                    self.bump();
                    self.finish();
                }
            }
        }
    }

    /// `(a)` or a tuple `(a, b, ...)`.
    fn paren_or_tuple(&mut self) {
        let open = self.current_range();
        let cp = self.checkpoint();
        self.bump();
        if self.at(R_PAREN) {
            let range = open.cover(self.current_range());
            self.push_error(SyntaxError::new(
                "empty parentheses `()` are not a value",
                range,
            ));
            self.wrap(cp, TUPLE_EXPR);
            self.bump();
            self.finish();
            return;
        }
        self.expr();
        let mut kind = PAREN_EXPR;
        while self.at(COMMA) {
            kind = TUPLE_EXPR;
            self.bump();
            if self.at(R_PAREN) {
                break;
            }
            self.expr();
        }
        self.wrap(cp, kind);
        self.close(R_PAREN, open);
        self.finish();
    }

    fn list(&mut self) {
        let open = self.current_range();
        self.start(LIST_EXPR);
        self.bump();
        while !self.at(R_BRACK) && !self.at_line_end() {
            self.expr();
            if !self.eat(COMMA) {
                break;
            }
        }
        self.close(R_BRACK, open);
        self.finish();
    }

    /// `( [arg {, arg} [,]] )` where an arg is `expr` or `name: expr`.
    fn arg_list(&mut self) {
        let open = self.current_range();
        self.start(ARG_LIST);
        self.bump();
        let mut seen = HashSet::new();
        // call arguments in a `def` default are not parameter names
        let in_def_head = std::mem::replace(&mut self.in_def_head, false);
        while !self.at(R_PAREN) && !self.at_line_end() {
            if self.at_label() {
                self.label(&mut seen);
            } else {
                self.expr();
            }
            if !self.eat(COMMA) {
                break;
            }
        }
        self.in_def_head = in_def_head;
        self.close(R_PAREN, open);
        self.finish();
    }

    /// Expects a closing bracket, with recovery.
    fn close(&mut self, kind: SyntaxKind, open: TextRange) {
        if self.eat(kind) {
            return;
        }
        let open_text = &self.src[open];
        if self.at_line_end() || matches!(self.current(), INDENT | DEDENT) {
            self.push_error(
                SyntaxError::new(format!("unclosed `{open_text}`"), open)
                    .with_label("this bracket is never closed")
                    .with_help(format!("add {} to close it", kind.describe())),
            );
            return;
        }
        let msg = format!(
            "expected `,` or {}, found {}",
            kind.describe(),
            self.found()
        );
        let range = self.current_range();
        self.push_error(SyntaxError::new(msg, range));
        // Skip to the matching closing bracket on this line, if any.
        self.start(ERROR);
        let mut depth = 0usize;
        while !self.at_line_end() {
            match self.current() {
                L_PAREN | L_BRACK => depth += 1,
                R_PAREN | R_BRACK if depth > 0 => depth -= 1,
                k if k == kind => break,
                R_PAREN | R_BRACK => break,
                _ => {}
            }
            self.bump();
        }
        self.finish();
        self.eat(kind);
    }
}

fn kind_keyword(kind: SyntaxKind) -> &'static str {
    match kind {
        SKETCH_STMT => "`sketch`",
        BODY_STMT => "`body`",
        _ => "the keyword",
    }
}
