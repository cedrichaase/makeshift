//! Token and node kinds of the concrete syntax tree.

/// Every kind of token and node in the makeshift syntax tree.
///
/// Tokens come first, then nodes. `INDENT` and `DEDENT` are produced by the
/// lexer but never stored in the tree (they are zero-width and carry no
/// text).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u16)]
#[allow(non_camel_case_types)]
pub enum SyntaxKind {
    // ---- trivia ----
    /// Spaces, tabs, and newlines that do not end a logical line.
    WHITESPACE = 0,
    /// `# ...` up to (not including) the line break.
    COMMENT,

    // ---- layout ----
    /// A line break that ends a logical line.
    NEWLINE,
    /// Zero-width: the following line is indented deeper (lexer only).
    INDENT,
    /// Zero-width: the following line is indented less (lexer only).
    DEDENT,

    // ---- literals and names ----
    IDENT,
    /// A number with an optional unit suffix: `12`, `0.4`, `2mm`, `1e-3`.
    NUMBER,
    /// A double-quoted string, including the quotes and any `{expr}`.
    STRING,

    // ---- keywords ----
    MAKESHIFT_KW,
    PARAM_KW,
    SKETCH_KW,
    BODY_KW,
    DEF_KW,
    FOR_KW,
    IN_KW,
    IF_KW,
    ELSE_KW,
    THEN_KW,
    CONSTRAIN_KW,
    ASSERT_KW,
    EXPORT_KW,
    AND_KW,
    OR_KW,
    NOT_KW,
    TRUE_KW,
    FALSE_KW,
    NONE_KW,
    THROUGH_KW,

    // ---- operators and punctuation ----
    PLUS,
    MINUS,
    STAR,
    SLASH,
    PERCENT,
    CARET,
    EQ2,
    NEQ,
    LT,
    LE,
    GT,
    GE,
    DOT2,
    DOT2EQ,
    EQ,
    COLON,
    COMMA,
    DOT,
    TILDE,
    L_PAREN,
    R_PAREN,
    L_BRACK,
    R_BRACK,

    /// A character the lexer does not understand.
    ERROR_TOKEN,

    // ---- nodes ----
    SOURCE_FILE,
    /// `makeshift 0.1`
    HEADER_STMT,
    /// `param name = expr {label}`
    PARAM_STMT,
    /// `name = command` or `name = expr`
    BINDING_STMT,
    /// `head [subject] {label}` + continuation lines + optional block.
    COMMAND,
    SKETCH_STMT,
    BODY_STMT,
    DEF_STMT,
    FOR_STMT,
    IF_STMT,
    /// `else` / `else if cond` with its block, a child of `IF_STMT`.
    ELSE_CLAUSE,
    CONSTRAIN_STMT,
    ASSERT_STMT,
    EXPORT_STMT,
    /// An indented block of statements.
    BLOCK,
    /// The positional argument of a command.
    SUBJECT,
    /// `name: value`, in commands, statements, `def` parameters and calls.
    LABEL,

    // ---- expressions ----
    /// number, string, `true` `false` `none` `through`
    LITERAL,
    NAME_REF,
    PAREN_EXPR,
    TUPLE_EXPR,
    LIST_EXPR,
    /// Binary operators, comparisons and ranges.
    BIN_EXPR,
    /// `-x`, `+x`, `~x`, `not x`
    PREFIX_EXPR,
    /// `if c then a else b`
    IF_EXPR,
    CALL_EXPR,
    ARG_LIST,
    MEMBER_EXPR,
    INDEX_EXPR,

    /// Tokens the parser could not make sense of.
    ERROR,

    #[doc(hidden)]
    __LAST,
}

use SyntaxKind::*;

impl SyntaxKind {
    /// Whitespace and comments.
    pub fn is_trivia(self) -> bool {
        matches!(self, WHITESPACE | COMMENT)
    }

    /// Zero-width layout tokens that are not stored in the tree.
    pub fn is_virtual(self) -> bool {
        matches!(self, INDENT | DEDENT)
    }

    pub fn is_keyword(self) -> bool {
        (MAKESHIFT_KW as u16..=THROUGH_KW as u16).contains(&(self as u16))
    }

    /// Keyword kind for an identifier-shaped word.
    pub fn from_keyword(word: &str) -> Option<SyntaxKind> {
        Some(match word {
            "makeshift" => MAKESHIFT_KW,
            "param" => PARAM_KW,
            "sketch" => SKETCH_KW,
            "body" => BODY_KW,
            "def" => DEF_KW,
            "for" => FOR_KW,
            "in" => IN_KW,
            "if" => IF_KW,
            "else" => ELSE_KW,
            "then" => THEN_KW,
            "constrain" => CONSTRAIN_KW,
            "assert" => ASSERT_KW,
            "export" => EXPORT_KW,
            "and" => AND_KW,
            "or" => OR_KW,
            "not" => NOT_KW,
            "true" => TRUE_KW,
            "false" => FALSE_KW,
            "none" => NONE_KW,
            "through" => THROUGH_KW,
            _ => return None,
        })
    }

    /// Literal keywords that may start a command subject (spec §3.2).
    pub fn is_literal_keyword(self) -> bool {
        matches!(self, TRUE_KW | FALSE_KW | NONE_KW | THROUGH_KW)
    }

    /// Keywords that can only start a statement, never appear in an
    /// expression.
    pub fn is_statement_keyword(self) -> bool {
        matches!(
            self,
            MAKESHIFT_KW
                | PARAM_KW
                | SKETCH_KW
                | BODY_KW
                | DEF_KW
                | FOR_KW
                | CONSTRAIN_KW
                | ASSERT_KW
                | EXPORT_KW
        )
    }

    /// Human readable description for error messages.
    pub fn describe(self) -> &'static str {
        match self {
            WHITESPACE => "whitespace",
            COMMENT => "a comment",
            NEWLINE => "end of line",
            INDENT => "indentation",
            DEDENT => "end of block",
            IDENT => "a name",
            NUMBER => "a number",
            STRING => "a string",
            MAKESHIFT_KW => "`makeshift`",
            PARAM_KW => "`param`",
            SKETCH_KW => "`sketch`",
            BODY_KW => "`body`",
            DEF_KW => "`def`",
            FOR_KW => "`for`",
            IN_KW => "`in`",
            IF_KW => "`if`",
            ELSE_KW => "`else`",
            THEN_KW => "`then`",
            CONSTRAIN_KW => "`constrain`",
            ASSERT_KW => "`assert`",
            EXPORT_KW => "`export`",
            AND_KW => "`and`",
            OR_KW => "`or`",
            NOT_KW => "`not`",
            TRUE_KW => "`true`",
            FALSE_KW => "`false`",
            NONE_KW => "`none`",
            THROUGH_KW => "`through`",
            PLUS => "`+`",
            MINUS => "`-`",
            STAR => "`*`",
            SLASH => "`/`",
            PERCENT => "`%`",
            CARET => "`^`",
            EQ2 => "`==`",
            NEQ => "`!=`",
            LT => "`<`",
            LE => "`<=`",
            GT => "`>`",
            GE => "`>=`",
            DOT2 => "`..`",
            DOT2EQ => "`..=`",
            EQ => "`=`",
            COLON => "`:`",
            COMMA => "`,`",
            DOT => "`.`",
            TILDE => "`~`",
            L_PAREN => "`(`",
            R_PAREN => "`)`",
            L_BRACK => "`[`",
            R_BRACK => "`]`",
            ERROR_TOKEN => "an invalid character",
            _ => "a syntax node",
        }
    }
}

impl From<SyntaxKind> for rowan::SyntaxKind {
    fn from(kind: SyntaxKind) -> Self {
        Self(kind as u16)
    }
}

/// The rowan language tag for makeshift trees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MakeshiftLanguage {}

impl rowan::Language for MakeshiftLanguage {
    type Kind = SyntaxKind;

    fn kind_from_raw(raw: rowan::SyntaxKind) -> SyntaxKind {
        assert!(raw.0 < __LAST as u16, "invalid syntax kind {}", raw.0);
        // SAFETY: SyntaxKind is repr(u16) with contiguous discriminants
        // starting at 0, and the assert above checks the range.
        unsafe { std::mem::transmute::<u16, SyntaxKind>(raw.0) }
    }

    fn kind_to_raw(kind: SyntaxKind) -> rowan::SyntaxKind {
        kind.into()
    }
}

pub type SyntaxNode = rowan::SyntaxNode<MakeshiftLanguage>;
pub type SyntaxToken = rowan::SyntaxToken<MakeshiftLanguage>;
pub type SyntaxElement = rowan::SyntaxElement<MakeshiftLanguage>;
