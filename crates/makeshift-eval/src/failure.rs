//! Failure diagnostics for fillets and chamfers (concept
//! `docs/design/reverse-engineering.md` §3.9, T8): when one fails, or the
//! body check blames it for an invalid solid, the diagnostic names the
//! edges that fail, not only the statement.
//!
//! The op is retried one edge at a time (at most [`MAX_RETRY`] edges, each
//! one kernel op on the evaluator's kernel, so through the app's memo
//! kernel; only after a failure). Each edge that fails alone is listed
//! with a point on it, the earlier fillets or chamfers whose faces it
//! meets, and, after the evaluation, its most stable name from the
//! reference writer, found in the source cut off before the statement (the
//! body there is the op's input, as for `fmt --suggest-refs`).

use makeshift_kernel::{Kernel, ShapeId};
use makeshift_syntax::TextRange;
use makeshift_syntax::ast::{self, AstNode};

use crate::Options;
use crate::diag::Diagnostic;
use crate::eval::{Evaluator, trim};
use crate::refwriter::{self, Stability};

/// Edges retried one at a time at most.
pub const MAX_RETRY: usize = 24;

/// A fillet or chamfer, remembered by its result.
#[derive(Clone, Debug)]
pub(crate) struct RoundOp {
    pub op: &'static str,
    pub body: usize,
    /// The body's shape before the op, and its timeline step.
    pub input: ShapeId,
    pub input_step: usize,
    pub edges: Vec<u32>,
    pub size: f64,
}

/// One edge that fails on its own.
#[derive(Clone, Debug)]
pub(crate) struct FailEdge {
    pub index: u32,
    pub mid: [f64; 3],
    /// Earlier fillets or chamfers whose faces the edge bounds: op, line
    /// and the size as written.
    pub meets: Vec<(&'static str, u32, String)>,
}

/// What retrying a failed op found, for the diagnostic it belongs to.
#[derive(Clone, Debug)]
pub(crate) struct RoundFailure {
    /// The diagnostic's range and message (to find it again).
    pub range: TextRange,
    pub message: String,
    pub op: &'static str,
    pub body: String,
    pub edges: usize,
    /// More than [`MAX_RETRY`] edges: not retried.
    pub too_many: bool,
    pub failing: Vec<FailEdge>,
    /// When every edge works alone: the edges without which the rest
    /// works (leaving one out at a time).
    pub culprits: Vec<FailEdge>,
    /// Edge count of the input shape (to check the cut-off source gives
    /// the same shape).
    pub input_edges: usize,
}

impl Evaluator<'_> {
    /// Retry `op` one edge at a time and record what fails, for the
    /// diagnostic `d` (see [`add_notes`]).
    pub(crate) fn diagnose_round(&mut self, op: &RoundOp, d: &Diagnostic) {
        if !self.diagnose || self.k.cancelled() {
            return;
        }
        let input_edges = self.k.edges(op.input).map_or(0, |e| e.len());
        let mut rec = RoundFailure {
            range: d.range,
            message: d.message.clone(),
            op: op.op,
            body: self.bodies[op.body].name.clone(),
            edges: op.edges.len(),
            too_many: op.edges.len() > MAX_RETRY,
            failing: Vec::new(),
            culprits: Vec::new(),
            input_edges,
        };
        if rec.too_many {
            self.round_failures.push(rec);
            return;
        }
        let infos = self.k.edges(op.input).unwrap_or_default();
        let origins = self.input_face_origins(op);
        let face_edges: Vec<Vec<u32>> = (0..self.k.faces(op.input).map_or(0, |f| f.len()) as u32)
            .map(|f| self.k.face_edges(op.input, f).unwrap_or_default())
            .collect();
        let describe = |e: u32| {
            let mid = infos.get(e as usize).map_or([0.0; 3], |i| i.mid);
            let mut meets: Vec<(&'static str, u32, String)> = Vec::new();
            for f in touching_faces(&infos, &face_edges, e) {
                for (o, line, size) in origins.get(f as usize).into_iter().flatten() {
                    let m = (*o, *line, size.clone());
                    if !meets.contains(&m) {
                        meets.push(m);
                    }
                }
            }
            meets.sort_by_key(|m| m.1);
            FailEdge {
                index: e,
                mid,
                meets,
            }
        };
        for &e in &op.edges {
            if !self.round_ok(op, &[e]) {
                rec.failing.push(describe(e));
            }
        }
        if rec.failing.is_empty() && op.edges.len() > 1 {
            for (i, &e) in op.edges.iter().enumerate() {
                let rest: Vec<u32> = op
                    .edges
                    .iter()
                    .enumerate()
                    .filter(|(j, _)| *j != i)
                    .map(|(_, &x)| x)
                    .collect();
                if self.round_ok(op, &rest) {
                    rec.culprits.push(describe(e));
                }
            }
        }
        self.round_failures.push(rec);
    }

    /// Whether the op on `edges` alone gives a valid solid.
    fn round_ok(&mut self, op: &RoundOp, edges: &[u32]) -> bool {
        let res = if op.op == "fillet" {
            self.k.fillet(op.input, edges, op.size)
        } else {
            self.k.chamfer(op.input, edges, op.size)
        };
        match res {
            Ok(r) => self.k.is_valid(r.shape).unwrap_or(false),
            Err(_) => false,
        }
    }

    /// For each face of the op's input: the earlier fillets and chamfers it
    /// came from (op, line, size as written).
    fn input_face_origins(&self, op: &RoundOp) -> Vec<Vec<(&'static str, u32, String)>> {
        let b = &self.bodies[op.body];
        let steps = &b.timeline.steps;
        if op.input_step >= steps.len() || steps[op.input_step].shape != op.input {
            return Vec::new();
        }
        let truncated = makeshift_kernel::naming::Timeline {
            steps: steps[..=op.input_step].to_vec(),
        };
        let Ok(origins) = truncated.face_origins(&*self.k) else {
            return Vec::new();
        };
        origins
            .iter()
            .map(|os| {
                let mut v: Vec<(&'static str, u32, String)> = Vec::new();
                for o in os {
                    let Some(m) = b.meta.get(o.step) else {
                        continue;
                    };
                    if m.op != "fillet" && m.op != "chamfer" {
                        continue;
                    }
                    let label = if m.op == "fillet" { "r" } else { "d" };
                    let size = m
                        .labels
                        .iter()
                        .find(|l| l.name == label)
                        .map(|l| format!("{label}: {}", self.text(l.range)))
                        .unwrap_or_default();
                    let e = (m.op, m.line, size);
                    if !v.contains(&e) {
                        v.push(e);
                    }
                }
                v
            })
            .collect()
    }
}

/// Faces bounded by edge `e` or touching one of its ends.
fn touching_faces(
    infos: &[makeshift_kernel::EdgeInfo],
    face_edges: &[Vec<u32>],
    e: u32,
) -> Vec<u32> {
    let Some(me) = infos.get(e as usize) else {
        return Vec::new();
    };
    let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|c| (a[c] - b[c]).abs() < 1e-6);
    let touches = |x: u32| {
        x == e
            || infos.get(x as usize).is_some_and(|o| {
                [o.p0, o.p1]
                    .iter()
                    .any(|p| near(*p, me.p0) || near(*p, me.p1))
            })
    };
    face_edges
        .iter()
        .enumerate()
        .filter(|(_, es)| es.iter().any(|&x| touches(x)))
        .map(|(f, _)| f as u32)
        .collect()
}

/// Add the notes of `failures` to the diagnostics they belong to, naming
/// each failing edge by the reference writer. `k` is the kernel the
/// evaluation ran with.
pub(crate) fn add_notes(
    k: &mut dyn Kernel,
    src: &str,
    opts: &Options,
    failures: &[RoundFailure],
    diags: &mut [Diagnostic],
) {
    for f in failures {
        let Some(d) = diags
            .iter_mut()
            .find(|d| d.range == f.range && d.message == f.message && d.notes.is_empty())
        else {
            continue;
        };
        let what = if f.edges == 1 { "edge" } else { "edges" };
        if f.too_many {
            d.notes.push(format!(
                "{} {what}: more than {MAX_RETRY}, so they were not retried one at a time",
                f.edges
            ));
            continue;
        }
        if f.failing.is_empty() && !f.culprits.is_empty() {
            let names = edge_names(k, src, opts, f, &f.culprits);
            let mut note = format!(
                "{} {what}; each works on its own, and the rest works without {}:",
                f.edges,
                if f.culprits.len() == 1 {
                    "this one"
                } else {
                    "any one of these"
                }
            );
            push_edges(&mut note, &f.culprits, &names);
            d.notes.push(note);
            d.help = Some(format!(
                "round {} in a {} of its own, or earlier",
                if f.culprits.len() == 1 { "it" } else { "them" },
                f.op
            ));
            continue;
        }
        if f.failing.is_empty() {
            d.notes.push(format!(
                "{} {what}; each works on its own, and leaving out any one still fails: they fail only together",
                f.edges
            ));
            d.help = Some(format!(
                "split the {} into statements for fewer edges at a time, or round some of them earlier",
                f.op
            ));
            continue;
        }
        let names = edge_names(k, src, opts, f, &f.failing);
        let mut note = format!(
            "{} {what}; {}ing them one at a time, {} fail{}:",
            f.edges,
            f.op.trim_end_matches('e'),
            if f.failing.len() == f.edges && f.edges > 1 {
                "all".to_string()
            } else {
                format!("{} of them", f.failing.len())
            },
            if f.failing.len() == 1 && f.edges == 1 {
                "s"
            } else {
                ""
            }
        );
        if f.edges == 1 {
            note = format!("1 edge; {}ing it alone fails:", f.op.trim_end_matches('e'));
        }
        push_edges(&mut note, &f.failing, &names);
        d.notes.push(note);
        if d.help.is_none() {
            let earlier = f.failing.iter().any(|e| !e.meets.is_empty());
            d.help = Some(if earlier {
                format!(
                    "try a smaller size, or round these edges before the {} they meet",
                    f.failing
                        .iter()
                        .flat_map(|e| e.meets.iter().map(|m| m.0))
                        .next()
                        .unwrap_or("fillet")
                )
            } else {
                "try a smaller size, or round these edges earlier".into()
            });
        }
    }
    // T14: the remedies try these rewrites and verify them
    for f in failures {
        if let Some(d) = diags
            .iter_mut()
            .find(|d| d.range == f.range && d.message == f.message)
        {
            d.help = Some(match d.help.take() {
                Some(h) => format!("{h}; `{REMEDIES}` tries other orders and sizes"),
                None => format!("`{REMEDIES}` tries other orders and sizes"),
            });
        }
    }
}

/// The command the help points to.
const REMEDIES: &str = "makeshift remedies FILE";

/// One line per edge: its name (or index), a point, the earlier
/// fillets it meets.
fn push_edges(note: &mut String, edges: &[FailEdge], names: &[Option<String>]) {
    for (i, e) in edges.iter().enumerate() {
        let mut line = match names.get(i).cloned().flatten() {
            Some(n) => format!("\n`{n}` at {}", point(e.mid)),
            None => format!("\nedge {} at {}", e.index, point(e.mid)),
        };
        for (op, l, size) in &e.meets {
            if size.is_empty() {
                line.push_str(&format!(", meets the faces of the `{op}` at line {l}"));
            } else {
                line.push_str(&format!(
                    ", meets the faces of the `{op}` at line {l} ({size})"
                ));
            }
        }
        note.push_str(&line);
    }
}

fn point(p: [f64; 3]) -> String {
    let n = |v: f64| {
        let r = (v * 1000.0).round() / 1000.0;
        format!("{:.3}", if r == 0.0 { 0.0 } else { r })
    };
    format!("({}, {}, {})", n(p[0]), n(p[1]), n(p[2]))
}

/// The writer's names for the failing edges (`None`: not named better than
/// a pick, or the cut-off source doesn't give the op's input).
fn edge_names(
    k: &mut dyn Kernel,
    src: &str,
    opts: &Options,
    f: &RoundFailure,
    edges: &[FailEdge],
) -> Vec<Option<String>> {
    let none = vec![None; edges.len()];
    let parse = makeshift_syntax::parse(src);
    let Some(node) = parse
        .syntax()
        .descendants()
        .filter_map(ast::Command::cast)
        .find(|c| trim(c.syntax()) == f.range)
    else {
        return none;
    };
    let Some((body, stmt)) = crate::suggest::body_statement(node.syntax()) else {
        return none;
    };
    if body != f.body {
        return none;
    }
    let start = usize::from(stmt.start());
    let cut = src[..start].rfind('\n').map_or(0, |i| i + 1);
    let prefix = &src[..cut];
    let Ok((outcome, _)) = crate::run_with(k, prefix, opts, None, false) else {
        return none;
    };
    let Some(bi) = outcome.bodies.iter().position(|b| b.name == body) else {
        return none;
    };
    let Some(shape) = outcome.bodies[bi].shape else {
        return none;
    };
    // the same shape as the op's input: same edges at the same places
    let Ok(infos) = k.edges(shape) else {
        return none;
    };
    let same = infos.len() == f.input_edges
        && edges.iter().all(|e| {
            infos
                .get(e.index as usize)
                .is_some_and(|i| (0..3).all(|c| (i.mid[c] - e.mid[c]).abs() < 1e-6))
        });
    if !same {
        return none;
    }
    let sets: Vec<Vec<u32>> = edges.iter().map(|e| vec![e.index]).collect();
    match refwriter::write_references(k, prefix, &outcome, bi, &sets) {
        Ok(v) => v
            .into_iter()
            .map(|r| {
                r.ok()
                    .filter(|w| w.stability != Stability::Pick && w.bindings.is_empty())
                    .map(|w| w.reference)
            })
            .collect(),
        Err(_) => none,
    }
}
