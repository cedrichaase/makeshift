//! The `reference` statement (spec §7.2, ADR 0008): a body declares the
//! solid of a model file it is meant to reproduce. Evaluation only records
//! it ([`ReferenceDecl`]): the file is never read, and nothing about the
//! body changes, so every output is the same with or without it.

use std::path::PathBuf;

use makeshift_kernel::{ShapeId, Transform};
use makeshift_syntax::TextRange;
use makeshift_syntax::ast::Expr;

use crate::diag::{Diagnostic, EResult, err};
use crate::eval::{Args, Evaluator, erange};
use crate::value::{Dim, Value};

/// `tol:` when the statement doesn't give one (spec §7.2).
pub const DEFAULT_TOL: f64 = 0.05;

/// One evaluated `reference` statement.
#[derive(Clone, Debug)]
pub struct ReferenceDecl {
    /// Index into [`crate::Outcome::bodies`].
    pub body: usize,
    pub body_name: String,
    /// The subject as written.
    pub file: String,
    /// The file resolved against [`crate::Options::base_dir`] (`None` for a
    /// relative name in unsaved text). It is not checked to exist.
    pub path: Option<PathBuf>,
    /// `solid:` (1-based), if given.
    pub solid: Option<usize>,
    /// `product:`, if given.
    pub product: Option<String>,
    /// `rotate:` in radians, applied about the origin, x then y then z.
    pub rotate: [f64; 3],
    /// `move:` in mm, applied after `rotate:`.
    pub move_by: [f64; 3],
    /// `tol:` in mm.
    pub tol: f64,
    /// `except:`: each face reference as written, with the faces it names
    /// in the body's state at the statement.
    pub except: Vec<ExceptRef>,
    /// The whole statement.
    pub range: TextRange,
    /// 1-based line of the statement.
    pub line: u32,
    /// The body's timeline step the statement sees (its state there).
    pub step: usize,
    /// That state's shape. It is a step of the body's timeline
    /// ([`crate::Body::timeline`]), so it lives as long as the outcome.
    pub shape: ShapeId,
    /// The steps of the body after the statement, for showing the
    /// reference with the final body (spec §7.2: rigid moves carry it).
    pub after: Vec<AfterStep>,
}

impl ReferenceDecl {
    /// The faces of `except:`, merged and sorted.
    pub fn except_faces(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self
            .except
            .iter()
            .flat_map(|e| e.faces.iter().copied())
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// The rigid transforms (`move`, `rotate`) after the statement, in
    /// order: what carries the reference to the final body for display.
    /// Other steps change the shape, not the frame, and are skipped
    /// (`scale` and `mirror` are listed in [`ReferenceDecl::after`] as
    /// [`AfterStep::Other`]; a viewer says the reference doesn't follow
    /// them, concept §4.4).
    pub fn carried(&self) -> Vec<Transform> {
        self.after
            .iter()
            .filter_map(|a| match a {
                AfterStep::Rigid { transforms, .. } => Some(transforms.clone()),
                AfterStep::Other { .. } => None,
            })
            .flatten()
            .collect()
    }
}

/// One `except:` element.
#[derive(Clone, Debug, PartialEq)]
pub struct ExceptRef {
    pub text: String,
    pub range: TextRange,
    /// Face indices of the state at the statement, sorted.
    pub faces: Vec<u32>,
}

/// A body step after a `reference` statement.
#[derive(Clone, Debug, PartialEq)]
pub enum AfterStep {
    /// `move` or `rotate`: the transforms it applied, in order.
    Rigid {
        op: &'static str,
        line: u32,
        transforms: Vec<Transform>,
    },
    /// Any other feature.
    Other { op: &'static str, line: u32 },
}

/// A recorded statement before the body's later steps are known.
#[derive(Clone, Debug)]
pub(crate) struct ReferenceRec {
    pub decl: ReferenceDecl,
}

impl Evaluator<'_> {
    pub(crate) fn reference(&mut self, args: Args) -> EResult<Value> {
        let Some(body) = self.current_body().filter(|_| self.sketch_mut().is_none()) else {
            return err(
                "`reference` declares the model a body reproduces, so it must be inside a `body` block",
                args.head_range,
            );
        };
        self.check_ref_labels(&args)?;
        let file = match &args.subject {
            Some((Value::Str(s), _)) => s.to_string(),
            Some((o, r)) => {
                return err(
                    format!(
                        "`reference` takes a file name in quotes, found {}",
                        o.type_name()
                    ),
                    *r,
                );
            }
            None => {
                return err(
                    "`reference` needs the model file: `reference \"part.step\" solid: 1`",
                    args.head_range,
                );
            }
        };
        let solid = match args.get("solid") {
            Some((v, r)) => {
                let n = self.to_count(v, r)?;
                if n == 0 {
                    return err("`solid:` counts from 1", r);
                }
                Some(n)
            }
            None => None,
        };
        let product = match args.get("product") {
            Some((Value::Str(s), _)) => Some(s.to_string()),
            Some((o, r)) => {
                return err(
                    format!("`product:` takes a name in quotes, found {}", o.type_name()),
                    r,
                );
            }
            None => None,
        };
        if let (Some(_), Some((_, r))) = (solid, args.get("product")) {
            return Err(Box::new(
                Diagnostic::error("`solid:` and `product:` both pick the solid; give one", r)
                    .with_help("`solid: N` counts solids in file order, `product:` names one"),
            ));
        }
        let rotate = match args.get("rotate") {
            Some((v, r)) => {
                let t = self.tuple_n(v, 3, r, "rotate:")?;
                [
                    self.to_angle(&t[0], r)?,
                    self.to_angle(&t[1], r)?,
                    self.to_angle(&t[2], r)?,
                ]
            }
            None => [0.0; 3],
        };
        let move_by = match args.get("move") {
            Some((v, r)) => match v {
                Value::Tuple(t) if t.len() == 3 => self.to_vec3(v, r)?,
                _ => {
                    return err(
                        format!("`move:` takes (x, y, z), found {}", v.type_name()),
                        r,
                    );
                }
            },
            None => [0.0; 3],
        };
        let tol = match args.get("tol") {
            Some((v, r)) => {
                if let Value::Num(n) = v
                    && n.dim != Dim::LENGTH
                {
                    return err(
                        format!("unit error: `tol:` is a length, found {}", n.dim.name()),
                        r,
                    );
                }
                let t = self.to_length(v, r)?;
                if !(t > 0.0) {
                    return err("`tol:` must be positive", r);
                }
                t
            }
            None => DEFAULT_TOL,
        };
        let Some(step) = self.bodies[body].last_step() else {
            return err(
                format!(
                    "body `{}` has no material yet: a `reference` is compared with the body as it is at the statement",
                    self.bodies[body].name
                ),
                args.head_range,
            );
        };
        let except = match args.labels.iter().find(|l| l.name == "except") {
            Some(l) => self.except_refs(body, &l.value, l.range, &l.expr)?,
            None => Vec::new(),
        };
        let path = crate::svg::resolve(&file, self.base_dir.as_deref()).ok();
        let shape = self.bodies[body].timeline.steps[step].shape;
        let decl = ReferenceDecl {
            body,
            body_name: self.bodies[body].name.clone(),
            file,
            path,
            solid,
            product,
            rotate,
            move_by,
            tol,
            except,
            range: args.range,
            line: self.line_of(args.range),
            step,
            shape,
            after: Vec::new(),
        };
        self.references.push(ReferenceRec { decl });
        Ok(Value::None)
    }

    fn check_ref_labels(&self, args: &Args) -> EResult<()> {
        let sig = makeshift_syntax::signatures::signature("reference").expect("signature");
        for l in &args.labels {
            if !sig.labels.contains(&l.name.as_str()) {
                return self.unknown_label(&l.name, "reference", l.name_range);
            }
        }
        Ok(())
    }

    /// `except:` as face sets of `body` at its current state: one face set
    /// or a list of them.
    fn except_refs(
        &self,
        body: usize,
        v: &Value,
        r: TextRange,
        e: &Expr,
    ) -> EResult<Vec<ExceptRef>> {
        let exprs: Vec<Option<Expr>> = match e {
            Expr::List(l) => l.elements().map(Some).collect(),
            _ => Vec::new(),
        };
        let items: Vec<(Value, TextRange, String)> = match v {
            Value::List(l) => l
                .iter()
                .enumerate()
                .map(|(i, x)| {
                    let range = exprs.get(i).cloned().flatten().map_or(r, |ex| erange(&ex));
                    (x.clone(), range, self.text(range).to_string())
                })
                .collect(),
            other => vec![(other.clone(), r, self.text(r).to_string())],
        };
        let mut out = Vec::new();
        for (x, range, text) in items {
            match &x {
                Value::Faces(fs) if fs.body == body => {
                    let now = self.faces_now(fs, range)?;
                    let mut faces = now.faces;
                    faces.sort_unstable();
                    faces.dedup();
                    out.push(ExceptRef { text, range, faces });
                }
                Value::Faces(_) => {
                    return err(
                        "`except:` takes faces of the body the reference is in",
                        range,
                    );
                }
                o => {
                    return err(
                        format!("`except:` takes faces, found {}", o.type_name()),
                        range,
                    );
                }
            }
        }
        Ok(out)
    }

    /// Records the transforms of a `move` / `rotate` step for
    /// [`AfterStep::Rigid`].
    pub(crate) fn note_rigid(&mut self, body: usize, transforms: Vec<Transform>) {
        if let Some(step) = self.bodies[body].last_step() {
            self.rigid_steps.insert((body, step), transforms);
        }
    }

    /// The recorded statements with the steps after each.
    pub(crate) fn reference_decls(&mut self) -> Vec<ReferenceDecl> {
        let recs = std::mem::take(&mut self.references);
        recs.into_iter()
            .map(|r| {
                let mut d = r.decl;
                let b = &self.bodies[d.body];
                d.after = (d.step + 1..b.timeline.steps.len())
                    .filter_map(|s| {
                        let m = b.meta.get(s)?;
                        Some(match self.rigid_steps.get(&(d.body, s)) {
                            Some(t) => AfterStep::Rigid {
                                op: m.op,
                                line: m.line,
                                transforms: t.clone(),
                            },
                            None => AfterStep::Other {
                                op: m.op,
                                line: m.line,
                            },
                        })
                    })
                    .collect();
                d
            })
            .collect()
    }
}

/// What a face of a body state is called, for reports (`compare`, concept
/// §3.5): the most stable reference to it in the final body and the
/// statement that made it.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceName {
    /// A verified generator name or selector naming exactly these faces in
    /// the body's final shape ([`crate::refwriter::write_face_references`]),
    /// if there is one.
    pub reference: Option<String>,
    /// Lazy bindings the reference needs (spec §13): (line, text to insert
    /// at the start of that statement).
    pub needs: Vec<(u32, String)>,
    /// The feature that made the face: its op and line.
    pub made_by: Option<(&'static str, u32)>,
    /// The faces of the final body they became (empty: a later feature
    /// removed them).
    pub final_faces: Vec<u32>,
}

/// Names for face sets of `outcome.bodies[body]` at timeline step `step`
/// (e.g. a `reference` statement's state). `k` must be the kernel the
/// outcome was evaluated with, `src` its source. Never fails: what can't
/// be named is `None`.
pub fn name_faces(
    k: &mut dyn makeshift_kernel::Kernel,
    src: &str,
    outcome: &crate::Outcome,
    body: usize,
    step: usize,
    sets: &[Vec<u32>],
) -> Vec<FaceName> {
    let Some(b) = outcome.bodies.get(body) else {
        return sets.iter().map(|_| unnamed()).collect();
    };
    let steps = &b.timeline.steps;
    if step >= steps.len() {
        return sets.iter().map(|_| unnamed()).collect();
    }
    let made = made_by(&*k, b, step);
    // forward to the final shape
    let finals: Vec<Vec<u32>> = sets
        .iter()
        .map(|set| {
            let mut f = set.clone();
            for s in &steps[step + 1..] {
                if let Some(h) = &s.body_history {
                    f.retain(|&x| (x as usize) < h.faces.len());
                    f = h.map_faces(&f);
                }
            }
            f
        })
        .collect();
    let wanted: Vec<Vec<u32>> = finals.iter().filter(|f| !f.is_empty()).cloned().collect();
    let written = if wanted.is_empty() {
        Vec::new()
    } else {
        crate::refwriter::write_face_references(k, src, outcome, body, &wanted).unwrap_or_default()
    };
    let lines = makeshift_syntax::LineIndex::new(src);
    let mut wi = 0;
    sets.iter()
        .zip(&finals)
        .map(|(set, fin)| {
            let made_by = set
                .iter()
                .filter_map(|&f| made.get(f as usize).copied().flatten())
                .min_by_key(|&(_, line)| line);
            let mut n = FaceName {
                reference: None,
                needs: Vec::new(),
                made_by,
                final_faces: fin.clone(),
            };
            if !fin.is_empty() {
                if let Some(Ok(w)) = written.get(wi) {
                    n.reference = Some(w.reference.clone());
                    n.needs = w
                        .bindings
                        .iter()
                        .map(|bi| (lines.line(bi.at) as u32 + 1, bi.text.clone()))
                        .collect();
                }
                wi += 1;
            }
            n
        })
        .collect()
}

fn unnamed() -> FaceName {
    FaceName {
        reference: None,
        needs: Vec::new(),
        made_by: None,
        final_faces: Vec::new(),
    }
}

/// For each face of the body's state at `step`: the feature that made it.
/// A generated face is its generator's (spec §8 origins); any other face
/// belongs to the step where it first appears without coming from an
/// earlier face (a boolean's tool faces: the `subtract`).
fn made_by(
    k: &dyn makeshift_kernel::Kernel,
    b: &crate::Body,
    step: usize,
) -> Vec<Option<(&'static str, u32)>> {
    let steps = &b.timeline.steps[..=step];
    let meta = |s: usize| b.meta.get(s).map(|m| (m.op, m.line));
    // where each face first appeared
    let mut born: Vec<Option<usize>> = Vec::new();
    for (i, s) in steps.iter().enumerate() {
        let n = k.faces(s.shape).map(|f| f.len()).unwrap_or(0);
        let mut next: Vec<Option<usize>> = vec![None; n];
        if let Some(h) = &s.body_history {
            for (f, from) in born.iter().enumerate() {
                if f >= h.faces.len() {
                    continue;
                }
                for d in h.map_faces(&[f as u32]) {
                    if let Some(slot) = next.get_mut(d as usize)
                        && (slot.is_none() || *slot > *from)
                    {
                        *slot = *from;
                    }
                }
            }
        }
        for slot in &mut next {
            if slot.is_none() {
                *slot = Some(i);
            }
        }
        born = next;
    }
    let truncated = makeshift_kernel::naming::Timeline {
        steps: steps.to_vec(),
    };
    let origins = truncated.face_origins(k).unwrap_or_default();
    born.iter()
        .enumerate()
        .map(|(f, bs)| {
            let s = origins
                .get(f)
                .and_then(|o| o.iter().map(|o| o.step).min())
                .or(*bs)?;
            meta(s)
        })
        .collect()
}

/// A rewrite of a `reference` statement's pose (`makeshift align`, concept
/// §3.7): the statement with new `rotate:` and `move:` values, formatted.
#[derive(Clone, Debug, PartialEq)]
pub struct PoseRewrite {
    /// The whole source with the rewrite applied.
    pub text: String,
    /// The changes as whole-line edits of the original source.
    pub edits: Vec<crate::intent::Edit>,
    /// The statement as it will read (formatted, dedented).
    pub code: String,
}

/// Set the `rotate:` and `move:` labels of the `reference` statement at
/// `stmt` (its [`ReferenceDecl::range`]) to the given source texts. A label
/// whose new value is `None` (a zero pose part) is removed when present and
/// not added otherwise. Only the statement is reformatted.
pub fn pose_rewrite(
    src: &str,
    stmt: TextRange,
    rotate: Option<&str>,
    move_by: Option<&str>,
) -> Result<PoseRewrite, String> {
    use crate::intent::{Edit, apply_edits, dedent, line_hunks, shifted_ranges};
    use makeshift_syntax::ast::{self, AstNode};
    let parse = makeshift_syntax::parse(src);
    let cmd = parse
        .syntax()
        .descendants()
        .filter_map(ast::Command::cast)
        .find(|c| {
            c.head().is_some_and(|h| h.text() == "reference")
                && crate::eval::trim(c.syntax()).intersect(stmt).is_some()
        })
        .ok_or("no `reference` statement there")?;
    let range = crate::eval::trim(cmd.syntax());
    let mut edits = Vec::new();
    for (name, value) in [("rotate", rotate), ("move", move_by)] {
        let label = cmd
            .labels()
            .find(|l| l.name().is_some_and(|n| n.text() == name));
        match (label, value) {
            (Some(l), Some(v)) => {
                let r = l
                    .value()
                    .map(|e| crate::eval::erange(&e))
                    .ok_or_else(|| format!("`{name}:` has no value"))?;
                edits.push(Edit {
                    range: r,
                    insert: v.to_string(),
                });
            }
            (Some(l), None) => {
                // the label and the space before it
                let r = crate::eval::trim(l.syntax());
                let start = src[..usize::from(r.start())].trim_end().len();
                edits.push(Edit {
                    range: TextRange::new((start as u32).into(), r.end()),
                    insert: String::new(),
                });
            }
            (None, Some(v)) => edits.push(Edit {
                range: TextRange::empty(range.end()),
                insert: format!(" {name}: {v}"),
            }),
            (None, None) => {}
        }
    }
    edits.sort_by_key(|e| e.range.start());
    if edits.is_empty() {
        return Ok(PoseRewrite {
            text: src.to_string(),
            edits: Vec::new(),
            code: dedent(&src[range]),
        });
    }
    let raw = apply_edits(src, &edits);
    let mut touched = shifted_ranges(&edits);
    // the whole statement, so the formatter lays its labels out again
    let delta: i64 = edits
        .iter()
        .map(|e| e.insert.len() as i64 - i64::from(u32::from(e.range.len())))
        .sum();
    let end = (i64::from(u32::from(range.end())) + delta) as u32;
    touched.push(TextRange::new(range.start(), end.into()));
    let text = makeshift_fmt::format_ranges_text(&raw, &touched)
        .map_err(|e| format!("the rewritten statement doesn't format: {e:?}"))?;
    let hunks = line_hunks(src, &text);
    let code = hunks
        .iter()
        .find(|e| e.range.start() <= range.end() && range.start() <= e.range.end())
        .map(|e| dedent(&e.insert))
        .unwrap_or_default();
    Ok(PoseRewrite {
        text,
        edits: hunks,
        code,
    })
}
