//! Name resolution for editor tooling: which binding every name in a file
//! refers to, following the scoping rules of spec §5, §6.1 and §9. The
//! editor's rename (spec §13 "a language-server rename") and "delete
//! dependants" are built on it.
//!
//! The index is static: it walks every branch of every `if` and every loop
//! body once, and resolves `def` bodies against the file's final top-level
//! scope. It mirrors the evaluator's scopes:
//!
//! - bindings are visible after their statement, in their block and the
//!   blocks inside it; `body` blocks and loop bodies get their own scope;
//! - a sketch's entity names leak into its enclosing scope (§6.1), where
//!   they can also be used qualified (`profile.foot`); a real binding
//!   shadows a leaked name, and a name leaked by two sketches is
//!   ambiguous (it resolves to nothing);
//! - names bound in a loop are visible after it under the same name (§5);
//!   names bound in every branch of an `if … else` are visible after it,
//!   and all of their bindings are one symbol;
//! - `def`s are hoisted; their bodies see their parameters and the
//!   top-level scope; names bound in a macro are reachable through the
//!   call's binding (`s = standoff …` then `s.post`, §9), and `label:`s of
//!   a call name the `def`'s parameters;
//! - `{expr}` interpolations in strings are resolved too;
//! - `for:` links (§16.2) resolve like the evaluator's: at once if the name
//!   is bound, else at the end of their body (or `def`), else at the end of
//!   the file; a body's requirement and target bindings are its members
//!   (`bracket.shelf`), and a command's vocabulary words (`indoor`) are
//!   not names.

use std::collections::HashMap;

use crate::ast::{self, AstNode, Expr, Stmt};
use crate::signatures::{FOR_LABEL, SignatureKind, Words, signature, words};
use crate::{LineIndex, SyntaxKind, SyntaxNode, SyntaxToken, TextRange, TextSize};

pub type SymbolId = usize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymbolKind {
    Param,
    Binding,
    Sketch,
    Body,
    Def,
    DefParam,
    LoopVar,
}

/// A name binding. A name bound in every branch of an `if … else` is one
/// symbol with several definition sites.
#[derive(Clone, Debug)]
pub struct Symbol {
    pub name: String,
    pub kind: SymbolKind,
    /// The name tokens that bind it.
    pub defs: Vec<TextRange>,
}

/// One name token that binds or uses a symbol.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Occurrence {
    pub range: TextRange,
    pub symbol: SymbolId,
    /// The token binds the symbol (rather than using it).
    pub def: bool,
}

/// A name bound twice in the same scope (an error, spec §5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rebind {
    pub name: String,
    pub range: TextRange,
    pub first: TextRange,
}

/// Every name of a file and what it refers to.
#[derive(Clone, Debug, Default)]
pub struct NameIndex {
    pub symbols: Vec<Symbol>,
    /// Sorted by position.
    pub occurrences: Vec<Occurrence>,
    /// Names that are neither bound nor built in, with where they are used.
    pub unresolved: Vec<(String, TextRange)>,
    pub rebinds: Vec<Rebind>,
}

impl NameIndex {
    /// The occurrence whose token contains `offset` (its end included, so a
    /// caret right after a name finds it).
    pub fn at(&self, offset: TextSize) -> Option<&Occurrence> {
        self.occurrences
            .iter()
            .find(|o| o.range.contains_inclusive(offset))
    }

    pub fn occurrences_of(&self, sym: SymbolId) -> impl Iterator<Item = &Occurrence> {
        self.occurrences.iter().filter(move |o| o.symbol == sym)
    }
}

/// Builds the name index of a parsed file.
pub fn index(file: &ast::SourceFile) -> NameIndex {
    let mut w = Walker::new();
    w.file(file);
    w.finish()
}

/// Builds the name index of a source text.
pub fn index_source(src: &str) -> NameIndex {
    index(&crate::parse(src).tree())
}

// ------------------------------------------------------------- built-ins --

const BUILTIN_VALUES: &[&str] = &[
    "x", "y", "z", "xy", "xz", "yz", "m2", "m2_5", "m3", "m4", "m5", "m6",
];

/// Names that evaluate to symbols (label values, type names).
const SYMBOLS: &[&str] = &[
    "u",
    "v",
    "corners",
    "flats",
    "clearance",
    "tap",
    "insert",
    "counterbore",
    "countersink",
    "nut",
    "baseline",
    "plane",
    "cone",
    "torus",
    "number",
    "length",
    "angle",
    "bool",
    "string",
    "vec2",
    "vec3",
    "list",
    "range",
    "dir",
    "fastener",
    "entity",
    "feature",
    "face",
    "edge",
    "faces",
    "edges",
    "body",
    "sketch",
];

const FUNCTIONS: &[&str] = &[
    "abs",
    "min",
    "max",
    "floor",
    "ceil",
    "round",
    "clamp",
    "sqrt",
    "sin",
    "cos",
    "tan",
    "asin",
    "acos",
    "atan2",
    "len",
    "sum",
    "range",
    "grid",
    "polar",
    "lerp",
    "str",
    "intersect",
    "edge",
    "distance",
    "angle",
    "corner",
];

/// Constraint predicates (§6.5).
const PREDICATES: &[&str] = &[
    "horizontal",
    "vertical",
    "parallel",
    "perpendicular",
    "tangent",
    "coincident",
    "on",
    "equal",
    "concentric",
    "midpoint",
    "symmetric",
];

/// An anchor name such as `bottom_left` or `center` (§6.3).
fn is_anchor(s: &str) -> bool {
    if s == "center" {
        return true;
    }
    let groups = [["top", "bottom"], ["left", "right"], ["front", "back"]];
    let mut seen = [false; 3];
    for p in s.split('_') {
        let Some(g) = groups.iter().position(|g| g.contains(&p)) else {
            return false;
        };
        if seen[g] {
            return false;
        }
        seen[g] = true;
    }
    true
}

/// A name the language defines: a built-in value (`x`, `xy`, `m3`), a
/// symbol (`countersink`, an anchor, a type name), a function, a
/// constraint predicate, or a command. Rename refuses to touch these or
/// to produce them.
pub fn is_builtin_name(n: &str) -> bool {
    BUILTIN_VALUES.contains(&n)
        || SYMBOLS.contains(&n)
        || FUNCTIONS.contains(&n)
        || PREDICATES.contains(&n)
        || is_anchor(n)
        || signature(n).is_some_and(|s| s.kind != SignatureKind::Statement)
}

/// A valid, non-keyword identifier (spec §2).
pub fn is_identifier(n: &str) -> bool {
    let mut chars = n.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && SyntaxKind::from_keyword(n).is_none()
}

// ---------------------------------------------------------------- walker --

#[derive(Clone, Copy, Debug)]
enum Shape {
    None,
    Sym(SymbolId),
    /// The result of a member access, resolved at the end.
    Pending(usize),
}

/// What a symbol's members are (for `a.b`).
#[derive(Clone, Debug)]
enum Ns {
    None,
    /// A sketch's entity names.
    Sketch(Vec<(String, SymbolId)>),
    /// The names bound by a call of this macro.
    Macro(String),
    /// The same as whatever this expression is.
    Alias(Shape),
}

struct Pending {
    recv: Shape,
    name: String,
}

#[derive(Clone)]
struct Slot {
    sym: SymbolId,
    /// Leaked by this sketch (§6.1).
    sketch: Option<String>,
    ambiguous: bool,
    range: TextRange,
}

#[derive(Default)]
struct Scope {
    names: Vec<(String, Slot)>,
    barrier: bool,
}

fn scope_get<'s>(s: &'s Scope, name: &str) -> Option<&'s Slot> {
    s.names.iter().find(|(k, _)| k == name).map(|(_, s)| s)
}

struct DefInfo {
    sym: SymbolId,
    node: ast::Def,
    params: Vec<(String, SymbolId)>,
    /// Names bound by a call (parameters first), once its body is walked.
    locals: Vec<(String, SymbolId)>,
}

enum Target {
    Sym(SymbolId),
    Pending(usize),
}

struct Walker {
    syms: Vec<Symbol>,
    ns: Vec<Ns>,
    parent: Vec<SymbolId>,
    occ: Vec<(TextRange, Target, bool)>,
    pending: Vec<Pending>,
    scopes: Vec<Scope>,
    defs: HashMap<String, DefInfo>,
    def_order: Vec<String>,
    unresolved: Vec<(String, TextRange)>,
    rebinds: Vec<Rebind>,
    /// Added to every recorded range: non-zero while walking an
    /// interpolation, whose tree is parsed from a wrapper text.
    shift: i64,
    /// `for:` link elements not resolved yet: index 0 waits for the end of
    /// the file, the others for the end of the body or `def` they are in.
    links: Vec<Vec<Expr>>,
    /// Symbols bound to a requirement or target command (§16): a body's
    /// members for `body.name` links.
    intent_syms: std::collections::HashSet<SymbolId>,
}

impl Walker {
    fn new() -> Self {
        Walker {
            syms: Vec::new(),
            ns: Vec::new(),
            parent: Vec::new(),
            occ: Vec::new(),
            pending: Vec::new(),
            scopes: Vec::new(),
            defs: HashMap::new(),
            def_order: Vec::new(),
            unresolved: Vec::new(),
            rebinds: Vec::new(),
            shift: 0,
            links: vec![Vec::new()],
            intent_syms: Default::default(),
        }
    }

    fn at(&self, r: TextRange) -> TextRange {
        if self.shift == 0 {
            return r;
        }
        let s = (i64::from(u32::from(r.start())) + self.shift).max(0) as u32;
        let e = (i64::from(u32::from(r.end())) + self.shift).max(0) as u32;
        TextRange::new(s.into(), e.into())
    }

    fn new_symbol(&mut self, name: &str, kind: SymbolKind, def: TextRange, ns: Ns) -> SymbolId {
        let id = self.syms.len();
        self.syms.push(Symbol {
            name: name.to_string(),
            kind,
            defs: vec![def],
        });
        self.ns.push(ns);
        self.parent.push(id);
        self.occ.push((def, Target::Sym(id), true));
        id
    }

    fn find(&self, mut s: SymbolId) -> SymbolId {
        while self.parent[s] != s {
            s = self.parent[s];
        }
        s
    }

    fn union(&mut self, a: SymbolId, b: SymbolId) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            let (lo, hi) = (a.min(b), a.max(b));
            self.parent[hi] = lo;
        }
    }

    fn reference(&mut self, range: TextRange, sym: SymbolId) {
        let r = self.at(range);
        self.occ.push((r, Target::Sym(sym), false));
    }

    // ------------------------------------------------------------ scopes --

    fn push_scope(&mut self, barrier: bool) {
        self.scopes.push(Scope {
            names: Vec::new(),
            barrier,
        });
    }

    fn pop_scope(&mut self) -> Scope {
        self.scopes.pop().expect("scope")
    }

    fn lookup(&self, name: &str) -> Option<&Slot> {
        for s in self.scopes.iter().rev() {
            if let Some(v) = scope_get(s, name) {
                return Some(v);
            }
            if s.barrier {
                return self.scopes.first().and_then(|t| scope_get(t, name));
            }
        }
        None
    }

    /// Bind an existing symbol in the current scope (spec §5: no
    /// re-binding in the same scope; a real binding shadows a leaked
    /// sketch name).
    fn bind_sym(&mut self, name: &str, sym: SymbolId, range: TextRange) {
        let scope = self.scopes.last_mut().expect("scope");
        if let Some((_, prev)) = scope.names.iter().find(|(k, _)| k == name) {
            if prev.sketch.is_none() {
                self.rebinds.push(Rebind {
                    name: name.to_string(),
                    range,
                    first: prev.range,
                });
                return;
            }
            scope.names.retain(|(k, _)| k != name);
        }
        scope.names.push((
            name.to_string(),
            Slot {
                sym,
                sketch: None,
                ambiguous: false,
                range,
            },
        ));
    }

    fn bind(&mut self, tok: &SyntaxToken, kind: SymbolKind, ns: Ns) -> SymbolId {
        let range = self.at(tok.text_range());
        let sym = self.new_symbol(tok.text(), kind, range, ns);
        self.bind_sym(tok.text(), sym, range);
        sym
    }

    fn leak(&mut self, name: &str, slot: Slot, sketch: &str) {
        let scope = self.scopes.last_mut().expect("scope");
        if let Some((_, prev)) = scope.names.iter_mut().find(|(k, _)| k == name) {
            if prev.sketch.as_deref().is_some_and(|o| o != sketch) {
                prev.ambiguous = true;
            }
            return;
        }
        scope.names.push((
            name.to_string(),
            Slot {
                sketch: Some(sketch.to_string()),
                ambiguous: false,
                ..slot
            },
        ));
    }

    // ------------------------------------------------------------- file --

    fn file(&mut self, file: &ast::SourceFile) {
        self.push_scope(false);
        // defs are hoisted (§5)
        for s in file.stmts() {
            let Stmt::Def(d) = s else { continue };
            let Some(name) = d.name() else { continue };
            let n = name.text().to_string();
            if let Some(prev) = self.defs.get(&n) {
                let first = self.syms[prev.sym].defs[0];
                self.rebinds.push(Rebind {
                    name: n,
                    range: name.text_range(),
                    first,
                });
                continue;
            }
            let sym = self.new_symbol(&n, SymbolKind::Def, name.text_range(), Ns::None);
            let mut params = Vec::new();
            for p in d.params() {
                let Some(pn) = p.name() else { continue };
                let ps =
                    self.new_symbol(pn.text(), SymbolKind::DefParam, pn.text_range(), Ns::None);
                params.push((pn.text().to_string(), ps));
            }
            self.def_order.push(n.clone());
            self.defs.insert(
                n,
                DefInfo {
                    sym,
                    node: d.clone(),
                    params,
                    locals: Vec::new(),
                },
            );
        }
        for s in file.stmts() {
            self.stmt(&s);
        }
        for e in std::mem::take(&mut self.links[0]) {
            self.expr(&e);
        }
        for n in self.def_order.clone() {
            self.def_body(&n);
        }
    }

    fn def_body(&mut self, name: &str) {
        let (node, params) = {
            let d = &self.defs[name];
            (d.node.clone(), d.params.clone())
        };
        // defaults are evaluated in the file scope
        for p in node.params() {
            if let Some(v) = p.value() {
                self.expr(&v);
            }
        }
        self.push_scope(true);
        for (n, s) in &params {
            let r = self.syms[*s].defs[0];
            self.bind_sym(n, *s, r);
        }
        self.links.push(Vec::new());
        if let Some(b) = node.block() {
            self.block(&b);
        }
        if let Some(e) = node.expr() {
            self.expr(&e);
        }
        // the file is walked: whatever is still unbound stays unresolved
        for e in self.links.pop().unwrap_or_default() {
            self.expr(&e);
        }
        let scope = self.pop_scope();
        let locals = scope.names.into_iter().map(|(n, s)| (n, s.sym)).collect();
        if let Some(d) = self.defs.get_mut(name) {
            d.locals = locals;
        }
    }

    fn block(&mut self, b: &ast::Block) {
        for s in b.stmts() {
            self.stmt(&s);
        }
    }

    fn labels(&mut self, labels: impl Iterator<Item = ast::Label>) {
        for l in labels {
            if let Some(v) = l.value() {
                if l.name().is_some_and(|n| n.text() == FOR_LABEL) {
                    self.link(&v);
                } else {
                    self.expr(&v);
                }
            }
        }
    }

    /// A `for:` value: each element now if its name is bound, else later.
    fn link(&mut self, e: &Expr) {
        let elems: Vec<Expr> = match e {
            Expr::List(l) => l.elements().collect(),
            _ => vec![e.clone()],
        };
        for x in elems {
            if !self.try_link(&x) {
                self.links.last_mut().expect("links").push(x);
            }
        }
    }

    /// Resolves a link element if the name it starts with is bound.
    fn try_link(&mut self, x: &Expr) -> bool {
        let head = match x {
            Expr::NameRef(n) => n.ident(),
            Expr::Member(m) => match m.receiver() {
                Some(Expr::NameRef(n)) => n.ident(),
                _ => None,
            },
            _ => None,
        };
        if head.is_some_and(|t| self.lookup(t.text()).is_none()) {
            return false;
        }
        self.expr(x);
        true
    }

    /// A subject or label value of `cmd`: an unbound vocabulary word is
    /// not a name (§16.1).
    fn word_or_expr(&mut self, cmd: Option<&str>, label: Option<&str>, e: &Expr) {
        let w = cmd.and_then(|c| words(c, label));
        match (w, e) {
            (Some(w), Expr::NameRef(n)) => {
                if let Some(t) = n.ident() {
                    let word = match w {
                        Words::Fixed(ws) => ws.contains(&t.text()),
                        Words::Materials | Words::Stock => true,
                    };
                    if word && self.lookup(t.text()).is_none() {
                        return;
                    }
                }
                self.expr(e);
            }
            (Some(_), Expr::List(l)) => {
                for x in l.elements() {
                    self.word_or_expr(cmd, label, &x);
                }
            }
            _ => {
                self.expr(e);
            }
        }
    }

    fn stmt(&mut self, s: &Stmt) {
        match s {
            Stmt::Header(_) | Stmt::Def(_) => {}
            Stmt::Param(p) => {
                if let Some(v) = p.value() {
                    self.expr(&v);
                }
                self.labels(p.labels());
                if let Some(n) = p.name() {
                    self.bind(&n, SymbolKind::Param, Ns::None);
                }
            }
            Stmt::Binding(b) => {
                let ns = if let Some(c) = b.command() {
                    self.command(&c)
                } else if let Some(e) = b.value() {
                    match &e {
                        Expr::NameRef(n)
                            if n.ident().is_some_and(|t| {
                                self.lookup(t.text()).is_none()
                                    && self
                                        .defs
                                        .get(t.text())
                                        .is_some_and(|d| !d.node.is_function())
                            }) =>
                        {
                            let t = n.ident().expect("ident");
                            let sym = self.defs[t.text()].sym;
                            self.reference(t.text_range(), sym);
                            Ns::Macro(t.text().to_string())
                        }
                        _ => Ns::Alias(self.expr(&e)),
                    }
                } else {
                    Ns::None
                };
                if let Some(n) = b.name() {
                    let sym = self.bind(&n, SymbolKind::Binding, ns);
                    let intent = b.command().and_then(|c| c.head()).is_some_and(|h| {
                        signature(h.text()).is_some_and(|s| {
                            matches!(s.kind, SignatureKind::Requirement | SignatureKind::Process)
                        })
                    }) || b.value().is_some_and(|e| {
                        matches!(&e, Expr::NameRef(r) if r.ident().is_some_and(|t| {
                            signature(t.text()).is_some_and(|s| s.kind == SignatureKind::Process)
                        }))
                    });
                    if intent {
                        self.intent_syms.insert(sym);
                    }
                }
            }
            Stmt::Command(c) => {
                self.command(c);
            }
            Stmt::Sketch(sk) => {
                self.labels(sk.labels());
                self.push_scope(false);
                if let Some(b) = sk.block() {
                    self.block(&b);
                }
                let scope = self.pop_scope();
                let label = match sk.name() {
                    Some(n) => n.text().to_string(),
                    None => format!("<sketch at {:?}>", sk.syntax().text_range().start()),
                };
                let names: Vec<(String, SymbolId)> = scope
                    .names
                    .iter()
                    .filter(|(_, s)| !s.ambiguous)
                    .map(|(n, s)| (n.clone(), s.sym))
                    .collect();
                for (n, slot) in scope.names {
                    self.leak(&n, slot, &label);
                }
                if let Some(n) = sk.name() {
                    self.bind(&n, SymbolKind::Sketch, Ns::Sketch(names));
                }
            }
            Stmt::Body(b) => {
                let sym = b.name().map(|n| self.bind(&n, SymbolKind::Body, Ns::None));
                self.labels(b.labels());
                self.push_scope(false);
                self.links.push(Vec::new());
                if let Some(bl) = b.block() {
                    self.block(&bl);
                }
                // links to names bound later in the body resolve here
                for e in self.links.pop().unwrap_or_default() {
                    if !self.try_link(&e) {
                        self.links[0].push(e);
                    }
                }
                let scope = self.pop_scope();
                if let Some(sym) = sym {
                    let members: Vec<(String, SymbolId)> = scope
                        .names
                        .iter()
                        .filter(|(_, s)| self.intent_syms.contains(&s.sym))
                        .map(|(n, s)| (n.clone(), s.sym))
                        .collect();
                    self.ns[sym] = Ns::Sketch(members);
                }
            }
            Stmt::For(f) => {
                if let Some(it) = f.iterable() {
                    self.expr(&it);
                }
                self.push_scope(false);
                let var = f
                    .var()
                    .map(|v| self.bind(&v, SymbolKind::LoopVar, Ns::None));
                if let Some(b) = f.block() {
                    self.block(&b);
                }
                let scope = self.pop_scope();
                // names bound in a loop are lists outside it (§5)
                for (n, slot) in scope.names {
                    // (the evaluator collects leaked sketch names too)
                    if Some(slot.sym) == var || slot.ambiguous {
                        continue;
                    }
                    self.bind_sym(&n, slot.sym, slot.range);
                }
            }
            Stmt::If(i) => {
                let mut branches: Vec<(Option<Expr>, Option<ast::Block>)> =
                    vec![(i.condition(), i.block())];
                for e in i.else_clauses() {
                    branches.push((e.condition(), e.block()));
                }
                let has_else =
                    branches.len() > 1 && branches.last().is_some_and(|(c, _)| c.is_none());
                let mut bound: Vec<Vec<(String, Slot)>> = Vec::new();
                for (cond, block) in &branches {
                    if let Some(c) = cond {
                        self.expr(c);
                    }
                    self.push_scope(false);
                    if let Some(b) = block {
                        self.block(b);
                    }
                    let scope = self.pop_scope();
                    // only names bound directly by a binding statement (as the evaluator)
                    let direct: Vec<String> = block
                        .as_ref()
                        .map(|b| {
                            b.stmts()
                                .filter_map(|s| match s {
                                    Stmt::Binding(b) => b.name().map(|t| t.text().to_string()),
                                    _ => None,
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    bound.push(
                        scope
                            .names
                            .into_iter()
                            .filter(|(n, _)| direct.contains(n))
                            .collect(),
                    );
                }
                if has_else {
                    let first = bound[0].clone();
                    for (n, slot) in first {
                        let all: Option<Vec<SymbolId>> = bound
                            .iter()
                            .map(|b| b.iter().find(|(k, _)| *k == n).map(|(_, s)| s.sym))
                            .collect();
                        let Some(all) = all else { continue };
                        for s in &all[1..] {
                            self.union(all[0], *s);
                        }
                        self.bind_sym(&n, all[0], slot.range);
                    }
                }
            }
            Stmt::Constrain(c) => {
                if let Some(e) = c.expr() {
                    self.expr(&e);
                }
            }
            Stmt::Assert(a) => {
                if let Some(e) = a.expr() {
                    self.expr(&e);
                }
                self.labels(a.labels());
            }
            Stmt::Export(x) => {
                if let Some(e) = x.expr() {
                    self.expr(&e);
                }
                self.labels(x.labels());
            }
        }
    }

    /// A command statement; returns what a binding of its result has as
    /// members (a macro call's names).
    fn command(&mut self, c: &ast::Command) -> Ns {
        let mut ns = Ns::None;
        let mut params: Vec<(String, SymbolId)> = Vec::new();
        if let Some(head) = c.head() {
            // a `def` wins over everything for a command head (as `dispatch`)
            if let Some(d) = self.defs.get(head.text()) {
                let sym = d.sym;
                params = d.params.clone();
                if !d.node.is_function() {
                    ns = Ns::Macro(head.text().to_string());
                }
                self.reference(head.text_range(), sym);
            }
        }
        let head = c.head().map(|h| h.text().to_string());
        if let Some(e) = c.subject() {
            self.word_or_expr(head.as_deref(), None, &e);
        }
        for l in c.labels() {
            if let Some(n) = l.name()
                && let Some((_, ps)) = params.iter().find(|(k, _)| k == n.text())
            {
                self.reference(n.text_range(), *ps);
            }
            if let Some(v) = l.value() {
                match l.name() {
                    Some(n) if n.text() == FOR_LABEL => self.link(&v),
                    n => self.word_or_expr(head.as_deref(), n.as_ref().map(|t| t.text()), &v),
                }
            }
        }
        if let Some(b) = c.block() {
            self.push_scope(false);
            self.block(&b);
            self.pop_scope();
        }
        ns
    }

    fn name_ref(&mut self, tok: &SyntaxToken) -> Shape {
        let name = tok.text();
        if let Some(slot) = self.lookup(name) {
            if slot.ambiguous {
                return Shape::None;
            }
            let sym = slot.sym;
            self.reference(tok.text_range(), sym);
            return Shape::Sym(sym);
        }
        if let Some(d) = self.defs.get(name) {
            let sym = d.sym;
            self.reference(tok.text_range(), sym);
            return Shape::None;
        }
        if !is_builtin_name(name) {
            let r = self.at(tok.text_range());
            self.unresolved.push((name.to_string(), r));
        }
        Shape::None
    }

    fn expr(&mut self, e: &Expr) -> Shape {
        match e {
            Expr::Literal(l) => {
                if let Some(t) = l.token()
                    && t.kind() == SyntaxKind::STRING
                {
                    self.interpolations(&t);
                }
                Shape::None
            }
            Expr::NameRef(n) => match n.ident() {
                Some(t) => self.name_ref(&t),
                None => Shape::None,
            },
            Expr::Paren(p) => p.expr().map_or(Shape::None, |e| self.expr(&e)),
            Expr::Tuple(t) => {
                for el in t.elements() {
                    self.expr(&el);
                }
                Shape::None
            }
            Expr::List(t) => {
                for el in t.elements() {
                    self.expr(&el);
                }
                Shape::None
            }
            Expr::Bin(b) => {
                if let Some(l) = b.lhs() {
                    self.expr(&l);
                }
                if let Some(r) = b.rhs() {
                    self.expr(&r);
                }
                Shape::None
            }
            Expr::Prefix(p) => {
                if let Some(x) = p.operand() {
                    self.expr(&x);
                }
                Shape::None
            }
            Expr::If(i) => {
                for x in [i.condition(), i.then_branch(), i.else_branch()]
                    .into_iter()
                    .flatten()
                {
                    self.expr(&x);
                }
                Shape::None
            }
            Expr::Call(c) => {
                let mut params: Vec<(String, SymbolId)> = Vec::new();
                match c.callee() {
                    Some(Expr::NameRef(n)) => {
                        if let Some(t) = n.ident() {
                            if self.lookup(t.text()).is_none()
                                && let Some(d) = self.defs.get(t.text())
                            {
                                params = d.params.clone();
                            }
                            self.name_ref(&t);
                        }
                    }
                    Some(other) => {
                        self.expr(&other);
                    }
                    None => {}
                }
                if let Some(al) = c.arg_list() {
                    for a in al.args() {
                        match a {
                            ast::Arg::Positional(e) => {
                                self.expr(&e);
                            }
                            ast::Arg::Labelled(l) => {
                                if let Some(n) = l.name()
                                    && let Some((_, ps)) =
                                        params.iter().find(|(k, _)| k == n.text())
                                {
                                    self.reference(n.text_range(), *ps);
                                }
                                if let Some(v) = l.value() {
                                    self.expr(&v);
                                }
                            }
                        }
                    }
                }
                Shape::None
            }
            Expr::Member(m) => {
                let recv = m.receiver().map_or(Shape::None, |r| self.expr(&r));
                let Some(name) = m.name() else {
                    return Shape::None;
                };
                if matches!(recv, Shape::None) {
                    return Shape::None;
                }
                let idx = self.pending.len();
                self.pending.push(Pending {
                    recv,
                    name: name.text().to_string(),
                });
                let r = self.at(name.text_range());
                self.occ.push((r, Target::Pending(idx), false));
                Shape::Pending(idx)
            }
            Expr::Index(ix) => {
                let base = ix.base().map_or(Shape::None, |b| self.expr(&b));
                if let Some(i) = ix.index() {
                    self.expr(&i);
                }
                // `h[0].post`: the elements of a loop-bound name have its members
                base
            }
        }
    }

    /// `{expr}` parts of a string literal (spec §2).
    fn interpolations(&mut self, tok: &SyntaxToken) {
        let text = tok.text();
        let base = i64::from(u32::from(tok.text_range().start())) + self.shift;
        let bytes = text.as_bytes();
        let mut i = 1;
        while i + 1 < bytes.len() {
            match bytes[i] {
                b'\\' => i += 2,
                b'{' if bytes.get(i + 1) == Some(&b'{') => i += 2,
                b'}' if bytes.get(i + 1) == Some(&b'}') => i += 2,
                b'{' => {
                    let start = i + 1;
                    let mut depth = 1;
                    let mut j = start;
                    while j < bytes.len() - 1 {
                        match bytes[j] {
                            b'{' => depth += 1,
                            b'}' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                        j += 1;
                    }
                    let inner = &text[start..j.min(text.len())];
                    const WRAP: &str = "__interp = ";
                    let wrapped = format!("{WRAP}{inner}\n");
                    let parse = crate::parse(&wrapped);
                    if parse.errors().is_empty()
                        && let Some(Stmt::Binding(b)) = parse.tree().stmts().next()
                        && let Some(e) = b.value()
                    {
                        let saved = self.shift;
                        self.shift = base + start as i64 - WRAP.len() as i64;
                        self.expr(&e);
                        self.shift = saved;
                    }
                    i = j + 1;
                }
                _ => i += 1,
            }
        }
    }

    // ----------------------------------------------------------- finish --

    /// The members of a symbol, if it has any.
    fn members(
        &self,
        sym: SymbolId,
        resolved: &[Option<SymbolId>],
        depth: usize,
    ) -> Option<Vec<(String, SymbolId)>> {
        if depth > 32 {
            return None;
        }
        match &self.ns[self.find(sym)] {
            Ns::None => None,
            Ns::Sketch(names) => Some(names.clone()),
            Ns::Macro(d) => self.defs.get(d).map(|d| d.locals.clone()),
            Ns::Alias(shape) => {
                let s = match *shape {
                    Shape::None => return None,
                    Shape::Sym(s) => s,
                    Shape::Pending(p) => resolved.get(p).copied().flatten()?,
                };
                self.members(s, resolved, depth + 1)
            }
        }
    }

    fn finish(mut self) -> NameIndex {
        // Pending members in creation order: a receiver is always created
        // before the member access on it. An alias may point at a later
        // pending entry, so iterate until nothing changes.
        let mut resolved: Vec<Option<SymbolId>> = vec![None; self.pending.len()];
        loop {
            let mut changed = false;
            for i in 0..self.pending.len() {
                if resolved[i].is_some() {
                    continue;
                }
                let recv = match self.pending[i].recv {
                    Shape::None => None,
                    Shape::Sym(s) => Some(s),
                    Shape::Pending(p) => resolved[p],
                };
                let Some(recv) = recv else { continue };
                let name = &self.pending[i].name;
                if let Some(ms) = self.members(recv, &resolved, 0)
                    && let Some((_, s)) = ms.iter().find(|(n, _)| n == name)
                {
                    resolved[i] = Some(*s);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        // canonical symbols
        let roots: Vec<SymbolId> = (0..self.syms.len()).map(|s| self.find(s)).collect();
        let mut remap: HashMap<SymbolId, SymbolId> = HashMap::new();
        let mut symbols: Vec<Symbol> = Vec::new();
        for (s, &root) in roots.iter().enumerate() {
            if root == s {
                remap.insert(s, symbols.len());
                symbols.push(Symbol {
                    defs: Vec::new(),
                    ..self.syms[s].clone()
                });
            }
        }
        for (s, &root) in roots.iter().enumerate() {
            let id = remap[&root];
            symbols[id].defs.extend(self.syms[s].defs.iter().copied());
        }
        let mut occurrences: Vec<Occurrence> = std::mem::take(&mut self.occ)
            .into_iter()
            .filter_map(|(range, t, def)| {
                let s = match t {
                    Target::Sym(s) => s,
                    Target::Pending(p) => resolved[p]?,
                };
                Some(Occurrence {
                    range,
                    symbol: remap[&roots[s]],
                    def,
                })
            })
            .collect();
        occurrences.sort_by_key(|o| (o.range.start(), o.range.end(), !o.def));
        occurrences.dedup_by(|a, b| a.range == b.range);
        NameIndex {
            symbols,
            occurrences,
            unresolved: self.unresolved,
            rebinds: self.rebinds,
        }
    }
}

// ---------------------------------------------------------------- rename --

/// A rename of one symbol: replace every range with the new name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rename {
    pub old: String,
    pub new: String,
    pub ranges: Vec<TextRange>,
}

impl Rename {
    /// The source with the rename applied.
    pub fn apply(&self, src: &str) -> String {
        let mut out = String::with_capacity(src.len());
        let mut last = 0usize;
        for r in &self.ranges {
            out.push_str(&src[last..usize::from(r.start())]);
            out.push_str(&self.new);
            last = usize::from(r.end());
        }
        out.push_str(&src[last..]);
        out
    }
}

/// What can be renamed at `offset`: the symbol's name, or why nothing can.
pub fn rename_target(src: &str, offset: TextSize) -> Result<String, String> {
    let parse = crate::parse(src);
    if let Some(e) = parse.errors().first() {
        return Err(format!("fix the syntax error first: {}", e.message));
    }
    let idx = index(&parse.tree());
    match idx.at(offset) {
        Some(o) => Ok(idx.symbols[o.symbol].name.clone()),
        None => Err(why_not(&parse.syntax(), offset)),
    }
}

fn why_not(root: &SyntaxNode, offset: TextSize) -> String {
    let tok = token_at(root, offset);
    match tok {
        Some(t) if t.kind().is_keyword() => {
            format!("`{}` is a keyword and cannot be renamed", t.text())
        }
        Some(t) if t.kind() == SyntaxKind::IDENT && is_builtin_name(t.text()) => {
            format!("`{}` is built in and cannot be renamed", t.text())
        }
        Some(t) if t.kind() == SyntaxKind::IDENT => {
            format!("`{}` is not a name bound in this file", t.text())
        }
        _ => "put the caret on a name to rename it".into(),
    }
}

/// The token at `offset`, preferring a name or keyword over what touches it.
fn token_at(root: &SyntaxNode, offset: TextSize) -> Option<SyntaxToken> {
    if offset > root.text_range().end() {
        return None;
    }
    match root.token_at_offset(offset) {
        rowan::TokenAtOffset::None => None,
        rowan::TokenAtOffset::Single(t) => Some(t),
        rowan::TokenAtOffset::Between(a, b) => {
            let wordy = |t: &SyntaxToken| t.kind() == SyntaxKind::IDENT || t.kind().is_keyword();
            if wordy(&b) { Some(b) } else { Some(a) }
        }
    }
}

/// Rename the symbol at `offset` to `new_name`, everywhere it is bound or
/// used. Refused when the new name is not an identifier, is a keyword or
/// built in, is already bound in a scope the symbol is bound in, or would
/// change what any other name refers to.
pub fn rename(src: &str, offset: TextSize, new_name: &str) -> Result<Rename, String> {
    let parse = crate::parse(src);
    if let Some(e) = parse.errors().first() {
        return Err(format!("fix the syntax error first: {}", e.message));
    }
    let idx = index(&parse.tree());
    let Some(occ) = idx.at(offset) else {
        return Err(why_not(&parse.syntax(), offset));
    };
    let sym = occ.symbol;
    let old = idx.symbols[sym].name.clone();
    if SyntaxKind::from_keyword(new_name).is_some() {
        return Err(format!("`{new_name}` is a keyword"));
    }
    if !is_identifier(new_name) {
        return Err(format!(
            "`{new_name}` is not a name: use letters, digits and `_`, not starting with a digit"
        ));
    }
    if is_builtin_name(new_name) {
        return Err(format!("`{new_name}` is built in; choose another name"));
    }
    let ranges: Vec<TextRange> = idx.occurrences_of(sym).map(|o| o.range).collect();
    let r = Rename {
        old: old.clone(),
        new: new_name.to_string(),
        ranges,
    };
    if new_name == old {
        return Ok(Rename {
            ranges: Vec::new(),
            ..r
        });
    }
    let out = r.apply(src);
    let lines = LineIndex::new(&out);
    let line = |at: TextSize| lines.line(at) + 1;
    let after_parse = crate::parse(&out);
    if !after_parse.errors().is_empty() {
        return Err(format!("renaming to `{new_name}` would not parse"));
    }
    let after = index(&after_parse.tree());
    // a new re-binding: the name is taken in a scope the symbol is bound in
    if let Some(rb) = after
        .rebinds
        .iter()
        .find(|rb| rb.name == new_name && !idx.rebinds.iter().any(|o| o.name == rb.name))
    {
        return Err(format!(
            "`{new_name}` is already bound in this scope (line {})",
            line(rb.first.start()).min(line(rb.range.start()))
        ));
    }
    // every other name must still refer to what it did
    let shape = |ix: &NameIndex| -> Vec<(bool, usize)> {
        let mut first: HashMap<SymbolId, usize> = HashMap::new();
        ix.occurrences
            .iter()
            .enumerate()
            .map(|(i, o)| (o.def, *first.entry(o.symbol).or_insert(i)))
            .collect()
    };
    let (a, b) = (shape(&idx), shape(&after));
    if a != b {
        // the first occurrence that differs, in the renamed text
        let i = a
            .iter()
            .zip(&b)
            .position(|(x, y)| x != y)
            .unwrap_or(a.len().min(b.len()));
        let at = after
            .occurrences
            .get(i)
            .map(|o| o.range.start())
            .unwrap_or_default();
        return Err(format!(
            "renaming to `{new_name}` would change what the name at line {} refers to",
            line(at)
        ));
    }
    let unresolved =
        |ix: &NameIndex| -> Vec<String> { ix.unresolved.iter().map(|(n, _)| n.clone()).collect() };
    if unresolved(&idx) != unresolved(&after) {
        return Err(format!(
            "`{new_name}` is used for something else in this file"
        ));
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rename the name at the first `$` (removed) to `new`.
    fn rn(src: &str, new: &str) -> Result<String, String> {
        let at = src.find('$').expect("caret");
        let clean = src.replacen('$', "", 1);
        rename(&clean, TextSize::from(at as u32), new).map(|r| r.apply(&clean))
    }

    #[test]
    fn renames_binding_and_uses() {
        let src = "param $wall = 2mm\nbody b\n  box size: (wall, wall, 2 * wall)\n";
        assert_eq!(
            rn(src, "t").unwrap(),
            "param t = 2mm\nbody b\n  box size: (t, t, 2 * t)\n"
        );
    }

    #[test]
    fn renames_follow_for_links() {
        // a link before the requirement, one from top level through the
        // body, and one in a list
        let src = "param w = 5 for: b.shelf\nbody b\n  box size: (w, 1, 1) for: shelf\n  $shelf = load 80N\n  fillet b.faces.edges r: 1 for: [shelf, b]\n";
        assert_eq!(
            rn(src, "rack").unwrap(),
            "param w = 5 for: b.rack\nbody b\n  box size: (w, 1, 1) for: rack\n  rack = load 80N\n  fillet b.faces.edges r: 1 for: [rack, b]\n"
        );
        // vocabulary words are not names (a binding of the same name
        // shadows the word, as in the evaluator)
        let idx = index_source(
            "body b\n  environment outdoor\n  cost low\nmake b with: p material: petg\np = fdm\n",
        );
        let names: Vec<&str> = idx.unresolved.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["p"]);
    }

    #[test]
    fn caret_on_use_or_after_name() {
        let src = "w = 2\nv = w$ + 1\n";
        assert_eq!(rn(src, "q").unwrap(), "q = 2\nv = q + 1\n");
    }

    #[test]
    fn shadowing_in_inner_scope_is_separate() {
        let src = "$a = 1\nbody b\n  a = 2\n  box size: (a, a, a)\nc = a\n";
        assert_eq!(
            rn(src, "k").unwrap(),
            "k = 1\nbody b\n  a = 2\n  box size: (a, a, a)\nc = k\n"
        );
        let src = "a = 1\nbody b\n  $a = 2\n  box size: (a, a, a)\nc = a\n";
        assert_eq!(
            rn(src, "k").unwrap(),
            "a = 1\nbody b\n  k = 2\n  box size: (k, k, k)\nc = a\n"
        );
    }

    #[test]
    fn loop_bound_names_are_visible_after() {
        let src = "for i in 0..3\n  $h = i * 2\nt = h[0]\n";
        assert_eq!(
            rn(src, "hh").unwrap(),
            "for i in 0..3\n  hh = i * 2\nt = hh[0]\n"
        );
        let src = "for $i in 0..3\n  h = i * 2\n";
        assert_eq!(rn(src, "j").unwrap(), "for j in 0..3\n  h = j * 2\n");
        // entity names of a sketch in a loop, too
        let src = "for i in 0..2\n  sketch on: xy\n    $c = circle d: 2\nx = c[0]\n";
        assert_eq!(
            rn(src, "k").unwrap(),
            "for i in 0..2\n  sketch on: xy\n    k = circle d: 2\nx = k[0]\n"
        );
    }

    #[test]
    fn if_branches_are_one_symbol() {
        let src = "if true\n  $r = 1\nelse\n  r = 2\nt = r\n";
        assert_eq!(
            rn(src, "q").unwrap(),
            "if true\n  q = 1\nelse\n  q = 2\nt = q\n"
        );
        // without else nothing leaks: the use after is a different (undefined) name
        let src = "if true\n  $r = 1\nt = 3\n";
        assert_eq!(rn(src, "q").unwrap(), "if true\n  q = 1\nt = 3\n");
    }

    #[test]
    fn rename_follows_into_reference_except() {
        let src = "body b\n  $top = box size: (1, 1, 1)\n  reference \"x.step\" solid: 1 except: [top.top]\n";
        assert_eq!(
            rn(src, "base").unwrap(),
            "body b\n  base = box size: (1, 1, 1)\n  reference \"x.step\" solid: 1 except: [base.top]\n"
        );
    }

    #[test]
    fn sketch_entities_unqualified_and_qualified() {
        let src = "sketch profile on: xz\n  $foot = rect size: (4, 2)\nbody b\n  l = extrude profile by: 3\n  fillet edge(l.side(foot.top), l.side(profile.foot.right)) r: 1\n";
        let out = rn(src, "base").unwrap();
        assert_eq!(
            out,
            "sketch profile on: xz\n  base = rect size: (4, 2)\nbody b\n  l = extrude profile by: 3\n  fillet edge(l.side(base.top), l.side(profile.base.right)) r: 1\n"
        );
        // and from a qualified use
        let src =
            "sketch profile on: xz\n  foot = rect size: (4, 2)\nx = profile.$foot.top\ny = foot\n";
        assert_eq!(
            rn(src, "base").unwrap(),
            "sketch profile on: xz\n  base = rect size: (4, 2)\nx = profile.base.top\ny = base\n"
        );
    }

    #[test]
    fn sketch_name_rename() {
        let src = "sketch $s on: xy\n  c = circle d: 3\nbody b\n  extrude s by: 2\n  t = s.c\n";
        assert_eq!(
            rn(src, "base").unwrap(),
            "sketch base on: xy\n  c = circle d: 3\nbody b\n  extrude base by: 2\n  t = base.c\n"
        );
    }

    #[test]
    fn macro_namespaces_and_params() {
        let src = "def standoff at: vec2 h: 6mm\n  $post = cylinder at: (at.x, at.y, 0) d: 7 h: h\n\nbody b\n  s = standoff at: (1, 2) h: 3\n  t = s.post.top\n";
        assert_eq!(
            rn(src, "boss").unwrap(),
            "def standoff at: vec2 h: 6mm\n  boss = cylinder at: (at.x, at.y, 0) d: 7 h: h\n\nbody b\n  s = standoff at: (1, 2) h: 3\n  t = s.boss.top\n"
        );
        // a def parameter: declaration, uses in the body, call labels
        let src = "def standoff at: vec2 $h: 6mm\n  post = cylinder at: (at.x, at.y, 0) d: 7 h: h\n\nbody b\n  s = standoff at: (1, 2) h: 3\n";
        assert_eq!(
            rn(src, "height").unwrap(),
            "def standoff at: vec2 height: 6mm\n  post = cylinder at: (at.x, at.y, 0) d: 7 h: height\n\nbody b\n  s = standoff at: (1, 2) height: 3\n"
        );
        // the def itself
        let src = "def $standoff at: vec2\n  post = cylinder at: (at.x, at.y, 0) d: 7 h: 2\n\nbody b\n  standoff at: (1, 2)\n";
        assert_eq!(
            rn(src, "boss").unwrap(),
            "def boss at: vec2\n  post = cylinder at: (at.x, at.y, 0) d: 7 h: 2\n\nbody b\n  boss at: (1, 2)\n"
        );
    }

    #[test]
    fn functions_and_call_labels() {
        let src = "def lerp2 $a: number b: number t: number = a + (b - a) * t\nx = lerp2(a: 0, b: 10, t: 0.5)\n";
        assert_eq!(
            rn(src, "lo").unwrap(),
            "def lerp2 lo: number b: number t: number = lo + (b - lo) * t\nx = lerp2(lo: 0, b: 10, t: 0.5)\n"
        );
    }

    #[test]
    fn interpolation() {
        let src = "param $w = 60mm\nlabel = \"{w}x{w / 2}\"\n";
        assert_eq!(
            rn(src, "width").unwrap(),
            "param width = 60mm\nlabel = \"{width}x{width / 2}\"\n"
        );
    }

    #[test]
    fn body_names_and_exports() {
        let src = "body $b\n  box size: (1, 1, 1)\n\nexport b\n";
        assert_eq!(
            rn(src, "part").unwrap(),
            "body part\n  box size: (1, 1, 1)\n\nexport part\n"
        );
    }

    #[test]
    fn refuses_conflicts() {
        // already bound in the same scope
        let e = rn("$a = 1\nb = 2\nc = a + b\n", "b").unwrap_err();
        assert!(e.contains("already bound"), "{e}");
        // capture: an inner use of an outer name would be shadowed
        let e = rn("a = 1\nbody q\n  $k = 2\n  box size: (a, k, 1)\n", "a").unwrap_err();
        assert!(e.contains("would change what"), "{e}");
        // keyword, built-ins, invalid
        assert!(rn("$a = 1\n", "body").unwrap_err().contains("keyword"));
        assert!(rn("$a = 1\n", "xy").unwrap_err().contains("built in"));
        assert!(rn("$a = 1\n", "circle").unwrap_err().contains("built in"));
        assert!(rn("$a = 1\n", "2a").unwrap_err().contains("not a name"));
        // on a built-in or keyword
        assert!(rn("a = $xy\n", "q").unwrap_err().contains("built in"));
        assert!(
            rn("$body b\n  box size: (1, 1, 1)\n", "q")
                .unwrap_err()
                .contains("keyword")
        );
    }

    #[test]
    fn unrelated_same_names_are_untouched() {
        let src = "body a\n  $l = extrude s by: 1\nbody c\n  l = extrude s by: 2\n";
        assert_eq!(
            rn(src, "m").unwrap(),
            "body a\n  m = extrude s by: 1\nbody c\n  l = extrude s by: 2\n"
        );
    }

    /// Every bound name of every example renames to a fresh name and back
    /// without changing any other name's meaning.
    #[test]
    fn corpus_round_trip() {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        let mut n = 0;
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_none_or(|e| e != "shift") {
                continue;
            }
            let src = std::fs::read_to_string(&p).unwrap();
            let idx = index_source(&src);
            assert!(idx.rebinds.is_empty(), "{}: {:?}", p.display(), idx.rebinds);
            // the corpus evaluates, so every name it uses is bound or built in
            assert!(
                idx.unresolved.is_empty(),
                "{}: {:?}",
                p.display(),
                idx.unresolved
            );
            for (si, s) in idx.symbols.iter().enumerate() {
                if is_builtin_name(&s.name) {
                    // shadows a built-in (allowed, §5): renaming back is refused
                    continue;
                }
                let at = s.defs[0].start();
                let r = rename(&src, at, "zz_renamed")
                    .unwrap_or_else(|e| panic!("{}: rename {}: {e}", p.display(), s.name));
                assert_eq!(r.ranges.len(), idx.occurrences_of(si).count());
                let out = r.apply(&src);
                assert!(crate::parse(&out).errors().is_empty());
                // the first definition moves by the renamed names before it
                let shift: i64 = r
                    .ranges
                    .iter()
                    .filter(|x| x.start() < at)
                    .map(|x| "zz_renamed".len() as i64 - i64::from(u32::from(x.len())))
                    .sum();
                let back_at = TextSize::from((i64::from(u32::from(at)) + shift) as u32);
                let back = rename(&out, back_at, &s.name).unwrap().apply(&out);
                assert_eq!(back, src, "{}: {}", p.display(), s.name);
                n += 1;
            }
        }
        assert!(n > 100, "only {n} symbols");
    }
}
