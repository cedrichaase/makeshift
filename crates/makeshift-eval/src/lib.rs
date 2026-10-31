//! The makeshift evaluator: `.shift` syntax tree → values → kernel
//! features → bodies → export plan.
//!
//! - [`evaluate`] runs a parsed program against any [`Kernel`]. It is
//!   kernel-independent: values, units (§4), scopes (§5), sketch geometry
//!   and profiles (§6), and reference resolution (§8) live here; OCCT stays
//!   behind the trait.
//! - [`render`] turns the evaluated bodies and `export` statements (§11)
//!   into files.
//!
//! A failing top-level statement does not stop evaluation: every
//! independent error is reported, each a [`Diagnostic`] with a
//! source span; it never panics on bad input.

pub mod cleanup;
pub mod diag;
mod entities;
mod eval;
pub mod explain;
mod failure;
mod failure_remedy;
pub mod fastener;
mod features;
pub mod geom;
pub mod intent;
pub mod locks;
pub mod manufacture;
mod members;
mod offset;
pub mod pin;
mod pocket;
pub mod provenance;
pub mod reference;
pub mod refwriter;
pub mod remedy;
pub mod render;
pub mod reverse;
pub mod sketch;
pub mod solver;
pub mod suggest;
pub mod svg;
pub mod text;
pub mod value;

use std::time::{Duration, Instant};

pub use diag::{Diagnostic, Level};
pub use eval::{
    ExportReq, LabelSource, Lit, Options, Probe, ProbeResult, ProbeValue, Progress, StepMeta, Unify,
};
use makeshift_kernel::naming::Timeline;
use makeshift_kernel::{Kernel, ShapeId};
use makeshift_syntax::TextRange;
pub use reference::{AfterStep, ExceptRef, ReferenceDecl};
use std::collections::{BTreeMap, HashMap};

/// One evaluated body.
#[derive(Clone, Debug)]
pub struct Body {
    pub name: String,
    /// The final solid (`None` if the body has no material).
    pub shape: Option<ShapeId>,
    pub range: TextRange,
    /// Number of features (timeline steps).
    pub steps: usize,
    /// The body's steps with their history, for face provenance.
    pub timeline: Timeline,
    /// Source facts per step (same indices as `timeline.steps`).
    pub meta: Vec<StepMeta>,
}

#[derive(Debug)]
pub struct Outcome {
    pub bodies: Vec<Body>,
    pub exports: Vec<ExportReq>,
    pub warnings: Vec<Diagnostic>,
    pub elapsed: Duration,
    /// Sketch entity id → name, for printing `.side(r.left)` references.
    pub entity_names: HashMap<u32, String>,
    /// Sketch entity id → the entity command that made it (trimmed range),
    /// for naming an unnamed entity lazily (§13, [`refwriter`]).
    pub entity_stmts: HashMap<u32, TextRange>,
    /// Sketch entity id → what its statement wrote, for dragging the
    /// sides it sweeps (§13, [`provenance`]).
    pub entity_dims: HashMap<u32, provenance::EntityDims>,
    /// Every reference expression of the source (generator names,
    /// selectors, `edge(...)`), with what it resolves to in its body's
    /// final shape. Sorted by range; a reference evaluated several times
    /// (a loop) is the union. References whose faces or edges no longer
    /// exist at the end (a filleted edge) are left out.
    pub refs: Vec<RefUse>,
    /// Every sketch block that was evaluated, once per block, in the order
    /// of their first evaluation (for the GUI, §13).
    pub sketches: Vec<SketchUse>,
    /// How many faces or edges each reference resolved to where it was
    /// used, keyed so the key survives edits elsewhere in the file (§8.1).
    /// Compare two evaluations with [`stability_warnings`], or let a
    /// [`Session`] do it.
    pub ref_counts: BTreeMap<String, RefCount>,
    /// [`Options::base_dir`] of the evaluation, for evaluating variants of
    /// the same source (the reference writer's checks).
    pub base_dir: Option<std::path::PathBuf>,
    /// [`Options::profile_dir`] of the evaluation.
    pub profile_dir: Option<std::path::PathBuf>,
    /// Manufacturing intent (spec §16): per body with requirements or a
    /// `make`, the derived material and settings and each requirement's
    /// status. Empty for a plain geometry file.
    pub intent: makeshift_make::Report,
    /// The `make` statements (spec §16.3), in source order: what `render`
    /// writes for them.
    pub makes: Vec<manufacture::MakeReq>,
    /// The `reference` statements (spec §7.2), in evaluation order: what
    /// `compare` and `check --references` compare. Recorded only; no file
    /// was read.
    pub references: Vec<reference::ReferenceDecl>,
}

/// Whether a reference is a face or an edge set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefKind {
    Faces,
    Edges,
}

/// What one reference resolved to at its point of use (§8.1).
#[derive(Clone, Debug, PartialEq)]
pub struct RefCount {
    pub kind: RefKind,
    pub count: usize,
    /// The reference expression (of its first evaluation, for a loop).
    pub range: TextRange,
}

/// §8.1 stability warning: references whose face or edge count differs
/// from `prev`, an earlier evaluation of the same program. Keys are the
/// enclosing top-level and body statements (binding name, or kind and
/// ordinal), the reference text and its occurrence, so an edit elsewhere
/// does not change them; references new in `now` are not compared. When a
/// changed reference contains another changed one (`plate.end.edges`
/// around `plate.end`), only the inner one is reported.
pub fn stability_warnings(
    prev: &BTreeMap<String, RefCount>,
    now: &BTreeMap<String, RefCount>,
) -> Vec<Diagnostic> {
    let changed: Vec<(&RefCount, &RefCount)> = now
        .iter()
        .filter_map(|(k, n)| prev.get(k).map(|p| (p, n)))
        .filter(|(p, n)| p.kind == n.kind && p.count != n.count)
        .collect();
    let mut out: Vec<Diagnostic> = Vec::new();
    for (p, n) in &changed {
        let inner = changed
            .iter()
            .any(|(_, m)| m.range != n.range && n.range.contains_range(m.range));
        if inner || out.iter().any(|d| d.range == n.range) {
            continue;
        }
        let what = |c: usize| {
            let unit = match (n.kind, c) {
                (RefKind::Faces, 1) => "face",
                (RefKind::Faces, _) => "faces",
                (RefKind::Edges, 1) => "edge",
                (RefKind::Edges, _) => "edges",
            };
            format!("{c} {unit}")
        };
        out.push(
            Diagnostic::warning(
                format!(
                    "this reference now resolves to {} (it was {})",
                    what(n.count),
                    what(p.count)
                ),
                n.range,
            )
            .with_label("the topology under it changed")
            .with_help(
                "an edit split, merged or removed faces here; check that the reference \
                 still means what you intended (spec §8.1)",
            ),
        );
    }
    out.sort_by_key(|d| d.range.start());
    out
}

/// Evaluations of one program over time, as in an editor (§8.1): each
/// successful evaluation is compared with the previous one, and references
/// whose face or edge count changed get a warning in its outcome.
#[derive(Debug, Default)]
pub struct Session {
    last: Option<BTreeMap<String, RefCount>>,
}

impl Session {
    pub const fn new() -> Self {
        Session { last: None }
    }

    /// Like [`evaluate`], plus the stability warnings against the previous
    /// successful evaluation of this session. A failed evaluation leaves
    /// the baseline as it was.
    pub fn evaluate(
        &mut self,
        k: &mut dyn Kernel,
        src: &str,
        opts: &Options,
    ) -> Result<Outcome, Failure> {
        let mut r = evaluate(k, src, opts);
        if let Ok(o) = &mut r {
            if let Some(prev) = &self.last {
                o.warnings.extend(stability_warnings(prev, &o.ref_counts));
            }
            self.last = Some(o.ref_counts.clone());
        }
        r
    }

    /// Forget the baseline (a different program was loaded).
    pub fn reset(&mut self) {
        self.last = None;
    }
}

/// A sketch block and its profile, as evaluated.
#[derive(Clone, Debug)]
pub struct SketchUse {
    /// The whole `sketch` statement, header to last statement.
    pub range: TextRange,
    pub name: Option<String>,
    /// Index into [`Outcome::bodies`] of the enclosing body, if any.
    pub body: Option<usize>,
    /// The sketch's frame (§6.2), of its first evaluation.
    pub frame: geom::Frame,
    /// The profile of its first evaluation, as `extrude` would use it
    /// (§6.4), or why there is none (open outlines, no entities).
    pub profile: Result<makeshift_kernel::Region, String>,
    /// How many times the block was evaluated (> 1 in a loop or a macro
    /// called several times: the GUI must not edit it).
    pub evaluations: usize,
    /// The rectangles and circles of the profile, for centring on them
    /// (design doc §5.3).
    pub shapes: Vec<SketchShape>,
    /// Every point literal that moving the whole sketch shifts (design doc
    /// §5.4), deduplicated, or why it can't be moved from the viewport.
    pub moves: Result<Vec<sketch::PointLit>, String>,
    /// The angles and lengths that turning and scaling the whole sketch
    /// rewrite besides [`SketchUse::moves`] (design doc §5.4), each
    /// deduplicated, or why it can't be turned or scaled.
    pub xform: sketch::XformLits,
    /// Every entity of the block, construction and consumed ones included,
    /// for drawing, picking and editing them (design doc §5.4–§5.6).
    pub entities: Vec<SketchEntity>,
    /// The block's `constrain` statements (locks, §13).
    pub constraints: Vec<locks::Constraint>,
    /// The solver's result, for a block with constraints (§6.5).
    pub solution: Option<solver::Solution>,
}

/// One entity of a sketch block, in sketch coordinates.
#[derive(Clone, Debug)]
pub struct SketchEntity {
    /// Its id: the key of [`Outcome::entity_names`] and
    /// [`Outcome::entity_stmts`].
    pub id: u32,
    /// The name it is bound to in the sketch, if any.
    pub name: Option<String>,
    pub kind: &'static str,
    pub construction: bool,
    /// Its geometry and members.
    pub props: sketch::Props,
    /// Its outline as a polyline (curves sampled); `closed` joins the ends.
    pub path: Vec<makeshift_kernel::Vec2>,
    pub closed: bool,
    /// How its point labels are written.
    pub points: Vec<sketch::PointCtl>,
    /// A rectangle's `angle:` (design doc §5.5).
    pub rot: Option<Result<sketch::RotLit, String>>,
    /// A `text`'s glyph contours, sampled (its `path` is empty).
    pub glyphs: Vec<Vec<makeshift_kernel::Vec2>>,
    /// How a `text` writes its string, font, size and anchor (design doc §5.8).
    pub text: Option<Result<sketch::TextLits, String>>,
}

/// A profile entity something can be centred on, in sketch coordinates.
#[derive(Clone, Debug, PartialEq)]
pub enum SketchShape {
    /// Corners counter-clockwise from the rectangle's own bottom left.
    Rect {
        center: makeshift_kernel::Vec2,
        corners: [makeshift_kernel::Vec2; 4],
        /// What typing its size rewrites, or why it can't (design doc §6.1).
        size: Result<sketch::SizeLit, String>,
    },
    /// A circle, or a `teardrop` (its circle; `tip` is its point's
    /// direction, radians from +u, §6.3): sized and moved the same way.
    Circle {
        center: makeshift_kernel::Vec2,
        r: f64,
        size: Result<sketch::SizeLit, String>,
        tip: Option<f64>,
    },
}

/// One reference expression and the final faces or edges it resolves to.
#[derive(Clone, Debug, PartialEq)]
pub struct RefUse {
    pub range: TextRange,
    pub body: usize,
    pub faces: Vec<u32>,
    pub edges: Vec<u32>,
}

/// The evaluation failed: syntax errors, or every independent evaluation
/// error (§5), with the warnings, in source order.
#[derive(Debug)]
pub struct Failure {
    pub diagnostics: Vec<Diagnostic>,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for d in self.diagnostics.iter().filter(|d| d.is_error()) {
            writeln!(f, "error: {d}")?;
        }
        Ok(())
    }
}

/// Parses and evaluates `src`.
pub fn evaluate(k: &mut dyn Kernel, src: &str, opts: &Options) -> Result<Outcome, Failure> {
    run(k, src, opts, None).map(|(o, _)| o)
}

/// Like [`evaluate`], and also evaluates `probe`'s expressions at the end of
/// its body, one result per expression (in order). If the body is never
/// reached the results are empty.
pub fn evaluate_probe(
    k: &mut dyn Kernel,
    src: &str,
    opts: &Options,
    probe: Probe,
) -> Result<(Outcome, Vec<ProbeResult>), Failure> {
    run(k, src, opts, Some(probe))
}

fn run(
    k: &mut dyn Kernel,
    src: &str,
    opts: &Options,
    probe: Option<Probe>,
) -> Result<(Outcome, Vec<ProbeResult>), Failure> {
    // probes evaluate cut-off or verified sources: no failure diagnosis
    let diagnose = probe.is_none();
    run_with(k, src, opts, probe, diagnose)
}

/// [`run`], with or without the edge-by-edge diagnosis of failed fillets
/// and chamfers ([`failure`]).
pub(crate) fn run_with(
    k: &mut dyn Kernel,
    src: &str,
    opts: &Options,
    probe: Option<Probe>,
    diagnose: bool,
) -> Result<(Outcome, Vec<ProbeResult>), Failure> {
    let start = Instant::now();
    k.begin_evaluation();
    let parse = makeshift_syntax::parse(src);
    if !parse.errors().is_empty() {
        return Err(Failure {
            diagnostics: parse
                .errors()
                .iter()
                .map(|e| {
                    let mut d = Diagnostic::error(&e.message, e.range);
                    d.label = e.label.clone();
                    d.help = e.help.clone();
                    d
                })
                .collect(),
        });
    }
    let mut ev = eval::Evaluator::new(k, src, opts);
    ev.probe = probe;
    ev.diagnose = diagnose;
    let mut errors = ev.run(&parse.tree());
    let mut warnings = ev.warnings.take();
    if !errors.is_empty() {
        let failures = std::mem::take(&mut ev.round_failures);
        if !failures.is_empty() {
            drop(ev);
            failure::add_notes(k, src, opts, &failures, &mut errors);
        }
        // every independent error, in source order (§14)
        warnings.extend(errors);
        warnings.sort_by_key(|d| d.range.start());
        return Err(Failure {
            diagnostics: warnings,
        });
    }
    let makes = ev.make_reqs();
    let references = ev.reference_decls();
    Ok((
        Outcome {
            refs: ev.final_refs(),
            sketches: sketch_uses(&ev.sketches),
            bodies: std::mem::take(&mut ev.bodies)
                .into_iter()
                .map(|b| Body {
                    name: b.name,
                    shape: b.timeline.current(),
                    range: b.range,
                    steps: b.timeline.steps.len(),
                    timeline: b.timeline,
                    meta: b.meta,
                })
                .collect(),
            exports: std::mem::take(&mut ev.exports),
            warnings,
            elapsed: start.elapsed(),
            entity_names: std::mem::take(&mut ev.entity_names),
            entity_stmts: std::mem::take(&mut ev.entity_stmts),
            entity_dims: entity_dims(&mut ev),
            ref_counts: std::mem::take(&mut ev.ref_counts),
            base_dir: opts.base_dir.clone(),
            profile_dir: opts.profile_dir.clone(),
            intent: std::mem::take(&mut ev.intent),
            makes,
            references,
        },
        std::mem::take(&mut ev.probe_results),
    ))
}

/// The evaluator's entity dimensions, with the entities of constrained
/// sketches marked (the solver places them, not their literals).
fn entity_dims(ev: &mut eval::Evaluator<'_>) -> HashMap<u32, provenance::EntityDims> {
    let mut dims = std::mem::take(&mut ev.entity_dims);
    for r in ev.sketches.iter().filter(|r| r.constrained) {
        for i in &r.sketch.items {
            if let sketch::Item::Entity(e) = i
                && let Some(d) = dims.get_mut(&e.id)
            {
                d.constrained = true;
            }
        }
    }
    dims
}

/// One [`SketchUse`] per sketch block, from its first evaluation.
fn sketch_uses(recs: &[eval::SketchRec]) -> Vec<SketchUse> {
    let mut out: Vec<SketchUse> = Vec::new();
    for r in recs {
        if let Some(u) = out.iter_mut().find(|u| u.range == r.range) {
            u.evaluations += 1;
            continue;
        }
        let items = r.sketch.profile_items();
        let profile = if items.is_empty() {
            Err("every entity is construction geometry or consumed".to_string())
        } else {
            sketch::assemble(&items)
        };
        let size = |e: &sketch::Entity| -> Result<sketch::SizeLit, String> {
            if r.constrained {
                return Err("the sketch has constraints: change it in code".into());
            }
            e.size
                .clone()
                .unwrap_or_else(|| Err(format!("a `{}` made this way is changed in code", e.kind)))
        };
        let shapes = items
            .iter()
            .filter_map(|i| match i {
                sketch::Item::Entity(e) => match &e.props {
                    sketch::Props::Rect {
                        center, corners, ..
                    } => Some(SketchShape::Rect {
                        center: *center,
                        corners: *corners,
                        size: size(e),
                    }),
                    sketch::Props::Circle { c, r } => Some(SketchShape::Circle {
                        center: *c,
                        r: *r,
                        size: size(e),
                        tip: None,
                    }),
                    sketch::Props::Teardrop { c, r, tip } => Some(SketchShape::Circle {
                        center: *c,
                        r: *r,
                        size: size(e),
                        tip: Some(*tip),
                    }),
                    _ => None,
                },
                sketch::Item::Region(_) => None,
            })
            .collect();
        out.push(SketchUse {
            range: r.range,
            name: r.sketch.name.clone(),
            body: r.body,
            frame: r.sketch.frame,
            profile,
            evaluations: 1,
            shapes,
            moves: sketch_moves(r),
            xform: sketch_xform(r),
            entities: sketch_entities(r),
            constraints: r.constraints.clone(),
            solution: r.solution.clone(),
        });
    }
    out
}

/// Every entity of a sketch evaluation, with the name it is bound to.
fn sketch_entities(r: &eval::SketchRec) -> Vec<SketchEntity> {
    let names: HashMap<u32, &str> = r
        .sketch
        .names
        .iter()
        .filter_map(|(n, v)| match v {
            value::Value::Entity(e) => Some((e.id, n.as_str())),
            _ => None,
        })
        .collect();
    r.sketch
        .items
        .iter()
        .filter_map(|i| match i {
            sketch::Item::Entity(e) => Some(e),
            sketch::Item::Region(_) => None,
        })
        .map(|e| SketchEntity {
            id: e.id,
            name: names.get(&e.id).map(|s| s.to_string()),
            kind: e.kind,
            construction: e.construction,
            props: e.props.clone(),
            path: if !e.glyphs.is_empty() {
                Vec::new()
            } else {
                e.samples()
            },
            closed: e.closed.is_some(),
            points: e.points.clone(),
            rot: e.rot.clone(),
            glyphs: if e.kind == "text" {
                e.glyphs.iter().map(sketch::Loop::samples).collect()
            } else {
                Vec::new()
            },
            text: e.text.clone(),
        })
        .collect()
}

/// The angles and lengths a turn or scale of the whole sketch rewrites
/// besides its points. Whatever refuses a move refuses both.
fn sketch_xform(r: &eval::SketchRec) -> sketch::XformLits {
    let refuse = |m: String| sketch::XformLits {
        angles: Err(m.clone()),
        lengths: Err(m),
    };
    if let Err(m) = sketch_moves(r) {
        return refuse(m);
    }
    let mut angles = Ok(Vec::new());
    let mut lengths = Ok(Vec::new());
    for i in &r.sketch.items {
        let sketch::Item::Entity(e) = i else { continue };
        let Some(x) = &e.xform else {
            return refuse(format!("a `{}` made this way is changed in code", e.kind));
        };
        merge(&mut angles, &x.angles);
        merge(&mut lengths, &x.lengths);
    }
    sketch::XformLits { angles, lengths }
}

/// Adds `more` to `acc` without duplicates; the first error wins.
fn merge<T: Clone + PartialEq>(acc: &mut Result<Vec<T>, String>, more: &Result<Vec<T>, String>) {
    match (acc.as_mut(), more) {
        (Err(_), _) => {}
        (Ok(_), Err(m)) => *acc = Err(m.clone()),
        (Ok(v), Ok(more)) => {
            for x in more {
                if !v.contains(x) {
                    v.push(x.clone());
                }
            }
        }
    }
}

/// The point literals a move of the whole sketch shifts: those of every
/// entity in it, construction and consumed ones included.
fn sketch_moves(r: &eval::SketchRec) -> Result<Vec<sketch::PointLit>, String> {
    if r.constrained {
        return Err("the sketch has constraints: move it in code".into());
    }
    let mut out: Vec<sketch::PointLit> = Vec::new();
    for i in &r.sketch.items {
        let sketch::Item::Entity(e) = i else { continue };
        match &e.place {
            Some(Ok(points)) => {
                for p in points {
                    if !out.contains(p) {
                        out.push(p.clone());
                    }
                }
            }
            Some(Err(m)) => return Err(format!("{}: {m}", e.kind)),
            None => return Err(format!("a `{}` made this way is moved in code", e.kind)),
        }
    }
    if out.is_empty() {
        return Err("nothing in the sketch has a position to move".into());
    }
    Ok(out)
}
