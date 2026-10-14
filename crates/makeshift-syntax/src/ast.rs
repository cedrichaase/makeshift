//! Typed wrappers over the untyped syntax tree.
//!
//! Each wrapper is a cheap handle on a [`SyntaxNode`]. Accessors return
//! `Option` because the tree may contain errors.

use crate::SyntaxKind::{self, *};
use crate::{SyntaxNode, SyntaxToken};

pub trait AstNode: Sized {
    fn can_cast(kind: SyntaxKind) -> bool;
    fn cast(node: SyntaxNode) -> Option<Self>;
    fn syntax(&self) -> &SyntaxNode;
}

macro_rules! ast_node {
    ($(#[$meta:meta])* $name:ident, $kind:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub struct $name(SyntaxNode);

        impl AstNode for $name {
            fn can_cast(kind: SyntaxKind) -> bool {
                kind == $kind
            }
            fn cast(node: SyntaxNode) -> Option<Self> {
                (node.kind() == $kind).then(|| Self(node))
            }
            fn syntax(&self) -> &SyntaxNode {
                &self.0
            }
        }
    };
}

fn child<N: AstNode>(node: &SyntaxNode) -> Option<N> {
    node.children().find_map(N::cast)
}

fn children<N: AstNode>(node: &SyntaxNode) -> impl Iterator<Item = N> + use<N> {
    node.children().filter_map(N::cast)
}

fn token(node: &SyntaxNode, kind: SyntaxKind) -> Option<SyntaxToken> {
    node.children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == kind)
}

/// First significant token of a node.
pub fn first_token(node: &SyntaxNode) -> Option<SyntaxToken> {
    node.descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| !t.kind().is_trivia())
}

/// Last significant token of a node.
pub fn last_token(node: &SyntaxNode) -> Option<SyntaxToken> {
    let mut tok = node.last_token()?;
    while tok.kind().is_trivia() || tok.kind() == NEWLINE {
        tok = tok.prev_token()?;
        if !node.text_range().contains_range(tok.text_range()) {
            return None;
        }
    }
    Some(tok)
}

ast_node!(
    /// A whole `.shift` file.
    SourceFile,
    SOURCE_FILE
);
ast_node!(Header, HEADER_STMT);
ast_node!(Param, PARAM_STMT);
ast_node!(Binding, BINDING_STMT);
ast_node!(Command, COMMAND);
ast_node!(Sketch, SKETCH_STMT);
ast_node!(Body, BODY_STMT);
ast_node!(Def, DEF_STMT);
ast_node!(For, FOR_STMT);
ast_node!(If, IF_STMT);
ast_node!(ElseClause, ELSE_CLAUSE);
ast_node!(Constrain, CONSTRAIN_STMT);
ast_node!(Assert, ASSERT_STMT);
ast_node!(Export, EXPORT_STMT);
ast_node!(Block, BLOCK);
ast_node!(Subject, SUBJECT);
ast_node!(Label, LABEL);

ast_node!(Literal, LITERAL);
ast_node!(NameRef, NAME_REF);
ast_node!(ParenExpr, PAREN_EXPR);
ast_node!(TupleExpr, TUPLE_EXPR);
ast_node!(ListExpr, LIST_EXPR);
ast_node!(BinExpr, BIN_EXPR);
ast_node!(PrefixExpr, PREFIX_EXPR);
ast_node!(IfExpr, IF_EXPR);
ast_node!(CallExpr, CALL_EXPR);
ast_node!(ArgList, ARG_LIST);
ast_node!(MemberExpr, MEMBER_EXPR);
ast_node!(IndexExpr, INDEX_EXPR);

/// A statement.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Stmt {
    Header(Header),
    Param(Param),
    Binding(Binding),
    Command(Command),
    Sketch(Sketch),
    Body(Body),
    Def(Def),
    For(For),
    If(If),
    Constrain(Constrain),
    Assert(Assert),
    Export(Export),
}

impl AstNode for Stmt {
    fn can_cast(kind: SyntaxKind) -> bool {
        matches!(
            kind,
            HEADER_STMT
                | PARAM_STMT
                | BINDING_STMT
                | COMMAND
                | SKETCH_STMT
                | BODY_STMT
                | DEF_STMT
                | FOR_STMT
                | IF_STMT
                | CONSTRAIN_STMT
                | ASSERT_STMT
                | EXPORT_STMT
        )
    }

    fn cast(node: SyntaxNode) -> Option<Self> {
        Some(match node.kind() {
            HEADER_STMT => Stmt::Header(Header(node)),
            PARAM_STMT => Stmt::Param(Param(node)),
            BINDING_STMT => Stmt::Binding(Binding(node)),
            COMMAND => Stmt::Command(Command(node)),
            SKETCH_STMT => Stmt::Sketch(Sketch(node)),
            BODY_STMT => Stmt::Body(Body(node)),
            DEF_STMT => Stmt::Def(Def(node)),
            FOR_STMT => Stmt::For(For(node)),
            IF_STMT => Stmt::If(If(node)),
            CONSTRAIN_STMT => Stmt::Constrain(Constrain(node)),
            ASSERT_STMT => Stmt::Assert(Assert(node)),
            EXPORT_STMT => Stmt::Export(Export(node)),
            _ => return None,
        })
    }

    fn syntax(&self) -> &SyntaxNode {
        match self {
            Stmt::Header(n) => n.syntax(),
            Stmt::Param(n) => n.syntax(),
            Stmt::Binding(n) => n.syntax(),
            Stmt::Command(n) => n.syntax(),
            Stmt::Sketch(n) => n.syntax(),
            Stmt::Body(n) => n.syntax(),
            Stmt::Def(n) => n.syntax(),
            Stmt::For(n) => n.syntax(),
            Stmt::If(n) => n.syntax(),
            Stmt::Constrain(n) => n.syntax(),
            Stmt::Assert(n) => n.syntax(),
            Stmt::Export(n) => n.syntax(),
        }
    }
}

impl Stmt {
    /// The block a statement opens, if any (for `if`, the first branch).
    pub fn block(&self) -> Option<Block> {
        match self {
            Stmt::Command(c) => c.block(),
            Stmt::Binding(b) => b.command().and_then(|c| c.block()),
            _ => child(self.syntax()),
        }
    }
}

/// An expression.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Expr {
    Literal(Literal),
    NameRef(NameRef),
    Paren(ParenExpr),
    Tuple(TupleExpr),
    List(ListExpr),
    Bin(BinExpr),
    Prefix(PrefixExpr),
    If(IfExpr),
    Call(CallExpr),
    Member(MemberExpr),
    Index(IndexExpr),
}

impl AstNode for Expr {
    fn can_cast(kind: SyntaxKind) -> bool {
        matches!(
            kind,
            LITERAL
                | NAME_REF
                | PAREN_EXPR
                | TUPLE_EXPR
                | LIST_EXPR
                | BIN_EXPR
                | PREFIX_EXPR
                | IF_EXPR
                | CALL_EXPR
                | MEMBER_EXPR
                | INDEX_EXPR
        )
    }

    fn cast(node: SyntaxNode) -> Option<Self> {
        Some(match node.kind() {
            LITERAL => Expr::Literal(Literal(node)),
            NAME_REF => Expr::NameRef(NameRef(node)),
            PAREN_EXPR => Expr::Paren(ParenExpr(node)),
            TUPLE_EXPR => Expr::Tuple(TupleExpr(node)),
            LIST_EXPR => Expr::List(ListExpr(node)),
            BIN_EXPR => Expr::Bin(BinExpr(node)),
            PREFIX_EXPR => Expr::Prefix(PrefixExpr(node)),
            IF_EXPR => Expr::If(IfExpr(node)),
            CALL_EXPR => Expr::Call(CallExpr(node)),
            MEMBER_EXPR => Expr::Member(MemberExpr(node)),
            INDEX_EXPR => Expr::Index(IndexExpr(node)),
            _ => return None,
        })
    }

    fn syntax(&self) -> &SyntaxNode {
        match self {
            Expr::Literal(n) => n.syntax(),
            Expr::NameRef(n) => n.syntax(),
            Expr::Paren(n) => n.syntax(),
            Expr::Tuple(n) => n.syntax(),
            Expr::List(n) => n.syntax(),
            Expr::Bin(n) => n.syntax(),
            Expr::Prefix(n) => n.syntax(),
            Expr::If(n) => n.syntax(),
            Expr::Call(n) => n.syntax(),
            Expr::Member(n) => n.syntax(),
            Expr::Index(n) => n.syntax(),
        }
    }
}

// ------------------------------------------------------------ statements --

impl SourceFile {
    pub fn stmts(&self) -> impl Iterator<Item = Stmt> + use<> {
        children(&self.0)
    }

    pub fn header(&self) -> Option<Header> {
        child(&self.0)
    }
}

impl Block {
    pub fn stmts(&self) -> impl Iterator<Item = Stmt> + use<> {
        children(&self.0)
    }
}

impl Header {
    /// The version number token, e.g. `0.1`.
    pub fn version(&self) -> Option<SyntaxToken> {
        token(&self.0, NUMBER)
    }
}

impl Param {
    pub fn name(&self) -> Option<SyntaxToken> {
        token(&self.0, IDENT)
    }
    pub fn value(&self) -> Option<Expr> {
        child(&self.0)
    }
    pub fn labels(&self) -> impl Iterator<Item = Label> + use<> {
        children(&self.0)
    }
}

impl Binding {
    pub fn name(&self) -> Option<SyntaxToken> {
        token(&self.0, IDENT)
    }
    /// The right-hand side when it is a command (`c = circle at: ...`).
    pub fn command(&self) -> Option<Command> {
        child(&self.0)
    }
    /// The right-hand side when it is an expression (`gap = wall / 2`).
    pub fn value(&self) -> Option<Expr> {
        child(&self.0)
    }
    /// A value binding's `for:` label (§16.2); a command's labels are the
    /// command's.
    pub fn labels(&self) -> impl Iterator<Item = Label> + use<> {
        children(&self.0)
    }
}

impl Command {
    /// The command name.
    pub fn head(&self) -> Option<SyntaxToken> {
        token(&self.0, IDENT)
    }
    pub fn subject(&self) -> Option<Expr> {
        child::<Subject>(&self.0).and_then(|s| s.expr())
    }
    pub fn labels(&self) -> impl Iterator<Item = Label> + use<> {
        children(&self.0)
    }
    pub fn block(&self) -> Option<Block> {
        child(&self.0)
    }
}

impl Subject {
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl Label {
    pub fn name(&self) -> Option<SyntaxToken> {
        token(&self.0, IDENT)
    }
    pub fn value(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl Sketch {
    /// `None` for an anonymous sketch.
    pub fn name(&self) -> Option<SyntaxToken> {
        token(&self.0, IDENT)
    }
    pub fn labels(&self) -> impl Iterator<Item = Label> + use<> {
        children(&self.0)
    }
    pub fn block(&self) -> Option<Block> {
        child(&self.0)
    }
}

impl Body {
    pub fn name(&self) -> Option<SyntaxToken> {
        token(&self.0, IDENT)
    }
    pub fn labels(&self) -> impl Iterator<Item = Label> + use<> {
        children(&self.0)
    }
    pub fn block(&self) -> Option<Block> {
        child(&self.0)
    }
}

impl Def {
    pub fn name(&self) -> Option<SyntaxToken> {
        token(&self.0, IDENT)
    }
    /// Parameter declarations: `h: length` (required) or `h: 6mm` (default).
    pub fn params(&self) -> impl Iterator<Item = Label> + use<> {
        children(&self.0)
    }
    /// The body of a `def name ... = expr` function.
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
    /// The block of a macro `def`.
    pub fn block(&self) -> Option<Block> {
        child(&self.0)
    }
    pub fn is_function(&self) -> bool {
        token(&self.0, EQ).is_some()
    }
}

impl For {
    pub fn var(&self) -> Option<SyntaxToken> {
        token(&self.0, IDENT)
    }
    pub fn iterable(&self) -> Option<Expr> {
        child(&self.0)
    }
    pub fn block(&self) -> Option<Block> {
        child(&self.0)
    }
}

impl If {
    pub fn condition(&self) -> Option<Expr> {
        child(&self.0)
    }
    pub fn block(&self) -> Option<Block> {
        child(&self.0)
    }
    pub fn else_clauses(&self) -> impl Iterator<Item = ElseClause> + use<> {
        children(&self.0)
    }
}

impl ElseClause {
    /// `Some` for `else if cond`.
    pub fn condition(&self) -> Option<Expr> {
        child(&self.0)
    }
    pub fn block(&self) -> Option<Block> {
        child(&self.0)
    }
}

impl Constrain {
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl Assert {
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
    pub fn labels(&self) -> impl Iterator<Item = Label> + use<> {
        children(&self.0)
    }
}

impl Export {
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
    pub fn labels(&self) -> impl Iterator<Item = Label> + use<> {
        children(&self.0)
    }
}

// ----------------------------------------------------------- expressions --

impl Literal {
    pub fn token(&self) -> Option<SyntaxToken> {
        self.0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| !t.kind().is_trivia())
    }
}

impl NameRef {
    pub fn ident(&self) -> Option<SyntaxToken> {
        token(&self.0, IDENT)
    }
}

impl ParenExpr {
    pub fn expr(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl TupleExpr {
    pub fn elements(&self) -> impl Iterator<Item = Expr> + use<> {
        children(&self.0)
    }
}

impl ListExpr {
    pub fn elements(&self) -> impl Iterator<Item = Expr> + use<> {
        children(&self.0)
    }
}

impl BinExpr {
    pub fn lhs(&self) -> Option<Expr> {
        children(&self.0).next()
    }
    pub fn rhs(&self) -> Option<Expr> {
        children(&self.0).nth(1)
    }
    pub fn op(&self) -> Option<SyntaxToken> {
        self.0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| !t.kind().is_trivia())
    }
}

impl PrefixExpr {
    pub fn op(&self) -> Option<SyntaxToken> {
        self.0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| !t.kind().is_trivia())
    }
    pub fn operand(&self) -> Option<Expr> {
        child(&self.0)
    }
}

impl IfExpr {
    pub fn condition(&self) -> Option<Expr> {
        children(&self.0).next()
    }
    pub fn then_branch(&self) -> Option<Expr> {
        children(&self.0).nth(1)
    }
    pub fn else_branch(&self) -> Option<Expr> {
        children(&self.0).nth(2)
    }
}

impl CallExpr {
    pub fn callee(&self) -> Option<Expr> {
        child(&self.0)
    }
    pub fn arg_list(&self) -> Option<ArgList> {
        child(&self.0)
    }
}

/// A call argument.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Arg {
    Positional(Expr),
    Labelled(Label),
}

impl Arg {
    pub fn syntax(&self) -> &SyntaxNode {
        match self {
            Arg::Positional(e) => e.syntax(),
            Arg::Labelled(l) => l.syntax(),
        }
    }
}

impl ArgList {
    pub fn args(&self) -> impl Iterator<Item = Arg> + use<> {
        self.0.children().filter_map(|n| {
            if n.kind() == LABEL {
                Label::cast(n).map(Arg::Labelled)
            } else {
                Expr::cast(n).map(Arg::Positional)
            }
        })
    }
}

impl MemberExpr {
    pub fn receiver(&self) -> Option<Expr> {
        child(&self.0)
    }
    pub fn name(&self) -> Option<SyntaxToken> {
        token(&self.0, IDENT)
    }
}

impl IndexExpr {
    pub fn base(&self) -> Option<Expr> {
        children(&self.0).next()
    }
    pub fn index(&self) -> Option<Expr> {
        children(&self.0).nth(1)
    }
}
