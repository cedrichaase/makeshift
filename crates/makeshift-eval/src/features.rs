//! Body features (spec §7). Each language feature may take several kernel
//! ops; their histories are composed into one timeline step, so reference
//! errors name the language feature and its line (spike recommendation 5).

use std::rc::Rc;

use makeshift_kernel::naming::compose;
use makeshift_kernel::{
    BoolOp, CurveKind, Fate, KernelError, OpResult, OperandHistory, Plane, Region, RegionLoop,
    RegionOp, Seg, ShapeId, SurfaceKind, Transform, Vec2, Vec3,
};
use makeshift_syntax::TextRange;

use crate::diag::{Diagnostic, EResult, err};
use crate::eval::{Args, Evaluator, LabelSource, StepMeta};
use crate::geom::{self, Frame, cross};
use crate::pocket;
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
                // experimental (D4)
                if ev.unify == crate::eval::Unify::AllBooleans {
                    let u = ev.k.unify(r.shape)?;
                    self.unary(u);
                }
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
            "scale" => self.scale(body, args),
            "join" | "subtract" | "intersect" => self.body_bool(body, args),
            "push" => self.push(body, args),
            "pocket" => self.pocket(body, args),
            "dogbone" => self.dogbone(body, args),
            "gusset" => self.gusset(body, args),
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
                let shape = self.bodies[fs.body].timeline.steps[fs.step].shape;
                let t = self.k.extrude_faces(shape, &fs.faces, by, draft);
                if sym {
                    // like a sketch: the same prism, moved back by half
                    // its height so the face is its middle
                    let n = self.face_normal(&fs, sr)?;
                    t.and_then(|t| {
                        let moved = self
                            .k
                            .transform(t.shape, Transform::Translate(geom::scale(n, -by / 2.0)))?;
                        let h = &moved.history.operands[0];
                        Ok(OpResult {
                            shape: moved.shape,
                            history: Default::default(),
                            named: map_named(&t.named, h),
                        })
                    })
                } else {
                    t
                }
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
        let draft = self.opt_angle(args, "draft")?.unwrap_or(0.0);
        let depth = match dv {
            Value::Through => None,
            v => {
                let d = self.to_length(v, dr)?;
                if d <= 0.0 {
                    return err("`cut depth:` must be positive", dr);
                }
                Some(d)
            }
        };
        let main = ["depth"];
        let mut tools = Vec::new();
        match prof {
            Prof::Region {
                region,
                frame,
                on_face,
            } => {
                let into = geom::scale(frame.n, -1.0);
                let plane = frame.plane();
                match depth {
                    Some(d) => tools.push(self.k.extrude_region(&plane, &region, -d, draft)),
                    // without draft, `through` overshoots generously; with
                    // draft the taper must not run out, so it stops just
                    // past the body
                    None if on_face && draft == 0.0 => {
                        let l = self.through_len(body, frame.origin);
                        tools.push(self.k.extrude_region(&plane, &region, -l, 0.0));
                    }
                    None if on_face => {
                        let l = self.reach(body, frame.origin, into);
                        tools.push(self.k.extrude_region(&plane, &region, -l, draft));
                    }
                    // on a datum plane, `through` cuts both ways (§7.1)
                    None if draft == 0.0 => {
                        let l = self.through_len(body, frame.origin);
                        tools.push(self.k.extrude_region(
                            &frame.offset(-l).plane(),
                            &region,
                            2.0 * l,
                            0.0,
                        ));
                    }
                    // ... and with draft each direction tapers from the plane
                    None => {
                        let down = self.reach(body, frame.origin, into);
                        let up = self.reach(body, frame.origin, frame.n);
                        tools.push(self.k.extrude_region(&plane, &region, -down, draft));
                        tools.push(self.k.extrude_region(&plane, &region, up, draft));
                    }
                }
            }
            Prof::Faces(fs) => {
                // a face profile cuts against its outward normal
                let n = self.face_normal(&fs, sr)?;
                let shape = self.bodies[fs.body].timeline.steps[fs.step].shape;
                let centroid = self.face_infos(&fs)?[fs.faces[0] as usize].centroid;
                let l = match depth {
                    Some(d) => d,
                    None => self.reach(body, centroid, geom::scale(n, -1.0)),
                };
                tools.push(self.k.extrude_faces(shape, &fs.faces, -l, draft));
            }
        }
        let mut c = self.composite(body);
        let mut sides = Vec::new();
        for tool in tools {
            let tool = tool.map_err(|e| self.kfail(args, &main, e))?;
            for s in Self::sides_of(&tool.named) {
                if !sides.contains(&s) {
                    sides.push(s);
                }
            }
            c.tool(self, BoolOp::Cut, tool)
                .map_err(|e| self.kfail(args, &main, e))?;
        }
        self.commit(body, c, "cut", args, sides)
    }

    /// How far the current body reaches from `from` along the unit
    /// direction `dir` (bounding box), plus 1 mm: the length of a `through`
    /// cut that must not overshoot much (a drafted one narrows as it goes).
    fn reach(&self, body: usize, from: Vec3, dir: Vec3) -> f64 {
        let Some(s) = self.bodies[body].timeline.current() else {
            return 1.0;
        };
        let Ok((lo, hi)) = self.k.bbox(s) else {
            return 1.0;
        };
        let mut m: f64 = 0.0;
        for i in 0..8 {
            let c = [
                if i & 1 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 4 == 0 { lo[2] } else { hi[2] },
            ];
            m = m.max(geom::dot(geom::sub(c, from), dir));
        }
        m + 1.0
    }

    fn revolve(&mut self, body: usize, args: &Args) -> EResult<Value> {
        let (sv, sr) = self.subject(args)?;
        let (region, frame) = match self.profile(sv, sr)? {
            Prof::Region { region, frame, .. } => (region, frame),
            Prof::Faces(fs) => return self.revolve_faces(body, args, fs, sr),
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

    /// `revolve <face>`: the axis is `u` / `v` of the face's sketch frame
    /// (§6.2), through its origin, or a sketch line.
    fn revolve_faces(
        &mut self,
        body: usize,
        args: &Args,
        fs: FaceSet,
        sr: TextRange,
    ) -> EResult<Value> {
        let (frame, _) = self.plane_of(&Value::Faces(Rc::new(fs.clone())), sr, "revolve")?;
        let (av, ar) = self.need(args, "axis")?;
        let (o, d): (Vec3, Vec3) = match av {
            Value::Symbol(s) if &**s == "u" => (frame.origin, frame.u),
            Value::Symbol(s) if &**s == "v" => (frame.origin, frame.v),
            Value::Entity(e) => match e.props {
                Props::Line { a, b } => {
                    let (a, b) = (e.frame.to3d(a), e.frame.to3d(b));
                    (a, geom::sub(b, a))
                }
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
        let shape = self.bodies[fs.body].timeline.steps[fs.step].shape;
        let tool = self
            .k
            .revolve_faces(shape, &fs.faces, o, d, angle)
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
                // The anchor is taken on the cylinder's bounding box in its
                // own frame: bottom/top along the axis, left/right and
                // front/back along u and v of a sketch frame with the axis
                // as its normal (§6.2), which are world x and y for the
                // default axis z.
                let t = (anchor[2] + 1.0) / 2.0;
                let across = Frame::on_face(axis, at);
                let base = geom::sub(
                    at,
                    geom::add(
                        geom::scale(axis, h * t),
                        geom::add(
                            geom::scale(across.u, anchor[0] * r),
                            geom::scale(across.v, anchor[1] * r),
                        ),
                    ),
                );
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
        let round = crate::failure::RoundOp {
            op,
            body,
            input: shape,
            input_step: self.bodies[body].timeline.steps.len().saturating_sub(1),
            edges: edges.clone(),
            size,
        };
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
                self.diagnose_round(&round, &d);
                return Err(d);
            }
        };
        self.round_ops.insert(res.shape, round);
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
            _ => need_f("nut")?.clearance,
        };
        let r0 = (d + fit) / 2.0;
        let main = ["style", "at"];
        // `tip:` (2026-10-14): a teardrop hole, its point that way in the
        // `on:` face's frame, for a hole printed on its side
        let tip = self.opt_angle(args, "tip")?;
        if tip.is_some() && !matches!(style.as_str(), "clearance" | "tap") {
            return err(
                format!(
                    "unsupported: `tip:` with `style: {style}` (a teardrop works for clearance and tap holes)"
                ),
                args.get("tip").expect("tip").1,
            );
        }
        let mut c = self.composite(body);
        let mut tools: Vec<OpResult> = Vec::new();
        for p in pts {
            let origin = frame.to3d(p);
            let drill = geom::scale(frame.n, -1.0);
            let l = match depth {
                Some(d) => d,
                None => self.through_len(body, origin),
            };
            if let Some(tip) = tip {
                let segs = teardrop_segs(p, r0, tip);
                let region = Region {
                    loops: vec![RegionLoop::Path(segs)],
                    program: vec![RegionOp::Loop(0)],
                };
                let mut tool = self
                    .k
                    .extrude_region(&frame.plane(), &region, -l, 0.0)
                    .map_err(|e| self.kfail(args, &main, e))?;
                let mut named: Named = Vec::new();
                for (k, f) in tool.named.drain(..) {
                    let role = match k.as_str() {
                        "end" if depth.is_some() => "floors",
                        "start" | "end" => continue,
                        _ => "walls",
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
                continue;
            }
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
            if style == "nut" {
                tool = self.nut_trap(body, args, tool, origin, &frame, r0, fit, depth)?;
            }
            let mut named: Named = Vec::new();
            for (k, f) in tool.named.drain(..) {
                let role = match k.as_str() {
                    "wall" | "cb_wall" | "csk" | "nut_wall" => "walls",
                    "floor" | "cb_floor" | "nut_floor" => "floors",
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

    /// `hole … style: nut`: a hex pocket, `nut_af + fit` across flats and
    /// `nut_h` deep, at the far side of the hole (where the drill leaves
    /// the body, or at `depth:`), fused onto the clearance hole `tool`.
    /// Two flats are parallel to the `on:` face's u axis.
    #[allow(clippy::too_many_arguments)]
    fn nut_trap(
        &mut self,
        body: usize,
        args: &Args,
        tool: OpResult,
        origin: Vec3,
        frame: &Frame,
        r0: f64,
        fit: f64,
        depth: Option<f64>,
    ) -> EResult<OpResult> {
        let main = ["style"];
        let Some(Value::Fastener(f)) = args.subject.as_ref().map(|(v, _)| v) else {
            unreachable!("checked by the caller")
        };
        let drill = geom::scale(frame.n, -1.0);
        let far = match depth {
            Some(d) => d,
            None => {
                // where the drill leaves the material: the far end of the
                // body's part inside the clearance hole
                let cur = self.bodies[body].timeline.current().expect("material");
                let l = self.through_len(body, origin);
                let probe = self
                    .k
                    .cylinder(origin, drill, r0, l)
                    .and_then(|c| self.k.boolean(BoolOp::Common, cur, c.shape))
                    .and_then(|c| self.k.edges(c.shape))
                    .map_err(|e| self.kfail(args, &main, e))?;
                probe
                    .iter()
                    .flat_map(|e| [e.p0, e.p1, e.mid])
                    .map(|p| geom::dot(geom::sub(p, origin), drill))
                    .fold(0.0, f64::max)
            }
        };
        if far <= f.nut_h + 1e-9 {
            return err(
                format!(
                    "the hole is not deeper than its nut trap ({}mm)",
                    crate::value::fmt_num(f.nut_h)
                ),
                args.range,
            );
        }
        // across flats → circumradius; vertices on ±u, so flats ∥ u
        let rc = (f.nut_af + fit) / 3f64.sqrt();
        let pts: Vec<Vec2> = (0..6)
            .map(|k| {
                let a = std::f64::consts::FRAC_PI_3 * k as f64;
                [rc * a.cos(), rc * a.sin()]
            })
            .collect();
        let segs: Vec<Seg> = (0..6)
            .map(|i| Seg::Line {
                a: pts[i],
                b: pts[(i + 1) % 6],
                tag: "nut_wall".into(),
            })
            .collect();
        let region = Region {
            loops: vec![RegionLoop::Path(segs)],
            program: vec![RegionOp::Loop(0)],
        };
        // from the far side back towards the `on:` face
        let plane = Plane {
            origin: geom::add(origin, geom::scale(drill, far)),
            normal: frame.n,
            u_axis: frame.u,
        };
        let mut hex = self
            .k
            .extrude_region(&plane, &region, f.nut_h, 0.0)
            .map_err(|e| self.kfail(args, &main, e))?;
        hex.named = hex
            .named
            .drain(..)
            .filter_map(|(k, f)| match k.as_str() {
                "end" => Some(("nut_floor".to_string(), f)),
                "nut_wall" => Some((k, f)),
                _ => None,
            })
            .collect();
        let r = self
            .k
            .boolean(BoolOp::Fuse, tool.shape, hex.shape)
            .map_err(|e| self.kfail(args, &main, e))?;
        let (h0, h1) = (&r.history.operands[0], &r.history.operands[1]);
        let mut named = map_named(&tool.named, h0);
        merge_named(&mut named, map_named(&hex.named, h1));
        Ok(OpResult {
            shape: r.shape,
            history: Default::default(),
            named,
        })
    }

    /// `push <faces> by: d` (§7.1, §15.3): each planar face is swept along
    /// its outward normal; a positive `by:` joins the prism, a negative one
    /// cuts it. Coplanar faces are merged afterwards so the neighbouring
    /// faces grow or shrink, and each pushed face continues as its moved
    /// cap (so `b.top` still means the top after `push b.top by: 5`).
    fn push(&mut self, body: usize, args: &Args) -> EResult<Value> {
        let Some(shape) = self.bodies[body].timeline.current() else {
            return err("`push` before any material", args.head_range);
        };
        let (sv, sr) = self.subject(args)?;
        let Value::Faces(fs) = sv else {
            return err(format!("`push` takes faces, found {}", sv.type_name()), sr);
        };
        let fs = self.faces_now(fs, sr)?;
        if fs.body != body {
            return err("these faces belong to another body", sr);
        }
        if fs.faces.is_empty() {
            return Err(Box::new(
                Diagnostic::error(format!("`{}` resolves to no faces", fs.desc), sr)
                    .with_label("nothing to push"),
            ));
        }
        let (bv, br) = self.need(args, "by")?;
        let by = self.to_length(bv, br)?;
        if by.abs() < 1e-9 {
            return err("`push by:` must not be zero", br);
        }
        let infos = self.face_infos(&fs)?;
        // one prism per normal direction, each along its own normal
        let mut groups: Vec<(Vec3, Vec<u32>)> = Vec::new();
        for &f in &fs.faces {
            let fi = &infos[f as usize];
            if fi.surface != SurfaceKind::Plane {
                return Err(Box::new(
                    Diagnostic::error("unsupported: push on a non-planar face", sr)
                        .with_label(format!("`{}` includes a curved face", fs.desc)),
                ));
            }
            match groups
                .iter_mut()
                .find(|(n, _)| geom::dot(*n, fi.normal) > 1.0 - 1e-9)
            {
                Some((_, g)) => g.push(f),
                None => groups.push((fi.normal, vec![f])),
            }
        }
        let main = ["by"];
        let op = if by > 0.0 { BoolOp::Fuse } else { BoolOp::Cut };
        let mut tools = Vec::new();
        for (_, g) in &groups {
            let t = self
                .k
                .extrude_faces(shape, g, by, 0.0)
                .map_err(|e| self.kfail(args, &main, e))?;
            tools.push(t);
        }
        let mut c = self.composite(body);
        for (gi, mut t) in tools.into_iter().enumerate() {
            let cap = t.named("end").unwrap_or(&[]).to_vec();
            t.named = vec![(format!("cap{gi}"), cap)];
            c.tool(self, op, t)
                .map_err(|e| self.kfail(args, &main, e))?;
        }
        let merged = self
            .k
            .unify(c.shape.expect("shape"))
            .map_err(|e| self.kfail(args, &main, e))?;
        c.unary(merged);
        let mut ends: Vec<u32> = Vec::new();
        let caps: Vec<Vec<u32>> = (0..groups.len())
            .map(|gi| {
                let key = format!("cap{gi}");
                c.named
                    .iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, f)| f.clone())
                    .unwrap_or_default()
            })
            .collect();
        if let Some(h) = c.hist.as_mut() {
            for ((_, g), cap) in groups.iter().zip(&caps) {
                if cap.is_empty() {
                    continue; // pushed out of existence: the reference ends here
                }
                for &f in g {
                    h.faces[f as usize].fate = Fate::Modified(cap.clone());
                }
            }
        }
        for cap in caps {
            ends.extend(cap);
        }
        ends.sort_unstable();
        ends.dedup();
        c.named = vec![("end".into(), ends)];
        self.commit(body, c, "push", args, vec![])
    }

    /// `pocket <face> pattern: hex cell: rib: depth: margin:` (§7.1,
    /// 2026-10-14): lightening pockets, every whole cell of the pattern
    /// that keeps `margin` from the face's edges, cut `depth` into the
    /// material along the face's inward normal.
    fn pocket(&mut self, body: usize, args: &Args) -> EResult<Value> {
        let Some(shape) = self.bodies[body].timeline.current() else {
            return err("`pocket` before any material", args.head_range);
        };
        let (sv, sr) = self.subject(args)?;
        let Value::Faces(fs) = sv else {
            return err(
                format!("`pocket` takes a planar face, found {}", sv.type_name()),
                sr,
            );
        };
        let fs = self.faces_now(fs, sr)?;
        if fs.body != body {
            return err("this face belongs to another body", sr);
        }
        let (frame, _) = self.plane_of(sv, sr, "pocket")?;
        let pattern = match args.get("pattern") {
            Some((v, r)) => self.to_symbol(v, r, &["hex", "grid", "tri"])?.to_string(),
            None => "hex".into(),
        };
        let len = |ev: &Self, name: &str| -> EResult<Option<(f64, TextRange)>> {
            match args.get(name) {
                Some((v, r)) => Ok(Some((ev.to_length(v, r)?, r))),
                None => Ok(None),
            }
        };
        let (cell, cr) = len(self, "cell")?.ok_or_else(|| {
            Box::new(Diagnostic::error(
                "`pocket` needs `cell:`, the size of one pocket",
                args.head_range,
            ))
        })?;
        let (rib, rr) = len(self, "rib")?.ok_or_else(|| {
            Box::new(Diagnostic::error(
                "`pocket` needs `rib:`, the wall between pockets",
                args.head_range,
            ))
        })?;
        let margin = len(self, "margin")?.map_or(rib, |m| m.0);
        let round = len(self, "round")?.map_or(0.0, |m| m.0);
        let angle = self.opt_angle(args, "angle")?.unwrap_or(0.0);
        if cell <= 0.0 {
            return err("`pocket cell:` must be positive", cr);
        }
        if rib <= 0.0 {
            return err("`pocket rib:` must be positive", rr);
        }
        if margin < 0.0 || round < 0.0 {
            return err("`margin:` and `round:` can't be negative", args.range);
        }
        // the face's outline in its frame
        let polys = self
            .k
            .edge_polylines(shape, 0.02, 0.05)
            .map_err(|e| self.kfail(args, &[], e))?;
        let mut bound: Vec<(Vec2, Vec2)> = Vec::new();
        for &f in &fs.faces {
            for e in self
                .k
                .face_edges(shape, f)
                .map_err(|e| self.kfail(args, &[], e))?
            {
                if let Some(pl) = polys.get(e as usize) {
                    for w in pl.windows(2) {
                        bound.push((frame.project(w[0]), frame.project(w[1])));
                    }
                }
            }
        }
        if bound.is_empty() {
            return err("`pocket`: the face has no outline", sr);
        }
        let cells = pocket::cells(&pattern, cell, rib, round, angle, margin, &bound)
            .map_err(|m| Diagnostic::error(m, args.range))?;
        if cells.is_empty() {
            let (lo, hi) = pocket::bounds(&bound);
            return Err(Box::new(
                Diagnostic::error(
                    format!(
                        "no whole {pattern} cell of {} fits {} from the face's edges",
                        crate::value::fmt_num(cell),
                        crate::value::fmt_num(margin)
                    ),
                    args.range,
                )
                .with_help(format!(
                    "the face is {} × {}mm; make `cell:` or `margin:` smaller",
                    crate::value::fmt_num((hi[0] - lo[0]).round()),
                    crate::value::fmt_num((hi[1] - lo[1]).round())
                )),
            ));
        }
        let depth = match args.get("depth") {
            Some((Value::Through, _)) => None,
            Some((v, r)) => {
                let d = self.to_length(v, r)?;
                if d <= 0.0 {
                    return err("`pocket depth:` must be positive", r);
                }
                Some(d)
            }
            None => {
                return err(
                    "`pocket` needs `depth:`, a length or `through`",
                    args.head_range,
                );
            }
        };
        let l = depth.unwrap_or_else(|| self.through_len(body, frame.origin));
        let mut loops = Vec::new();
        let mut program = Vec::new();
        for (i, c) in cells.into_iter().enumerate() {
            loops.push(RegionLoop::Path(c));
            program.push(RegionOp::Loop(i as u32));
            if i > 0 {
                program.push(RegionOp::Disjoint);
            }
        }
        let region = Region { loops, program };
        let main = ["cell", "depth"];
        let mut tool = self
            .k
            .extrude_region(&frame.plane(), &region, -l, 0.0)
            .map_err(|e| self.kfail(args, &main, e))?;
        let mut named: Named = Vec::new();
        for (k, f) in tool.named.drain(..) {
            let role = match k.as_str() {
                "end" if depth.is_some() => "floors",
                "start" | "end" => continue,
                _ => "walls",
            };
            merge_named(&mut named, vec![(role.into(), f)]);
        }
        for role in ["walls", "floors"] {
            if !named.iter().any(|(k, _)| k == role) {
                named.push((role.into(), vec![]));
            }
        }
        tool.named = named;
        let mut c = self.composite(body);
        c.tool(self, BoolOp::Cut, tool)
            .map_err(|e| self.kfail(args, &main, e))?;
        self.commit(body, c, "pocket", args, vec![])
    }

    /// The two faces either side of each edge, with their outward normals.
    fn edge_sides(&self, shape: ShapeId, edges: &[u32]) -> Result<Vec<[u32; 2]>, KernelError> {
        let n = self.k.faces(shape)?.len();
        let mut sides: Vec<Vec<u32>> = vec![Vec::new(); edges.len()];
        for f in 0..n as u32 {
            for e in self.k.face_edges(shape, f)? {
                if let Some(i) = edges.iter().position(|&x| x == e)
                    && !sides[i].contains(&f)
                {
                    sides[i].push(f);
                }
            }
        }
        Ok(sides
            .into_iter()
            .map(|s| {
                [
                    s.first().copied().unwrap_or(u32::MAX),
                    s.get(1).copied().unwrap_or(u32::MAX),
                ]
            })
            .collect())
    }

    /// A straight edge between two planar faces that meet in an inner
    /// corner: its ends, its direction and the faces' outward normals.
    fn inner_corner(
        &self,
        shape: ShapeId,
        e: u32,
        sides: [u32; 2],
        what: &str,
        r: TextRange,
    ) -> EResult<(Vec3, Vec3, [Vec3; 2], [Vec3; 2])> {
        let fail = |m: String| Box::new(Diagnostic::error(m, r));
        let edges = self.k.edges(shape).map_err(|e| fail(e.message))?;
        let faces = self.k.faces(shape).map_err(|e| fail(e.message))?;
        let ei = &edges[e as usize];
        if ei.curve != CurveKind::Line {
            return Err(fail(format!(
                "`{what}` works on straight edges; this one is curved"
            )));
        }
        let [fa, fb] = sides;
        let (Some(a), Some(b)) = (faces.get(fa as usize), faces.get(fb as usize)) else {
            return Err(fail(format!("`{what}`: an edge without two faces")));
        };
        if a.surface != SurfaceKind::Plane || b.surface != SurfaceKind::Plane {
            return Err(fail(format!(
                "`{what}` needs flat faces on both sides of the edge"
            )));
        }
        let dir = geom::normalize(geom::sub(ei.p1, ei.p0)).unwrap_or([0.0, 0.0, 1.0]);
        // in each face, the way away from the edge
        let away = |f: &makeshift_kernel::FaceInfo| {
            let d = geom::normalize(cross(dir, f.normal)).unwrap_or([1.0, 0.0, 0.0]);
            if geom::dot(geom::sub(f.centroid, ei.mid), d) < 0.0 {
                geom::scale(d, -1.0)
            } else {
                d
            }
        };
        let (da, db) = (away(a), away(b));
        // an inner corner: each face rises from the other on the air side
        if geom::dot(db, a.normal) <= 1e-6 || geom::dot(da, b.normal) <= 1e-6 {
            return Err(Box::new(
                Diagnostic::error(
                    format!("`{what}` works on inner corners; this edge is an outer one"),
                    r,
                )
                .with_help("an outer edge is rounded with `fillet` or `chamfer`"),
            ));
        }
        Ok((ei.p0, ei.p1, [da, db], [a.normal, b.normal]))
    }

    /// `dogbone <edges> d:` (§7.1, 2026-10-14): at each inner corner, a
    /// round relief of diameter `d` (the router's tool) whose rim passes
    /// through the corner, so a square part fits into a milled pocket.
    fn dogbone(&mut self, body: usize, args: &Args) -> EResult<Value> {
        let edges = self.subject_edges(body, args)?;
        let (dv, dr) = self.need(args, "d")?;
        let d = self.to_length(dv, dr)?;
        if d <= 0.0 {
            return err("`dogbone d:` must be positive", dr);
        }
        let shape = self.bodies[body].timeline.current().expect("non-empty");
        let sr = self.subject(args)?.1;
        let sides = self
            .edge_sides(shape, &edges)
            .map_err(|e| self.kfail(args, &[], e))?;
        let main = ["d"];
        let r = d / 2.0;
        let mut tools = Vec::new();
        for (&e, s) in edges.iter().zip(&sides) {
            let (p0, p1, _, [na, nb]) = self.inner_corner(shape, e, *s, "dogbone", sr)?;
            let bis = geom::normalize(geom::add(na, nb)).unwrap_or(na);
            let axis = geom::sub(p1, p0);
            let h = geom::norm(axis);
            let base = geom::add(p0, geom::scale(bis, r));
            let t = self
                .k
                .cylinder(base, geom::scale(axis, 1.0 / h), r, h)
                .map_err(|e| self.kfail(args, &main, e))?;
            tools.push(t);
        }
        let mut c = self.composite(body);
        for mut t in tools {
            let side = t.named("side").unwrap_or(&[]).to_vec();
            t.named = vec![("walls".into(), side)];
            c.tool(self, BoolOp::Cut, t)
                .map_err(|e| self.kfail(args, &main, e))?;
        }
        self.commit(body, c, "dogbone", args, vec![])
    }

    /// `gusset <edges> size: thickness:` (§7.1, 2026-10-14): a triangular
    /// rib in each inner corner, `size` along both faces (or `(a, b)`),
    /// `thickness` across, centred on the edge; `count:` spreads several
    /// evenly along it.
    fn gusset(&mut self, body: usize, args: &Args) -> EResult<Value> {
        let edges = self.subject_edges(body, args)?;
        let (zv, zr) = self.need(args, "size")?;
        let (a, b) = match zv {
            Value::Num(_) => {
                let s = self.to_length(zv, zr)?;
                (s, s)
            }
            _ => {
                let t = self.tuple_n(zv, 2, zr, "size:")?;
                (self.to_length(&t[0], zr)?, self.to_length(&t[1], zr)?)
            }
        };
        if a <= 0.0 || b <= 0.0 {
            return err("`gusset size:` must be positive", zr);
        }
        let (tv, tr) = self.need(args, "thickness")?;
        let t = self.to_length(tv, tr)?;
        if t <= 0.0 {
            return err("`gusset thickness:` must be positive", tr);
        }
        let count = match args.get("count") {
            Some((v, r)) => {
                let n = self.to_count(v, r)?;
                if n == 0 {
                    return err("`gusset count:` must be at least 1", r);
                }
                n
            }
            None => 1,
        };
        let shape = self.bodies[body].timeline.current().expect("non-empty");
        let sr = self.subject(args)?.1;
        let sides = self
            .edge_sides(shape, &edges)
            .map_err(|e| self.kfail(args, &[], e))?;
        let main = ["size", "thickness"];
        let mut tools = Vec::new();
        for (&e, s) in edges.iter().zip(&sides) {
            let (p0, p1, [da, db], _) = self.inner_corner(shape, e, *s, "gusset", sr)?;
            let axis = geom::sub(p1, p0);
            let len = geom::norm(axis);
            if t > len / count as f64 + 1e-9 {
                return err(
                    format!(
                        "{count} gusset(s) of {} don't fit along this {}mm edge",
                        crate::value::fmt_num(t),
                        crate::value::fmt_num((len * 100.0).round() / 100.0)
                    ),
                    tr,
                );
            }
            let dir = geom::scale(axis, 1.0 / len);
            for i in 0..count {
                let at = geom::add(p0, geom::scale(dir, len * (i as f64 + 0.5) / count as f64));
                let plane = Plane {
                    origin: geom::sub(at, geom::scale(dir, t / 2.0)),
                    normal: dir,
                    u_axis: da,
                };
                let v = cross(dir, da);
                let q = [geom::dot(db, da) * b, geom::dot(db, v) * b];
                // the two legs overlap the faces a little, so the rib fuses
                let tag = |s: &str| s.to_string();
                let segs = vec![
                    Seg::Line {
                        a: [0.0, 0.0],
                        b: [a, 0.0],
                        tag: tag("foot"),
                    },
                    Seg::Line {
                        a: [a, 0.0],
                        b: q,
                        tag: tag("slope"),
                    },
                    Seg::Line {
                        a: q,
                        b: [0.0, 0.0],
                        tag: tag("back"),
                    },
                ];
                let region = Region {
                    loops: vec![RegionLoop::Path(segs)],
                    program: vec![RegionOp::Loop(0)],
                };
                let tool = self
                    .k
                    .extrude_region(&plane, &region, t, 0.0)
                    .map_err(|e| self.kfail(args, &main, e))?;
                tools.push(tool);
            }
        }
        let mut c = self.composite(body);
        for mut tool in tools {
            let mut named: Named = Vec::new();
            for (k, f) in tool.named.drain(..) {
                let role = match k.as_str() {
                    "slope" => "slope",
                    "start" | "end" => "sides",
                    _ => continue,
                };
                merge_named(&mut named, vec![(role.into(), f)]);
            }
            tool.named = named;
            c.tool(self, BoolOp::Fuse, tool)
                .map_err(|e| self.kfail(args, &main, e))?;
        }
        let merged = self
            .k
            .unify(c.shape.expect("shape"))
            .map_err(|e| self.kfail(args, &main, e))?;
        c.unary(merged);
        self.commit(body, c, "gusset", args, vec![])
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
            let r = self
                .k
                .boolean(BoolOp::Fuse, shape, res.shape)
                .map_err(|e| self.kfail(args, &["plane"], e))?;
            // Every face and edge continues as itself and its mirror image
            // (§8), so references made before the mirror cover both.
            let mut ops = r.history.operands.into_iter();
            let mut h0 = ops.next().expect("operand 0");
            let h1 = ops.next().expect("operand 1");
            let img = &res.history.operands[0];
            let both = |own: &mut [makeshift_kernel::SubShapeHistory],
                        image: &[makeshift_kernel::SubShapeHistory],
                        fused: &[makeshift_kernel::SubShapeHistory]| {
                for (i, h) in own.iter_mut().enumerate() {
                    let mut d: Vec<u32> = h.descendants().to_vec();
                    for &j in image[i].descendants() {
                        d.extend_from_slice(fused[j as usize].descendants());
                    }
                    d.sort_unstable();
                    d.dedup();
                    if !d.is_empty() {
                        h.fate = Fate::Modified(d);
                    }
                }
            };
            both(&mut h0.faces, &img.faces, &h1.faces);
            both(&mut h0.edges, &img.edges, &h1.edges);
            c.chain(h0);
            c.shape = Some(r.shape);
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
        for &t in &ts {
            let res = self
                .k
                .transform(cur, t)
                .map_err(|e| self.kfail(args, &["by"], e))?;
            cur = res.shape;
            c.unary(res);
        }
        let v = self.commit(body, c, op, args, vec![])?;
        self.note_rigid(body, ts);
        Ok(v)
    }

    /// `scale by: k` or `by: (kx, ky, kz)`, about the world origin like
    /// `rotate` (spec §7.1).
    fn scale(&mut self, body: usize, args: &Args) -> EResult<Value> {
        let Some(shape) = self.bodies[body].timeline.current() else {
            return err("`scale` before any material", args.head_range);
        };
        let (v, r) = self.need(args, "by")?;
        let factors = match v {
            Value::Tuple(_) => {
                let t = self.tuple_n(v, 3, r, "scale by:")?;
                [
                    self.to_number(&t[0], r)?,
                    self.to_number(&t[1], r)?,
                    self.to_number(&t[2], r)?,
                ]
            }
            v => [self.to_number(v, r)?; 3],
        };
        if factors.iter().any(|&f| !(f > 0.0)) {
            return err(
                "scale factors must be positive (use `mirror` to reflect)",
                r,
            );
        }
        let mut c = self.composite(body);
        let res = self
            .k
            .transform(
                shape,
                Transform::Scale {
                    origin: [0.0; 3],
                    factors,
                },
            )
            .map_err(|e| self.kfail(args, &["by"], e))?;
        c.unary(res);
        self.commit(body, c, "scale", args, vec![])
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
        self.tool_bodies.insert(*other);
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
        // experimental (D4): merge the coplanar splits the boolean left
        // (AllBooleans did it in `tool`)
        if self.unify == crate::eval::Unify::BodyBooleans
            && let Some(shape) = c.shape
        {
            let merged = self.k.unify(shape).map_err(|e| self.kfail(args, &[], e))?;
            c.unary(merged);
        }
        self.commit(body, c, name, args, vec![])
    }
}

/// A 45deg teardrop around `c` of radius `r`, its point towards `tip`
/// (radians), as a region loop: `hole … tip:` (§7.1). The same outline as
/// the `teardrop` entity (§6.3).
fn teardrop_segs(c: Vec2, r: f64, tip: f64) -> Vec<Seg> {
    use std::f64::consts::{FRAC_PI_4, PI};
    let at = |a: f64, d: f64| [c[0] + d * a.cos(), c[1] + d * a.sin()];
    let (t1, t2) = (at(tip + FRAC_PI_4, r), at(tip - FRAC_PI_4, r));
    let point = at(tip, r * std::f64::consts::SQRT_2);
    let tag = || "wall".to_string();
    vec![
        Seg::Arc {
            a: t1,
            m: at(tip + PI, r),
            b: t2,
            tag: tag(),
        },
        Seg::Line {
            a: t2,
            b: point,
            tag: tag(),
        },
        Seg::Line {
            a: point,
            b: t1,
            tag: tag(),
        },
    ]
}
