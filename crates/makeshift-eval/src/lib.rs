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
//! Evaluation stops at the first error, which is a [`Diagnostic`] with a
//! source span; it never panics on bad input.

pub mod diag;
mod entities;
mod eval;
pub mod fastener;
mod features;
pub mod locks;
pub mod geom;
mod members;
mod offset;
pub mod provenance;
pub mod refwriter;
pub mod render;
pub mod sketch;
pub mod solver;
pub mod text;
pub mod value;

use std::time::{Duration, Instant};

pub use diag::{Diagnostic, Level};
pub use eval::{ExportReq, LabelSource, Lit, Options, Probe, ProbeResult, ProbeValue, StepMeta};
use makeshift_kernel::naming::Timeline;
use makeshift_kernel::{Kernel, ShapeId};
use makeshift_syntax::TextRange;
use std::collections::HashMap;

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
    /// Every reference expression of the source (generator names,
    /// selectors, `edge(...)`), with what it resolves to in its body's
    /// final shape. Sorted by range; a reference evaluated several times
    /// (a loop) is the union. References whose faces or edges no longer
    /// exist at the end (a filleted edge) are left out.
    pub refs: Vec<RefUse>,
    /// Every sketch block that was evaluated, once per block, in the order
    /// of their first evaluation (for the GUI, §13).
    pub sketches: Vec<SketchUse>,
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
    Circle {
        center: makeshift_kernel::Vec2,
        r: f64,
        size: Result<sketch::SizeLit, String>,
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

/// The evaluation failed: syntax errors, or the first evaluation error,
/// plus any warnings issued before it.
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
    let start = Instant::now();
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
    let r = ev.run(&parse.tree());
    let mut warnings = ev.warnings.take();
    match r {
        Ok(()) => Ok((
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
            },
            std::mem::take(&mut ev.probe_results),
        )),
        Err(e) => {
            warnings.push(*e);
            Err(Failure {
                diagnostics: warnings,
            })
        }
    }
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
            name: names.get(&e.id).map(|s| s.to_string()),
            kind: e.kind,
            construction: e.construction,
            props: e.props.clone(),
            path: if e.kind == "text" { Vec::new() } else { e.samples() },
            closed: e.closed.is_some(),
            points: e.points.clone(),
            rot: e.rot.clone(),
        })
        .collect()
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
