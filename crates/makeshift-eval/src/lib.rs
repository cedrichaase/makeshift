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
pub mod geom;
mod members;
pub mod provenance;
pub mod render;
pub mod sketch;
mod solver;
pub mod text;
pub mod value;

use std::time::{Duration, Instant};

pub use diag::{Diagnostic, Level};
pub use eval::{ExportReq, LabelSource, Lit, Options, StepMeta};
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
    let r = ev.run(&parse.tree());
    let mut warnings = ev.warnings.take();
    match r {
        Ok(()) => Ok(Outcome {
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
            exports: ev.exports,
            warnings,
            elapsed: start.elapsed(),
            entity_names: ev.entity_names,
        }),
        Err(e) => {
            warnings.push(*e);
            Err(Failure {
                diagnostics: warnings,
            })
        }
    }
}
