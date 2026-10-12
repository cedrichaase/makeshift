//! Sketch constraints (spec §6.5) by re-evaluation.
//!
//! Every `~hint` in a sketch block is an unknown (one per scalar component).
//! The block is evaluated with trial values for all unknowns; `constrain`
//! statements contribute residuals. Levenberg–Marquardt, started at the
//! hints, drives the residuals to zero. Damped steps from the hints are
//! (near) minimum-norm, so among the solutions the one closest to the hints
//! is found, which keeps under-constrained sketches deterministic.

use makeshift_kernel::Vec2;
use makeshift_syntax::ast::{self, AstNode, Expr};
use makeshift_syntax::{SyntaxKind, TextRange};

use crate::diag::{Diagnostic, EResult, err};
use crate::eval::Lit;
use crate::eval::{Ctx, Evaluator, Scope, SketchBuilder, erange};
use crate::geom::Frame;
use crate::sketch::{NumLit, Props};
use crate::value::{Dim, Num, Value};

/// State of a trial evaluation.
#[derive(Default)]
pub(crate) struct Solve {
    /// Trial values (`None`: collect the hints).
    pub values: Option<Vec<f64>>,
    pub cursor: usize,
    pub hints: Vec<f64>,
    /// One per unknown: the literal it was written as, if plain (§13).
    pub lits: Vec<Option<NumLit>>,
    pub residuals: Vec<f64>,
    /// One per residual: the constraint that produced it.
    pub sources: Vec<TextRange>,
}

/// A solved sketch (§6.5), for the GUI: every unknown with its hint and
/// solved value, and the remaining degrees of freedom.
#[derive(Clone, Debug, PartialEq)]
pub struct Solution {
    pub unknowns: Vec<Unknown>,
    /// Unknowns minus the rank of the constraint Jacobian at the solution.
    pub dof: usize,
}

/// One scalar unknown (a component of a `~` hint).
#[derive(Clone, Debug, PartialEq)]
pub struct Unknown {
    /// The hint's literal (digits range, value in mm, mm per unit) when the
    /// hint is a plain length or number; `None` for computed hints and angles.
    pub lit: Option<NumLit>,
    /// The value the hint was written as.
    pub hint: f64,
    /// The solved value (mm for lengths).
    pub value: f64,
    /// The constraints leave this unknown free to move (it has a component
    /// in the Jacobian's null space).
    pub free: bool,
}

pub(crate) fn has_constraints(b: &ast::Block) -> bool {
    b.syntax()
        .descendants()
        .any(|n| n.kind() == SyntaxKind::CONSTRAIN_STMT)
}

/// Constraint predicates (§6.5) and their parameter names, which also
/// serve as labels (`symmetric(a, b, about: l)`).
pub(crate) const PREDICATES: &[(&str, &[&str])] = &[
    ("horizontal", &["l"]),
    ("vertical", &["l"]),
    ("parallel", &["a", "b"]),
    ("perpendicular", &["a", "b"]),
    ("tangent", &["a", "b"]),
    ("coincident", &["p", "q"]),
    ("on", &["p", "curve"]),
    ("equal", &["a", "b"]),
    ("concentric", &["a", "b"]),
    ("midpoint", &["p", "l"]),
    ("symmetric", &["a", "b", "about"]),
];

#[allow(clippy::needless_range_loop)]
fn solve_linear(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for c in 0..n {
        let p = (c..n).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))?;
        if a[p][c].abs() < 1e-300 {
            return None;
        }
        a.swap(c, p);
        b.swap(c, p);
        for r in c + 1..n {
            let f = a[r][c] / a[c][c];
            if f != 0.0 {
                for k in c..n {
                    a[r][k] -= f * a[c][k];
                }
                b[r] -= f * b[c];
            }
        }
    }
    let mut x = vec![0.0; n];
    for c in (0..n).rev() {
        let s: f64 = (c + 1..n).map(|k| a[c][k] * x[k]).sum();
        x[c] = (b[c] - s) / a[c][c];
    }
    Some(x)
}

/// Remaining degrees of freedom of an `m × n` Jacobian (n − rank), and for
/// each unknown whether the null space moves it. Gaussian elimination with
/// full pivoting; entries below a tolerance relative to the largest count
/// as zero (the Jacobian is a finite difference).
pub(crate) fn freedom(jac: &[Vec<f64>], n: usize) -> (usize, Vec<bool>) {
    let mut a: Vec<Vec<f64>> = jac.to_vec();
    let m = a.len();
    let scale = a
        .iter()
        .flatten()
        .fold(0.0f64, |acc, v| acc.max(v.abs()))
        .max(1e-300);
    let tol = 1e-6 * scale;
    let mut cols: Vec<usize> = (0..n).collect();
    let mut rank = 0;
    while rank < m.min(n) {
        // largest remaining entry
        let mut best = (0.0, rank, rank);
        for (i, row) in a.iter().enumerate().skip(rank) {
            for (c, v) in row.iter().enumerate().skip(rank) {
                if v.abs() > best.0 {
                    best = (v.abs(), i, c);
                }
            }
        }
        if best.0 <= tol {
            break;
        }
        a.swap(rank, best.1);
        for row in a.iter_mut() {
            row.swap(rank, best.2);
        }
        cols.swap(rank, best.2);
        let p = a[rank][rank];
        for v in a[rank].iter_mut() {
            *v /= p;
        }
        let pivot_row = a[rank].clone();
        for (i, row) in a.iter_mut().enumerate() {
            if i != rank && row[rank] != 0.0 {
                let f = row[rank];
                for (v, pv) in row.iter_mut().zip(&pivot_row) {
                    *v -= f * pv;
                }
            }
        }
        rank += 1;
    }
    // Null-space basis: one vector per free (non-pivot) column k, with
    // x_k = 1 and pivot unknowns x_i = -a[i][k].
    let mut free = vec![false; n];
    for k in rank..n {
        free[cols[k]] = true;
        for i in 0..rank {
            if a[i][k].abs() > 1e-6 {
                free[cols[i]] = true;
            }
        }
    }
    (n - rank, free)
}

fn norm2(r: &[f64]) -> f64 {
    r.iter().map(|v| v * v).sum()
}

impl Evaluator<'_> {
    /// `~expr` (§6.5): a hinted value, or the solver's trial value.
    pub(crate) fn hint(&mut self, v: Value, range: TextRange, operand: &Expr) -> EResult<Value> {
        if self.solve.is_none() {
            return Ok(v);
        }
        let lits: Vec<Option<NumLit>> = match Lit::of(operand) {
            Some(Lit::Num {
                range,
                value,
                unit_mm,
                ..
            }) => vec![Some((range, value, unit_mm))],
            Some(Lit::Tuple(parts)) => parts
                .into_iter()
                .map(|p| match p {
                    Some(Lit::Num {
                        range,
                        value,
                        unit_mm,
                        ..
                    }) => Some((range, value, unit_mm)),
                    _ => None,
                })
                .collect(),
            None => Vec::new(),
        };
        let first = self.solve.as_ref().map_or(0, |s| s.lits.len());
        let out = self.hint_value(v, range)?;
        if let Some(s) = self.solve.as_mut() {
            let n = s.hints.len() - first;
            for i in 0..n {
                s.lits.push(if lits.len() == n { lits[i] } else { None });
            }
        }
        Ok(out)
    }

    fn hint_value(&mut self, v: Value, range: TextRange) -> EResult<Value> {
        match v {
            Value::Num(n) => {
                let s = self.solve.as_mut().expect("solve");
                s.hints.push(n.v);
                let out = match &s.values {
                    Some(vals) => {
                        let Some(&x) = vals.get(s.cursor) else {
                            return err("the sketch changed shape while solving", range);
                        };
                        x
                    }
                    None => n.v,
                };
                s.cursor += 1;
                Ok(Value::Num(Num { v: out, dim: n.dim }))
            }
            Value::Tuple(t) => {
                let mut out = Vec::new();
                for x in t.iter() {
                    out.push(self.hint_value(x.clone(), range)?);
                }
                Ok(Value::Tuple(std::rc::Rc::new(out)))
            }
            o => err(
                format!(
                    "a `~` hint must be a number, length, angle or point, found {}",
                    o.type_name()
                ),
                range,
            ),
        }
    }

    fn line_of_value(&self, v: &Value, r: TextRange) -> EResult<(Vec2, Vec2)> {
        match v {
            Value::Entity(e) => match e.props {
                Props::Line { a, b } => Ok((a, b)),
                _ => err(format!("expected a line, found a {}", e.kind), r),
            },
            o => err(format!("expected a line, found {}", o.type_name()), r),
        }
    }

    fn circle_of_value(&self, v: &Value, r: TextRange) -> EResult<(Vec2, f64)> {
        match v {
            Value::Entity(e) => match e.props {
                Props::Circle { c, r } | Props::Arc { c, r, .. } => Ok((c, r)),
                _ => err(format!("expected a circle or arc, found a {}", e.kind), r),
            },
            o => err(
                format!("expected a circle or arc, found {}", o.type_name()),
                r,
            ),
        }
    }

    /// The point pairs `symmetric(a, b, about: l)` mirrors: two points, or
    /// the start points and the end points of two lines.
    fn symmetric_pairs(
        &self,
        a: &(Value, TextRange),
        b: &(Value, TextRange),
    ) -> EResult<Vec<(Vec2, Vec2)>> {
        let is_line =
            |v: &Value| matches!(v, Value::Entity(e) if matches!(e.props, Props::Line { .. }));
        match (is_line(&a.0), is_line(&b.0)) {
            (true, true) => {
                let (a0, a1) = self.line_of_value(&a.0, a.1)?;
                let (b0, b1) = self.line_of_value(&b.0, b.1)?;
                Ok(vec![(a0, b0), (a1, b1)])
            }
            (false, false) => Ok(vec![(
                self.to_point2(&a.0, a.1, None)?,
                self.to_point2(&b.0, b.1, None)?,
            )]),
            _ => err("`symmetric` takes two points or two lines", a.1.cover(b.1)),
        }
    }

    fn residual(&mut self, v: f64, src: TextRange) {
        if let Some(s) = self.solve.as_mut() {
            s.residuals.push(v);
            s.sources.push(src);
        }
    }

    /// Evaluates a `constrain` statement into residuals.
    pub(crate) fn constrain(&mut self, c: &ast::Constrain, range: TextRange) -> EResult<()> {
        if self.solve.is_none() {
            return err("`constrain` is only meaningful inside a sketch", range);
        }
        let Some(e) = c.expr() else { return Ok(()) };
        match &e {
            Expr::Bin(b) if b.op().is_some_and(|o| o.kind() == SyntaxKind::EQ2) => {
                let (Some(l), Some(r)) = (b.lhs(), b.rhs()) else {
                    return Ok(());
                };
                let lv = self.expr(&l)?;
                let rv = self.expr(&r)?;
                self.relation(lv, rv, range)
            }
            Expr::Call(call) => {
                let name = match call.callee() {
                    Some(Expr::NameRef(n)) => n.ident().map(|t| t.text().to_string()),
                    _ => None,
                };
                let Some((name, params)) =
                    name.and_then(|n| PREDICATES.iter().find(|(p, _)| *p == n).copied())
                else {
                    return err(
                        format!(
                            "`constrain` takes `a == b` or a predicate ({})",
                            PREDICATES
                                .iter()
                                .map(|(p, _)| *p)
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                        erange(&e),
                    );
                };
                // positional arguments fill the parameters in order; labelled
                // ones go by name, in any order after them
                let mut slots: Vec<Option<(Value, TextRange)>> = vec![None; params.len()];
                let mut next = 0;
                if let Some(al) = call.arg_list() {
                    for a in al.args() {
                        match a {
                            ast::Arg::Positional(x) => {
                                let r = erange(&x);
                                if next >= params.len() {
                                    return err(
                                        format!(
                                            "`{name}` takes {} argument(s): {}",
                                            params.len(),
                                            params.join(", ")
                                        ),
                                        r,
                                    );
                                }
                                slots[next] = Some((self.expr(&x)?, r));
                                next += 1;
                            }
                            ast::Arg::Labelled(l) => {
                                let r = l.syntax().text_range();
                                let label =
                                    l.name().map(|t| t.text().to_string()).unwrap_or_default();
                                let Some(i) = params.iter().position(|p| *p == label) else {
                                    let mut d = Diagnostic::error(
                                        format!("`{name}` has no argument `{label}:`"),
                                        r,
                                    );
                                    d = d.with_help(format!(
                                        "its arguments are {}",
                                        params.join(", ")
                                    ));
                                    return Err(Box::new(d));
                                };
                                if slots[i].is_some() {
                                    return err(format!("`{label}` is given twice"), r);
                                }
                                let Some(v) = l.value() else { return Ok(()) };
                                slots[i] = Some((self.expr(&v)?, erange(&v)));
                            }
                        }
                    }
                }
                let mut args = Vec::new();
                for (i, s) in slots.into_iter().enumerate() {
                    match s {
                        Some(a) => args.push(a),
                        None => {
                            return err(
                                format!("`{name}` needs `{}` ({})", params[i], params.join(", ")),
                                range,
                            );
                        }
                    }
                }
                self.predicate(name, &args, range)
            }
            _ => err(
                "`constrain` takes `a == b` or a predicate such as `horizontal(l)`",
                erange(&e),
            ),
        }
    }

    fn relation(&mut self, a: Value, b: Value, range: TextRange) -> EResult<()> {
        match (&a, &b) {
            (Value::Num(x), Value::Num(y)) => {
                let Some((_, p, q)) = Num::unify(*x, *y) else {
                    return err(
                        format!(
                            "unit error: cannot equate {} and {}",
                            x.dim.name(),
                            y.dim.name()
                        ),
                        range,
                    );
                };
                self.residual(p - q, range);
                Ok(())
            }
            (Value::Tuple(_), Value::Tuple(_)) => {
                let p = self.to_point2(&a, range, None)?;
                let q = self.to_point2(&b, range, None)?;
                self.residual(p[0] - q[0], range);
                self.residual(p[1] - q[1], range);
                Ok(())
            }
            _ => err(
                format!("cannot constrain {} == {}", a.type_name(), b.type_name()),
                range,
            ),
        }
    }

    fn predicate(
        &mut self,
        name: &str,
        args: &[(Value, TextRange)],
        range: TextRange,
    ) -> EResult<()> {
        let dir = |(a, b): (Vec2, Vec2)| {
            let d = [b[0] - a[0], b[1] - a[1]];
            let l = (d[0] * d[0] + d[1] * d[1]).sqrt().max(1e-12);
            [d[0] / l, d[1] / l]
        };
        match name {
            "symmetric" => {
                // a and b mirror each other about the line `about` (§6.5):
                // their midpoint is on it, and a→b is perpendicular to it
                let axis = self.line_of_value(&args[2].0, args[2].1)?;
                let u = dir(axis);
                for (p, q) in self.symmetric_pairs(&args[0], &args[1])? {
                    let mid = [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0];
                    let o = axis.0;
                    self.residual(u[0] * (mid[1] - o[1]) - u[1] * (mid[0] - o[0]), range);
                    self.residual((q[0] - p[0]) * u[0] + (q[1] - p[1]) * u[1], range);
                }
            }
            "horizontal" | "vertical" => {
                let (a, b) = self.line_of_value(&args[0].0, args[0].1)?;
                let k = usize::from(name == "horizontal");
                self.residual(b[k] - a[k], range);
            }
            "parallel" | "perpendicular" => {
                let d1 = dir(self.line_of_value(&args[0].0, args[0].1)?);
                let d2 = dir(self.line_of_value(&args[1].0, args[1].1)?);
                let v = if name == "parallel" {
                    d1[0] * d2[1] - d1[1] * d2[0]
                } else {
                    d1[0] * d2[0] + d1[1] * d2[1]
                };
                self.residual(v, range);
            }
            "coincident" | "concentric" | "midpoint" => {
                let p = match name {
                    "concentric" => self.circle_of_value(&args[0].0, args[0].1)?.0,
                    _ => self.to_point2(&args[0].0, args[0].1, None)?,
                };
                let q = match name {
                    "concentric" => self.circle_of_value(&args[1].0, args[1].1)?.0,
                    "midpoint" => {
                        let (a, b) = self.line_of_value(&args[1].0, args[1].1)?;
                        [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]
                    }
                    _ => self.to_point2(&args[1].0, args[1].1, None)?,
                };
                self.residual(p[0] - q[0], range);
                self.residual(p[1] - q[1], range);
            }
            "equal" => {
                let len = |ev: &Self, v: &(Value, TextRange)| -> EResult<f64> {
                    if let Ok((a, b)) = ev.line_of_value(&v.0, v.1) {
                        return Ok(((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt());
                    }
                    Ok(ev.circle_of_value(&v.0, v.1)?.1)
                };
                let (x, y) = (len(self, &args[0])?, len(self, &args[1])?);
                self.residual(x - y, range);
            }
            "tangent" | "on" => {
                // a line (or point) against a circle/arc, or two circles
                let first_line = self.line_of_value(&args[0].0, args[0].1).ok();
                let second_line = self.line_of_value(&args[1].0, args[1].1).ok();
                let dist_line = |p: Vec2, (a, b): (Vec2, Vec2)| {
                    let d = dir((a, b));
                    (p[0] - a[0]) * d[1] - (p[1] - a[1]) * d[0]
                };
                let v = if name == "on" {
                    let p = self.to_point2(&args[0].0, args[0].1, None)?;
                    match second_line {
                        Some(l) => dist_line(p, l),
                        None => {
                            let (c, r) = self.circle_of_value(&args[1].0, args[1].1)?;
                            ((p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2)).sqrt() - r
                        }
                    }
                } else {
                    match (first_line, second_line) {
                        (Some(l), None) | (None, Some(l)) => {
                            let other = if first_line.is_some() {
                                &args[1]
                            } else {
                                &args[0]
                            };
                            let (c, r) = self.circle_of_value(&other.0, other.1)?;
                            dist_line(c, l).abs() - r
                        }
                        (None, None) => {
                            let (c1, r1) = self.circle_of_value(&args[0].0, args[0].1)?;
                            let (c2, r2) = self.circle_of_value(&args[1].0, args[1].1)?;
                            ((c1[0] - c2[0]).powi(2) + (c1[1] - c2[1]).powi(2)).sqrt() - (r1 + r2)
                        }
                        (Some(_), Some(_)) => {
                            return err("`tangent` of two lines: use `parallel`", range);
                        }
                    }
                };
                self.residual(v, range);
            }
            _ => unreachable!("predicate"),
        }
        Ok(())
    }

    /// `distance(p, q)`, `angle(a, b)` and `corner(a, b)` for constraint relations.
    pub(crate) fn measure(
        &self,
        name: &str,
        args: &[(Value, TextRange)],
        range: TextRange,
    ) -> EResult<Value> {
        if args.len() != 2 {
            return err(format!("`{name}` takes 2 arguments"), range);
        }
        if name == "distance" {
            let p = self.to_point2(&args[0].0, args[0].1, None)?;
            let q = self.to_point2(&args[1].0, args[1].1, None)?;
            return Ok(Value::len(
                ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt(),
            ));
        }
        let (a1, b1) = self.line_of_value(&args[0].0, args[0].1)?;
        let (a2, b2) = self.line_of_value(&args[1].0, args[1].1)?;
        if name == "corner" {
            // inside angle at the shared end point, in [0°, 180°] (§6.5)
            let dist = |p: Vec2, q: Vec2| (p[0] - q[0]).hypot(p[1] - q[1]);
            let (s, u, v) = [
                (a1, b1, a2, b2),
                (a1, b1, b2, a2),
                (b1, a1, a2, b2),
                (b1, a1, b2, a2),
            ]
            .into_iter()
            .map(|(p, pf, q, qf)| (dist(p, q), p, pf, qf))
            .min_by(|x, y| x.0.total_cmp(&y.0))
            .map(|(d, p, pf, qf)| {
                (
                    d,
                    [pf[0] - p[0], pf[1] - p[1]],
                    [qf[0] - p[0], qf[1] - p[1]],
                )
            })
            .expect("four pairs");
            if s > 1e-6 {
                return err(
                    "`corner(a, b)` needs two lines that share an end point",
                    range,
                );
            }
            let c =
                (u[0] * v[0] + u[1] * v[1]) / ((u[0].hypot(u[1])) * (v[0].hypot(v[1]))).max(1e-300);
            return Ok(Value::Num(Num {
                v: c.clamp(-1.0, 1.0).acos(),
                dim: Dim::ANGLE,
            }));
        }
        let d1 = [b1[0] - a1[0], b1[1] - a1[1]];
        let d2 = [b2[0] - a2[0], b2[1] - a2[1]];
        let c = (d1[0] * d2[0] + d1[1] * d2[1]).abs()
            / ((d1[0].hypot(d1[1])) * (d2[0].hypot(d2[1]))).max(1e-300);
        // unsigned angle between undirected lines, in [0°, 90°] (§6.5)
        Ok(Value::Num(Num {
            v: c.min(1.0).acos(),
            dim: Dim::ANGLE,
        }))
    }

    fn trial(
        &mut self,
        block: &ast::Block,
        frame: Frame,
        on_face: bool,
        ids0: u32,
        x: Option<&[f64]>,
    ) -> EResult<(Solve, Scope, SketchBuilder)> {
        self.ids.0 = ids0;
        self.solve = Some(Solve {
            values: x.map(|v| v.to_vec()),
            ..Solve::default()
        });
        self.ctx.push(Ctx::Sketch(SketchBuilder {
            frame,
            on_face,
            items: Vec::new(),
        }));
        self.push_scope(false);
        let r = self.block(block);
        let scope = self.pop_scope();
        let Some(Ctx::Sketch(sb)) = self.ctx.pop() else {
            unreachable!("sketch context")
        };
        let s = self.solve.take().expect("solve");
        r?;
        if s.residuals.is_empty() {
            return err("no constraints", TextRange::empty(0.into()));
        }
        Ok((s, scope, sb))
    }

    /// Runs a constrained sketch block: solve, then evaluate at the solution.
    pub(crate) fn solve_sketch(
        &mut self,
        block: &ast::Block,
        frame: Frame,
        on_face: bool,
        range: TextRange,
    ) -> EResult<(Scope, SketchBuilder, Solution)> {
        let ids0 = self.ids.0;
        let (s0, _, _) = self.trial(block, frame, on_face, ids0, None)?;
        let mut x = s0.hints.clone();
        let n = x.len();
        let res = |ev: &mut Self, x: &[f64]| -> EResult<(Vec<f64>, Vec<TextRange>)> {
            let (s, _, _) = ev.trial(block, frame, on_face, ids0, Some(x))?;
            if s.cursor != x.len() {
                return err("the sketch changed shape while solving", range);
            }
            Ok((s.residuals, s.sources))
        };
        // forward-difference Jacobian
        let jacobian = |ev: &mut Self, x: &[f64], r: &[f64]| -> EResult<Vec<Vec<f64>>> {
            let m = r.len();
            let mut jac = vec![vec![0.0; x.len()]; m];
            for j in 0..x.len() {
                let h = 1e-7 * x[j].abs().max(1.0);
                let mut xp = x.to_vec();
                xp[j] += h;
                let (rp, _) = res(ev, &xp)?;
                for i in 0..m {
                    jac[i][j] = (rp[i] - r[i]) / h;
                }
            }
            Ok(jac)
        };
        let (mut r, sources) = res(self, &x)?;
        let m = r.len();
        if n == 0 {
            if norm2(&r).sqrt() > 1e-7 {
                return Err(self.over_constrained(&r, &sources, range, 0));
            }
        } else {
            let mut lambda = 1e-3;
            for _ in 0..200 {
                if r.iter().all(|v| v.abs() < 1e-11) {
                    break;
                }
                let jac = jacobian(self, &x, &r)?;
                let mut improved = false;
                for _ in 0..30 {
                    let mut a = vec![vec![0.0; n]; n];
                    let mut g = vec![0.0; n];
                    for i in 0..m {
                        for j in 0..n {
                            g[j] -= jac[i][j] * r[i];
                            for k in 0..n {
                                a[j][k] += jac[i][j] * jac[i][k];
                            }
                        }
                    }
                    for (j, row) in a.iter_mut().enumerate() {
                        row[j] += lambda;
                    }
                    let Some(dx) = solve_linear(a, g) else {
                        lambda *= 10.0;
                        continue;
                    };
                    let xn: Vec<f64> = x.iter().zip(&dx).map(|(a, b)| a + b).collect();
                    match res(self, &xn) {
                        Ok((rn, _)) if norm2(&rn) < norm2(&r) => {
                            x = xn;
                            r = rn;
                            lambda = (lambda / 3.0).max(1e-12);
                            improved = true;
                            break;
                        }
                        _ => lambda *= 4.0,
                    }
                }
                if !improved {
                    break;
                }
            }
            if r.iter().any(|v| v.abs() > 1e-7) {
                return Err(self.over_constrained(&r, &sources, range, n));
            }
        }
        let (dof, free) = if n == 0 {
            (0, Vec::new())
        } else {
            let jac = jacobian(self, &x, &r)?;
            freedom(&jac, n)
        };
        let (s, scope, sb) = self.trial(block, frame, on_face, ids0, Some(&x))?;
        let unknowns = (0..n)
            .map(|j| Unknown {
                lit: s.lits.get(j).cloned().flatten(),
                hint: s0.hints[j],
                value: x[j],
                free: free[j],
            })
            .collect();
        Ok((scope, sb, Solution { unknowns, dof }))
    }

    fn over_constrained(
        &self,
        r: &[f64],
        sources: &[TextRange],
        range: TextRange,
        n: usize,
    ) -> Box<Diagnostic> {
        let mut bad: Vec<(f64, TextRange)> = r
            .iter()
            .zip(sources)
            .filter(|(v, _)| v.abs() > 1e-7)
            .map(|(v, s)| (v.abs(), *s))
            .collect();
        bad.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut d = Diagnostic::error(
            format!(
                "the sketch constraints cannot all be satisfied ({} unknown(s), {} equation(s))",
                n,
                r.len()
            ),
            range,
        )
        .with_label("over-constrained or inconsistent")
        .with_help(
            "remove a conflicting constraint, or turn a fixed value it drives into a `~` hint",
        );
        for (v, s) in bad.into_iter().take(4) {
            d = d.with_secondary(s, format!("off by {v:.4}"));
        }
        Box::new(d)
    }
}
