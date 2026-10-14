//! Name checks run by `makeshift check` after a successful parse: undefined
//! names (with "did you mean"), unknown commands, unknown labels, and
//! re-binding a name in the same scope (spec §5, §14).
//!
//! This is a deliberately lenient first pass, not the evaluator's name
//! resolution:
//! - Names bound inside `sketch`, `body` and `for` blocks stay visible after
//!   the block (the corpus refers to sketch entities such as `foot.top`
//!   directly from a body). Names bound in an `if` are visible after it only
//!   when every branch binds them.
//! - `def` bodies see every top-level name (defs are hoisted, §5).
//! - Member names (`.top`) and string interpolations are not checked.

use std::collections::{HashMap, HashSet};

use makeshift_syntax::ast::{self, AstNode, Expr, Label, Stmt};
use makeshift_syntax::signatures::{FOR_LABEL, SIGNATURES, SignatureKind, Words, signature, words};
use makeshift_syntax::{LineIndex, Parse, SyntaxKind, SyntaxNode, TextRange, did_you_mean};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
}

#[derive(Debug, Clone)]
pub struct Problem {
    pub level: Level,
    pub message: String,
    pub range: TextRange,
    pub label: Option<String>,
    pub help: Option<String>,
    /// A related location, such as the first binding of a name.
    pub secondary: Option<(TextRange, String)>,
}

impl Problem {
    pub fn is_error(&self) -> bool {
        self.level == Level::Error
    }
}

/// Built-in values (§4, §10.2), enum-like label values (§6.3, §7.1) and
/// type names used in `def` parameters (§4, §9).
#[rustfmt::skip]
const BUILTIN_VALUES: &[&str] = &[
    // axes, planes, sketch axes
    "x", "y", "z", "u", "v", "xy", "xz", "yz",
    // fastener presets
    "m2", "m2_5", "m3", "m4", "m5", "m6",
    // text alignment, polygon `across:`
    "baseline", "corners", "flats",
    // hole styles
    "clearance", "tap", "insert", "counterbore", "countersink", "nut",
    // types
    "number", "length", "angle", "bool", "string", "vec2", "vec3", "list", "range", "dir", "plane",
    "fastener", "entity", "feature", "face", "edge", "faces", "edges", "cylinder",
];

/// Built-in functions (§6.5, §8, §10.1).
#[rustfmt::skip]
const BUILTIN_FUNCTIONS: &[&str] = &[
    "abs", "min", "max", "floor", "ceil", "round", "clamp", "sqrt", "sin", "cos", "tan", "asin", "acos",
    "atan2", "len", "sum", "range", "grid", "polar", "lerp", "str", "intersect", "edge", "horizontal",
    "vertical", "parallel", "perpendicular", "tangent", "coincident", "on", "equal", "concentric",
    "midpoint", "symmetric", "distance", "angle", "corner",
];

/// Anchor names: `center` and the compass/box corner names (§6.3, §7.1).
fn anchors() -> Vec<String> {
    let mut out = vec!["center".to_string()];
    for v in ["top", "bottom", ""] {
        for h in ["left", "right", ""] {
            for d in ["front", "back", ""] {
                let parts: Vec<&str> = [v, h, d].into_iter().filter(|p| !p.is_empty()).collect();
                if !parts.is_empty() {
                    out.push(parts.join("_"));
                }
            }
        }
    }
    out
}

fn commands() -> impl Iterator<Item = &'static str> {
    SIGNATURES
        .iter()
        .filter(|s| {
            matches!(
                s.kind,
                SignatureKind::Entity
                    | SignatureKind::Feature
                    | SignatureKind::Requirement
                    | SignatureKind::Process
            )
        })
        .map(|s| s.name)
}

pub fn check(parse: &Parse) -> Vec<Problem> {
    let root = parse.syntax();
    let src = root.to_string();
    let mut builtins: HashSet<String> = BUILTIN_VALUES.iter().map(|s| s.to_string()).collect();
    builtins.extend(BUILTIN_FUNCTIONS.iter().map(|s| s.to_string()));
    builtins.extend(commands().map(str::to_string));
    builtins.extend(anchors());

    let mut defs = HashMap::new();
    for d in root.descendants().filter_map(ast::Def::cast) {
        if let Some(name) = d.name() {
            let params: Vec<String> = d
                .params()
                .filter_map(|p| Some(p.name()?.text().to_string()))
                .collect();
            defs.insert(name.text().to_string(), params);
        }
    }
    let mut all_bound = HashMap::new();
    collect_bindings(&root, &mut all_bound);

    let mut c = Checker {
        lines: LineIndex::new(&src),
        builtins,
        defs,
        all_bound,
        scopes: vec![Scope::default()],
        problems: Vec::new(),
        def_bodies: Vec::new(),
    };
    let file = parse.tree();
    let stmts: Vec<Stmt> = file.stmts().collect();
    c.stmts(&stmts);

    // `def` bodies see every top-level name.
    let top = c.scopes[0].clone();
    for d in std::mem::take(&mut c.def_bodies) {
        c.scopes = vec![top.clone(), Scope::default()];
        c.def(&d);
    }
    c.problems.sort_by_key(|p| p.range.start());
    c.problems
}

/// Every name bound anywhere, for "bound later" hints.
fn collect_bindings(root: &SyntaxNode, out: &mut HashMap<String, TextRange>) {
    for n in root.descendants() {
        let tok = match n.kind() {
            SyntaxKind::PARAM_STMT
            | SyntaxKind::BINDING_STMT
            | SyntaxKind::SKETCH_STMT
            | SyntaxKind::BODY_STMT => n
                .children_with_tokens()
                .filter_map(|e| e.into_token())
                .find(|t| t.kind() == SyntaxKind::IDENT),
            SyntaxKind::FOR_STMT => n
                .children_with_tokens()
                .filter_map(|e| e.into_token())
                .find(|t| t.kind() == SyntaxKind::IDENT),
            _ => None,
        };
        if let Some(t) = tok {
            out.entry(t.text().to_string()).or_insert(t.text_range());
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Scope {
    /// Names bound directly in this scope.
    own: HashMap<String, TextRange>,
    /// Names that leaked out of nested blocks.
    leaked: HashMap<String, TextRange>,
}

impl Scope {
    fn get(&self, name: &str) -> bool {
        self.own.contains_key(name) || self.leaked.contains_key(name)
    }

    fn names(&self) -> impl Iterator<Item = (&String, &TextRange)> {
        self.own.iter().chain(self.leaked.iter())
    }
}

struct Checker {
    lines: LineIndex,
    builtins: HashSet<String>,
    defs: HashMap<String, Vec<String>>,
    all_bound: HashMap<String, TextRange>,
    scopes: Vec<Scope>,
    problems: Vec<Problem>,
    def_bodies: Vec<ast::Def>,
}

impl Checker {
    fn error(
        &mut self,
        message: String,
        range: TextRange,
        label: Option<String>,
        help: Option<String>,
    ) {
        self.problems.push(Problem {
            level: Level::Error,
            message,
            range,
            label,
            help,
            secondary: None,
        });
    }

    fn warning(&mut self, message: String, range: TextRange, help: Option<String>) {
        self.problems.push(Problem {
            level: Level::Warning,
            message,
            range,
            label: None,
            help,
            secondary: None,
        });
    }

    fn line(&self, range: TextRange) -> usize {
        self.lines.line(range.start()) + 1
    }

    fn bind(&mut self, tok: Option<makeshift_syntax::SyntaxToken>) {
        let Some(tok) = tok else { return };
        let name = tok.text().to_string();
        let range = tok.text_range();
        let scope = self.scopes.last_mut().unwrap();
        if let Some(prev) = scope.own.get(&name).copied() {
            self.error(
                format!("`{name}` is already bound in this scope"),
                range,
                Some("bound again here".into()),
                Some("bindings are immutable (spec §5); choose a different name".into()),
            );
            self.problems.last_mut().unwrap().secondary = Some((prev, "first bound here".into()));
            return;
        }
        scope.own.insert(name, range);
    }

    fn is_bound(&self, name: &str) -> bool {
        self.scopes.iter().any(|s| s.get(name))
            || self.builtins.contains(name)
            || self.defs.contains_key(name)
    }

    fn resolve(&mut self, name: &str, range: TextRange) {
        if self.is_bound(name) {
            return;
        }
        if let Some(&at) = self.all_bound.get(name) {
            let line = self.line(at);
            let help = if at.start() > range.start() {
                format!(
                    "`{name}` is bound later, at line {line}; names must be bound before they are used"
                )
            } else {
                format!("`{name}` is bound at line {line}, but in a block that is not visible here")
            };
            self.error(
                format!("`{name}` is not defined here"),
                range,
                None,
                Some(help),
            );
            return;
        }
        let mut candidates: Vec<String> = self
            .scopes
            .iter()
            .flat_map(|s| s.names().map(|(n, _)| n.clone()))
            .collect();
        candidates.extend(self.builtins.iter().cloned());
        candidates.extend(self.defs.keys().cloned());
        let help = did_you_mean(name, candidates.iter().map(String::as_str))
            .map(|s| format!("did you mean `{s}`?"));
        self.error(
            format!("undefined name `{name}`"),
            range,
            Some("not found in this scope".into()),
            help,
        );
    }

    // -------------------------------------------------------- statements --

    fn stmts(&mut self, stmts: &[Stmt]) {
        for s in stmts {
            self.stmt(s);
        }
    }

    /// Runs `f` in a new scope and returns the names it bound.
    fn scoped(&mut self, f: impl FnOnce(&mut Self)) -> Scope {
        self.scopes.push(Scope::default());
        f(self);
        self.scopes.pop().unwrap()
    }

    fn leak(&mut self, scope: Scope) {
        let cur = self.scopes.last_mut().unwrap();
        for (n, r) in scope.own.into_iter().chain(scope.leaked) {
            cur.leaked.insert(n, r);
        }
    }

    fn block(&mut self, block: Option<ast::Block>) {
        if let Some(b) = block {
            let stmts: Vec<Stmt> = b.stmts().collect();
            self.stmts(&stmts);
        }
    }

    fn stmt(&mut self, s: &Stmt) {
        match s {
            Stmt::Header(_) => {}
            Stmt::Param(p) => {
                self.opt_expr(p.value());
                self.labels("param", p.labels());
                self.bind(p.name());
            }
            Stmt::Binding(b) => {
                match b.command() {
                    Some(c) => self.command(&c),
                    None => self.opt_expr(b.value()),
                }
                self.bind(b.name());
            }
            Stmt::Command(c) => self.command(c),
            Stmt::Sketch(sk) => {
                self.labels("sketch", sk.labels());
                self.bind(sk.name());
                let inner = self.scoped(|c| c.block(sk.block()));
                self.leak(inner);
            }
            Stmt::Body(b) => {
                for l in b.labels() {
                    self.opt_expr(l.value());
                }
                self.bind(b.name());
                let inner = self.scoped(|c| c.block(b.block()));
                self.leak(inner);
            }
            Stmt::Def(d) => self.def_bodies.push(d.clone()),
            Stmt::For(f) => {
                self.opt_expr(f.iterable());
                let var = f.var();
                let mut inner = self.scoped(|c| {
                    c.bind(var.clone());
                    c.block(f.block());
                });
                if let Some(v) = var {
                    inner.own.remove(v.text());
                }
                self.leak(inner);
            }
            Stmt::If(i) => {
                self.opt_expr(i.condition());
                let mut branches = vec![self.scoped(|c| c.block(i.block()))];
                let mut has_else = false;
                for clause in i.else_clauses() {
                    has_else |= clause.condition().is_none();
                    self.opt_expr(clause.condition());
                    branches.push(self.scoped(|c| c.block(clause.block())));
                }
                if has_else {
                    let mut common = branches[0].clone();
                    common.own.retain(|n, _| branches.iter().all(|b| b.get(n)));
                    common
                        .leaked
                        .retain(|n, _| branches.iter().all(|b| b.get(n)));
                    self.leak(common);
                }
            }
            Stmt::Constrain(c) => self.opt_expr(c.expr()),
            Stmt::Assert(a) => {
                self.opt_expr(a.expr());
                self.labels("assert", a.labels());
            }
            Stmt::Export(x) => {
                self.opt_expr(x.expr());
                self.labels("export", x.labels());
            }
        }
    }

    fn def(&mut self, d: &ast::Def) {
        for p in d.params() {
            // `h: length` names a type; `h: 6mm` is a default value.
            self.opt_expr(p.value());
            self.bind(p.name());
        }
        self.opt_expr(d.expr());
        self.block(d.block());
    }

    fn command(&mut self, c: &ast::Command) {
        let Some(head) = c.head() else { return };
        let name = head.text().to_string();
        let known = signature(&name).is_some()
            || self.defs.contains_key(&name)
            || BUILTIN_FUNCTIONS.contains(&name.as_str());
        if !known && !self.scopes.iter().any(|s| s.get(&name)) {
            let candidates: Vec<String> = commands()
                .map(str::to_string)
                .chain(self.defs.keys().cloned())
                .collect();
            let help = match did_you_mean(&name, candidates.iter().map(String::as_str)) {
                Some(s) => format!("did you mean `{s}`?"),
                None => "commands are the sketch entities (§6.3), body features (§7.1) and `def`s"
                    .into(),
            };
            self.error(
                format!("unknown command `{name}`"),
                head.text_range(),
                None,
                Some(help),
            );
        }
        if let Some(e) = c.subject() {
            self.word_or_expr(&name, None, &e);
        }
        self.labels(&name, c.labels());
        let inner = self.scoped(|ch| ch.block(c.block()));
        drop(inner);
    }

    /// Checks label values, and label names against the signature of
    /// `owner` when it is known.
    fn labels(&mut self, owner: &str, labels: impl Iterator<Item = Label>) {
        let sig: Option<Vec<String>> = match self.defs.get(owner) {
            Some(p) => Some(p.clone()),
            None => signature(owner).map(|s| s.labels.iter().map(|l| l.to_string()).collect()),
        };
        for l in labels {
            // `for:` is accepted everywhere and may name what is bound later
            if l.name().is_some_and(|n| n.text() == FOR_LABEL) {
                if let Some(v) = l.value() {
                    self.link(&v);
                }
                continue;
            }
            if let (Some(sig), Some(n)) = (&sig, l.name())
                && !sig.iter().any(|s| s == n.text())
            {
                let help = match did_you_mean(n.text(), sig.iter().map(String::as_str)) {
                    Some(s) => format!("did you mean `{s}:`?"),
                    None if sig.is_empty() => format!("`{owner}` takes no labels"),
                    None => format!(
                        "`{owner}` takes {}",
                        sig.iter()
                            .map(|s| format!("`{s}:`"))
                            .collect::<Vec<_>>()
                            .join(" ")
                    ),
                };
                self.warning(
                    format!("unknown label `{}:` for `{owner}`", n.text()),
                    n.text_range(),
                    Some(help),
                );
            }
            match (l.value(), l.name()) {
                (Some(v), Some(n)) => self.word_or_expr(owner, Some(n.text()), &v),
                (v, _) => self.opt_expr(v),
            }
        }
    }

    /// A `for:` value (§16.2): links resolve after the whole file, so a
    /// name bound anywhere in it will do; members aren't checked.
    fn link(&mut self, e: &Expr) {
        let elems: Vec<Expr> = match e {
            Expr::List(l) => l.elements().collect(),
            _ => vec![e.clone()],
        };
        for x in elems {
            let head = match &x {
                Expr::NameRef(n) => n.ident(),
                Expr::Member(m) => match m.receiver() {
                    Some(Expr::NameRef(n)) => n.ident(),
                    _ => None,
                },
                _ => None,
            };
            match head {
                Some(t) if self.all_bound.contains_key(t.text()) || self.is_bound(t.text()) => {}
                Some(t) => self.resolve(t.text(), t.text_range()),
                None => self.expr(&x),
            }
        }
    }

    /// A subject or label value: an unbound vocabulary word of the command
    /// (`indoor`, `cyclic`, a material) is not a name (§16.1).
    fn word_or_expr(&mut self, cmd: &str, label: Option<&str>, e: &Expr) {
        match (words(cmd, label), e) {
            (Some(w), Expr::NameRef(n)) => {
                if let Some(t) = n.ident() {
                    let word = match w {
                        Words::Fixed(ws) => ws.contains(&t.text()),
                        Words::Materials | Words::Stock => true,
                    };
                    if word && !self.is_bound(t.text()) {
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
            _ => self.expr(e),
        }
    }

    // ------------------------------------------------------- expressions --

    fn opt_expr(&mut self, e: Option<Expr>) {
        if let Some(e) = e {
            self.expr(&e);
        }
    }

    fn expr(&mut self, e: &Expr) {
        match e {
            Expr::NameRef(n) => {
                if let Some(t) = n.ident() {
                    self.resolve(t.text(), t.text_range());
                }
            }
            Expr::Call(call) => {
                self.opt_expr(call.callee());
                let owner = match call.callee() {
                    Some(Expr::NameRef(n)) => n.ident().map(|t| t.text().to_string()),
                    _ => None,
                };
                if let Some(args) = call.arg_list() {
                    let mut labels = Vec::new();
                    for a in args.args() {
                        match a {
                            ast::Arg::Positional(e) => self.expr(&e),
                            ast::Arg::Labelled(l) => labels.push(l),
                        }
                    }
                    match owner {
                        Some(o) => self.labels(&o, labels.into_iter()),
                        None => {
                            for l in labels {
                                self.opt_expr(l.value());
                            }
                        }
                    }
                }
            }
            Expr::Member(m) => self.opt_expr(m.receiver()),
            _ => {
                for child in e.syntax().children() {
                    if let Some(sub) = Expr::cast(child) {
                        self.expr(&sub);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problems(src: &str) -> Vec<String> {
        let parse = makeshift_syntax::parse(src);
        assert!(parse.errors().is_empty(), "{:?}", parse.errors());
        check(&parse).into_iter().map(|p| p.message).collect()
    }

    #[test]
    fn scoping() {
        // Loop names leak (as lists); the loop variable does not.
        assert_eq!(
            problems("for i in 0..3\n  h = i\nx = h\n"),
            Vec::<String>::new()
        );
        assert_eq!(
            problems("for i in 0..3\n  h = i\nx = i\n"),
            ["`i` is not defined here"]
        );
        // `if` names are visible after only when every branch binds them.
        assert_eq!(
            problems("c = true\nif c\n  a = 1\nelse\n  a = 2\nx = a\n"),
            Vec::<String>::new()
        );
        assert_eq!(
            problems("c = true\nif c\n  a = 1\nx = a\n"),
            ["`a` is not defined here"]
        );
        // Sketch entities are visible after the sketch (corpus usage).
        assert_eq!(
            problems(
                "sketch s\n  r = rect size: (1, 1)\nbody b\n  e = extrude s by: 1\n  fillet e.side(r.top) r: 1\n"
            ),
            Vec::<String>::new()
        );
        // `def`s are hoisted and see every top-level name.
        assert_eq!(
            problems("body b\n  post h: 3\ndef post h: length\n  cylinder d: d0 h: h\nd0 = 2\n"),
            Vec::<String>::new()
        );
        // A def's parameters are only visible inside it.
        assert_eq!(problems("def f h: 1 = h\nx = h\n"), ["undefined name `h`"]);
        // Shadowing in an inner scope is allowed; re-binding is not.
        assert_eq!(problems("a = 1\nbody b\n  a = 2\n"), Vec::<String>::new());
        assert_eq!(
            problems("a = 1\na = 2\n"),
            ["`a` is already bound in this scope"]
        );
    }

    #[test]
    fn builtins_resolve() {
        let src = "sketch s on: xy.offset(2)\n  rect at: (0, 0) size: (1, 1) anchor: bottom_left\n  polygon sides: 6 d: 3 across: flats\nbody b\n  hole m2_5 at: polar(count: 3, r: 2) on: z style: countersink\n  box size: (1, 1, 1) anchor: top_left_front\n";
        assert_eq!(problems(src), Vec::<String>::new());
    }

    #[test]
    fn intent_statements() {
        let src = "printer = fdm nozzle: 0.6
param w = 5 min: printer.min_wall for: b.shelf
body b
  environment outdoor
  box size: (w, 1, 1) for: [shelf, printer]
  shelf = load 80N duty: cyclic
  flex kind: snap
make b with: printer material: petg
";
        assert_eq!(problems(src), Vec::<String>::new());
        assert_eq!(
            problems(
                "body b
  box size: (1, 1, 1) for: nope
  environment inside
"
            ),
            ["undefined name `nope`", "undefined name `inside`"]
        );
    }

    #[test]
    fn unknown_names_and_labels() {
        assert_eq!(problems("x = sqrtt(2)\n"), ["undefined name `sqrtt`"]);
        assert_eq!(
            problems("circle radius: 2\n"),
            ["unknown label `radius:` for `circle`"]
        );
        assert_eq!(
            problems("def f a: 1\n  circle d: a\nbody b\n  f b: 2\n"),
            ["unknown label `b:` for `f`"]
        );
        assert_eq!(
            problems("extrud s by: 1\n"),
            ["unknown command `extrud`", "undefined name `s`"]
        );
    }
}
