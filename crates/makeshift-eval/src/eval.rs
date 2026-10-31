//! The interpreter: scopes, statements, expressions and unit checks
//! (spec §3–§5, §9). Commands are dispatched to `entities.rs` (sketch
//! context) and `features.rs` (body context).

use std::collections::HashMap;
use std::rc::Rc;

use makeshift_kernel::naming::Timeline;
use makeshift_kernel::{Kernel, ShapeId, Transform, Vec2, Vec3};
use makeshift_syntax::ast::{self, AstNode, Expr, Stmt};
use makeshift_syntax::signatures::{SignatureKind, signature};
use makeshift_syntax::{LineIndex, SyntaxKind, SyntaxNode, TextRange, did_you_mean};

use crate::diag::{Diagnostic, EResult, err};
use crate::fastener;
use crate::geom::Frame;
use crate::sketch::{Ids, Item, RegionKind, RegionNode, RegionVal, SketchVal};
use crate::value::{Dim, Num, Value};

/// A requested export (§11).
#[derive(Clone, Debug)]
pub struct ExportReq {
    pub bodies: Vec<usize>,
    pub file: Option<String>,
    /// Radians, applied x then y then z.
    pub rotate: Vec3,
    pub move_by: Vec3,
    pub on_bed: bool,
    pub range: TextRange,
}

#[derive(Clone, Debug)]
pub struct StepMeta {
    pub op: &'static str,
    pub line: u32,
    pub range: TextRange,
    /// Generated names that count as `.sides`.
    pub sides: Vec<String>,
    /// The first name the feature was bound to (`plate` in `plate = extrude …`).
    pub name: Option<String>,
    /// The feature's labels as written, for mapping GUI edits back to the
    /// source (§13).
    pub labels: Vec<LabelSource>,
    /// Primitives: the anchor as −1/0/+1 per axis (§7.1).
    pub anchor: Vec3,
    /// `extrude symmetric: true`.
    pub symmetric: bool,
}

/// One label of a feature, as written in the source.
#[derive(Clone, Debug)]
pub struct LabelSource {
    pub name: String,
    /// The value expression.
    pub range: TextRange,
    /// The value, if it is a plain literal or a tuple with literal parts.
    pub lit: Option<Lit>,
}

/// A number written literally in the source: what a GUI gesture can
/// rewrite without touching anything else (§13).
#[derive(Clone, Debug, PartialEq)]
pub enum Lit {
    /// A length or a bare number. `range` covers the digits and a leading
    /// `-`, not the unit suffix.
    Num {
        range: TextRange,
        /// Value in mm (bare numbers count as mm).
        value: f64,
        /// mm per unit of the literal: `mm` and bare → 1, `cm` → 10, `in` → 25.4.
        unit_mm: f64,
        /// The value was written as a bare `param` name: `range` is then
        /// the param's default literal, not the label value (§13).
        param: Option<String>,
    },
    Tuple(Vec<Option<Lit>>),
}

impl Lit {
    /// The literal of a label value, if it is one. Angles are not lengths
    /// and are not reported.
    pub(crate) fn of(e: &Expr) -> Option<Lit> {
        match e {
            Expr::Literal(l) => {
                let t = l.token()?;
                if t.kind() != SyntaxKind::NUMBER {
                    return None;
                }
                let text = t.text();
                let n = parse_number(text)?;
                if n.dim != Dim::LENGTH && n.dim != Dim::NUMBER {
                    return None;
                }
                let digits = text
                    .find(|c: char| c.is_ascii_alphabetic() && c != 'e' && c != 'E')
                    .unwrap_or(text.len());
                let value: f64 = text[..digits].parse().ok()?;
                let unit_mm = if value != 0.0 {
                    n.v / value
                } else {
                    unit_mm_of(&text[digits..])?
                };
                let start = t.text_range().start();
                Some(Lit::Num {
                    range: TextRange::at(start, (digits as u32).into()),
                    value: n.v,
                    unit_mm,
                    param: None,
                })
            }
            Expr::Prefix(p) => {
                let op = p.op()?;
                if op.text() != "-" {
                    return None;
                }
                match Lit::of(&p.operand()?)? {
                    Lit::Num {
                        range,
                        value,
                        unit_mm,
                        param,
                    } => Some(Lit::Num {
                        range: TextRange::new(op.text_range().start(), range.end()),
                        value: -value,
                        unit_mm,
                        param,
                    }),
                    Lit::Tuple(_) => None,
                }
            }
            Expr::Paren(p) => Lit::of(&p.expr()?),
            Expr::Tuple(t) => Some(Lit::Tuple(t.elements().map(|e| Lit::of(&e)).collect())),
            _ => None,
        }
    }
}

fn unit_mm_of(unit: &str) -> Option<f64> {
    Some(match unit {
        "" | "mm" => 1.0,
        "cm" => 10.0,
        "m" => 1000.0,
        "in" => 25.4,
        _ => return None,
    })
}

pub struct BodyState {
    pub name: String,
    pub range: TextRange,
    pub timeline: Timeline,
    pub meta: Vec<StepMeta>,
    /// Results of features that rebuilt the body, not checked with BRepCheck
    /// yet, each with the error to report if it is the first invalid one.
    /// See [`Evaluator::check_body`].
    pub unchecked: Vec<(ShapeId, Box<Diagnostic>)>,
    /// The requirements it has (§16.1), indices into `Evaluator::reqs`, in
    /// the order they were adopted.
    pub reqs: Vec<usize>,
    /// Requirements and targets bound in its block, for `body.name` links.
    pub req_names: Vec<(String, Value)>,
    /// `bear` joints (§16.9): faces that bear on other faces under load.
    pub bears: Vec<(crate::value::FaceSet, crate::value::FaceSet, TextRange)>,
}

impl BodyState {
    pub fn last_step(&self) -> Option<usize> {
        self.timeline.steps.len().checked_sub(1)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Slot {
    pub value: Value,
    pub range: TextRange,
    /// Bound by an entity of this sketch and leaked into the enclosing
    /// scope (§6.1).
    pub sketch: Option<String>,
    /// Several sketches leaked this name: using it unqualified is an error.
    pub ambiguous: Vec<String>,
}

#[derive(Default)]
pub(crate) struct Scope {
    pub names: Vec<(String, Slot)>,
    /// Lookups stop here and continue at the top-level scope (macro and
    /// function bodies are lexically scoped to the file, §9).
    pub barrier: bool,
}

impl Scope {
    fn get(&self, n: &str) -> Option<&Slot> {
        self.names.iter().find(|(k, _)| k == n).map(|(_, s)| s)
    }
}

pub(crate) struct SketchBuilder {
    pub frame: Frame,
    pub on_face: bool,
    pub items: Vec<Item>,
}

pub(crate) enum Ctx {
    Top,
    Body(usize),
    Sketch(SketchBuilder),
}

#[derive(Clone, Default)]
pub struct Options {
    /// `-D name=value` overrides (value is makeshift source text).
    pub overrides: Vec<(String, String)>,
    /// Called as evaluation gets further through the source; see [`Progress`].
    pub progress: Option<Progress>,
    /// The directory of the `.shift` file, which relative file names
    /// (`svg "logo.svg"`, §6.3) are relative to. `None` for unsaved text:
    /// only absolute names work then.
    pub base_dir: Option<std::path::PathBuf>,
    /// The user's machine profiles (§16.7), searched after `profiles/` next
    /// to the source and before the bundled ones. `None`: not searched.
    pub profile_dir: Option<std::path::PathBuf>,
    /// **Experimental, off by default** (concept
    /// `docs/design/reverse-engineering.md` §8.1 D4): merge coplanar faces
    /// and collinear edges ([`Kernel::unify`]) after booleans, to measure
    /// what that would change. The language's behaviour is unchanged;
    /// nothing in the CLI or the app sets it (the measurement is
    /// `crates/makeshift-eval/tests/d4_unify.rs`).
    pub unify: Unify,
}

/// Which booleans [`Options::unify`] merges after (experimental, D4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Unify {
    /// None: the language as specified.
    #[default]
    Off,
    /// After `join`, `subtract` and `intersect`.
    BodyBooleans,
    /// After every boolean a feature makes: also a body's extrudes,
    /// revolves and primitives fused together, `cut`, `hole`, `pocket` …
    AllBooleans,
}

/// How far an evaluation has got, for a progress bar: the start of the
/// furthest statement reached, as a fraction (0–1) of the source length.
/// It only grows, so loops and macros (which re-run earlier text) hold it
/// where it is. Called on the evaluating thread, once per new furthest
/// statement.
pub type Progress = std::sync::Arc<dyn Fn(f32) + Send + Sync>;

/// Expressions to evaluate in a body's final scope, as if they were written
/// as the body's last statements (the GUI's reference writer verifies its
/// candidates with this, design doc §3.4). See [`crate::evaluate_probe`].
#[derive(Clone, Debug, Default)]
pub struct Probe {
    /// The body whose final scope the expressions see.
    pub body: String,
    /// Extra feature bindings, `(timeline step, name)`, visible to the
    /// probe only: a lazy binding (spec §13) without editing the source.
    pub bindings: Vec<(usize, String)>,
    /// Expression texts, e.g. `edge(b.top, b.front)`.
    pub exprs: Vec<String>,
}

/// What one probe expression resolved to, in the body's final shape.
#[derive(Clone, Debug, PartialEq)]
pub enum ProbeValue {
    Faces(Vec<u32>),
    Edges(Vec<u32>),
    /// Something else: its type name.
    Other(String),
}

/// A probe expression's value, or the message of the error it raised.
pub type ProbeResult = Result<ProbeValue, String>;

pub(crate) struct Evaluator<'a> {
    pub k: &'a mut dyn Kernel,
    pub src: Rc<str>,
    pub lines: LineIndex,
    pub probe: Option<Probe>,
    pub probe_results: Vec<ProbeResult>,
    /// Every face or edge set an expression of the source evaluated to,
    /// with the expression's range (for code → viewport highlighting).
    pub refs: Vec<(TextRange, Value)>,
    /// `refs` is only recorded while `src` is the program text.
    pub record_refs: bool,
    pub scopes: Vec<Scope>,
    pub defs: HashMap<String, ast::Def>,
    pub bodies: Vec<BodyState>,
    pub ctx: Vec<Ctx>,
    pub exports: Vec<ExportReq>,
    pub ids: Ids,
    pub warnings: std::cell::RefCell<Vec<Diagnostic>>,
    pub overrides: Vec<(String, String, bool)>,
    pub depth: usize,
    /// Set while a constrained sketch is being solved (§6.5).
    pub solve: Option<crate::solver::Solve>,
    /// Sketch entity id → the first name it was bound to, for printing
    /// generator references (`plate.side(r.left)`).
    pub entity_names: HashMap<u32, String>,
    /// Sketch entity id → the entity command that made it (its trimmed
    /// range), for naming an unnamed entity lazily (§13).
    pub entity_stmts: HashMap<u32, TextRange>,
    /// Sketch entity id → its statement's dimensions (§13 side drags).
    pub entity_dims: HashMap<u32, crate::provenance::EntityDims>,
    /// Top-level `param`s whose default is a plain number literal (and not
    /// overridden): name → (name token range, the default as a [`Lit`]).
    /// A label written as just that name is draggable (§13).
    pub params: HashMap<String, (TextRange, Lit)>,
    /// Every sketch block evaluated, in order (for the GUI, §13).
    pub sketches: Vec<SketchRec>,
    /// Names bound by top-level statements that failed. Using one is an
    /// error that is not reported again (it would only repeat the first).
    pub poisoned: std::collections::HashSet<String>,
    /// Where references are evaluated: the top-level statement and the
    /// statement directly in a body block, as edit-stable keys (§8.1).
    pub ref_path: Vec<String>,
    /// How many faces or edges each reference resolved to (§8.1).
    pub ref_counts: std::collections::BTreeMap<String, crate::RefCount>,
    ref_seen: HashMap<String, usize>,
    /// The progress callback and the furthest statement start reported.
    progress: Option<(Progress, u32)>,
    /// See [`Options::base_dir`].
    pub base_dir: Option<std::path::PathBuf>,
    /// See [`Options::profile_dir`].
    pub profile_dir: Option<std::path::PathBuf>,
    /// See [`Options::unify`].
    pub unify: Unify,
    /// Manufacturing intent (§16): requirements, targets, `make`s, `for:`
    /// links still to resolve and the errors resolving them gave.
    pub reqs: Vec<crate::manufacture::ReqRec>,
    pub targets: Vec<crate::manufacture::TargetRec>,
    pub makes: Vec<crate::manufacture::MakeRec>,
    pub links: Vec<crate::manufacture::PendingLink>,
    pub link_errors: Vec<Diagnostic>,
    /// The intent report, built at the end of the run.
    pub intent: makeshift_make::Report,
    /// `reference` statements (§7.2), in evaluation order.
    pub(crate) references: Vec<crate::reference::ReferenceRec>,
    /// The transforms of each `move` / `rotate` step, by (body, step).
    pub(crate) rigid_steps: std::collections::BTreeMap<(usize, usize), Vec<Transform>>,
    /// Fillets and chamfers by their result, for naming the edges when the
    /// body check blames one (concept §3.9, T8).
    pub(crate) round_ops: HashMap<ShapeId, crate::failure::RoundOp>,
    /// What retrying failed fillets one edge at a time found.
    pub(crate) round_failures: Vec<crate::failure::RoundFailure>,
    /// Whether failed fillets are retried edge by edge (not in probes).
    pub(crate) diagnose: bool,
    /// The "several disjoint solids" warning of each body that got one
    /// (§7: dropped at the end for a tool body).
    pub(crate) disjoint: Vec<(usize, Diagnostic)>,
    /// Bodies used as the operand of `join`, `subtract` or `intersect`.
    pub(crate) tool_bodies: std::collections::BTreeSet<usize>,
}

/// The text of a "poisoned" diagnostic: a use of a name whose statement
/// already failed. It carries a NUL so it never matches a real message.
const POISON: char = '\u{0}';

/// Whether `d` only repeats an earlier error (a use of a poisoned name).
pub(crate) fn is_poison(d: &Diagnostic) -> bool {
    d.message.contains(POISON)
}

/// An edit-stable key for a statement (§8.1 stability warning): its
/// binding name, or its kind (command head) and ordinal among statements
/// of that kind in the same block.
fn stmt_key(s: &Stmt, ordinals: &mut HashMap<String, usize>) -> String {
    let name = |t: Option<makeshift_syntax::SyntaxToken>| t.map(|t| t.text().to_string());
    let (kind, n) = match s {
        Stmt::Binding(b) => ("=".to_string(), name(b.name())),
        Stmt::Param(p) => ("param".to_string(), name(p.name())),
        Stmt::Sketch(k) => ("sketch".to_string(), name(k.name())),
        Stmt::Body(b) => ("body".to_string(), name(b.name())),
        Stmt::Command(c) => (name(c.head()).unwrap_or_else(|| "command".into()), None),
        Stmt::For(_) => ("for".to_string(), None),
        Stmt::If(_) => ("if".to_string(), None),
        Stmt::Constrain(_) => ("constrain".to_string(), None),
        Stmt::Assert(_) => ("assert".to_string(), None),
        Stmt::Export(_) => ("export".to_string(), None),
        Stmt::Header(_) | Stmt::Def(_) => ("-".to_string(), None),
    };
    match n {
        Some(n) => format!("{kind} {n}"),
        None => {
            let o = ordinals.entry(kind.clone()).or_insert(0);
            *o += 1;
            format!("{kind}#{o}")
        }
    }
}

/// Every name a statement can bind in its enclosing scope: its own name,
/// and for sketches, loops and `if`s the names bound in their blocks
/// (sketch names leak, §6.1; loop names become lists, §5).
fn bound_names(s: &Stmt) -> Vec<String> {
    let mut out = Vec::new();
    let of_block = |b: Option<ast::Block>, out: &mut Vec<String>| {
        if let Some(b) = b {
            for s in b.stmts() {
                out.extend(bound_names(&s));
            }
        }
    };
    match s {
        Stmt::Binding(b) => out.extend(b.name().map(|t| t.text().to_string())),
        Stmt::Param(p) => out.extend(p.name().map(|t| t.text().to_string())),
        Stmt::Body(b) => out.extend(b.name().map(|t| t.text().to_string())),
        Stmt::Sketch(k) => {
            out.extend(k.name().map(|t| t.text().to_string()));
            of_block(k.block(), &mut out);
        }
        Stmt::For(f) => of_block(f.block(), &mut out),
        Stmt::If(i) => {
            of_block(i.block(), &mut out);
            for e in i.else_clauses() {
                of_block(e.block(), &mut out);
            }
        }
        _ => {}
    }
    out
}

/// One evaluation of a sketch block.
pub(crate) struct SketchRec {
    /// The whole `sketch` statement.
    pub range: TextRange,
    pub body: Option<usize>,
    pub sketch: Rc<SketchVal>,
    /// The block has `constrain` statements: the solver places its entities.
    pub constrained: bool,
    /// The solver's result for a constrained block (§6.5).
    pub solution: Option<crate::solver::Solution>,
    /// The block's `constrain` statements, and which are GUI locks (§13).
    pub constraints: Vec<crate::locks::Constraint>,
}

/// Names that evaluate to themselves as symbols (§6.3, §7.1 label values,
/// §9 type names).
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

pub(crate) const FUNCTIONS: &[&str] = &[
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

pub(crate) fn is_anchor(s: &str) -> bool {
    if s == "center" {
        return true;
    }
    let parts: Vec<&str> = s.split('_').collect();
    let groups = [["top", "bottom"], ["left", "right"], ["front", "back"]];
    let mut seen = [false; 3];
    for p in &parts {
        let Some(g) = groups.iter().position(|g| g.contains(p)) else {
            return false;
        };
        if seen[g] {
            return false;
        }
        seen[g] = true;
    }
    !parts.is_empty()
}

/// Range of a node without leading/trailing trivia and newlines.
pub(crate) fn trim(node: &SyntaxNode) -> TextRange {
    match (ast::first_token(node), ast::last_token(node)) {
        (Some(a), Some(b)) => TextRange::new(a.text_range().start(), b.text_range().end()),
        _ => node.text_range(),
    }
}

pub(crate) fn erange(e: &Expr) -> TextRange {
    trim(e.syntax())
}

/// Parses a number literal: value in internal units, dimension.
pub(crate) fn parse_number(text: &str) -> Option<Num> {
    let split = text
        .find(|c: char| c.is_ascii_alphabetic() && c != 'e' && c != 'E')
        .or({
            // "1e-3" has no unit; "2mm" does. An 'e' followed by a digit or sign is an exponent.
            None
        });
    let (num, unit) = match split {
        Some(i) => (&text[..i], &text[i..]),
        None => (text, ""),
    };
    // a unit can start with 'e'? no unit does; but "deg" contains 'e' after 'd'
    let v: f64 = num.parse().ok()?;
    Some(match unit {
        "" => Num::number(v),
        "mm" => Num::length(v),
        "cm" => Num::length(v * 10.0),
        "m" => Num::length(v * 1000.0),
        "in" => Num::length(v * 25.4),
        "deg" => Num::angle(v.to_radians()),
        "rad" => Num::angle(v),
        "turn" => Num::angle(v * std::f64::consts::TAU),
        "N" => Num { v, dim: Dim::FORCE },
        "kN" => Num {
            v: v * 1000.0,
            dim: Dim::FORCE,
        },
        "Nm" => Num {
            v: v * 1000.0,
            dim: Dim::TORQUE,
        },
        "g" => Num { v, dim: Dim::MASS },
        "kg" => Num {
            v: v * 1000.0,
            dim: Dim::MASS,
        },
        "degC" => Num {
            v,
            dim: Dim::TEMPERATURE,
        },
        _ => return None,
    })
}

impl<'a> Evaluator<'a> {
    pub fn new(k: &'a mut dyn Kernel, src: &'a str, opts: &Options) -> Self {
        Evaluator {
            k,
            src: Rc::from(src),
            lines: LineIndex::new(src),
            probe: None,
            probe_results: Vec::new(),
            refs: Vec::new(),
            record_refs: true,
            scopes: vec![Scope::default()],
            defs: HashMap::new(),
            bodies: Vec::new(),
            ctx: vec![Ctx::Top],
            exports: Vec::new(),
            ids: Ids(0),
            warnings: Default::default(),
            overrides: opts
                .overrides
                .iter()
                .map(|(n, v)| (n.clone(), v.clone(), false))
                .collect(),
            depth: 0,
            solve: None,
            entity_names: HashMap::new(),
            entity_stmts: HashMap::new(),
            entity_dims: HashMap::new(),
            params: HashMap::new(),
            sketches: Vec::new(),
            poisoned: Default::default(),
            ref_path: Vec::new(),
            ref_counts: Default::default(),
            ref_seen: HashMap::new(),
            progress: opts.progress.clone().map(|p| (p, 0)),
            base_dir: opts.base_dir.clone(),
            profile_dir: opts.profile_dir.clone(),
            unify: opts.unify,
            reqs: Vec::new(),
            targets: Vec::new(),
            makes: Vec::new(),
            links: Vec::new(),
            link_errors: Vec::new(),
            intent: Default::default(),
            references: Vec::new(),
            rigid_steps: Default::default(),
            round_ops: HashMap::new(),
            round_failures: Vec::new(),
            diagnose: true,
            disjoint: Vec::new(),
            tool_bodies: Default::default(),
        }
    }

    fn report_progress(&mut self, at: u32) {
        let len = self.src.len().max(1) as f32;
        if let Some((p, furthest)) = &mut self.progress
            && at > *furthest
        {
            *furthest = at;
            p(at as f32 / len);
        }
    }

    pub fn text(&self, r: TextRange) -> &str {
        &self.src[r]
    }

    /// 1-based line of an offset.
    pub fn line_of(&self, r: TextRange) -> u32 {
        self.lines.line(r.start()) as u32 + 1
    }

    /// Records a warning once: a statement in a loop, a macro called
    /// several times or a sketch the solver re-runs warns only once.
    pub fn warn(&self, d: Diagnostic) {
        let mut w = self.warnings.borrow_mut();
        if !w.contains(&d) {
            w.push(d);
        }
    }

    // ------------------------------------------------------------ scopes --

    pub fn lookup(&self, name: &str) -> Option<&Slot> {
        for s in self.scopes.iter().rev() {
            if let Some(v) = s.get(name) {
                return Some(v);
            }
            if s.barrier {
                return self.scopes[0].get(name);
            }
        }
        None
    }

    /// Binds a name written in the source. In an inner scope, shadowing an
    /// outer name or a built-in earns a lint warning (§5).
    pub fn bind(&mut self, name: &str, value: Value, range: TextRange) -> EResult<()> {
        self.bind_as(name, value, range, true)
    }

    /// Binds without the shadowing lint: `def` parameters, and names
    /// re-bound after a loop or an `if` (their inner binding was linted).
    pub fn bind_quiet(&mut self, name: &str, value: Value, range: TextRange) -> EResult<()> {
        self.bind_as(name, value, range, false)
    }

    /// The slot `name` refers to outside the current scope, as [`lookup`]
    /// would find it from here.
    ///
    /// [`lookup`]: Self::lookup
    fn outer_slot(&self, name: &str) -> Option<&Slot> {
        let cur = self.scopes.len() - 1;
        let mut order = Vec::new();
        if self.scopes[cur].barrier {
            if cur != 0 {
                order.push(0);
            }
        } else {
            for i in (0..cur).rev() {
                order.push(i);
                if self.scopes[i].barrier {
                    if i != 0 {
                        order.push(0);
                    }
                    break;
                }
            }
        }
        order.into_iter().find_map(|i| self.scopes[i].get(name))
    }

    /// §5: an inner scope may shadow outer names and built-ins, with a
    /// warning. Names leaked from sketches don't count (§6.1 has its own
    /// ambiguity rule for those).
    fn shadow_lint(&self, name: &str, range: TextRange) {
        if self.scopes.len() < 2 || !self.record_refs {
            return;
        }
        if let Some(slot) = self.outer_slot(name) {
            if slot.sketch.is_none() && slot.range != range {
                self.warn(
                    Diagnostic::warning(format!("`{name}` shadows an outer binding"), range)
                        .with_label("hides the outer value in this block")
                        .with_secondary(slot.range, "outer binding")
                        .with_help("choose a different name (spec §5)"),
                );
            }
            return;
        }
        let builtin = matches!(name, "x" | "y" | "z" | "xy" | "xz" | "yz")
            || fastener::lookup(name).is_some()
            || FUNCTIONS.contains(&name);
        if builtin {
            self.warn(
                Diagnostic::warning(format!("`{name}` shadows the built-in `{name}`"), range)
                    .with_help("choose a different name (spec §5)"),
            );
        }
    }

    fn bind_as(&mut self, name: &str, value: Value, range: TextRange, lint: bool) -> EResult<()> {
        self.note_name(name, &value);
        let rebinds = self.scopes.last().expect("scope").get(name).is_some();
        if lint && !rebinds {
            self.shadow_lint(name, range);
        }
        let scope = self.scopes.last_mut().expect("scope");
        if let Some((_, prev)) = scope.names.iter().find(|(k, _)| k == name) {
            if prev.sketch.is_none() {
                return Err(Box::new(
                    Diagnostic::error(format!("`{name}` is already bound in this scope"), range)
                        .with_label("re-bound here")
                        .with_secondary(prev.range, "first bound here")
                        .with_help("bindings are immutable (spec §5); choose a new name"),
                ));
            }
            // a leaked sketch name is shadowed by a real binding
            scope.names.retain(|(k, _)| k != name);
        }
        scope.names.push((
            name.to_string(),
            Slot {
                value,
                range,
                sketch: None,
                ambiguous: Vec::new(),
            },
        ));
        Ok(())
    }

    /// Remember the first name a feature or sketch entity gets, so the GUI
    /// can print references the way a user would write them.
    fn note_name(&mut self, name: &str, value: &Value) {
        match value {
            Value::Feature(f) => {
                if let Some(m) = self
                    .bodies
                    .get_mut(f.body)
                    .and_then(|b| b.meta.get_mut(f.step))
                    && m.name.is_none()
                {
                    m.name = Some(name.to_string());
                }
            }
            Value::Entity(e) => {
                self.entity_names
                    .entry(e.id)
                    .or_insert_with(|| name.to_string());
            }
            Value::Requirement(i) => {
                self.reqs[*i].name.get_or_insert_with(|| name.to_string());
            }
            Value::Target(i) => {
                self.targets[*i]
                    .name
                    .get_or_insert_with(|| name.to_string());
            }
            _ => {}
        }
    }

    fn bind_leaked(&mut self, name: &str, value: Value, range: TextRange, sketch: &str) {
        self.note_name(name, &value);
        let scope = self.scopes.last_mut().expect("scope");
        if let Some((_, prev)) = scope.names.iter_mut().find(|(k, _)| k == name) {
            if let Some(other) = &prev.sketch
                && other != sketch
            {
                let o = other.clone();
                if prev.ambiguous.is_empty() {
                    prev.ambiguous.push(o);
                }
                prev.ambiguous.push(sketch.to_string());
            }
            // a real binding keeps precedence over a leaked entity name
            return;
        }
        scope.names.push((
            name.to_string(),
            Slot {
                value,
                range,
                sketch: Some(sketch.to_string()),
                ambiguous: Vec::new(),
            },
        ));
    }

    pub fn push_scope(&mut self, barrier: bool) {
        self.scopes.push(Scope {
            names: Vec::new(),
            barrier,
        });
    }

    pub fn pop_scope(&mut self) -> Scope {
        self.scopes.pop().expect("scope")
    }

    pub fn current_body(&self) -> Option<usize> {
        self.ctx.iter().rev().find_map(|c| match c {
            Ctx::Body(b) => Some(*b),
            _ => None,
        })
    }

    pub fn sketch_mut(&mut self) -> Option<&mut SketchBuilder> {
        match self.ctx.last_mut() {
            Some(Ctx::Sketch(s)) => Some(s),
            _ => None,
        }
    }

    pub fn sketch_frame(&self) -> Option<Frame> {
        match self.ctx.last() {
            Some(Ctx::Sketch(s)) => Some(s.frame),
            _ => None,
        }
    }

    // ----------------------------------------------------------- program --

    /// Runs the program and returns its errors (none: success).
    ///
    /// A failing top-level statement does not stop evaluation: later
    /// statements still run, and the names the failed one would have bound
    /// are *poisoned*, so their uses fail quietly instead of repeating the
    /// error. Inside a body, the first error ends the body.
    pub fn run(&mut self, file: &ast::SourceFile) -> Vec<Diagnostic> {
        // Bodies are checked once each, when they end (`check_body`).
        let check = self.k.set_check_rebuilds(false);
        let r = self.run_stmts(file);
        self.k.set_check_rebuilds(check);
        r
    }

    fn run_stmts(&mut self, file: &ast::SourceFile) -> Vec<Diagnostic> {
        let mut errors: Vec<Diagnostic> = Vec::new();
        let stmts: Vec<Stmt> = file.stmts().collect();
        // defs are hoisted (§5)
        for s in &stmts {
            if let Stmt::Def(d) = s {
                let Some(name) = d.name() else { continue };
                let n = name.text().to_string();
                if self.defs.contains_key(&n) {
                    errors.push(Diagnostic::error(
                        format!("`{n}` is defined twice"),
                        name.text_range(),
                    ));
                    continue;
                }
                self.defs.insert(n, d.clone());
            }
        }
        let mut ordinals = HashMap::new();
        for s in &stmts {
            self.ref_path = vec![stmt_key(s, &mut ordinals)];
            if let Err(e) = self.stmt(s) {
                self.recover(s);
                if !is_poison(&e) {
                    errors.push(*e);
                }
                if self.k.cancelled() {
                    // nothing after a cancellation is worth evaluating
                    break;
                }
            }
        }
        self.ref_path.clear();
        if let Err(e) = self.unused_overrides(file) {
            errors.push(*e);
        }
        self.drop_tool_body_warnings();
        // §16.2: links resolve after the whole file is evaluated
        self.flush_links(None, true);
        errors.append(&mut self.link_errors);
        if errors.is_empty() {
            self.intent = self.intent_report();
        }
        errors
    }

    /// After a top-level statement failed: back to the top-level state, and
    /// poison the names it would have bound (§14: one error per cause).
    fn recover(&mut self, s: &Stmt) {
        self.scopes.truncate(1);
        self.ctx.truncate(1);
        self.depth = 0;
        self.solve = None;
        let range = trim(s.syntax());
        for n in bound_names(s) {
            let top = &mut self.scopes[0];
            match top.get(&n).map(|slot| range.contains_range(slot.range)) {
                // bound by an earlier statement: that binding stands
                Some(false) => continue,
                // bound by the failed statement itself (a body's name)
                Some(true) => top.names.retain(|(k, _)| *k != n),
                None => {}
            }
            self.poisoned.insert(n);
        }
    }

    /// `-D` overrides that name no parameter.
    fn unused_overrides(&self, file: &ast::SourceFile) -> EResult<()> {
        for (name, _, used) in &self.overrides {
            if !used {
                let params: Vec<String> = file
                    .stmts()
                    .filter_map(|s| match s {
                        Stmt::Param(p) => p.name().map(|t| t.text().to_string()),
                        _ => None,
                    })
                    .collect();
                let mut d = Diagnostic::error(
                    format!("-D {name}: there is no parameter `{name}`"),
                    TextRange::empty(0.into()),
                );
                if let Some(s) = did_you_mean(name, params.iter().map(|s| s.as_str())) {
                    d = d.with_help(format!("did you mean `{s}`?"));
                } else if !params.is_empty() {
                    d = d.with_help(format!("parameters: {}", params.join(", ")));
                }
                return Err(Box::new(d));
            }
        }
        Ok(())
    }

    pub fn block(&mut self, b: &ast::Block) -> EResult<()> {
        for s in b.stmts() {
            self.stmt(&s)?;
        }
        Ok(())
    }

    pub fn stmt(&mut self, s: &Stmt) -> EResult<()> {
        let range = trim(s.syntax());
        if self.k.cancelled() {
            return err("cancelled", range);
        }
        if self.record_refs {
            self.report_progress(range.start().into());
        }
        match s {
            Stmt::Header(_) | Stmt::Def(_) => Ok(()),
            Stmt::Param(p) => self.param(p, range),
            Stmt::Binding(b) => {
                let Some(name) = b.name() else { return Ok(()) };
                let v = if let Some(c) = b.command() {
                    self.command(&c)?
                } else if let Some(e) = b.value() {
                    self.split_for(b.labels(), name.text())?;
                    match &e {
                        Expr::NameRef(n) if n.ident().is_some_and(|t| self.invocable(t.text())) => {
                            let t = n.ident().expect("ident");
                            self.invoke_bare(t.text(), erange(&e))?
                        }
                        _ => self.expr(&e)?,
                    }
                } else {
                    return Ok(());
                };
                self.bind(name.text(), v, name.text_range())
            }
            Stmt::Command(c) => {
                self.command(c)?;
                if let Some(h) = c.head()
                    && self.current_body().is_none()
                    && signature(h.text()).is_some_and(|s| s.kind == SignatureKind::Requirement)
                {
                    self.lint_loose_requirement(h.text(), range);
                }
                Ok(())
            }
            Stmt::Sketch(sk) => self.sketch_stmt(sk, range),
            Stmt::Body(b) => self.body_stmt(b, range),
            Stmt::For(f) => self.for_stmt(f),
            Stmt::If(i) => self.if_stmt(i),
            Stmt::Constrain(c) => {
                if self.sketch_mut().is_none() {
                    return err("`constrain` is only meaningful inside a sketch", range);
                }
                self.constrain(c, range)
            }
            Stmt::Assert(a) => {
                let Some(e) = a.expr() else { return Ok(()) };
                let v = self.expr(&e)?;
                let ok = self.to_bool(&v, erange(&e))?;
                if !ok {
                    let mut msg = format!("assertion failed: {}", self.text(erange(&e)));
                    for l in a.labels() {
                        if l.name().is_some_and(|n| n.text() == "message")
                            && let Some(m) = l.value()
                        {
                            let mv = self.expr(&m)?;
                            msg = format!("assertion failed: {}", mv.display());
                        }
                    }
                    return err(msg, erange(&e));
                }
                Ok(())
            }
            Stmt::Export(x) => self.export_stmt(x, range),
        }
    }

    fn param(&mut self, p: &ast::Param, range: TextRange) -> EResult<()> {
        let (Some(name), Some(e)) = (p.name(), p.value()) else {
            return Ok(());
        };
        if self.scopes.len() != 1 {
            return err("`param` is only allowed at top level", range);
        }
        let default = self.expr(&e)?;
        let mut v = default.clone();
        let n = name.text().to_string();
        let mut origin = String::new();
        if let Some(i) = self.overrides.iter().position(|(o, _, _)| *o == n) {
            self.overrides[i].2 = true;
            let text = self.overrides[i].1.clone();
            v = self.eval_override(&n, &text, &default, erange(&e))?;
            origin = format!(" (from -D {n}={text})");
        } else if let Some(Lit::Num {
            range,
            value,
            unit_mm,
            ..
        }) = Lit::of(&e)
        {
            let lit = Lit::Num {
                range,
                value,
                unit_mm,
                param: Some(n.clone()),
            };
            self.params.insert(n.clone(), (name.text_range(), lit));
        }
        // min/max/step/options (§5), checked for the default and for -D
        let mut labels: Vec<(String, Value, TextRange, TextRange)> = Vec::new();
        for l in self.split_for(p.labels(), &n)? {
            let (Some(ln), Some(le)) = (l.name(), l.value()) else {
                continue;
            };
            let known = ["min", "max", "step", "options"];
            if !known.contains(&ln.text()) {
                let mut d = Diagnostic::warning(
                    format!("unknown label `{}:` for `param`; it is ignored", ln.text()),
                    ln.text_range(),
                );
                d = match did_you_mean(ln.text(), known) {
                    Some(s) => d.with_help(format!("did you mean `{s}:`?")),
                    None => d.with_help("`param` takes `min:` `max:` `step:` `options:`"),
                };
                self.warn(d);
                continue;
            }
            let lv = self.expr(&le)?;
            labels.push((ln.text().to_string(), lv, erange(&le), trim(l.syntax())));
        }
        let outside = |why: String, at: TextRange, note: &str| {
            Box::new(
                Diagnostic::error(
                    format!("parameter `{n}` = {}{origin} {why}", v.display()),
                    erange(&e),
                )
                .with_secondary(at, note.to_string())
                .with_help(format!("the default and every -D {n}=… must satisfy it")),
            )
        };
        let min = labels.iter().find(|l| l.0 == "min").map(|l| l.1.clone());
        for (ln, lv, lr, at) in &labels {
            match (ln.as_str(), &v, lv) {
                ("min" | "max", Value::Num(a), Value::Num(b)) => {
                    let bad = Num::unify(*a, *b).map(|(_, x, y)| {
                        if ln == "min" {
                            x < y - 1e-12
                        } else {
                            x > y + 1e-12
                        }
                    });
                    if bad == Some(true) {
                        let why = format!("is outside its range ({ln}: {})", self.text(*lr));
                        return Err(outside(why, *at, "limit set here"));
                    }
                }
                ("step", Value::Num(a), Value::Num(s)) => {
                    let base = match &min {
                        Some(Value::Num(m)) => *m,
                        _ => Num { v: 0.0, dim: a.dim },
                    };
                    let (Some((_, x, b)), Some((_, _, st))) =
                        (Num::unify(*a, base), Num::unify(*a, *s))
                    else {
                        return err(
                            format!(
                                "unit error: `step:` of `{n}` is {}, the parameter is {}",
                                s.dim.name(),
                                a.dim.name()
                            ),
                            *lr,
                        );
                    };
                    if st <= 0.0 {
                        return err("`step:` must be positive", *lr);
                    }
                    let k = (x - b) / st;
                    if (k - k.round()).abs() > 1e-6 {
                        let from = if min.is_some() { "`min:`" } else { "0" };
                        let why = format!(
                            "is not a whole number of steps from {from} (step: {})",
                            self.text(*lr)
                        );
                        return Err(outside(why, *at, "step set here"));
                    }
                }
                ("options", _, Value::List(opts)) => {
                    let mut found = false;
                    for o in opts.iter() {
                        if self.values_equal(&v, o, *lr)? {
                            found = true;
                            break;
                        }
                    }
                    if !found {
                        let why = format!("is not one of its options ({})", self.text(*lr));
                        return Err(outside(why, *at, "options set here"));
                    }
                }
                ("options", _, o) => {
                    return err(
                        format!("`options:` takes a list, found {}", o.type_name()),
                        *lr,
                    );
                }
                ("step", _, _) => {
                    return err("`step:` applies to number, length or angle parameters", *lr);
                }
                _ => {}
            }
        }
        self.bind(&n, v, name.text_range())
    }

    /// [`Lit::of`] for a feature label, where a bare name of a top-level
    /// `param` with a literal default (not shadowed) stands for that
    /// default literal (§13: dragging such a face edits the param).
    fn label_lit(&self, e: &Expr) -> Option<Lit> {
        match e {
            Expr::NameRef(n) => {
                let t = n.ident()?;
                let (at, lit) = self.params.get(t.text())?;
                (self.lookup(t.text())?.range == *at).then(|| lit.clone())
            }
            Expr::Paren(p) => self.label_lit(&p.expr()?),
            Expr::Tuple(t) => Some(Lit::Tuple(
                t.elements().map(|e| self.label_lit(&e)).collect(),
            )),
            _ => Lit::of(e),
        }
    }

    fn eval_override(
        &mut self,
        name: &str,
        text: &str,
        default: &Value,
        def_range: TextRange,
    ) -> EResult<Value> {
        let wrapped = format!("__override = {text}\n");
        let parse = makeshift_syntax::parse(&wrapped);
        let bad = |msg: String| {
            Box::new(
                Diagnostic::error(format!("-D {name}={text}: {msg}"), def_range)
                    .with_label("parameter declared here"),
            )
        };
        if !parse.errors().is_empty() {
            // a bare word that is not an expression is taken as a string
            if matches!(default, Value::Str(_)) {
                return Ok(Value::Str(text.into()));
            }
            return Err(bad(format!(
                "not a valid value ({})",
                parse.errors()[0].message
            )));
        }
        let Some(Stmt::Binding(b)) = parse.tree().stmts().next() else {
            return Err(bad("not a valid value".into()));
        };
        let Some(e) = b.value() else {
            return Err(bad("not a valid value".into()));
        };
        // spans inside `e` point into `wrapped`, so evaluate against it
        let v = self
            .expr_in(&wrapped, &e)
            .map_err(|d| bad(d.message.clone()))?;
        // dimension check against the default
        match (default, &v) {
            (Value::Num(a), Value::Num(b)) if a.dim != b.dim => {
                if b.dim == Dim::NUMBER {
                    let Some((_, _, conv)) = Num::unify(*b, *a).map(|(d, x, _)| (d, x, x)) else {
                        return Err(bad(format!(
                            "expected {}, found {}",
                            a.dim.name(),
                            b.dim.name()
                        )));
                    };
                    return Ok(Value::Num(Num {
                        v: conv,
                        dim: a.dim,
                    }));
                }
                if a.dim != Dim::NUMBER {
                    return Err(bad(format!(
                        "expected {}, found {}",
                        a.dim.name(),
                        b.dim.name()
                    )));
                }
                Ok(v)
            }
            (Value::Str(_), Value::Str(_)) | (Value::Bool(_), Value::Bool(_)) => Ok(v),
            (Value::Str(_), _) => Ok(Value::Str(text.into())),
            (Value::Bool(_), _) => Err(bad("expected true or false".into())),
            _ => Ok(v),
        }
    }

    fn for_stmt(&mut self, f: &ast::For) -> EResult<()> {
        let (Some(var), Some(it), Some(block)) = (f.var(), f.iterable(), f.block()) else {
            return Ok(());
        };
        let items = match self.expr(&it)? {
            Value::List(l) => l.as_ref().clone(),
            other => {
                return err(
                    format!("`for` needs a list or range, found {}", other.type_name()),
                    erange(&it),
                );
            }
        };
        let mut collected: Vec<(String, TextRange, Vec<Value>)> = Vec::new();
        for (i, item) in items.into_iter().enumerate() {
            self.push_scope(false);
            self.bind(var.text(), item, var.text_range())?;
            let r = self.block(&block);
            let scope = self.pop_scope();
            r?;
            for (n, slot) in scope.names {
                if n == var.text() {
                    continue;
                }
                match collected.iter_mut().find(|(k, _, _)| *k == n) {
                    Some((_, _, vals)) => vals.push(slot.value),
                    None if i == 0 => collected.push((n, slot.range, vec![slot.value])),
                    None => {}
                }
            }
        }
        // names bound in a loop are lists outside it (§5)
        for (n, r, vals) in collected {
            self.bind_quiet(&n, Value::list(vals), r)?;
        }
        Ok(())
    }

    fn if_stmt(&mut self, i: &ast::If) -> EResult<()> {
        let mut branches: Vec<(Option<Expr>, Option<ast::Block>)> =
            vec![(i.condition(), i.block())];
        for e in i.else_clauses() {
            branches.push((e.condition(), e.block()));
        }
        let has_else = branches.last().is_some_and(|(c, _)| c.is_none()) && branches.len() > 1;
        // names bound (directly) in every branch are visible afterwards (§5)
        let bound_in = |b: &Option<ast::Block>| -> Vec<String> {
            b.as_ref()
                .map(|b| {
                    b.stmts()
                        .filter_map(|s| match s {
                            Stmt::Binding(b) => b.name().map(|t| t.text().to_string()),
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        let common: Vec<String> = if has_else {
            let sets: Vec<Vec<String>> = branches.iter().map(|(_, b)| bound_in(b)).collect();
            sets[0]
                .iter()
                .filter(|n| sets.iter().all(|s| s.contains(n)))
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        for (cond, block) in branches {
            let take = match &cond {
                None => true,
                Some(c) => {
                    let v = self.expr(c)?;
                    self.to_bool(&v, erange(c))?
                }
            };
            if take {
                let Some(block) = block else { return Ok(()) };
                self.push_scope(false);
                let r = self.block(&block);
                let scope = self.pop_scope();
                r?;
                for (n, slot) in scope.names {
                    if common.contains(&n) {
                        self.bind_quiet(&n, slot.value, slot.range)?;
                    }
                }
                return Ok(());
            }
        }
        Ok(())
    }

    fn sketch_stmt(&mut self, sk: &ast::Sketch, range: TextRange) -> EResult<()> {
        let mut frame = Frame::XY;
        let mut on_face = false;
        let what = match sk.name() {
            Some(t) => format!("sketch {}", t.text()),
            None => "sketch".to_string(),
        };
        for l in self.split_for(sk.labels(), &what)? {
            let (Some(n), Some(e)) = (l.name(), l.value()) else {
                continue;
            };
            if n.text() != "on" {
                let msg = format!("unknown label `{}:` for `sketch`", n.text());
                return Err(Box::new(
                    Diagnostic::error(msg, n.text_range()).with_help("`sketch` takes `on:`"),
                ));
            }
            let v = self.expr(&e)?;
            (frame, on_face) = self.plane_of(&v, erange(&e), "sketch on:")?;
        }
        let name = sk.name().map(|t| t.text().to_string());
        if let Some(b) = self.current_body() {
            let _ = b;
        }
        let constrained = sk
            .block()
            .is_some_and(|b| crate::solver::has_constraints(&b));
        let mut solution = None;
        let (scope, sb) = match sk.block() {
            Some(b) if crate::solver::has_constraints(&b) => {
                if self.solve.is_some() {
                    return err("a constrained sketch cannot be nested in another", range);
                }
                let (scope, sb, sol) = self.solve_sketch(&b, frame, on_face, range)?;
                solution = Some(sol);
                (scope, sb)
            }
            block => {
                self.ctx.push(Ctx::Sketch(SketchBuilder {
                    frame,
                    on_face,
                    items: Vec::new(),
                }));
                self.push_scope(false);
                let r = block.map(|b| self.block(&b)).unwrap_or(Ok(()));
                let scope = self.pop_scope();
                let Some(Ctx::Sketch(sb)) = self.ctx.pop() else {
                    unreachable!("sketch context")
                };
                r?;
                (scope, sb)
            }
        };
        let names: Vec<(String, Value)> = scope
            .names
            .iter()
            .map(|(n, s)| (n.clone(), s.value.clone()))
            .collect();
        let label = name
            .clone()
            .unwrap_or_else(|| format!("<sketch at line {}>", self.line_of(range)));
        for (n, slot) in scope.names {
            self.bind_leaked(&n, slot.value, slot.range, &label);
        }
        let sv = Rc::new(SketchVal {
            name: name.clone(),
            frame: sb.frame,
            on_face: sb.on_face,
            items: sb.items,
            names,
        });
        if self.record_refs {
            self.sketches.push(SketchRec {
                range,
                body: self.current_body(),
                sketch: sv.clone(),
                constrained,
                solution,
                constraints: sk
                    .block()
                    .map(|b| crate::locks::constraints(&b))
                    .unwrap_or_default(),
            });
        }
        let v = Value::Sketch(sv);
        if let Some(t) = sk.name() {
            self.bind(t.text(), v, t.text_range())?;
        }
        Ok(())
    }

    fn body_stmt(&mut self, b: &ast::Body, range: TextRange) -> EResult<()> {
        let Some(name) = b.name() else { return Ok(()) };
        if self.current_body().is_some() || self.scopes.len() != 1 {
            return err("`body` blocks are only allowed at top level", range);
        }
        let idx = self.bodies.len();
        self.bodies.push(BodyState {
            name: name.text().to_string(),
            range: name.text_range(),
            timeline: Timeline::new(),
            meta: Vec::new(),
            unchecked: Vec::new(),
            reqs: Vec::new(),
            req_names: Vec::new(),
            bears: Vec::new(),
        });
        self.bind(name.text(), Value::Body(idx), name.text_range())?;
        for l in self.split_for(b.labels(), &format!("body {}", name.text()))? {
            if let Some(n) = l.name() {
                return self.unknown_label(n.text(), "body", n.text_range());
            }
        }
        self.ctx.push(Ctx::Body(idx));
        self.push_scope(false);
        let r = match b.block() {
            Some(bl) => {
                let mut ordinals = HashMap::new();
                let depth = self.ref_path.len();
                let mut r = Ok(());
                for s in bl.stmts() {
                    self.ref_path.truncate(depth);
                    self.ref_path.push(stmt_key(&s, &mut ordinals));
                    r = self.stmt(&s);
                    if r.is_err() {
                        break;
                    }
                }
                self.ref_path.truncate(depth);
                r
            }
            None => Ok(()),
        };
        if r.is_ok() && self.probe.as_ref().is_some_and(|p| p.body == name.text()) {
            self.run_probe(idx);
        }
        self.end_body_links(idx);
        self.pop_scope();
        self.ctx.pop();
        // An invalid step is the likelier cause of a later error, so it wins.
        self.check_body(idx)?;
        r?;
        let body = &self.bodies[idx];
        match body.timeline.current() {
            None => self.warn(
                Diagnostic::warning(format!("body `{}` has no material", body.name), body.range)
                    .with_help(
                        "start the body with an additive feature such as `box` or `extrude`",
                    ),
            ),
            Some(s) => {
                let n = self.k.solid_count(s).unwrap_or(1);
                // parts printed in place that `bear` joints hold together
                // are meant (§16.9)
                if n > 1 && !self.bears_join_all(idx) {
                    let msg = format!("body `{}` consists of {n} disjoint solids", body.name);
                    let r = body.range;
                    let d = Diagnostic::warning(msg, r);
                    self.disjoint.push((idx, d.clone()));
                    self.warn(d);
                }
            }
        }
        Ok(())
    }

    /// §7 (2026-10-31): a body that is only an operand of `join`,
    /// `subtract` or `intersect`, and is never exported (an `export` names
    /// other bodies) or made, may be several disjoint solids without a
    /// warning.
    fn drop_tool_body_warnings(&mut self) {
        if self.exports.is_empty() {
            // without an `export`, every body with material is exported
            return;
        }
        let pending = std::mem::take(&mut self.disjoint);
        for (b, d) in pending {
            let exported = self.exports.iter().any(|e| e.bodies.contains(&b));
            let made = self.makes.iter().any(|m| m.body == b);
            if self.tool_bodies.contains(&b) && !exported && !made {
                self.warnings.borrow_mut().retain(|w| *w != d);
            }
        }
    }

    /// Validate the body's unchecked results (kernel ops that rebuild the
    /// body skip BRepCheck during evaluation, see [`Self::run`]). Checking
    /// costs time in proportion to the whole body, so only the newest result
    /// is checked; if it is invalid, the first invalid step is the error,
    /// which names the same feature that checking every step would have.
    pub(crate) fn check_body(&mut self, body: usize) -> EResult<()> {
        let unchecked = std::mem::take(&mut self.bodies[body].unchecked);
        let valid = |ev: &Self, s: ShapeId| ev.k.is_valid(s).unwrap_or(false);
        let n = unchecked.len();
        match unchecked.last() {
            None => return Ok(()),
            Some(&(s, _)) if valid(self, s) => return Ok(()),
            Some(_) => {}
        }
        // the newest is invalid: report the first one that is
        for (i, (s, d)) in unchecked.into_iter().enumerate() {
            if i + 1 == n || !valid(self, s) {
                if let Some(op) = self.round_ops.get(&s).cloned() {
                    self.diagnose_round(&op, &d);
                }
                return Err(d);
            }
        }
        Ok(())
    }

    /// The recorded reference expressions, mapped to their bodies' final
    /// shapes and merged per (range, body).
    pub fn final_refs(&self) -> Vec<crate::RefUse> {
        use std::collections::{BTreeMap, BTreeSet};
        type Sets = (BTreeSet<u32>, BTreeSet<u32>);
        let mut acc: BTreeMap<(u32, u32, usize), Sets> = BTreeMap::new();
        for (range, v) in &self.refs {
            let (body, faces, edges) = match v {
                Value::Faces(fs) => match self.faces_now(fs, *range) {
                    Ok(f) => (f.body, f.faces, vec![]),
                    Err(_) => continue,
                },
                Value::Edges(es) => match self.edges_now(es, *range) {
                    Ok(e) => (e.body, vec![], e.edges),
                    Err(_) => continue,
                },
                _ => continue,
            };
            let e = acc
                .entry((range.start().into(), range.end().into(), body))
                .or_default();
            e.0.extend(faces);
            e.1.extend(edges);
        }
        acc.into_iter()
            .map(|((a, b, body), (faces, edges))| crate::RefUse {
                range: TextRange::new(a.into(), b.into()),
                body,
                faces: faces.into_iter().collect(),
                edges: edges.into_iter().collect(),
            })
            .collect()
    }

    /// Evaluates the probe's expressions in body `idx`'s final scope. Each
    /// one succeeds or fails on its own; their warnings are dropped.
    fn run_probe(&mut self, idx: usize) {
        let Some(probe) = self.probe.take() else {
            return;
        };
        let warned = self.warnings.borrow().len();
        self.push_scope(false);
        for (step, name) in &probe.bindings {
            let Some(m) = self.bodies[idx].meta.get(*step) else {
                continue;
            };
            let v = Value::Feature(Rc::new(crate::value::FeatureRef {
                body: idx,
                step: *step,
                op: m.op,
                name: name.clone(),
            }));
            self.scopes.last_mut().expect("scope").names.push((
                name.clone(),
                Slot {
                    value: v,
                    range: TextRange::empty(0.into()),
                    sketch: None,
                    ambiguous: Vec::new(),
                },
            ));
        }
        for text in &probe.exprs {
            let r = self.probe_expr(idx, text);
            self.probe_results.push(r);
        }
        self.pop_scope();
        self.warnings.borrow_mut().truncate(warned);
    }

    fn probe_expr(&mut self, idx: usize, text: &str) -> ProbeResult {
        let wrapped = format!("__probe = {text}\n");
        let parse = makeshift_syntax::parse(&wrapped);
        let e = match parse.tree().stmts().next() {
            Some(Stmt::Binding(b)) if parse.errors().is_empty() => b.value(),
            _ => None,
        };
        let Some(e) = e else {
            return Err(format!("`{text}` is not an expression"));
        };
        let at = TextRange::empty(0.into());
        let other_body = || Err("the reference belongs to another body".to_string());
        match self.expr_in(&wrapped, &e).map_err(|d| d.message)? {
            Value::Faces(fs) => {
                let fs = self.faces_now(&fs, at).map_err(|d| d.message)?;
                if fs.body != idx {
                    return other_body();
                }
                Ok(ProbeValue::Faces(fs.faces))
            }
            Value::Edges(es) => {
                let es = self.edges_now(&es, at).map_err(|d| d.message)?;
                if es.body != idx {
                    return other_body();
                }
                Ok(ProbeValue::Edges(es.edges))
            }
            v => Ok(ProbeValue::Other(v.type_name())),
        }
    }

    fn export_stmt(&mut self, x: &ast::Export, range: TextRange) -> EResult<()> {
        let Some(e) = x.expr() else { return Ok(()) };
        if self.scopes.len() != 1 {
            return err("`export` is only allowed at top level", range);
        }
        let v = self.expr(&e)?;
        let items = match &v {
            Value::List(l) => l.as_ref().clone(),
            other => vec![other.clone()],
        };
        let mut bodies = Vec::new();
        for it in items {
            match it {
                Value::Body(b) => bodies.push(b),
                other => {
                    return err(
                        format!("`export` takes bodies, found {}", other.type_name()),
                        erange(&e),
                    );
                }
            }
        }
        let mut req = ExportReq {
            bodies,
            file: None,
            rotate: [0.0; 3],
            move_by: [0.0; 3],
            on_bed: true,
            range,
        };
        for l in self.split_for(x.labels(), "export")? {
            let (Some(n), Some(le)) = (l.name(), l.value()) else {
                continue;
            };
            let lv = self.expr(&le)?;
            let r = erange(&le);
            match n.text() {
                "file" => match lv {
                    Value::Str(s) => req.file = Some(s.to_string()),
                    o => {
                        return err(
                            format!("expected a file name string, found {}", o.type_name()),
                            r,
                        );
                    }
                },
                "rotate" => {
                    let t = self.tuple_n(&lv, 3, r, "rotate:")?;
                    let mut a = [0.0; 3];
                    for i in 0..3 {
                        a[i] = self.to_angle(&t[i], r)?;
                    }
                    req.rotate = a;
                }
                "move" => req.move_by = self.to_vec3(&lv, r)?,
                "on_bed" => req.on_bed = self.to_bool(&lv, r)?,
                other => {
                    return self.unknown_label(other, "export", n.text_range());
                }
            }
        }
        self.exports.push(req);
        Ok(())
    }

    pub fn unknown_label<T>(&self, label: &str, cmd: &str, range: TextRange) -> EResult<T> {
        let labels = signature(cmd).map(|s| s.labels).unwrap_or(&[]);
        let mut d = Diagnostic::error(format!("unknown label `{label}:` for `{cmd}`"), range);
        if let Some(s) = did_you_mean(label, labels.iter().copied()) {
            d = d.with_help(format!("did you mean `{s}:`?"));
        } else if !labels.is_empty() {
            d = d.with_help(format!(
                "`{cmd}` takes {}",
                labels
                    .iter()
                    .map(|l| format!("`{l}:`"))
                    .collect::<Vec<_>>()
                    .join(" ")
            ));
        }
        Err(Box::new(d))
    }

    // ---------------------------------------------------------- commands --

    fn invocable(&self, name: &str) -> bool {
        self.lookup(name).is_none()
            && (self.defs.get(name).is_some_and(|d| !d.is_function())
                || signature(name).is_some_and(|s| {
                    matches!(
                        s.kind,
                        SignatureKind::Entity
                            | SignatureKind::Feature
                            | SignatureKind::Requirement
                            | SignatureKind::Process
                    )
                }))
    }

    fn invoke_bare(&mut self, name: &str, range: TextRange) -> EResult<Value> {
        let args = Args {
            head: name.to_string(),
            head_range: range,
            range,
            subject: None,
            subject_expr: None,
            labels: Vec::new(),
        };
        self.dispatch(args, None)
    }

    pub fn command(&mut self, c: &ast::Command) -> EResult<Value> {
        let Some(head) = c.head() else {
            return Ok(Value::None);
        };
        let range = trim(c.syntax());
        let name = head.text().to_string();
        // macro calls take their labels unevaluated-by-signature
        let subject_expr = c.subject();
        let subject = match &subject_expr {
            Some(e) => Some((self.word_expr(&name, None, e)?, erange(e))),
            None => None,
        };
        // `for:` links (§16.2) are not arguments: they resolve later
        let what = c
            .syntax()
            .parent()
            .and_then(ast::Binding::cast)
            .and_then(|b| b.name())
            .map(|t| t.text().to_string())
            .unwrap_or_else(|| name.clone());
        let mut labels = Vec::new();
        for l in self.split_for(c.labels(), &what)? {
            let (Some(n), Some(e)) = (l.name(), l.value()) else {
                continue;
            };
            let v = self.word_expr(&name, Some(n.text()), &e)?;
            labels.push(LabelArg {
                name: n.text().to_string(),
                value: v,
                range: erange(&e),
                name_range: n.text_range(),
                lit: self.label_lit(&e),
                expr: e,
            });
        }
        let args = Args {
            head: name,
            head_range: head.text_range(),
            range,
            subject,
            subject_expr,
            labels,
        };
        self.dispatch(args, c.block())
    }

    fn dispatch(&mut self, args: Args, block: Option<ast::Block>) -> EResult<Value> {
        let name = args.head.clone();
        if let Some(d) = self.defs.get(&name).cloned() {
            if d.is_function() {
                return err(
                    format!("`{name}` is a function; call it in an expression: `{name}(...)`"),
                    args.head_range,
                );
            }
            if block.is_some() {
                return err("a macro call cannot take a block", args.range);
            }
            return self.call_macro(&d, args);
        }
        if let Some(b) = block {
            return err(format!("`{name}` does not take a block"), trim(b.syntax()));
        }
        let sig = signature(&name);
        match name.as_str() {
            "require" => return self.require(args),
            "bear" => {
                self.check_labels(&args)?;
                return self.bear(args);
            }
            "make" => return self.make(args),
            "reference" => return self.reference(args),
            _ => {}
        }
        match sig.map(|s| s.kind) {
            Some(SignatureKind::Requirement) => {
                self.check_labels(&args)?;
                self.requirement(args)
            }
            Some(SignatureKind::Process) => {
                self.check_labels(&args)?;
                self.target(args)
            }
            Some(SignatureKind::Entity) => {
                if self.sketch_mut().is_none() {
                    return Err(Box::new(Diagnostic::error(
                        format!("`{name}` is a sketch entity; it must be inside a `sketch` block"),
                        args.head_range,
                    )));
                }
                self.check_labels(&args)?;
                let range = args.range;
                let v = self.entity(args)?;
                let ents = match &v {
                    Value::Entity(e) => vec![e.id],
                    Value::List(l) => l
                        .iter()
                        .filter_map(|x| match x {
                            Value::Entity(e) => Some(e.id),
                            _ => None,
                        })
                        .collect(),
                    _ => Vec::new(),
                };
                for id in ents {
                    self.entity_stmts.insert(id, range);
                }
                Ok(v)
            }
            Some(SignatureKind::Feature) => {
                if self.current_body().is_none() || self.sketch_mut().is_some() {
                    return Err(Box::new(Diagnostic::error(
                        format!("`{name}` is a body feature; it must be inside a `body` block"),
                        args.head_range,
                    )));
                }
                self.check_labels(&args)?;
                self.feature(args)
            }
            _ => {
                let mut cands: Vec<&str> = makeshift_syntax::signatures::SIGNATURES
                    .iter()
                    .filter(|s| matches!(s.kind, SignatureKind::Entity | SignatureKind::Feature))
                    .map(|s| s.name)
                    .collect();
                let defs: Vec<String> = self.defs.keys().cloned().collect();
                cands.extend(defs.iter().map(|s| s.as_str()));
                let mut d = Diagnostic::error(format!("unknown command `{name}`"), args.head_range);
                if let Some(s) = did_you_mean(&name, cands) {
                    d = d.with_help(format!("did you mean `{s}`?"));
                }
                Err(Box::new(d))
            }
        }
    }

    fn check_labels(&self, args: &Args) -> EResult<()> {
        let sig = signature(&args.head).expect("signature");
        for l in &args.labels {
            if !sig.labels.contains(&l.name.as_str()) {
                return self.unknown_label(&l.name, &args.head, l.name_range);
            }
        }
        Ok(())
    }

    fn call_macro(&mut self, d: &ast::Def, args: Args) -> EResult<Value> {
        let name = args.head.clone();
        if self.depth > 32 {
            return err(
                format!("macro `{name}` nests too deeply (macros cannot recurse)"),
                args.range,
            );
        }
        if let Some((_, r)) = &args.subject {
            return err(format!("macro `{name}` takes labelled arguments only"), *r);
        }
        let params: Vec<ast::Label> = d.params().collect();
        let mut bound: Vec<(String, Value, TextRange)> = Vec::new();
        for l in &args.labels {
            if !params
                .iter()
                .any(|p| p.name().is_some_and(|n| n.text() == l.name))
            {
                let names: Vec<String> = params
                    .iter()
                    .filter_map(|p| p.name().map(|n| n.text().to_string()))
                    .collect();
                let mut dg = Diagnostic::error(
                    format!("unknown label `{}:` for `{name}`", l.name),
                    l.name_range,
                );
                if let Some(s) = did_you_mean(&l.name, names.iter().map(|s| s.as_str())) {
                    dg = dg.with_help(format!("did you mean `{s}:`?"));
                }
                return Err(Box::new(dg));
            }
        }
        // defaults are evaluated in the file scope
        let saved = std::mem::take(&mut self.scopes);
        let mut top = Vec::new();
        let mut scopes = saved;
        top.push(std::mem::take(&mut scopes[0]));
        self.scopes = top;
        let mut result = Ok(());
        for p in &params {
            let (Some(pn), Some(pe)) = (p.name(), p.value()) else {
                continue;
            };
            let pname = pn.text().to_string();
            if let Some(l) = args.labels.iter().find(|l| l.name == pname) {
                bound.push((pname, l.value.clone(), pn.text_range()));
                continue;
            }
            let is_type = matches!(&pe, Expr::NameRef(n) if n.ident().is_some_and(|t| is_type_name(t.text())));
            if is_type {
                result = err(
                    format!("`{name}` needs `{pname}:` ({})", self.text(erange(&pe))),
                    args.range,
                );
                break;
            }
            match self.expr(&pe) {
                Ok(v) => bound.push((pname, v, pn.text_range())),
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        scopes[0] = self.scopes.pop().expect("top");
        self.scopes = scopes;
        result?;
        self.push_scope(true);
        for (n, v, r) in bound {
            self.bind_quiet(&n, v, r)?;
        }
        self.depth += 1;
        let r = d.block().map(|b| self.block(&b)).unwrap_or(Ok(()));
        self.depth -= 1;
        let scope = self.pop_scope();
        r.map_err(|mut e| {
            if e.secondary.is_empty() {
                e.secondary
                    .push((args.range, format!("in this call of `{name}`")));
            }
            e
        })?;
        Ok(Value::Namespace(Rc::new(crate::value::Namespace {
            def: name,
            names: scope.names.into_iter().map(|(n, s)| (n, s.value)).collect(),
        })))
    }

    pub fn call_function(
        &mut self,
        d: &ast::Def,
        args: Vec<(Option<String>, Value, TextRange)>,
        range: TextRange,
    ) -> EResult<Value> {
        let name = d.name().map(|t| t.text().to_string()).unwrap_or_default();
        if self.depth > 64 {
            return err(
                format!("function `{name}` recursed too deeply (limit 64)"),
                range,
            );
        }
        let params: Vec<ast::Label> = d.params().collect();
        let pnames: Vec<String> = params
            .iter()
            .filter_map(|p| p.name().map(|n| n.text().to_string()))
            .collect();
        let mut vals: Vec<Option<Value>> = vec![None; pnames.len()];
        let mut pos = 0;
        for (label, v, r) in args {
            match label {
                Some(l) => {
                    let Some(i) = pnames.iter().position(|p| *p == l) else {
                        return err(format!("unknown argument `{l}:` for `{name}`"), r);
                    };
                    vals[i] = Some(v);
                }
                None => {
                    if pos >= pnames.len() {
                        return err(format!("too many arguments for `{name}`"), r);
                    }
                    vals[pos] = Some(v);
                    pos += 1;
                }
            }
        }
        let mut bound = Vec::new();
        for (i, p) in params.iter().enumerate() {
            let Some(pe) = p.value() else { continue };
            match vals[i].take() {
                Some(v) => bound.push((pnames[i].clone(), v)),
                None => {
                    let is_type = matches!(&pe, Expr::NameRef(n) if n.ident().is_some_and(|t| is_type_name(t.text())));
                    if is_type {
                        return err(format!("`{name}` needs `{}:`", pnames[i]), range);
                    }
                    bound.push((pnames[i].clone(), self.expr(&pe)?));
                }
            }
        }
        self.push_scope(true);
        for (n, v) in bound {
            self.bind_quiet(&n, v, range)?;
        }
        self.depth += 1;
        let r = d.expr().map(|e| self.expr(&e)).unwrap_or(Ok(Value::None));
        self.depth -= 1;
        self.pop_scope();
        r
    }

    // -------------------------------------------------------- expressions --

    pub fn expr(&mut self, e: &Expr) -> EResult<Value> {
        let v = self.expr_value(e)?;
        if self.record_refs && matches!(v, Value::Faces(_) | Value::Edges(_)) {
            self.count_ref(erange(e), &v);
            self.refs.push((erange(e), v.clone()));
        }
        Ok(v)
    }

    /// Records how many faces or edges a reference resolved to where it
    /// is used (§8.1), under a key that survives edits elsewhere: the
    /// enclosing statements' keys, the reference text, and its occurrence.
    fn count_ref(&mut self, range: TextRange, v: &Value) {
        let (kind, count) = match v {
            Value::Faces(f) => (crate::RefKind::Faces, f.faces.len()),
            Value::Edges(e) => (crate::RefKind::Edges, e.edges.len()),
            _ => return,
        };
        let base = format!("{} | {}", self.ref_path.join(" / "), self.text(range));
        let seen = self.ref_seen.entry(base.clone()).or_insert(0);
        let key = format!("{base} | #{seen}");
        *seen += 1;
        self.ref_counts
            .entry(key)
            .or_insert(crate::RefCount { kind, count, range });
    }

    fn expr_value(&mut self, e: &Expr) -> EResult<Value> {
        let range = erange(e);
        match e {
            Expr::Literal(l) => self.literal(l, range),
            Expr::NameRef(n) => {
                let Some(t) = n.ident() else {
                    return Ok(Value::None);
                };
                self.name(t.text(), range)
            }
            Expr::Paren(p) => match p.expr() {
                Some(e) => self.expr(&e),
                None => Ok(Value::None),
            },
            Expr::Tuple(t) => {
                let mut v = Vec::new();
                for el in t.elements() {
                    v.push(self.expr(&el)?);
                }
                Ok(Value::Tuple(Rc::new(v)))
            }
            Expr::List(t) => {
                let mut v = Vec::new();
                for el in t.elements() {
                    v.push(self.expr(&el)?);
                }
                Ok(Value::list(v))
            }
            Expr::Bin(b) => self.binary(b, range),
            Expr::Prefix(p) => {
                let (Some(op), Some(x)) = (p.op(), p.operand()) else {
                    return Ok(Value::None);
                };
                let v = self.expr(&x)?;
                match op.kind() {
                    SyntaxKind::MINUS => self.negate(v, range),
                    SyntaxKind::PLUS => Ok(v),
                    // solver hints are plain values without a solver (§6.5)
                    SyntaxKind::TILDE => self.hint(v, range, &x),
                    SyntaxKind::NOT_KW => Ok(Value::Bool(!self.to_bool(&v, erange(&x))?)),
                    _ => err("unknown operator", range),
                }
            }
            Expr::If(i) => {
                let (Some(c), Some(t), Some(f)) = (i.condition(), i.then_branch(), i.else_branch())
                else {
                    return Ok(Value::None);
                };
                let cv = self.expr(&c)?;
                if self.to_bool(&cv, erange(&c))? {
                    self.expr(&t)
                } else {
                    self.expr(&f)
                }
            }
            Expr::Call(c) => self.call(c, range),
            Expr::Member(m) => {
                let (Some(recv), Some(name)) = (m.receiver(), m.name()) else {
                    return Ok(Value::None);
                };
                // qualified sketch access never hits the ambiguity rule
                let rv = self.expr(&recv)?;
                self.member(rv, name.text(), erange(&recv), name.text_range(), range)
            }
            Expr::Index(ix) => {
                let (Some(b), Some(i)) = (ix.base(), ix.index()) else {
                    return Ok(Value::None);
                };
                let bv = self.expr(&b)?;
                let iv = self.expr(&i)?;
                let n = self.to_number(&iv, erange(&i))?;
                let idx = n as i64;
                if (idx as f64 - n).abs() > 1e-9 {
                    return err("index must be a whole number", erange(&i));
                }
                self.index(bv, idx, range, erange(&i))
            }
        }
    }

    fn literal(&mut self, l: &ast::Literal, range: TextRange) -> EResult<Value> {
        let Some(t) = l.token() else {
            return Ok(Value::None);
        };
        Ok(match t.kind() {
            SyntaxKind::NUMBER => match parse_number(t.text()) {
                Some(n) => Value::Num(n),
                None => return err(format!("invalid number `{}`", t.text()), range),
            },
            SyntaxKind::STRING => Value::Str(self.string(t.text(), t.text_range())?.into()),
            SyntaxKind::TRUE_KW => Value::Bool(true),
            SyntaxKind::FALSE_KW => Value::Bool(false),
            SyntaxKind::NONE_KW => Value::None,
            SyntaxKind::THROUGH_KW => Value::Through,
            _ => return err("unknown literal", range),
        })
    }

    /// Unescapes a string literal and evaluates `{expr}` interpolations.
    fn string(&mut self, text: &str, range: TextRange) -> EResult<String> {
        let inner = &text[1..text.len().saturating_sub(1).max(1)];
        let mut out = String::new();
        let mut chars = inner.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            match c {
                '\\' => match chars.next() {
                    Some((_, 'n')) => out.push('\n'),
                    Some((_, 't')) => out.push('\t'),
                    Some((_, '"')) => out.push('"'),
                    Some((_, '\\')) => out.push('\\'),
                    Some((_, 'u')) => {
                        let rest = &inner[i + 2..];
                        if let Some(end) = rest.find('}') {
                            let hex = &rest[1..end];
                            if let Some(ch) =
                                u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
                            {
                                out.push(ch);
                            }
                            for _ in 0..end + 1 {
                                chars.next();
                            }
                        }
                    }
                    Some((_, o)) => out.push(o),
                    None => {}
                },
                '{' if chars.peek().map(|(_, c)| *c) == Some('{') => {
                    chars.next();
                    out.push('{');
                }
                '}' if chars.peek().map(|(_, c)| *c) == Some('}') => {
                    chars.next();
                    out.push('}');
                }
                '{' => {
                    let start = i + 1;
                    let mut depth = 1;
                    let mut end = start;
                    for (j, c) in chars.by_ref() {
                        match c {
                            '{' => depth += 1,
                            '}' => {
                                depth -= 1;
                                if depth == 0 {
                                    end = j;
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    let src = &inner[start..end];
                    let v = self.interpolate(src, range)?;
                    out.push_str(&v.display());
                }
                c => out.push(c),
            }
        }
        Ok(out)
    }

    fn interpolate(&mut self, src: &str, range: TextRange) -> EResult<Value> {
        let wrapped = format!("__interp = {src}\n");
        let parse = makeshift_syntax::parse(&wrapped);
        let e = match parse.tree().stmts().next() {
            Some(Stmt::Binding(b)) if parse.errors().is_empty() => b.value(),
            _ => None,
        };
        let Some(e) = e else {
            return err(format!("invalid interpolation `{{{src}}}`"), range);
        };
        self.expr_in(&wrapped, &e)
            .map_err(|d| Box::new(Diagnostic::error(d.message, range)))
    }

    /// Evaluates `e`, whose spans point into `text` rather than the program.
    pub(crate) fn expr_in(&mut self, text: &str, e: &Expr) -> EResult<Value> {
        let saved_src = std::mem::replace(&mut self.src, Rc::from(text));
        let saved_lines = std::mem::replace(&mut self.lines, LineIndex::new(text));
        let saved_rec = std::mem::replace(&mut self.record_refs, false);
        let r = self.expr(e);
        self.src = saved_src;
        self.lines = saved_lines;
        self.record_refs = saved_rec;
        r
    }

    pub fn name(&mut self, n: &str, range: TextRange) -> EResult<Value> {
        if let Some(slot) = self.lookup(n) {
            if !slot.ambiguous.is_empty() {
                let list = slot
                    .ambiguous
                    .iter()
                    .map(|s| format!("`{s}`"))
                    .collect::<Vec<_>>()
                    .join(" and ");
                return Err(Box::new(
                    Diagnostic::error(
                        format!("ambiguous: `{n}` is bound by sketches {list}"),
                        range,
                    )
                    .with_help(format!("qualify it: `{}.{n}`", slot.ambiguous[0])),
                ));
            }
            return Ok(slot.value.clone());
        }
        if let Some(v) = builtin_value(n) {
            return Ok(v);
        }
        if signature(n).is_some_and(|s| {
            matches!(
                s.kind,
                SignatureKind::Entity | SignatureKind::Feature | SignatureKind::Process
            )
        }) {
            return Ok(Value::Symbol(n.into()));
        }
        if self.poisoned.contains(n) {
            return err(
                format!("{POISON}`{n}` is unavailable: the statement that binds it failed"),
                range,
            );
        }
        if FUNCTIONS.contains(&n) || self.defs.get(n).is_some_and(|d| d.is_function()) {
            return err(format!("`{n}` is a function; call it: `{n}(...)`"), range);
        }
        let mut cands: Vec<String> = Vec::new();
        for s in &self.scopes {
            cands.extend(s.names.iter().map(|(k, _)| k.clone()));
        }
        cands.extend(self.defs.keys().cloned());
        let mut d = Diagnostic::error(format!("undefined name `{n}`"), range);
        if let Some(s) = did_you_mean(n, cands.iter().map(|s| s.as_str())) {
            d = d.with_help(format!("did you mean `{s}`?"));
        }
        Err(Box::new(d))
    }

    fn negate(&mut self, v: Value, range: TextRange) -> EResult<Value> {
        Ok(match v {
            Value::Num(n) => Value::Num(Num {
                v: -n.v,
                dim: n.dim,
            }),
            Value::Dir(d) => Value::Dir(d.map(|c| -c)),
            Value::Tuple(t) => {
                let mut out = Vec::new();
                for x in t.iter() {
                    out.push(self.negate(x.clone(), range)?);
                }
                Value::Tuple(Rc::new(out))
            }
            o => return err(format!("cannot negate {}", o.type_name()), range),
        })
    }

    fn binary(&mut self, b: &ast::BinExpr, range: TextRange) -> EResult<Value> {
        let (Some(l), Some(r), Some(op)) = (b.lhs(), b.rhs(), b.op()) else {
            return Ok(Value::None);
        };
        let kind = op.kind();
        if matches!(kind, SyntaxKind::AND_KW | SyntaxKind::OR_KW) {
            let lv = self.expr(&l)?;
            let lb = self.to_bool(&lv, erange(&l))?;
            if (kind == SyntaxKind::AND_KW && !lb) || (kind == SyntaxKind::OR_KW && lb) {
                return Ok(Value::Bool(lb));
            }
            let rv = self.expr(&r)?;
            return Ok(Value::Bool(self.to_bool(&rv, erange(&r))?));
        }
        let lv = self.expr(&l)?;
        let rv = self.expr(&r)?;
        self.binop(kind, lv, rv, range, op.text_range())
    }

    pub fn binop(
        &mut self,
        kind: SyntaxKind,
        lv: Value,
        rv: Value,
        range: TextRange,
        op_range: TextRange,
    ) -> EResult<Value> {
        use SyntaxKind::*;
        let mismatch = |lv: &Value, rv: &Value, what: &str| -> Box<Diagnostic> {
            Box::new(
                Diagnostic::error(
                    format!("cannot {what} {} and {}", lv.type_name(), rv.type_name()),
                    range,
                )
                .with_secondary(op_range, "this operator"),
            )
        };
        match (kind, &lv, &rv) {
            (PLUS | MINUS, Value::Num(a), Value::Num(b)) => {
                let Some((dim, x, y)) = Num::unify(*a, *b) else {
                    return Err(Box::new(
                        Diagnostic::error(
                            format!(
                                "unit error: cannot {} {} and {}",
                                if kind == PLUS { "add" } else { "subtract" },
                                a.dim.name(),
                                b.dim.name()
                            ),
                            range,
                        )
                        .with_secondary(op_range, "this operator"),
                    ));
                };
                Ok(Value::Num(Num {
                    v: if kind == PLUS { x + y } else { x - y },
                    dim,
                }))
            }
            (STAR, Value::Num(a), Value::Num(b)) => Ok(Value::Num(Num {
                v: a.v * b.v,
                dim: a.dim.mul(b.dim),
            })),
            (SLASH | PERCENT, Value::Num(a), Value::Num(b)) => {
                if b.v == 0.0 {
                    return err("division by zero", range);
                }
                if kind == PERCENT {
                    let Some((dim, x, y)) = Num::unify(*a, *b) else {
                        return Err(mismatch(&lv, &rv, "take the remainder of"));
                    };
                    return Ok(Value::Num(Num {
                        v: x.rem_euclid(y),
                        dim,
                    }));
                }
                // a bare number divided by a length is suspicious but allowed
                Ok(Value::Num(Num {
                    v: a.v / b.v,
                    dim: a.dim.div(b.dim),
                }))
            }
            (CARET, Value::Num(a), Value::Num(b)) => {
                if b.dim != Dim::NUMBER {
                    return err("the exponent must be a plain number", range);
                }
                let p = b.v;
                if a.dim != Dim::NUMBER && (p - p.round()).abs() > 1e-12 {
                    return err(
                        "a length or angle can only be raised to a whole power",
                        range,
                    );
                }
                Ok(Value::Num(Num {
                    v: a.v.powf(p),
                    dim: a.dim.pow(p.round() as i8),
                }))
            }
            (EQ2 | NEQ | LT | LE | GT | GE, Value::Num(a), Value::Num(b)) => {
                let Some((_, x, y)) = Num::unify(*a, *b) else {
                    return Err(Box::new(Diagnostic::error(
                        format!(
                            "unit error: cannot compare {} and {}",
                            a.dim.name(),
                            b.dim.name()
                        ),
                        range,
                    )));
                };
                Ok(Value::Bool(match kind {
                    EQ2 => x == y,
                    NEQ => x != y,
                    LT => x < y,
                    LE => x <= y,
                    GT => x > y,
                    _ => x >= y,
                }))
            }
            (EQ2 | NEQ, _, _) => {
                let eq = self.values_equal(&lv, &rv, range)?;
                Ok(Value::Bool(if kind == EQ2 { eq } else { !eq }))
            }
            (DOT2 | DOT2EQ, Value::Num(a), Value::Num(b)) => {
                if a.dim != Dim::NUMBER || b.dim != Dim::NUMBER {
                    return err("ranges are over plain numbers", range);
                }
                let (s, e) = (a.v, b.v);
                if s.fract() != 0.0 || e.fract() != 0.0 {
                    return err("range bounds must be whole numbers", range);
                }
                let (s, mut e) = (s as i64, e as i64);
                if kind == DOT2EQ {
                    e += 1;
                }
                Ok(Value::list(
                    (s..e.max(s)).map(|i| Value::num(i as f64)).collect(),
                ))
            }
            (PLUS, Value::Str(a), Value::Str(b)) => Ok(Value::Str(format!("{a}{b}").into())),
            (PLUS | MINUS, Value::Tuple(a), Value::Tuple(b)) if a.len() == b.len() => {
                let mut out = Vec::new();
                for (x, y) in a.iter().zip(b.iter()) {
                    out.push(self.binop(kind, x.clone(), y.clone(), range, op_range)?);
                }
                Ok(Value::Tuple(Rc::new(out)))
            }
            (STAR | SLASH, Value::Tuple(a), Value::Num(_)) => {
                let mut out = Vec::new();
                for x in a.iter() {
                    out.push(self.binop(kind, x.clone(), rv.clone(), range, op_range)?);
                }
                Ok(Value::Tuple(Rc::new(out)))
            }
            (STAR, Value::Num(_), Value::Tuple(b)) => {
                let mut out = Vec::new();
                for y in b.iter() {
                    out.push(self.binop(kind, lv.clone(), y.clone(), range, op_range)?);
                }
                Ok(Value::Tuple(Rc::new(out)))
            }
            (PLUS, Value::Faces(a), Value::Faces(b)) => {
                let (a2, b2) = (self.faces_now(a, range)?, self.faces_now(b, range)?);
                if a2.body != b2.body {
                    return err("cannot combine faces of different bodies", range);
                }
                let mut f = a2.faces.clone();
                f.extend(b2.faces.iter().copied());
                f.sort_unstable();
                f.dedup();
                Ok(Value::Faces(Rc::new(crate::value::FaceSet {
                    faces: f,
                    desc: self.text(range).to_string(),
                    ..a2
                })))
            }
            (PLUS, Value::Edges(a), Value::Edges(b)) => {
                let (a2, b2) = (self.edges_now(a, range)?, self.edges_now(b, range)?);
                if a2.body != b2.body {
                    return err("cannot combine edges of different bodies", range);
                }
                let mut f = a2.edges.clone();
                f.extend(b2.edges.iter().copied());
                f.sort_unstable();
                f.dedup();
                Ok(Value::Edges(Rc::new(crate::value::EdgeSet {
                    edges: f,
                    desc: self.text(range).to_string(),
                    ..a2
                })))
            }
            (PLUS | MINUS, a, b) if is_region(a) && is_region(b) => {
                let k = if kind == PLUS {
                    RegionKind::Union
                } else {
                    RegionKind::Difference
                };
                self.region_op(k, a.clone(), b.clone(), range)
            }
            (PLUS, ..) => Err(mismatch(&lv, &rv, "add")),
            (MINUS, ..) => Err(mismatch(&lv, &rv, "subtract")),
            (STAR, ..) => Err(mismatch(&lv, &rv, "multiply")),
            (SLASH | PERCENT, ..) => Err(mismatch(&lv, &rv, "divide")),
            _ => Err(mismatch(&lv, &rv, "combine")),
        }
    }

    /// `==` on any two values (§4: exact, no tolerance). Numbers compare by
    /// value after unit checks; tuples, points and lists component-wise;
    /// directions after normalising (`(0, 0, 2) == z`). Values of
    /// different kinds are unequal.
    pub fn values_equal(&self, a: &Value, b: &Value, range: TextRange) -> EResult<bool> {
        let unit = |a: &Num, b: &Num| {
            Box::new(Diagnostic::error(
                format!(
                    "unit error: cannot compare {} and {}",
                    a.dim.name(),
                    b.dim.name()
                ),
                range,
            ))
        };
        let as_dir = |v: &Value| -> Option<Vec3> {
            match v {
                Value::Dir(d) => crate::geom::normalize(*d),
                Value::Tuple(t) if t.len() == 3 => {
                    let mut c = [0.0; 3];
                    for (i, x) in t.iter().enumerate() {
                        match x {
                            Value::Num(n) if n.dim == Dim::NUMBER || n.dim == Dim::LENGTH => {
                                c[i] = n.v
                            }
                            _ => return None,
                        }
                    }
                    crate::geom::normalize(c)
                }
                _ => None,
            }
        };
        Ok(match (a, b) {
            (Value::Num(x), Value::Num(y)) => {
                let Some((_, p, q)) = Num::unify(*x, *y) else {
                    return Err(unit(x, y));
                };
                p == q
            }
            (Value::Dir(_), Value::Dir(_) | Value::Tuple(_)) | (Value::Tuple(_), Value::Dir(_)) => {
                match (as_dir(a), as_dir(b)) {
                    (Some(p), Some(q)) => p == q,
                    _ => false,
                }
            }
            (Value::Tuple(x), Value::Tuple(y)) | (Value::List(x), Value::List(y)) => {
                if x.len() != y.len() {
                    return Ok(false);
                }
                let mut eq = true;
                for (p, q) in x.iter().zip(y.iter()) {
                    // every pair is checked, so a unit error is never hidden
                    eq &= self.values_equal(p, q, range)?;
                }
                eq
            }
            (Value::Bool(x), Value::Bool(y)) => x == y,
            (Value::Str(x), Value::Str(y)) => x == y,
            (Value::Symbol(x), Value::Symbol(y)) => x == y,
            (Value::Fastener(x), Value::Fastener(y)) => x.name == y.name,
            (Value::Body(x), Value::Body(y)) => x == y,
            (Value::Requirement(x), Value::Requirement(y)) => x == y,
            (Value::Target(x), Value::Target(y)) => x == y,
            (Value::None, Value::None) | (Value::Through, Value::Through) => true,
            _ => false,
        })
    }

    /// Region arithmetic (§6.4): operands are consumed.
    pub fn region_op(
        &mut self,
        k: RegionKind,
        a: Value,
        b: Value,
        range: TextRange,
    ) -> EResult<Value> {
        let node = |v: &Value| -> Option<(Rc<RegionNode>, Frame, bool)> {
            match v {
                Value::Entity(e) => {
                    e.consumed.set(true);
                    Some((
                        Rc::new(RegionNode::Leaf(e.clone())),
                        e.frame,
                        e.on_face.get(),
                    ))
                }
                Value::Region(r) => {
                    r.consumed.set(true);
                    Some((r.node.clone(), r.frame, r.on_face))
                }
                _ => None,
            }
        };
        for v in [&a, &b] {
            if let Value::Entity(e) = v
                && !e.is_region()
            {
                return err(
                    format!(
                        "a {} is not a closed region, so it cannot be combined",
                        e.kind
                    ),
                    range,
                );
            }
        }
        let (Some((na, fa, of)), Some((nb, _, _))) = (node(&a), node(&b)) else {
            return err("region arithmetic needs sketch entities or regions", range);
        };
        let rv = Rc::new(RegionVal {
            node: Rc::new(RegionNode::Op(k, na, nb)),
            frame: fa,
            on_face: of,
            consumed: std::cell::Cell::new(false),
        });
        if let Some(s) = self.sketch_mut() {
            s.items.push(Item::Region(rv.clone()));
        }
        Ok(Value::Region(rv))
    }

    fn call(&mut self, c: &ast::CallExpr, range: TextRange) -> EResult<Value> {
        let Some(callee) = c.callee() else {
            return Ok(Value::None);
        };
        let mut args = Vec::new();
        if let Some(al) = c.arg_list() {
            for a in al.args() {
                match a {
                    ast::Arg::Positional(e) => args.push((None, self.expr(&e)?, erange(&e))),
                    ast::Arg::Labelled(l) => {
                        let (Some(n), Some(e)) = (l.name(), l.value()) else {
                            continue;
                        };
                        args.push((Some(n.text().to_string()), self.expr(&e)?, erange(&e)));
                    }
                }
            }
        }
        match &callee {
            Expr::NameRef(n) => {
                let Some(t) = n.ident() else {
                    return Ok(Value::None);
                };
                let name = t.text();
                if self.lookup(name).is_none() {
                    if let Some(d) = self.defs.get(name).cloned() {
                        if !d.is_function() {
                            return err(
                                format!(
                                    "`{name}` is a macro; use it as a statement: `{name} label: value`"
                                ),
                                range,
                            );
                        }
                        return self.call_function(&d, args, range);
                    }
                    if FUNCTIONS.contains(&name) {
                        return self.builtin_call(name, args, range);
                    }
                    if signature(name).is_some_and(|s| {
                        matches!(s.kind, SignatureKind::Entity | SignatureKind::Feature)
                    }) {
                        return err(
                            format!(
                                "`{name}(...)` is call syntax; as a statement write `{name} label: value`"
                            ),
                            range,
                        );
                    }
                }
                let v = self.name(name, erange(&callee))?;
                err(
                    format!("{} is not callable", v.type_name()),
                    erange(&callee),
                )
            }
            Expr::Member(m) => {
                let (Some(recv), Some(name)) = (m.receiver(), m.name()) else {
                    return Ok(Value::None);
                };
                let rv = self.expr(&recv)?;
                self.method(
                    rv,
                    name.text(),
                    args,
                    erange(&recv),
                    name.text_range(),
                    range,
                )
            }
            _ => err("this expression is not callable", erange(&callee)),
        }
    }

    // ------------------------------------------------------- conversions --

    pub fn to_bool(&self, v: &Value, r: TextRange) -> EResult<bool> {
        match v {
            Value::Bool(b) => Ok(*b),
            o => err(format!("expected bool, found {}", o.type_name()), r),
        }
    }

    pub fn num_of(&self, v: &Value, r: TextRange, want: &str) -> EResult<Num> {
        match v {
            Value::Num(n) => Ok(*n),
            o => err(format!("expected {want}, found {}", o.type_name()), r),
        }
    }

    pub fn to_length(&self, v: &Value, r: TextRange) -> EResult<f64> {
        let n = self.num_of(v, r, "length")?;
        match n.dim {
            Dim::LENGTH | Dim::NUMBER => Ok(n.v),
            _ => Err(Box::new(
                Diagnostic::error(
                    format!("unit error: expected length, found {}", n.dim.name()),
                    r,
                )
                .with_label(format!("this is {}", n.dim.name())),
            )),
        }
    }

    pub fn to_angle(&self, v: &Value, r: TextRange) -> EResult<f64> {
        let n = self.num_of(v, r, "angle")?;
        match n.dim {
            Dim::ANGLE => Ok(n.v),
            Dim::NUMBER => Ok(n.v.to_radians()),
            _ => Err(Box::new(
                Diagnostic::error(
                    format!("unit error: expected angle, found {}", n.dim.name()),
                    r,
                )
                .with_label(format!("this is {}", n.dim.name())),
            )),
        }
    }

    pub fn to_number(&self, v: &Value, r: TextRange) -> EResult<f64> {
        let n = self.num_of(v, r, "number")?;
        if n.dim != Dim::NUMBER {
            return Err(Box::new(Diagnostic::error(
                format!(
                    "unit error: expected a plain number, found {}",
                    n.dim.name()
                ),
                r,
            )));
        }
        Ok(n.v)
    }

    pub fn to_count(&self, v: &Value, r: TextRange) -> EResult<usize> {
        let n = self.to_number(v, r)?;
        if n < 0.0 || n.fract() != 0.0 {
            return err(
                format!("expected a whole, non-negative count, found {n}"),
                r,
            );
        }
        Ok(n as usize)
    }

    pub fn tuple_n(&self, v: &Value, n: usize, r: TextRange, what: &str) -> EResult<Vec<Value>> {
        match v {
            Value::Tuple(t) if t.len() == n => Ok(t.as_ref().clone()),
            Value::Num(x) if x.dim != Dim::LENGTH && x.dim != Dim::NUMBER => Err(Box::new(
                Diagnostic::error(
                    format!("unit error: expected length, found {}", x.dim.name()),
                    r,
                )
                .with_label(format!("`{what}` takes a vec{n} of lengths")),
            )),
            o => err(
                format!("`{what}` expected a vec{n}, found {}", o.type_name()),
                r,
            ),
        }
    }

    /// A 2D point in the current sketch (or `frame`); 3D points are
    /// projected (§6.2).
    pub fn to_point2(&self, v: &Value, r: TextRange, frame: Option<&Frame>) -> EResult<Vec2> {
        match v {
            Value::Tuple(t) if t.len() == 2 => {
                Ok([self.to_length(&t[0], r)?, self.to_length(&t[1], r)?])
            }
            Value::Tuple(t) if t.len() == 3 => {
                let p = [
                    self.to_length(&t[0], r)?,
                    self.to_length(&t[1], r)?,
                    self.to_length(&t[2], r)?,
                ];
                let f = frame.copied().or(self.sketch_frame()).unwrap_or(Frame::XY);
                Ok(f.project(p))
            }
            Value::Num(x) if x.dim != Dim::LENGTH && x.dim != Dim::NUMBER => {
                Err(Box::new(Diagnostic::error(
                    format!(
                        "unit error: expected a point (x, y), found {}",
                        x.dim.name()
                    ),
                    r,
                )))
            }
            o => err(
                format!("expected a point (x, y), found {}", o.type_name()),
                r,
            ),
        }
    }

    pub fn to_vec3(&self, v: &Value, r: TextRange) -> EResult<Vec3> {
        match v {
            Value::Tuple(t) if t.len() == 3 => Ok([
                self.to_length(&t[0], r)?,
                self.to_length(&t[1], r)?,
                self.to_length(&t[2], r)?,
            ]),
            Value::Tuple(t) if t.len() == 2 => {
                Ok([self.to_length(&t[0], r)?, self.to_length(&t[1], r)?, 0.0])
            }
            Value::Num(x) if x.dim != Dim::LENGTH && x.dim != Dim::NUMBER => Err(Box::new(
                Diagnostic::error(
                    format!("unit error: expected length, found {}", x.dim.name()),
                    r,
                )
                .with_label("expected a vec3 of lengths"),
            )),
            o => err(
                format!("expected a vec3 (x, y, z), found {}", o.type_name()),
                r,
            ),
        }
    }

    pub fn to_dir(&self, v: &Value, r: TextRange) -> EResult<Vec3> {
        let d = match v {
            Value::Dir(d) => *d,
            Value::Tuple(_) => self.to_vec3(v, r)?,
            Value::Faces(_) => {
                let fs = self.faces_now(
                    match v {
                        Value::Faces(f) => f,
                        _ => unreachable!(),
                    },
                    r,
                )?;
                self.face_normal(&fs, r)?
            }
            o => {
                return err(
                    format!("expected a direction such as `z`, found {}", o.type_name()),
                    r,
                );
            }
        };
        crate::geom::normalize(d).ok_or_else(|| Box::new(Diagnostic::error("zero direction", r)))
    }

    pub fn to_symbol<'v>(&self, v: &'v Value, r: TextRange, options: &[&str]) -> EResult<&'v str> {
        if let Value::Symbol(s) = v
            && (options.is_empty() || options.contains(&s.as_ref()))
        {
            return Ok(s);
        }
        let mut d = Diagnostic::error(
            format!(
                "expected one of {}, found {}",
                options
                    .iter()
                    .map(|o| format!("`{o}`"))
                    .collect::<Vec<_>>()
                    .join(" "),
                match v {
                    Value::Symbol(s) => format!("`{s}`"),
                    o => o.type_name(),
                }
            ),
            r,
        );
        if let Value::Symbol(s) = v
            && let Some(m) = did_you_mean(s, options.iter().copied())
        {
            d = d.with_help(format!("did you mean `{m}`?"));
        }
        Err(Box::new(d))
    }
}

pub(crate) fn is_region(v: &Value) -> bool {
    matches!(v, Value::Entity(_) | Value::Region(_))
}

pub(crate) fn is_type_name(s: &str) -> bool {
    matches!(
        s,
        "number"
            | "length"
            | "angle"
            | "bool"
            | "string"
            | "vec2"
            | "vec3"
            | "list"
            | "range"
            | "dir"
            | "plane"
            | "fastener"
            | "entity"
            | "feature"
            | "face"
            | "edge"
            | "faces"
            | "edges"
            | "body"
            | "sketch"
    )
}

pub(crate) fn builtin_value(n: &str) -> Option<Value> {
    Some(match n {
        "x" => Value::Dir([1.0, 0.0, 0.0]),
        "y" => Value::Dir([0.0, 1.0, 0.0]),
        "z" => Value::Dir([0.0, 0.0, 1.0]),
        "xy" => Value::Plane(Frame::XY),
        "xz" => Value::Plane(Frame::XZ),
        "yz" => Value::Plane(Frame::YZ),
        _ => {
            if let Some(f) = fastener::lookup(n) {
                Value::Fastener(f)
            } else if SYMBOLS.contains(&n) || is_anchor(n) {
                Value::Symbol(n.into())
            } else {
                return None;
            }
        }
    })
}

/// Evaluated command arguments.
pub(crate) struct Args {
    pub head: String,
    pub head_range: TextRange,
    pub range: TextRange,
    pub subject: Option<(Value, TextRange)>,
    /// The subject as written (for the GUI's view of a `text` string).
    pub subject_expr: Option<Expr>,
    pub labels: Vec<LabelArg>,
}

pub(crate) struct LabelArg {
    pub name: String,
    pub value: Value,
    pub range: TextRange,
    pub name_range: TextRange,
    pub lit: Option<Lit>,
    /// The value expression (for the GUI's view of point labels and hints).
    pub expr: Expr,
}

impl Args {
    pub fn get(&self, name: &str) -> Option<(&Value, TextRange)> {
        self.labels
            .iter()
            .find(|l| l.name == name)
            .map(|l| (&l.value, l.range))
    }

    /// `head label: <source>` for kernel error messages (§14 style).
    pub fn describe(&self, src: &str, main: &[&str]) -> String {
        let mut s = self.head.clone();
        for m in main {
            if let Some(l) = self.labels.iter().find(|l| l.name == *m) {
                s.push_str(&format!(" {}: {}", l.name, &src[l.range]));
                break;
            }
        }
        s
    }
}

#[cfg(test)]
mod builtin_name_tests {
    /// The editor's rename (`makeshift_syntax::names`) keeps its own list
    /// of built-in names; it must know every one the evaluator has.
    #[test]
    fn syntax_knows_every_builtin() {
        use makeshift_syntax::names::is_builtin_name;
        let mut names: Vec<&str> = super::SYMBOLS.to_vec();
        names.extend(super::FUNCTIONS);
        names.extend(crate::solver::PREDICATES.iter().map(|(n, _)| *n));
        names.extend(crate::fastener::FASTENERS.iter().map(|f| f.name));
        names.extend([
            "x",
            "y",
            "z",
            "xy",
            "xz",
            "yz",
            "center",
            "top_left",
            "bottom_front_right",
        ]);
        for n in names {
            assert!(
                is_builtin_name(n),
                "makeshift_syntax::names does not know `{n}`"
            );
        }
    }
}
