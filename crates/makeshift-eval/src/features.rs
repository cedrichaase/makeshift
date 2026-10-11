//! Body features (spec §7). Each language feature may take several kernel
//! ops; their histories are composed into one timeline step, so reference
//! errors name the language feature and its line (spike recommendation 5).

use std::rc::Rc;

use makeshift_kernel::naming::compose;
use makeshift_kernel::{
    BoolOp, KernelError, OpResult, OperandHistory, Plane, Region, RegionLoop, RegionOp, Seg,
    ShapeId, Transform, Vec2, Vec3,
};
use makeshift_syntax::TextRange;

use crate::diag::{Diagnostic, EResult, err};
use crate::eval::{Args, Evaluator, LabelSource, StepMeta};
use crate::geom::{self, Frame, cross};
use crate::sketch::{self, Item, Props};
use crate::value::{FaceSet, FeatureRef, Value};

type Named = Vec<(String, Vec<u32>)>;

/// Accumulates the kernel ops of one feature.
struct Composite {
    started_empty: bool,
    shape: Option<ShapeId>,
    hist: Option<OperandHistory>,
    named: Named,
}

fn merge_named(into: &mut Named, add: Named) {
    for (k, f) in add {
        match into.iter_mut().find(|(t, _)| *t == k) {
            Some((_, v)) => {
                v.extend(f);
                v.sort_unstable();
                v.dedup();
            }
            None => into.push((k, f)),
        }
    }
}

fn map_named(named: &Named, h: &OperandHistory) -> Named {
    named
        .iter()
        .map(|(k, f)| (k.clone(), h.map_faces(f)))
        .collect()
}

impl Composite {
    fn chain(&mut self, h0: OperandHistory) {
        if self.started_empty {
            return;
        }
        self.hist = Some(match self.hist.take() {
            None => h0,
            Some(p) => compose(&p, &h0),
        });
    }

    fn tool(&mut self, ev: &mut Evaluator, op: BoolOp, tool: OpResult) -> Result<(), KernelError> {
        match self.shape {
            None => {
                self.shape = Some(tool.shape);
                self.named = tool.named;
            }
            Some(cur) => {
                let t = std::time::Instant::now();
                let r = ev.k.boolean(op, cur, tool.shape)?;
                if std::env::var_os("MAKESHIFT_TRACE").is_some() {
                    eprintln!(
                        "[trace]   boolean {op:?} {:.1} ms",
                        t.elapsed().as_secs_f64() * 1e3
                    );
                }
                let mut ops = r.history.operands.into_iter();
                let h0 = ops.next().expect("operand 0");
                let h1 = ops.next().expect("operand 1");
                let mut named = map_named(&self.named, &h0);
                merge_named(&mut named, map_named(&tool.named, &h1));
                self.named = named;
                self.chain(h0);
                self.shape = Some(r.shape);
            }
        }
        Ok(())
    }

    fn unary(&mut self, r: OpResult) {
        let mut ops = r.history.operands.into_iter();
        let h0 = ops.next().expect("operand 0");
        let mut named = map_named(&self.named, &h0);
        merge_named(&mut named, r.named);
        self.named = named;
        self.chain(h0);
        self.shape = Some(r.shape);
    }
}

enum Prof {
    Region {
        region: Region,
        frame: Frame,
        on_face: bool,
    },
    Faces(FaceSet),
}

fn anchor3(s: &str) -> Option<Vec3> {
    let mut a = [0.0; 3];
    if s == "center" {
        return Some(a);
    }
    for p in s.split('_') {
        match p {
            "left" => a[0] = -1.0,
            "right" => a[0] = 1.0,
            "front" => a[1] = -1.0,
            "back" => a[1] = 1.0,
            "bottom" => a[2] = -1.0,
            "top" => a[2] = 1.0,
            _ => return None,
        }
    }
    Some(a)
}

const ANCHORS3: &[&str] = &[
    "center",
    "bottom",
    "top",
    "left",
    "right",
    "front",
    "back",
    "bottom_left",
    "bottom_right",
    "bottom_front",
    "bottom_back",
    "top_left",
    "top_right",
    "top_front",
    "top_back",
    "left_front",
    "left_back",
    "right_front",
    "right_back",
    "bottom_left_front",
    "bottom_left_back",
    "bottom_right_front",
    "bottom_right_back",
    "top_left_front",
    "top_left_back",
    "top_right_front",
    "top_right_back",
];

impl Evaluator<'_> {
    fn kfail(&self, args: &Args, main: &[&str], e: KernelError) -> Box<Diagnostic> {
        Box::new(
            Diagnostic::error(
                format!("{} failed: {}", args.describe(&self.src, main), e.message),
                args.range,
            )
            .with_label("the geometry kernel rejected this feature"),
        )
    }

    fn composite(&self, body: usize) -> Composite {
        let shape = self.bodies[body].timeline.current();
        Composite {
            started_empty: shape.is_none(),
            shape,
            hist: None,
            named: Vec::new(),
        }
    }

    fn commit(
        &mut self,
        body: usize,
        c: Composite,
        op: &'static str,
        args: &Args,
        sides: Vec<String>,
    ) -> EResult<Value> {
        let line = self.line_of(args.range);
        let shape = c.shape.expect("feature produced a shape");
        // Near-coincident geometry can leave valid but zero-area faces that
        // break the mesh. Say so at the feature that made them.
        let slivers = |ev: &Self, s: Option<ShapeId>| {
            s.and_then(|s| ev.k.faces(s).ok())
                .map_or(0, |f| f.iter().filter(|f| f.area.abs() < 1e-6).count())
        };
        let before = slivers(self, self.bodies[body].timeline.current());
        let after = slivers(self, Some(shape));
        if after > before {
            self.warn(
                Diagnostic::warning(
                    format!("`{op}` left {} sliver face(s) of zero area", after - before),
                    args.range,
                )
                .with_label("nearly coincident geometry")
                .with_help("the exported mesh may not be watertight; avoid edges that land exactly on existing ones (e.g. reorder the features)"),
            );
        }
        if !c.started_empty {
            let invalid = KernelError {
                op,
                message: "the result is not a valid solid (BRepCheck failed)".into(),
            };
            let first = args.labels.first().map(|l| l.name.as_str());
            let d = self.kfail(args, first.as_slice(), invalid);
            self.bodies[body].unchecked.push((shape, d));
        }
        let hist = if c.started_empty { None } else { c.hist };
        let b = &mut self.bodies[body];
        b.timeline
            .push_named(&*self.k, None, op, line, shape, hist, c.named)
            .map_err(|e| self.kfail(args, &[], e))?;
        let b = &mut self.bodies[body];
        b.meta.push(StepMeta {
            op,
            line,
            range: args.range,
            sides,
            name: None,
            labels: args
                .labels
                .iter()
                .map(|l| LabelSource {
                    name: l.name.clone(),
                    range: l.range,
                    lit: l.lit.clone(),
                })
                .collect(),
            anchor: [0.0; 3],
            symmetric: false,
        });
        let step = b.meta.len() - 1;
        Ok(Value::Feature(Rc::new(FeatureRef {
            body,
            step,
            op,
            name: op.to_string(),
        })))
    }

    fn need<'x>(&self, args: &'x Args, name: &str) -> EResult<(&'x Value, TextRange)> {
        args.get(name).ok_or_else(|| {
            Box::new(Diagnostic::error(
                format!("`{}` needs `{name}:`", args.head),
                args.head_range,
            ))
        })
    }

    fn opt_len(&self, args: &Args, name: &str) -> EResult<Option<f64>> {
        args.get(name)
            .map(|(v, r)| self.to_length(v, r))
            .transpose()
    }

    fn opt_angle(&self, args: &Args, name: &str) -> EResult<Option<f64>> {
        args.get(name).map(|(v, r)| self.to_angle(v, r)).transpose()
    }

    fn opt_bool(&self, args: &Args, name: &str) -> EResult<Option<bool>> {
        args.get(name).map(|(v, r)| self.to_bool(v, r)).transpose()
    }

    fn subject<'x>(&self, args: &'x Args) -> EResult<(&'x Value, TextRange)> {
        args.subject.as_ref().map(|(v, r)| (v, *r)).ok_or_else(|| {
            Box::new(Diagnostic::error(
                format!("`{}` needs a subject", args.head),
                args.head_range,
            ))
        })
    }

    /// A length long enough to pass through the whole current body.
    fn through_len(&self, body: usize, from: Vec3) -> f64 {
        let Some(s) = self.bodies[body].timeline.current() else {
            return 1000.0;
        };
        let (lo, hi) = self.k.bbox(s).unwrap_or(([-500.0; 3], [500.0; 3]));
        let mut m: f64 = 0.0;
        for i in 0..8 {
            let c = [
                if i & 1 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 4 == 0 { lo[2] } else { hi[2] },
            ];
            m = m.max(geom::norm(geom::sub(c, from)));
        }
        m + 1.0
    }

    fn profile(&self, v: &Value, r: TextRange) -> EResult<Prof> {
        let bad = |m: String| Box::new(Diagnostic::error(m, r));
        let (items, frame, on_face) = match v {
            Value::Sketch(s) => {
                let items = s.profile_items();
                if items.is_empty() {
                    return Err(bad(format!(
                        "sketch `{}` has no profile: every entity is construction geometry or consumed",
                        s.name.as_deref().unwrap_or("?")
                    )));
                }
                (items, s.frame, s.on_face)
            }
            Value::Entity(e) => (vec![Item::Entity(e.clone())], e.frame, e.on_face.get()),
            Value::Region(rv) => (vec![Item::Region(rv.clone())], rv.frame, rv.on_face),
            Value::List(l) => {
                let mut items = Vec::new();
                let mut frame = None;
                let mut on_face = false;
                for x in l.iter() {
                    let (it, f, of) = match x {
                        Value::Entity(e) => (Item::Entity(e.clone()), e.frame, e.on_face.get()),
                        Value::Region(rv) => (Item::Region(rv.clone()), rv.frame, rv.on_face),
                        o => {
                            return Err(bad(format!(
                                "a profile list takes entities, found {}",
                                o.type_name()
                            )));
                        }
                    };
                    if frame.is_some_and(|fr| fr != f) {
                        return Err(bad(
                            "the entities of a profile must be in the same sketch".into()
                        ));
                    }
                    frame = Some(f);
                    on_face = of;
                    items.push(it);
                }
                let Some(frame) = frame else {
                    return Err(bad("the profile list is empty".into()));
                };
                (items, frame, on_face)
            }
            Value::Faces(fs) => return Ok(Prof::Faces(self.faces_now(fs, r)?)),
            Value::Feature(f) => {
                return Err(Box::new(
                    Diagnostic::error(format!("a feature ({}) is not a profile", f.op), r)
                        .with_help("name a face of it, e.g. `.end`, or a sketch"),
                ));
            }
            o => {
                return Err(bad(format!(
                    "expected a profile (sketch, entity, region or planar face), found {}",
                    o.type_name()
                )));
            }
        };
        let region = sketch::assemble(&items).map_err(bad)?;
        Ok(Prof::Region {
            region,
            frame,
            on_face,
        })
    }

    pub(crate) fn feature(&mut self, args: Args) -> EResult<Value> {
        let t = std::time::Instant::now();
        let r = self.feature_inner(&args);
        if std::env::var_os("MAKESHIFT_TRACE").is_some() {
            eprintln!(
                "[trace] line {:3} {:10} {:8.1} ms",
                self.line_of(args.range),
                args.head,
                t.elapsed().as_secs_f64() * 1e3
            );
        }
        r
    }

    fn feature_inner(&mut self, args: &Args) -> EResult<Value> {
        let body = self.current_body().expect("body context");
        match args.head.as_str() {
            "extrude" => self.extrude(body, args),
            "cut" => self.cut(body, args),
            "revolve" => self.revolve(body, args),
            "box" | "cylinder" | "sphere" => self.primitive(body, args),
            "fillet" | "chamfer" => self.round_edges(body, args),
            "shell" => self.shell(body, args),
            "hole" => self.hole(body, args),
            "mirror" => self.mirror(body, args),
            "move" | "rotate" => self.move_rotate(body, args),
            "join" | "subtract" | "intersect" => self.body_bool(body, args),
            "push" => err(
                "unsupported: `push` (direct face edits, spec §15.3) is not implemented yet",
                args.head_range,
            ),
            other => err(format!("unknown feature `{other}`"), args.head_range),
        }
    }

    fn sides_of(named: &Named) -> Vec<String> {
        named
            .iter()
            .map(|(k, _)| k.clone())
            .filter(|k| k != "start" && k != "end")
            .collect()
    }

    fn extrude(&mut self, body: usize, args: &Args) -> EResult<Value> {
        let (sv, sr) = self.subject(args)?;
        let prof = self.profile(sv, sr)?;
        let (bv, br) = self.need(args, "by")?;
        let by = self.to_length(bv, br)?;
        if by.abs() < 1e-9 {
            return err("`extrude by:` must not be zero", br);
        }
        let sym = self.opt_bool(args, "symmetric")?.unwrap_or(false);
        let draft = self.opt_angle(args, "draft")?.unwrap_or(0.0);
        let main = ["by"];
        let tool = match prof {
            Prof::Region { region, frame, .. } => {
                let (f, d) = if sym {
                    (frame.offset(-by / 2.0), by)
                } else {
                    (frame, by)
                };
                self.k.extrude_region(&f.plane(), &region, d, draft)
            }
            Prof::Faces(fs) => {
                if sym {
                    return err(
                        "unsupported: `symmetric:` when extruding a face",
                        args.range,
                    );
                }
                let shape = self.bodies[fs.body].timeline.steps[fs.step].shape;
                self.k.extrude_faces(shape, &fs.faces, by, draft)
            }
        }
        .map_err(|e| self.kfail(args, &main, e))?;
        let sides = Self::sides_of(&tool.named);
        let mut c = self.composite(body);
        c.tool(self, BoolOp::Fuse, tool)
            .map_err(|e| self.kfail(args, &main, e))?;
        let v = self.commit(body, c, "extrude", args, sides)?;
        if let Some(m) = self.bodies[body].meta.last_mut() {
            m.symmetric = sym;
        }
        Ok(v)
    }

    fn cut(&mut self, body: usize, args: &Args) -> EResult<Value> {
        if self.bodies[body].timeline.current().is_none() {
            return err(
                "`cut` before any material: the body is still empty",
                args.head_range,
            );
        }
        let (sv, sr) = self.subject(args)?;
        let prof = self.profile(sv, sr)?;
        let (dv, dr) = self.need(args, "depth")?;
        if self.opt_angle(args, "draft")?.is_some_and(|d| d != 0.0) {
            return err(
                "unsupported: `draft:` on `cut` is not implemented yet",
                args.get("draft").expect("draft").1,
            );
        }
        let Prof::Region {
            region,
            frame,
            on_face,
        } = prof
        else {
            return err(
                "unsupported: cutting with a face as the profile; sketch on the face instead",
                sr,
            );
        };
        let main = ["depth"];
        let tool = match dv {
            Value::Through => {
                let l = self.through_len(body, frame.origin);
                if on_face {
                    self.k.extrude_region(&frame.plane(), &region, -l, 0.0)
                } else {
                    // on a datum plane, `through` cuts both ways (§7.1)
                    self.k
                        .extrude_region(&frame.offset(-l).plane(), &region, 2.0 * l, 0.0)
                }
            }
            v => {
                let d = self.to_length(v, dr)?;
                if d <= 0.0 {
                    return err("`cut depth:` must be positive", dr);
                }
                self.k.extrude_region(&frame.plane(), &region, -d, 0.0)
            }
        }
        .map_err(|e| self.kfail(args, &main, e))?;
        let sides = Self::sides_of(&tool.named);
        let mut c = self.composite(body);
        c.tool(self, BoolOp::Cut, tool)
            .map_err(|e| self.kfail(args, &main, e))?;
        self.commit(body, c, "cut", args, sides)
    }

    fn revolve(&mut self, body: usize, args: &Args) -> EResult<Value> {
        let (sv, sr) = self.subject(args)?;
        let Prof::Region { region, frame, .. } = self.profile(sv, sr)? else {
            return err("unsupported: revolving a face; revolve a sketch", sr);
        };
        let (av, ar) = self.need(args, "axis")?;
        let (o, d): (Vec2, Vec2) = match av {
            Value::Symbol(s) if &**s == "u" => ([0.0, 0.0], [1.0, 0.0]),
            Value::Symbol(s) if &**s == "v" => ([0.0, 0.0], [0.0, 1.0]),
            Value::Entity(e) => match e.props {
                Props::Line { a, b } => (a, [b[0] - a[0], b[1] - a[1]]),
                _ => {
                    return err(
                        format!("`revolve axis:` takes a line, found a {}", e.kind),
                        ar,
                    );
                }
            },
            o => {
                return err(
                    format!(
                        "`revolve axis:` takes `u`, `v` or a sketch line, found {}",
                        o.type_name()
                    ),
                    ar,
                );
            }
        };
        let angle = self
            .opt_angle(args, "angle")?
            .unwrap_or(std::f64::consts::TAU);
        let tool = self
            .k
            .revolve_region(&frame.plane(), &region, o, d, angle)
            .map_err(|e| self.kfail(args, &["axis"], e))?;
        let sides = Self::sides_of(&tool.named);
        let mut c = self.composite(body);
        c.tool(self, BoolOp::Fuse, tool)
            .map_err(|e| self.kfail(args, &["axis"], e))?;
        self.commit(body, c, "revolve", args, sides)
    }

    fn radius(&self, args: &Args) -> EResult<f64> {
        match (self.opt_len(args, "d")?, self.opt_len(args, "r")?) {
            (Some(d), None) => Ok(d / 2.0),
            (None, Some(r)) => Ok(r),
            (Some(_), Some(_)) => err("give either `d:` or `r:`, not both", args.range),
            (None, None) => err(
                format!("`{}` needs `d:` or `r:`", args.head),
                args.head_range,
            ),
        }
    }

    fn primitive(&mut self, body: usize, args: &Args) -> EResult<Value> {
        let at = match args.get("at") {
            Some((v, r)) => self.to_vec3(v, r)?,
            None => [0.0; 3],
        };
        let anchor = match args.get("anchor") {
            Some((v, r)) => {
                let s = self.to_symbol(v, r, ANCHORS3)?;
                anchor3(s).expect("valid anchor")
            }
            None => [0.0, 0.0, if args.head == "sphere" { 0.0 } else { -1.0 }],
        };
        let (op, tool) = match args.head.as_str() {
            "box" => {
                let (sv, sr) = self.need(args, "size")?;
                let size = match sv {
                    Value::Tuple(t) if t.len() == 3 => self.to_vec3(sv, sr)?,
                    _ => {
                        self.tuple_n(sv, 3, sr, "size:")?;
                        unreachable!()
                    }
                };
                if size.iter().any(|&c| c <= 0.0) {
                    return err("`box size:` must be positive in every axis", sr);
                }
                let center = [0, 1, 2].map(|i| at[i] - anchor[i] * size[i] / 2.0);
                let origin = [0, 1, 2].map(|i| center[i] - size[i] / 2.0);
                ("box", self.k.make_box(origin, size))
            }
            "cylinder" => {
                let r = self.radius(args)?;
                let (hv, hr) = self.need(args, "h")?;
                let h = self.to_length(hv, hr)?;
                if r <= 0.0 || h <= 0.0 {
                    return err("cylinder size must be positive", args.range);
                }
                let axis = match args.get("axis") {
                    Some((v, r)) => self.to_dir(v, r)?,
                    None => [0.0, 0.0, 1.0],
                };
                // the anchor is taken along the axis: bottom, center or top
                let t = (anchor[2] + 1.0) / 2.0;
                let base = geom::sub(at, geom::scale(axis, h * t));
                ("cylinder", self.k.cylinder(base, axis, r, h))
            }
            _ => {
                let r = self.radius(args)?;
                ("sphere", self.k.sphere(at, r))
            }
        };
        let main = ["size", "d", "r"];
        let tool = tool.map_err(|e| self.kfail(args, &main, e))?;
        let mut c = self.composite(body);
        c.tool(self, BoolOp::Fuse, tool)
            .map_err(|e| self.kfail(args, &main, e))?;
        let sides = if op == "cylinder" {
            vec!["side".into()]
        } else {
            vec![]
        };
        let v = self.commit(body, c, op, args, sides)?;
        if let Some(m) = self.bodies[body].meta.last_mut() {
            m.anchor = anchor;
        }
        Ok(v)
    }

    /// The current body's edges named by a fillet/chamfer subject.
    fn subject_edges(&self, body: usize, args: &Args) -> EResult<Vec<u32>> {
        let (sv, sr) = self.subject(args)?;
        let es = match sv {
            Value::Edges(es) => self.edges_now(es, sr)?,
            Value::Faces(_) => {
                return Err(Box::new(
                    Diagnostic::error(format!("`{}` takes edges, found faces", args.head), sr)
                        .with_help(format!("use the face's edges: `{}.edges`", self.text(sr))),
                ));
            }
            o => {
                return err(
                    format!("`{}` takes edges, found {}", args.head, o.type_name()),
                    sr,
                );
            }
        };
        if es.body != body {
            return err("these edges belong to another body", sr);
        }
        if es.edges.is_empty() {
            // §8.1: empty is an error where it would be a silent no-op
            return Err(Box::new(
                Diagnostic::error(format!("`{}` resolves to no edges", es.desc), sr)
                    .with_label(format!("nothing to {}", args.head))
                    .with_help("an upstream edit may have changed the topology; check the faces this selects"),
            ));
        }
        Ok(es.edges)
    }

    fn round_edges(&mut self, body: usize, args: &Args) -> EResult<Value> {
        let edges = self.subject_edges(body, args)?;
        let (label, op): (&str, &'static str) = if args.head == "fillet" {
            ("r", "fillet")
        } else {
            ("d", "chamfer")
        };
        let (v, r) = self.need(args, label)?;
        let size = self.to_length(v, r)?;
        if size <= 0.0 {
            return err(format!("`{op} {label}:` must be positive"), r);
        }
        let shape = self.bodies[body].timeline.current().expect("non-empty");
        let run = |ev: &mut Self, s: f64| {
            if op == "fillet" {
                ev.k.fillet(shape, &edges, s)
            } else {
                ev.k.chamfer(shape, &edges, s)
            }
        };
        let res = match run(self, size) {
            Ok(res) => res,
            Err(e) => {
                let mut d = self.kfail(args, &[label], e);
                // estimate the largest size that works (spec §14 style)
                let (mut lo, mut hi) = (0.0, size);
                for _ in 0..10 {
                    let mid = (lo + hi) / 2.0;
                    if run(self, mid).is_ok() {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                if lo > 0.0 {
                    let max = (lo * 10.0).floor() / 10.0;
                    d.message = format!(
                        "{op} {label}: {} is too large for these edges (max ≈ {}mm)",
                        self.text(r),
                        crate::value::fmt_num(if max > 0.0 { max } else { lo })
                    );
                    d.label = Some(d.label.take().unwrap_or_default());
                }
                return Err(d);
            }
        };
        let mut c = self.composite(body);
        c.unary(res);
        self.commit(body, c, op, args, vec![])
    }

    fn shell(&mut self, body: usize, args: &Args) -> EResult<Value> {
        let Some(shape) = self.bodies[body].timeline.current() else {
            return err("`shell` before any material", args.head_range);
        };
        let (tv, tr) = self.need(args, "thickness")?;
        let t = self.to_length(tv, tr)?;
        let open = match args.get("open") {
            Some((Value::Faces(fs), r)) => {
                let fs = self.faces_now(fs, r)?;
                if fs.body != body {
                    return err("`open:` faces belong to another body", r);
                }
                fs.faces
            }
            Some((Value::None, _)) | None => vec![],
            Some((v, r)) => {
                return err(
                    format!("`shell open:` takes faces, found {}", v.type_name()),
                    r,
                );
            }
        };
        let res = self
            .k
            .shell(shape, &open, t)
            .map_err(|e| self.kfail(args, &["thickness"], e))?;
        let mut c = self.composite(body);
        c.unary(res);
        self.commit(body, c, "shell", args, vec![])
    }

    fn hole(&mut self, body: usize, args: &Args) -> EResult<Value> {
        if self.bodies[body].timeline.current().is_none() {
            return err("`hole` before any material", args.head_range);
        }
        let (sv, sr) = self.subject(args)?;
        let (fast, plain_d) = match sv {
            Value::Fastener(f) => (Some(*f), None),
            Value::Num(_) => (None, Some(self.to_length(sv, sr)?)),
            o => {
                return err(
                    format!(
                        "`hole` takes a fastener such as `m3` or a diameter, found {}",
                        o.type_name()
                    ),
                    sr,
                );
            }
        };
        let style = match args.get("style") {
            Some((v, r)) => self
                .to_symbol(
                    v,
                    r,
                    &[
                        "clearance",
                        "tap",
                        "insert",
                        "counterbore",
                        "countersink",
                        "nut",
                    ],
                )?
                .to_string(),
            None => "clearance".into(),
        };
        let need_f = |what: &str| -> EResult<&'static crate::fastener::Fastener> {
            fast.ok_or_else(|| {
                Box::new(Diagnostic::error(
                    format!(
                        "`style: {what}` needs a fastener preset such as `m3`, not a plain diameter"
                    ),
                    sr,
                ))
            })
        };
        let fit = self.opt_len(args, "fit")?.unwrap_or(0.0);
        let (ov, or) = self.need(args, "on")?;
        let (frame, _) = self.plane_of(ov, or, "hole on:")?;
        let (av, ar) = self.need(args, "at")?;
        let pts: Vec<Vec2> = match av {
            Value::List(l) => l
                .iter()
                .map(|p| self.to_point2(p, ar, Some(&frame)))
                .collect::<EResult<_>>()?,
            v => vec![self.to_point2(v, ar, Some(&frame))?],
        };
        let depth = match args.get("depth") {
            Some((Value::Through, _)) => None,
            Some((v, r)) => Some(self.to_length(v, r)?),
            None if style == "insert" => Some(need_f("insert")?.insert_depth),
            None => None,
        };
        let d = match style.as_str() {
            "clearance" => plain_d.unwrap_or_else(|| fast.map_or(0.0, |f| f.clearance)),
            "tap" => need_f("tap")?.tap,
            "insert" => need_f("insert")?.insert_d,
            "counterbore" | "countersink" => plain_d.unwrap_or(need_f(&style)?.clearance),
            _ => {
                return err(
                    "unsupported: `style: nut` (nut traps) is not implemented yet",
                    args.get("style").expect("style").1,
                );
            }
        };
        let r0 = (d + fit) / 2.0;
        let main = ["style", "at"];
        let mut c = self.composite(body);
        let mut tools: Vec<OpResult> = Vec::new();
        for p in pts {
            let origin = frame.to3d(p);
            let drill = geom::scale(frame.n, -1.0);
            let l = match depth {
                Some(d) => d,
                None => self.through_len(body, origin),
            };
            // (radius, depth) outline revolved about the drill axis
            let mut outline: Vec<(Vec2, &str)> = vec![([0.0, 0.0], "cap")];
            match style.as_str() {
                "counterbore" => {
                    let f = need_f("counterbore")?;
                    let (rh, hh) = ((f.head_d + fit) / 2.0, f.head_h);
                    if l <= hh {
                        return err("the hole is not deeper than its counterbore", args.range);
                    }
                    outline.push(([rh, 0.0], "cb_wall"));
                    outline.push(([rh, hh], "cb_floor"));
                    outline.push(([r0, hh], "wall"));
                }
                "countersink" => {
                    let f = need_f("countersink")?;
                    let rc = (f.csk_d + fit) / 2.0;
                    if l <= rc - r0 {
                        return err("the hole is not deeper than its countersink", args.range);
                    }
                    outline.push(([rc, 0.0], "csk"));
                    outline.push(([r0, rc - r0], "wall"));
                }
                _ => outline.push(([r0, 0.0], "wall")),
            }
            outline.push(([r0, l], "floor"));
            outline.push(([0.0, l], "axis"));
            let segs: Vec<Seg> = (0..outline.len())
                .map(|i| Seg::Line {
                    a: outline[i].0,
                    b: outline[(i + 1) % outline.len()].0,
                    tag: outline[i].1.to_string(),
                })
                .collect();
            let region = Region {
                loops: vec![RegionLoop::Path(segs)],
                program: vec![RegionOp::Loop(0)],
            };
            let plane = Plane {
                origin,
                normal: cross(frame.u, drill),
                u_axis: frame.u,
            };
            let mut tool = self
                .k
                .revolve_region(
                    &plane,
                    &region,
                    [0.0, 0.0],
                    [0.0, 1.0],
                    std::f64::consts::TAU,
                )
                .map_err(|e| self.kfail(args, &main, e))?;
            let mut named: Named = Vec::new();
            for (k, f) in tool.named.drain(..) {
                let role = match k.as_str() {
                    "wall" | "cb_wall" | "csk" => "walls",
                    "floor" | "cb_floor" => "floors",
                    _ => continue,
                };
                merge_named(&mut named, vec![(role.into(), f)]);
            }
            for role in ["walls", "floors"] {
                if !named.iter().any(|(k, _)| k == role) {
                    named.push((role.into(), vec![]));
                }
            }
            tool.named = named;
            tools.push(tool);
        }
        // one boolean for all holes of the feature
        let tool = if tools.len() == 1 {
            tools.pop().expect("one tool")
        } else {
            let parts: Vec<ShapeId> = tools.iter().map(|t| t.shape).collect();
            let comp = self
                .k
                .compound(&parts)
                .map_err(|e| self.kfail(args, &main, e))?;
            let mut named: Named = Vec::new();
            for (t, h) in tools.iter().zip(&comp.history.operands) {
                merge_named(&mut named, map_named(&t.named, h));
            }
            OpResult {
                shape: comp.shape,
                history: Default::default(),
                named,
            }
        };
        c.tool(self, BoolOp::Cut, tool)
            .map_err(|e| self.kfail(args, &main, e))?;
        self.commit(body, c, "hole", args, vec![])
    }

    fn mirror(&mut self, body: usize, args: &Args) -> EResult<Value> {
        let Some(shape) = self.bodies[body].timeline.current() else {
            return err("`mirror` before any material", args.head_range);
        };
        let (pv, pr) = self.need(args, "plane")?;
        let (frame, _) = self.plane_of(pv, pr, "mirror plane:")?;
        let keep = self.opt_bool(args, "keep")?.unwrap_or(true);
        let t = Transform::Mirror {
            origin: frame.origin,
            normal: frame.n,
        };
        let res = self
            .k
            .transform(shape, t)
            .map_err(|e| self.kfail(args, &["plane"], e))?;
        let mut c = self.composite(body);
        if keep {
            let tool = OpResult {
                shape: res.shape,
                history: Default::default(),
                named: vec![],
            };
            c.tool(self, BoolOp::Fuse, tool)
                .map_err(|e| self.kfail(args, &["plane"], e))?;
        } else {
            c.unary(res);
        }
        self.commit(body, c, "mirror", args, vec![])
    }

    fn move_rotate(&mut self, body: usize, args: &Args) -> EResult<Value> {
        let Some(shape) = self.bodies[body].timeline.current() else {
            return err(
                format!("`{}` before any material", args.head),
                args.head_range,
            );
        };
        let mut ts = Vec::new();
        if args.head == "move" {
            let (v, r) = self.need(args, "by")?;
            ts.push(Transform::Translate(self.to_vec3(v, r)?));
        } else if let Some((v, r)) = args.get("by") {
            let t = self.tuple_n(v, 3, r, "rotate by:")?;
            for (i, a) in t.iter().enumerate() {
                let ang = self.to_angle(a, r)?;
                if ang != 0.0 {
                    let mut axis = [0.0; 3];
                    axis[i] = 1.0;
                    ts.push(Transform::Rotate {
                        origin: [0.0; 3],
                        axis,
                        angle: ang,
                    });
                }
            }
        } else {
            let (av, ar) = self.need(args, "axis")?;
            let axis = self.to_dir(av, ar)?;
            let (gv, gr) = self.need(args, "angle")?;
            ts.push(Transform::Rotate {
                origin: [0.0; 3],
                axis,
                angle: self.to_angle(gv, gr)?,
            });
        }
        let op: &'static str = if args.head == "move" {
            "move"
        } else {
            "rotate"
        };
        let mut c = self.composite(body);
        let mut cur = shape;
        if ts.is_empty() {
            ts.push(Transform::Translate([0.0; 3]));
        }
        for t in ts {
            let res = self
                .k
                .transform(cur, t)
                .map_err(|e| self.kfail(args, &["by"], e))?;
            cur = res.shape;
            c.unary(res);
        }
        self.commit(body, c, op, args, vec![])
    }

    fn body_bool(&mut self, body: usize, args: &Args) -> EResult<Value> {
        let (sv, sr) = self.subject(args)?;
        let Value::Body(other) = sv else {
            return err(
                format!("`{}` takes a body, found {}", args.head, sv.type_name()),
                sr,
            );
        };
        if *other == body {
            return err(format!("a body cannot `{}` itself", args.head), sr);
        }
        let Some(os) = self.bodies[*other].timeline.current() else {
            return err(
                format!("body `{}` has no material", self.bodies[*other].name),
                sr,
            );
        };
        let (op, name): (BoolOp, &'static str) = match args.head.as_str() {
            "join" => (BoolOp::Fuse, "join"),
            "subtract" => (BoolOp::Cut, "subtract"),
            _ => (BoolOp::Common, "intersect"),
        };
        if op != BoolOp::Fuse && self.bodies[body].timeline.current().is_none() {
            return err(format!("`{name}` before any material"), args.head_range);
        }
        let tool = OpResult {
            shape: os,
            history: Default::default(),
            named: vec![],
        };
        let mut c = self.composite(body);
        c.tool(self, op, tool)
            .map_err(|e| self.kfail(args, &[], e))?;
        self.commit(body, c, name, args, vec![])
    }
}
