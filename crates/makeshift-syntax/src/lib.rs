//! Lexer, lossless syntax tree and parser for the makeshift language.
//!
//! ```
//! let parse = makeshift_syntax::parse("param wall = 2mm min: 1mm\n");
//! assert!(parse.errors().is_empty());
//! assert_eq!(parse.syntax().to_string(), "param wall = 2mm min: 1mm\n");
//! ```
//!
//! The tree is a [rowan] concrete syntax tree: every byte of the input,
//! including comments and whitespace, is kept, so `syntax().to_string()`
//! always reproduces the source exactly. Typed accessors live in [`ast`].

pub mod ast;
mod diagnostic;
mod kind;
pub mod lexer;
pub mod names;
pub mod params;
mod parser;
pub mod signatures;
pub mod stmt_edit;

pub use diagnostic::{LineIndex, SyntaxError, did_you_mean, edit_distance};
pub use kind::{MakeshiftLanguage, SyntaxElement, SyntaxKind, SyntaxNode, SyntaxToken};
pub use rowan::{self, NodeOrToken, TextRange, TextSize, WalkEvent};

/// The language version written by `makeshift fmt` when a file has no
/// header (spec §12.2).
pub const LANGUAGE_VERSION: &str = "0.1";

/// The result of parsing: a syntax tree (always produced) and the errors.
#[derive(Debug, Clone)]
pub struct Parse {
    green: rowan::GreenNode,
    errors: Vec<SyntaxError>,
}

impl Parse {
    /// The root node (`SOURCE_FILE`).
    pub fn syntax(&self) -> SyntaxNode {
        SyntaxNode::new_root(self.green.clone())
    }

    /// The typed root.
    pub fn tree(&self) -> ast::SourceFile {
        use ast::AstNode;
        ast::SourceFile::cast(self.syntax()).expect("root is a SOURCE_FILE")
    }

    /// Syntax errors, sorted by position.
    pub fn errors(&self) -> &[SyntaxError] {
        &self.errors
    }

    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }

    /// An indented S-expression-like dump of the tree, for tests and
    /// debugging.
    pub fn debug_tree(&self) -> String {
        let mut out = String::new();
        for event in self.syntax().preorder_with_tokens() {
            match event {
                rowan::WalkEvent::Enter(el) => {
                    let depth = el.ancestors().count() - 1;
                    out.push_str(&"  ".repeat(depth));
                    match el {
                        rowan::NodeOrToken::Node(n) => {
                            out.push_str(&format!("{:?}@{:?}\n", n.kind(), n.text_range()));
                        }
                        rowan::NodeOrToken::Token(t) => {
                            out.push_str(&format!(
                                "{:?}@{:?} {:?}\n",
                                t.kind(),
                                t.text_range(),
                                t.text()
                            ));
                        }
                    }
                }
                rowan::WalkEvent::Leave(_) => {}
            }
        }
        out
    }
}

/// Parses a makeshift source file.
pub fn parse(src: &str) -> Parse {
    let (green, errors) = parser::parse_source(src);
    Parse { green, errors }
}
