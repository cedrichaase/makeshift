//! Members, methods, indexing, built-in functions (§4, §8, §10.1), and
//! face/edge reference resolution through the body timeline (§8, §8.1).

use std::f64::consts::TAU;
use std::rc::Rc;

use makeshift_kernel::naming::{KeyError, shared_edges};
use makeshift_kernel::{CurveKind, SurfaceKind, Vec3};
use makeshift_syntax::{TextRange, did_you_mean};

use crate::diag::{Diagnostic, EResult, err};
use crate::eval::Evaluator;
use crate::fastener;
use crate::geom::{self, Frame, dot};
use crate::sketch::{self, EdgeRef, Entity, Item, Props, RegionKind};
use crate::value::{Bounds, Dim, EdgeSet, FaceSet, FeatureRef, Num, Value};

type CallArgs = Vec<(Option<String>, Value, TextRange)>;

/// Edge sampling for `edge_near` distances: fine enough that a point
/// written to 0.01 mm on an edge is closest to that edge.
pub(crate) const PICK_LINEAR_MM: f64 = 0.001;
pub(crate) const PICK_ANGULAR_RAD: f64 = 0.02;

/// Normal tolerance for `.where(normal:)` (spec §15.10: 0.01 rad).
const NORMAL_TOL: f64 = 0.01;

impl Evaluator<'_> {
    // ------------------------------------------------- face/edge sets --

    fn step_shape(&self, body: usize, step: usize) -> makeshift_kernel::ShapeId {
        self.bodies[body].timeline.steps[step].shape
    }

    /// `… no longer exists` (§8.1), with a `help:` that suggests what to
    /// refer to instead (§14). `normal` is the removed faces' common normal,
    /// if known.
    fn removed_error(
        &self,
        desc: &str,
        body: usize,
        step: usize,
        range: TextRange,
        normal: Option<Vec3>,
    ) -> Box<Diagnostic> {
        let meta = &self.bodies[body].meta[step];
        let mut d = Diagnostic::error(format!("reference `{desc}` no longer exists"), range)
            .with_label(format!("removed by `{}` at line {}", meta.op, meta.line))
            .with_secondary(meta.range, format!("`{desc}` was removed here"));
        if let Some(h) = self.removed_help(body, step, normal) {
            d = d.with_help(h);
        }
        Box::new(d)
    }

    /// What to refer to instead of a face that step `step` removed.
    fn removed_help(&self, body: usize, step: usize, normal: Option<Vec3>) -> Option<String> {
        let meta = &self.bodies[body].meta[step];
        let op = meta.op;
        let named = |n: &str| -> Vec<String> {
            self.step_names(body, step)
                .into_iter()
                .map(|g| format!("`{n}{g}`"))
                .collect()
        };
        match op {
            "shell" => {
                let sel = match normal.and_then(axis_text) {
                    Some(d) => format!(".inner.min({d})"),
                    None => ".inner".to_string(),
                };
                Some(match &meta.name {
                    Some(n) => format!("use the shell's inner faces instead: `{n}{sel}`"),
                    None => format!(
                        "bind the shell (`walls = shell …`) and use its inner faces instead: `walls{sel}`"
                    ),
                })
            }
            "cut" | "hole" | "subtract" | "fillet" | "chamfer" | "intersect" | "push"
            | "pocket" | "dogbone" | "gusset" => match &meta.name {
                Some(n) => {
                    let refs = named(n);
                    (!refs.is_empty()).then(|| {
                        format!(
                            "refer to the faces the `{op}` made instead: {}",
                            refs.join(", ")
                        )
                    })
                }
                None => {
                    let refs = named("");
                    let list = if refs.is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", refs.join(", "))
                    };
                    Some(format!(
                        "bind the `{op}` at line {} (`{op}1 = {op} …`) to refer to the faces it made{list}",
                        meta.line
                    ))
                }
            },
            _ => None,
        }
    }

    /// The generated references of a step, as written after its binding
    /// (`.end`, `.sides`, `.faces`).
    fn step_names(&self, body: usize, step: usize) -> Vec<String> {
        let st = &self.bodies[body].timeline.steps[step];
        let mut v: Vec<String> = st
            .named
            .iter()
            .filter(|(t, f, _)| !f.is_empty() && !t.contains('.') && !t.starts_with("edge"))
            .map(|(t, _, _)| format!(".{t}"))
            .collect();
        if !self.bodies[body].meta[step].sides.is_empty() {
            v.push(".sides".into());
        }
        v.dedup();
        v
    }

    /// The common outward normal of `faces` at `step`, if they share one.
    fn faces_normal_at(&self, body: usize, step: usize, faces: &[u32]) -> Option<Vec3> {
        let infos = self.k.faces(self.step_shape(body, step)).ok()?;
        let n = infos.get(*faces.first()? as usize)?.normal;
        faces
            .iter()
            .all(|&f| {
                infos
                    .get(f as usize)
                    .is_some_and(|i| dot(i.normal, n) > 1.0 - 1e-6)
            })
            .then_some(n)
    }

    /// Maps a face set to the body's current state (point of use, §8).
    pub fn faces_now(&self, fs: &FaceSet, range: TextRange) -> EResult<FaceSet> {
        let b = &self.bodies[fs.body];
        let last = b.last_step().expect("set of a non-empty body");
        let mut f = fs.faces.clone();
        for s in fs.step + 1..=last {
            let h = b.timeline.steps[s].body_history.as_ref().expect("history");
            f = h.map_faces(&f);
            if f.is_empty() && !fs.faces.is_empty() {
                let n = self.faces_normal_at(fs.body, fs.step, &fs.faces);
                return Err(self.removed_error(&fs.desc, fs.body, s, range, n));
            }
        }
        Ok(FaceSet {
            body: fs.body,
            step: last,
            faces: f,
            desc: fs.desc.clone(),
        })
    }

    pub fn edges_now(&self, es: &EdgeSet, range: TextRange) -> EResult<EdgeSet> {
        let b = &self.bodies[es.body];
        let last = b.last_step().expect("set of a non-empty body");
        let mut e = es.edges.clone();
        for s in es.step + 1..=last {
            let h = b.timeline.steps[s].body_history.as_ref().expect("history");
            let mut out: Vec<u32> = e
                .iter()
                .flat_map(|&i| h.edges[i as usize].descendants().iter().copied())
                .collect();
            out.sort_unstable();
            out.dedup();
            e = out;
            if e.is_empty() && !es.edges.is_empty() {
                return Err(self.removed_error(&es.desc, es.body, s, range, None));
            }
        }
        Ok(EdgeSet {
            body: es.body,
            step: last,
            edges: e,
            desc: es.desc.clone(),
        })
    }

    /// Resolves generator names of a feature at the body's current state.
    pub fn resolve(
        &self,
        f: &FeatureRef,
        keys: &[String],
        desc: &str,
        range: TextRange,
    ) -> EResult<FaceSet> {
        let b = &self.bodies[f.body];
        let at = b.last_step().expect("feature in body");
        let refs: Vec<&str> = keys.iter().map(|s| s.as_str()).collect();
        match b.timeline.resolve_keys(&*self.k, f.step, &refs, at) {
            Ok(r) => {
                if !r.suspicious.is_empty() {
                    // geometric guard (kernel spike): a descendant changed
                    // surface type or normal, so the history looks wrong
                    self.warn(
                        Diagnostic::warning(
                            format!("history for `{desc}` is suspicious: {} face(s) changed type or normal", r.suspicious.len()),
                            range,
                        )
                        .with_help("the reference may now point at a different face; check it in the viewport"),
                    );
                }
                Ok(FaceSet {
                    body: f.body,
                    step: at,
                    faces: r.faces,
                    desc: desc.to_string(),
                })
            }
            Err(KeyError::Consumed { step }) => {
                let st = &b.timeline.steps[f.step];
                let mut faces: Vec<u32> = st
                    .named
                    .iter()
                    .filter(|(t, _, _)| keys.contains(t))
                    .flat_map(|(_, fs, _)| fs.iter().copied())
                    .collect();
                faces.sort_unstable();
                faces.dedup();
                let n = self.faces_normal_at(f.body, f.step, &faces);
                Err(self.removed_error(desc, f.body, step, range, n))
            }
            Err(KeyError::NothingGenerated) => Err(Box::new(
                Diagnostic::error(format!("reference `{desc}` was never created"), range)
                    .with_label(format!(
                        "the `{}` at line {} generated no face for it",
                        f.op, b.meta[f.step].line
                    )),
            )),
            Err(KeyError::UnknownName) => {
                let names = self.feature_names(f);
                let mut d = Diagnostic::error(
                    format!(
                        "`{}` ({}) has no face named `{}`",
                        f.name,
                        f.op,
                        keys.join("`/`")
                    ),
                    range,
                );
                let plain: Vec<&str> = names
                    .iter()
                    .filter_map(|n| n.strip_prefix('.'))
                    .filter(|n| !n.contains('('))
                    .collect();
                let guess = match keys {
                    [k] => did_you_mean(k, plain.iter().copied()),
                    _ => None,
                };
                d = match guess {
                    Some(g) => d.with_help(format!(
                        "did you mean `.{g}`? `{}` has: {}",
                        f.name,
                        names.join(" ")
                    )),
                    None => d.with_help(format!("it has: {}", names.join(" "))),
                };
                Err(Box::new(d))
            }
            Err(KeyError::Kernel(e)) => err(e.message, range),
        }
    }

    fn feature_names(&self, f: &FeatureRef) -> Vec<String> {
        let st = &self.bodies[f.body].timeline.steps[f.step];
        let mut v: Vec<String> = st
            .named
            .iter()
            .map(|(t, _, _)| t.clone())
            .filter(|t| !t.contains('.') && !t.starts_with("edge"))
            .map(|t| format!(".{t}"))
            .collect();
        if !self.bodies[f.body].meta[f.step].sides.is_empty() {
            v.push(".side(e)".into());
            v.push(".sides".into());
        }
        v.push(".edges".into());
        v
    }

    pub fn face_infos(&self, fs: &FaceSet) -> EResult<Vec<makeshift_kernel::FaceInfo>> {
        self.k
            .faces(self.step_shape(fs.body, fs.step))
            .map_err(|e| Box::new(Diagnostic::error(e.message, TextRange::empty(0.into()))))
    }

    pub fn face_normal(&self, fs: &FaceSet, r: TextRange) -> EResult<Vec3> {
        let infos = self.face_infos(fs)?;
        let Some(&f0) = fs.faces.first() else {
            return err(format!("`{}` is empty", fs.desc), r);
        };
        let n = infos[f0 as usize].normal;
        for &f in &fs.faces {
            if dot(infos[f as usize].normal, n) < 1.0 - 1e-6 {
                return err(format!("`{}` has faces with different normals", fs.desc), r);
            }
        }
        Ok(n)
    }

    /// `sketch on:` / `hole on:` / `mirror plane:` (§6.2, §8.1): a datum
    /// plane, or a planar face set whose faces are all coplanar.
    pub fn plane_of(&self, v: &Value, r: TextRange, what: &str) -> EResult<(Frame, bool)> {
        match v {
            Value::Plane(f) => Ok((*f, false)),
            Value::Faces(fs) => {
                let fs = self.faces_now(fs, r)?;
                let infos = self.face_infos(&fs)?;
                if fs.faces.is_empty() {
                    return err(format!("`{what}` got an empty face set"), r);
                }
                let f0 = &infos[fs.faces[0] as usize];
                for &f in &fs.faces {
                    let fi = &infos[f as usize];
                    if fi.surface != SurfaceKind::Plane {
                        return Err(Box::new(
                            Diagnostic::error(format!("`{what}` needs a planar face"), r)
                                .with_label(format!("`{}` includes a curved face", fs.desc)),
                        ));
                    }
                    let off = dot(geom::sub(fi.centroid, f0.centroid), f0.normal).abs();
                    if dot(fi.normal, f0.normal) < 1.0 - 1e-9 || off > 1e-6 {
                        return Err(Box::new(
                            Diagnostic::error(
                                format!("`{what}` needs one plane, but `{}` resolves to {} faces that are not coplanar", fs.desc, fs.faces.len()),
                                r,
                            )
                            .with_help("pick one face, e.g. with `.max(z)` or `.near(point)`"),
                        ));
                    }
                }
                Ok((Frame::on_face(f0.normal, f0.centroid), true))
            }
            o => err(
                format!(
                    "`{what}` expected a plane or a planar face, found {}",
                    o.type_name()
                ),
                r,
            ),
        }
    }

    fn all_faces_of_feature(&self, f: &FeatureRef, desc: &str, r: TextRange) -> EResult<FaceSet> {
        let st = &self.bodies[f.body].timeline.steps[f.step];
        let keys: Vec<String> = st.named.iter().map(|(t, _, _)| t.clone()).collect();
        let b = &self.bodies[f.body];
        let at = b.last_step().expect("step");
        let mut faces = Vec::new();
        for k in &keys {
            if let Ok(res) = b.timeline.resolve_keys(&*self.k, f.step, &[k.as_str()], at) {
                faces.extend(res.faces);
            }
        }
        faces.sort_unstable();
        faces.dedup();
        if faces.is_empty() {
            return err(
                format!("`{desc}`: every face of `{}` has been removed", f.name),
                r,
            );
        }
        Ok(FaceSet {
            body: f.body,
            step: at,
            faces,
            desc: desc.into(),
        })
    }

    fn edges_of(&self, fs: &FaceSet, desc: &str) -> EResult<EdgeSet> {
        let shape = self.step_shape(fs.body, fs.step);
        let mut e = Vec::new();
        for &f in &fs.faces {
            e.extend(
                self.k.face_edges(shape, f).map_err(|e| {
                    Box::new(Diagnostic::error(e.message, TextRange::empty(0.into())))
                })?,
            );
        }
        // degenerate edges (sphere poles, seams collapse) are not useful
        let infos = self
            .k
            .edges(shape)
            .map_err(|e| Box::new(Diagnostic::error(e.message, TextRange::empty(0.into()))))?;
        e.retain(|&i| infos[i as usize].curve != CurveKind::Degenerate);
        e.sort_unstable();
        e.dedup();
        Ok(EdgeSet {
            body: fs.body,
            step: fs.step,
            edges: e,
            desc: desc.into(),
        })
    }

    fn body_faces(&self, b: usize, desc: &str, r: TextRange) -> EResult<FaceSet> {
        let Some(at) = self.bodies[b].last_step() else {
            return err(
                format!("body `{}` has no material yet", self.bodies[b].name),
                r,
            );
        };
        let n = self
            .k
            .faces(self.step_shape(b, at))
            .map_err(|e| Box::new(Diagnostic::error(e.message, r)))?
            .len() as u32;
        Ok(FaceSet {
            body: b,
            step: at,
            faces: (0..n).collect(),
            desc: desc.into(),
        })
    }

    // ------------------------------------------------------------ members --

    pub fn member(
        &mut self,
        v: Value,
        name: &str,
        recv_range: TextRange,
        name_range: TextRange,
        range: TextRange,
    ) -> EResult<Value> {
        let desc = self.text(range).to_string();
        let unknown = |what: String, cands: &[&str]| -> Box<Diagnostic> {
            let mut d = Diagnostic::error(format!("{what} has no member `.{name}`"), name_range);
            if let Some(s) = did_you_mean(name, cands.iter().copied()) {
                d = d.with_help(format!("did you mean `.{s}`?"));
            } else if !cands.is_empty() {
                d = d.with_help(format!(
                    "members: {}",
                    cands
                        .iter()
                        .map(|c| format!(".{c}"))
                        .collect::<Vec<_>>()
                        .join(" ")
                ));
            }
            Box::new(d)
        };
        match &v {
            Value::Tuple(t) => {
                let i = match name {
                    "x" => 0,
                    "y" => 1,
                    "z" => 2,
                    _ => return Err(unknown(v.type_name(), &["x", "y", "z"])),
                };
                t.get(i)
                    .cloned()
                    .ok_or_else(|| unknown(v.type_name(), &["x", "y"]))
            }
            Value::Fastener(f) => f
                .field(name)
                .map(Value::len)
                .ok_or_else(|| unknown(format!("fastener `{}`", f.name), fastener::FIELDS)),
            Value::Bounds(b) => match name {
                "w" => Ok(Value::len(b.max[0] - b.min[0])),
                "h" => Ok(Value::len(b.max[1] - b.min[1])),
                "min" => Ok(Value::Tuple(Rc::new(
                    b.min.iter().map(|&c| Value::len(c)).collect(),
                ))),
                "max" => Ok(Value::Tuple(Rc::new(
                    b.max.iter().map(|&c| Value::len(c)).collect(),
                ))),
                _ => Err(unknown("bounds".into(), &["w", "h", "min", "max"])),
            },
            Value::Sketch(s) => match s.names.iter().find(|(n, _)| n == name) {
                Some((_, v)) => Ok(v.clone()),
                None => {
                    let c: Vec<&str> = s.names.iter().map(|(n, _)| n.as_str()).collect();
                    Err(unknown(
                        format!("sketch `{}`", s.name.as_deref().unwrap_or("?")),
                        &c,
                    ))
                }
            },
            Value::Namespace(ns) => match ns.names.iter().find(|(n, _)| n == name) {
                Some((_, v)) => Ok(v.clone()),
                None => {
                    let c: Vec<&str> = ns.names.iter().map(|(n, _)| n.as_str()).collect();
                    Err(unknown(format!("this call of `{}`", ns.def), &c))
                }
            },
            Value::Entity(e) => self
                .entity_member(e, name, name_range)
                .map_err(|_| unknown(format!("a {}", e.kind), entity_members(e))),
            Value::Feature(f) => {
                let f = f.clone();
                match name {
                    "edges" => {
                        let fs = self.all_faces_of_feature(&f, &desc, range)?;
                        Ok(Value::Edges(Rc::new(self.edges_of(&fs, &desc)?)))
                    }
                    "sides" => {
                        let sides = self.bodies[f.body].meta[f.step].sides.clone();
                        if sides.is_empty() {
                            return Err(unknown(format!("`{}` ({})", f.name, f.op), &[]));
                        }
                        Ok(Value::Faces(Rc::new(
                            self.resolve(&f, &sides, &desc, range)?,
                        )))
                    }
                    "faces" => {
                        let has = self.bodies[f.body].timeline.steps[f.step]
                            .named
                            .iter()
                            .any(|(t, _, _)| t == "faces");
                        if has {
                            Ok(Value::Faces(Rc::new(self.resolve(
                                &f,
                                &["faces".into()],
                                &desc,
                                range,
                            )?)))
                        } else {
                            Ok(Value::Faces(Rc::new(
                                self.all_faces_of_feature(&f, &desc, range)?,
                            )))
                        }
                    }
                    "side" if f.op != "cylinder" => err(
                        format!(
                            "`.side` of a `{}` needs the generating entity: `.side(e)`",
                            f.op
                        ),
                        name_range,
                    ),
                    _ => Ok(Value::Faces(Rc::new(self.resolve(
                        &f,
                        &[name.to_string()],
                        &desc,
                        range,
                    )?))),
                }
            }
            Value::Faces(fs) => {
                let fs = self.faces_now(fs, recv_range)?;
                match name {
                    "edges" => Ok(Value::Edges(Rc::new(self.edges_of(&fs, &desc)?))),
                    "center" => {
                        let infos = self.face_infos(&fs)?;
                        let (mut c, mut a) = ([0.0; 3], 0.0);
                        for &f in &fs.faces {
                            let fi = &infos[f as usize];
                            c = geom::add(c, geom::scale(fi.centroid, fi.area));
                            a += fi.area;
                        }
                        if a <= 0.0 {
                            return err(format!("`{}` is empty", fs.desc), range);
                        }
                        Ok(Value::point3(geom::scale(c, 1.0 / a)))
                    }
                    "normal" => Ok(Value::Dir(self.face_normal(&fs, range)?)),
                    "bounds" => self.face_bounds(&fs, range),
                    "count" => Ok(Value::num(fs.faces.len() as f64)),
                    _ => Err(unknown(
                        "faces".into(),
                        &["center", "normal", "bounds", "edges", "count"],
                    )),
                }
            }
            Value::EdgeRef(e) => {
                let what = format!("edge `.{}` of a {}", e.part, e.entity.kind);
                let Some((a, b)) = e.line() else {
                    return Err(unknown(what, &[]));
                };
                let d = [b[0] - a[0], b[1] - a[1]];
                Ok(match name {
                    "start" => Value::point2(a),
                    "end" => Value::point2(b),
                    "mid" => Value::point2([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]),
                    "length" => Value::len(d[0].hypot(d[1])),
                    "angle" => Value::Num(Num::angle(d[1].atan2(d[0]))),
                    _ => return Err(unknown(what, EDGE_MEMBERS)),
                })
            }
            Value::Edges(es) => match name {
                "count" => Ok(Value::num(
                    self.edges_now(es, recv_range)?.edges.len() as f64
                )),
                _ => Err(unknown("edges".into(), &["count"])),
            },
            Value::Target(t) => self.target_member(*t, name, range),
            Value::Body(b) if self.bodies[*b].req_names.iter().any(|(n, _)| n == name) => {
                let (_, v) = self.bodies[*b]
                    .req_names
                    .iter()
                    .find(|(n, _)| n == name)
                    .expect("found");
                Ok(v.clone())
            }
            Value::Body(b) => match name {
                "faces" => Ok(Value::Faces(Rc::new(self.body_faces(*b, &desc, range)?))),
                "edges" => {
                    let fs = self.body_faces(*b, &desc, range)?;
                    Ok(Value::Edges(Rc::new(self.edges_of(&fs, &desc)?)))
                }
                _ => Err(unknown(
                    format!("body `{}`", self.bodies[*b].name),
                    &["faces", "edges"],
                )),
            },
            Value::List(l) => {
                // broadcast members over lists (e.g. `holes.center`)
                let mut out = Vec::new();
                for x in l.iter() {
                    out.push(self.member(x.clone(), name, recv_range, name_range, range)?);
                }
                Ok(Value::list(out))
            }
            o => Err(unknown(o.type_name(), &[])),
        }
    }

    fn entity_member(&mut self, e: &Rc<Entity>, name: &str, r: TextRange) -> EResult<Value> {
        let edge = |part: &str| {
            Value::EdgeRef(Rc::new(EdgeRef {
                entity: e.clone(),
                part: part.into(),
            }))
        };
        let p2 = Value::point2;
        let bounds = || {
            let (lo, hi) = e.bounds();
            Value::Bounds(Rc::new(Bounds {
                min: lo.to_vec(),
                max: hi.to_vec(),
            }))
        };
        if name == "bounds" {
            return Ok(bounds());
        }
        Ok(match (&e.props, name) {
            (Props::Point { p }, "x") => Value::len(p[0]),
            (Props::Point { p }, "y") => Value::len(p[1]),
            (Props::Line { a, .. }, "start") | (Props::Arc { a, .. }, "start") => p2(*a),
            (Props::Line { b, .. }, "end") | (Props::Arc { b, .. }, "end") => p2(*b),
            (Props::Line { a, b }, "mid") => p2([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]),
            (Props::Line { a, b }, "length") => {
                Value::len(((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt())
            }
            (Props::Line { a, b }, "angle") => {
                Value::Num(Num::angle((b[1] - a[1]).atan2(b[0] - a[0])))
            }
            (Props::Arc { c, .. }, "center") | (Props::Circle { c, .. }, "center") => p2(*c),
            (Props::Arc { r, .. }, "r") | (Props::Circle { r, .. }, "r") => Value::len(*r),
            (Props::Circle { r, .. }, "d") => Value::len(2.0 * r),
            (Props::Teardrop { c, .. }, "center") => p2(*c),
            (Props::Teardrop { r, .. }, "r") => Value::len(*r),
            (Props::Teardrop { r, .. }, "d") => Value::len(2.0 * r),
            (Props::Rect { .. }, "left" | "right" | "top" | "bottom") => edge(name),
            (Props::Rect { corners, .. }, "corners") => {
                Value::list(corners.iter().map(|c| p2(*c)).collect())
            }
            (Props::Rect { center, .. }, "center") => p2(*center),
            (Props::Rect { w, .. }, "w") => Value::len(*w),
            (Props::Rect { h, .. }, "h") => Value::len(*h),
            (Props::Slot { a, .. }, "start") => p2(*a),
            (Props::Slot { b, .. }, "end") => p2(*b),
            (Props::Polygon { corners }, "corners") => {
                Value::list(corners.iter().map(|c| p2(*c)).collect())
            }
            (Props::Polygon { corners }, "edges") => Value::list(
                (0..corners.len())
                    .map(|k| edge(&format!("edge{k}")))
                    .collect(),
            ),
            (Props::Polyline { points }, "points") => {
                Value::list(points.iter().map(|c| p2(*c)).collect())
            }
            (Props::Polyline { points }, "segments") => {
                // one per segment, not counting `round:` corner arcs
                let n = points.len() - usize::from(e.closed.is_none());
                Value::list((0..n).map(|k| edge(&format!("segment{k}"))).collect())
            }
            _ => return err("no such member", r),
        })
    }

    // ------------------------------------------------------------ methods --

    pub fn method(
        &mut self,
        v: Value,
        name: &str,
        args: CallArgs,
        recv_range: TextRange,
        name_range: TextRange,
        range: TextRange,
    ) -> EResult<Value> {
        let desc = self.text(range).to_string();
        let arg = |i: usize, label: &str| -> Option<(Value, TextRange)> {
            args.iter()
                .find(|(l, _, _)| l.as_deref() == Some(label))
                .or_else(|| args.iter().filter(|(l, _, _)| l.is_none()).nth(i))
                .map(|(_, v, r)| (v.clone(), *r))
        };
        let need = |i: usize, label: &str| -> EResult<(Value, TextRange)> {
            arg(i, label).ok_or_else(|| {
                Box::new(Diagnostic::error(
                    format!("`.{name}(...)` needs `{label}`"),
                    range,
                ))
            })
        };
        match (&v, name) {
            (Value::Plane(f), "offset") => {
                let (d, r) = need(0, "by")?;
                Ok(Value::Plane(f.offset(self.to_length(&d, r)?)))
            }
            (Value::Faces(_), "offset") => {
                let (f, _) = self.plane_of(&v, recv_range, "offset")?;
                let (d, r) = need(0, "by")?;
                Ok(Value::Plane(f.offset(self.to_length(&d, r)?)))
            }
            (Value::Feature(f), "side") => {
                let f = f.clone();
                let (a, r) = need(0, "e")?;
                let keys = self.generator_tags(&a, r)?;
                if keys.is_empty() {
                    return err("`.side(...)` got nothing", r);
                }
                Ok(Value::Faces(Rc::new(
                    self.resolve(&f, &keys, &desc, range)?,
                )))
            }
            (Value::Entity(e), "inset") if matches!(e.props, Props::Rect { .. }) => {
                let (d, r) = need(0, "d")?;
                let d = self.to_length(&d, r)?;
                let Props::Rect {
                    center,
                    w,
                    h,
                    angle,
                    ..
                } = e.props
                else {
                    unreachable!()
                };
                let id = self.ids.fresh();
                let mut ne = sketch::rect(
                    id,
                    e.frame,
                    center,
                    [w - 2.0 * d, h - 2.0 * d],
                    [0.0, 0.0],
                    0.0,
                    angle,
                )
                .map_err(|m| Box::new(Diagnostic::error(m, range)))?;
                ne.construction = true;
                Ok(Value::Entity(Rc::new(ne)))
            }
            (Value::Faces(fs), _) => {
                let fs = self.faces_now(fs, recv_range)?;
                self.face_selector(fs, name, &args, name_range, range)
            }
            (Value::Edges(es), _) => {
                let es = self.edges_now(es, recv_range)?;
                self.edge_selector(es, name, &args, name_range, range)
            }
            (Value::Body(b), "edge_near") => {
                let b = *b;
                let (p, r) = need(0, "p")?;
                let p = self.to_vec3(&p, r)?;
                self.edge_near(b, p, range)
            }
            (Value::Body(b), "face_near") => {
                let b = *b;
                let (p, r) = need(0, "p")?;
                let p = self.to_vec3(&p, r)?;
                self.face_near(b, p, range)
            }
            (
                Value::Feature(_) | Value::Body(_),
                "where" | "parallel" | "max" | "min" | "near" | "except",
            ) => {
                let all = self.member(v.clone(), "faces", recv_range, name_range, recv_range)?;
                self.method(all, name, args, recv_range, name_range, range)
            }
            (Value::Sketch(s), "only") => {
                let s = s.clone();
                let mut items = Vec::new();
                for (label, v, r) in &args {
                    if let Some(l) = label {
                        return err(format!("`.only(...)` takes no `{l}:`"), *r);
                    }
                    self.only_items(&s, v, *r, &mut items)?;
                }
                if items.is_empty() {
                    return err(
                        "`.only(...)` needs at least one entity of the sketch",
                        range,
                    );
                }
                let node =
                    sketch::only(&items).map_err(|m| Box::new(Diagnostic::error(m, range)))?;
                Ok(self.sketch_region(&s, node))
            }
            (Value::Sketch(s), "region_near") => {
                let s = s.clone();
                let (p, r) = need(0, "p")?;
                let p = self.to_point2(&p, r, Some(&s.frame))?;
                let items = s.profile_items();
                let node = sketch::region_near(&items, p)
                    .map_err(|m| Box::new(Diagnostic::error(m, range)))?;
                Ok(self.sketch_region(&s, node))
            }
            _ => err(
                format!("{} has no method `.{name}(...)`", v.type_name()),
                name_range,
            ),
        }
    }

    /// `body.edge_near(p)` (spec §8, a pick): the edge of the body's
    /// current shape closest to `p`, measured to the edge's curve. Ties go
    /// to the edge whose midpoint is closer, then to the lowest edge index.
    /// Flagged as fragile.
    fn edge_near(&mut self, b: usize, p: Vec3, range: TextRange) -> EResult<Value> {
        let Some(at) = self.bodies[b].last_step() else {
            return err(
                format!("body `{}` has no material yet", self.bodies[b].name),
                range,
            );
        };
        let shape = self.step_shape(b, at);
        let n = self
            .k
            .edges(shape)
            .map_err(|e| Box::new(Diagnostic::error(e.message, range)))?
            .len() as u32;
        let all: Vec<u32> = (0..n).collect();
        let Some(e) = self.nearest_edge(shape, &all, p, range)? else {
            return err(
                format!("body `{}` has no edges", self.bodies[b].name),
                range,
            );
        };
        self.warn(
            Diagnostic::warning("picking an edge by position is fragile", range).with_help(
                "prefer `edge(a, b)` with generator names, or a selector (spec §8); \
                 `makeshift fmt --suggest-refs` proposes one",
            ),
        );
        Ok(Value::Edges(Rc::new(EdgeSet {
            body: b,
            step: at,
            edges: vec![e],
            desc: self.text(range).into(),
        })))
    }

    /// `body.face_near(p)` (spec §8, a pick): the face of the body's
    /// current shape closest to `p` (exact distance to the face). Ties go to
    /// the face whose centroid is closer, then to the lowest face index.
    /// Flagged as fragile.
    fn face_near(&mut self, b: usize, p: Vec3, range: TextRange) -> EResult<Value> {
        let all = self.body_faces(b, "", range)?;
        let shape = self.step_shape(b, all.step);
        let Some(f) = self.nearest_face(shape, &all.faces, p, range)? else {
            return err(
                format!("body `{}` has no faces", self.bodies[b].name),
                range,
            );
        };
        self.warn(
            Diagnostic::warning("picking a face by position is fragile", range).with_help(
                "prefer a generator name such as `plate.end`, or a selector (spec §8); \
                 `makeshift fmt --suggest-refs` proposes one",
            ),
        );
        Ok(Value::Faces(Rc::new(FaceSet {
            body: b,
            step: all.step,
            faces: vec![f],
            desc: self.text(range).into(),
        })))
    }

    /// The face of `faces` nearest to `p` (exact distance to the face),
    /// ties broken by centroid distance, then by index.
    fn nearest_face(
        &self,
        shape: makeshift_kernel::ShapeId,
        faces: &[u32],
        p: Vec3,
        range: TextRange,
    ) -> EResult<Option<u32>> {
        let kerr = |e: makeshift_kernel::KernelError| Box::new(Diagnostic::error(e.message, range));
        let dist = self.k.face_distances(shape, faces, p).map_err(kerr)?;
        let infos = self.k.faces(shape).map_err(kerr)?;
        Ok(nearest(faces, &dist, |f| {
            geom::norm(geom::sub(infos[f as usize].centroid, p))
        }))
    }

    /// The edge of `edges` nearest to `p` (distance to the edge's curve,
    /// sampled to [`PICK_LINEAR_MM`]), ties broken by midpoint distance,
    /// then by index. Degenerate edges never win.
    fn nearest_edge(
        &self,
        shape: makeshift_kernel::ShapeId,
        edges: &[u32],
        p: Vec3,
        range: TextRange,
    ) -> EResult<Option<u32>> {
        let kerr = |e: makeshift_kernel::KernelError| Box::new(Diagnostic::error(e.message, range));
        let polys = self
            .k
            .edge_polylines(shape, PICK_LINEAR_MM, PICK_ANGULAR_RAD)
            .map_err(kerr)?;
        let infos = self.k.edges(shape).map_err(kerr)?;
        let dist: Vec<f64> = edges
            .iter()
            .map(|&e| match polys.get(e as usize) {
                Some(pl) if !pl.is_empty() => geom::polyline_distance(pl, p),
                _ => f64::INFINITY,
            })
            .collect();
        Ok(nearest(edges, &dist, |e| {
            geom::norm(geom::sub(infos[e as usize].mid, p))
        }))
    }

    /// `.bounds` of a planar face (or coplanar face set) in the face's
    /// sketch frame (§4, §6.2): the box around its boundary edges, whose
    /// curves are sampled to [`PICK_LINEAR_MM`].
    fn face_bounds(&self, fs: &FaceSet, range: TextRange) -> EResult<Value> {
        let (frame, _) = self.plane_of(&Value::Faces(Rc::new(fs.clone())), range, ".bounds")?;
        let shape = self.step_shape(fs.body, fs.step);
        let kerr = |e: makeshift_kernel::KernelError| Box::new(Diagnostic::error(e.message, range));
        let polys = self
            .k
            .edge_polylines(shape, PICK_LINEAR_MM, PICK_ANGULAR_RAD)
            .map_err(kerr)?;
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for &f in &fs.faces {
            for e in self.k.face_edges(shape, f).map_err(kerr)? {
                for &q in polys.get(e as usize).map_or(&[][..], Vec::as_slice) {
                    let uv = frame.project(q);
                    for i in 0..2 {
                        lo[i] = lo[i].min(uv[i]);
                        hi[i] = hi[i].max(uv[i]);
                    }
                }
            }
        }
        if !lo[0].is_finite() {
            return err(format!("`{}` has no boundary", fs.desc), range);
        }
        Ok(Value::Bounds(Rc::new(Bounds {
            min: lo.to_vec(),
            max: hi.to_vec(),
        })))
    }

    /// Generator tags named by an entity edge, an entity, or a list.
    pub fn generator_tags(&self, v: &Value, r: TextRange) -> EResult<Vec<String>> {
        Ok(match v {
            Value::EdgeRef(e) => e.tags(),
            Value::Entity(e) => e.tags(),
            Value::Region(_) => {
                return err(
                    "`.side(...)` takes an entity or an entity edge, not a region",
                    r,
                );
            }
            Value::List(l) => {
                let mut out = Vec::new();
                for x in l.iter() {
                    out.extend(self.generator_tags(x, r)?);
                }
                out
            }
            o => {
                return err(
                    format!(
                        "`.side(...)` takes a sketch entity or entity edge, found {}",
                        o.type_name()
                    ),
                    r,
                );
            }
        })
    }

    fn face_selector(
        &mut self,
        fs: FaceSet,
        name: &str,
        args: &CallArgs,
        name_range: TextRange,
        range: TextRange,
    ) -> EResult<Value> {
        let infos = self.face_infos(&fs)?;
        let desc = self.text(range).to_string();
        let first = |label: &str| {
            args.iter()
                .find(|(l, _, _)| l.as_deref() == Some(label))
                .or(args.first())
                .cloned()
        };
        let keep: Vec<u32> = match name {
            "where" => {
                let mut out = fs.faces.clone();
                for (l, v, r) in args {
                    match l.as_deref() {
                        Some("normal") => {
                            let d = self.to_dir(v, *r)?;
                            out.retain(|&f| {
                                let fi = &infos[f as usize];
                                fi.surface == SurfaceKind::Plane
                                    && dot(fi.normal, d) > NORMAL_TOL.cos()
                            });
                        }
                        Some("type") => {
                            let t = self.to_symbol(
                                v,
                                *r,
                                &["plane", "cylinder", "cone", "sphere", "torus"],
                            )?;
                            let want = match t {
                                "plane" => SurfaceKind::Plane,
                                "cylinder" => SurfaceKind::Cylinder,
                                "cone" => SurfaceKind::Cone,
                                "sphere" => SurfaceKind::Sphere,
                                _ => SurfaceKind::Torus,
                            };
                            out.retain(|&f| infos[f as usize].surface == want);
                        }
                        _ => return err("`.where(...)` takes `normal:` or `type:`", *r),
                    }
                }
                out
            }
            "max" | "min" => {
                let (_, v, r) = first("dir").ok_or_else(|| {
                    Box::new(Diagnostic::error(
                        format!("`.{name}(...)` needs a direction"),
                        range,
                    ))
                })?;
                let d = self.to_dir(&v, r)?;
                let sgn = if name == "max" { 1.0 } else { -1.0 };
                extreme(&fs.faces, |f| sgn * dot(infos[f as usize].centroid, d))
            }
            "near" => {
                let (_, v, r) = first("p").ok_or_else(|| {
                    Box::new(Diagnostic::error("`.near(...)` needs a point", range))
                })?;
                let p = self.to_vec3(&v, r)?;
                let shape = self.step_shape(fs.body, fs.step);
                self.nearest_face(shape, &fs.faces, p, range)?
                    .into_iter()
                    .collect()
            }
            "except" => {
                let (_, v, r) = first("set").ok_or_else(|| {
                    Box::new(Diagnostic::error("`.except(...)` needs a face set", range))
                })?;
                let Value::Faces(o) = v else {
                    return err(
                        format!(
                            "`.except(...)` on faces takes faces, found {}",
                            v.type_name()
                        ),
                        r,
                    );
                };
                let o = self.faces_now(&o, r)?;
                fs.faces
                    .iter()
                    .copied()
                    .filter(|f| !o.faces.contains(f))
                    .collect()
            }
            "parallel" => {
                return err(
                    "`.parallel(dir)` selects edges; for faces use `.where(normal: dir)`",
                    name_range,
                );
            }
            _ => return err(format!("faces have no method `.{name}(...)`"), name_range),
        };
        Ok(Value::Faces(Rc::new(FaceSet {
            faces: keep,
            desc,
            ..fs
        })))
    }

    fn edge_selector(
        &mut self,
        es: EdgeSet,
        name: &str,
        args: &CallArgs,
        name_range: TextRange,
        range: TextRange,
    ) -> EResult<Value> {
        let shape = self.step_shape(es.body, es.step);
        let infos = self
            .k
            .edges(shape)
            .map_err(|e| Box::new(Diagnostic::error(e.message, range)))?;
        let desc = self.text(range).to_string();
        let first = args.first().cloned();
        let keep: Vec<u32> = match name {
            "parallel" => {
                let (_, v, r) = first.ok_or_else(|| {
                    Box::new(Diagnostic::error(
                        "`.parallel(...)` needs a direction",
                        range,
                    ))
                })?;
                let d = self.to_dir(&v, r)?;
                es.edges
                    .iter()
                    .copied()
                    .filter(|&e| {
                        let ei = &infos[e as usize];
                        ei.curve == CurveKind::Line
                            && geom::normalize(geom::sub(ei.p1, ei.p0))
                                .is_some_and(|t| dot(t, d).abs() > NORMAL_TOL.cos())
                    })
                    .collect()
            }
            "max" | "min" => {
                let (_, v, r) = first.ok_or_else(|| {
                    Box::new(Diagnostic::error(
                        format!("`.{name}(...)` needs a direction"),
                        range,
                    ))
                })?;
                let d = self.to_dir(&v, r)?;
                let sgn = if name == "max" { 1.0 } else { -1.0 };
                extreme(&es.edges, |e| sgn * dot(infos[e as usize].mid, d))
            }
            "near" => {
                let (_, v, r) = first.ok_or_else(|| {
                    Box::new(Diagnostic::error("`.near(...)` needs a point", range))
                })?;
                let p = self.to_vec3(&v, r)?;
                self.nearest_edge(shape, &es.edges, p, range)?
                    .into_iter()
                    .collect()
            }
            "except" => {
                let (_, v, r) = first.ok_or_else(|| {
                    Box::new(Diagnostic::error("`.except(...)` needs an edge set", range))
                })?;
                let Value::Edges(o) = v else {
                    return err(
                        format!(
                            "`.except(...)` on edges takes edges, found {}",
                            v.type_name()
                        ),
                        r,
                    );
                };
                let o = self.edges_now(&o, r)?;
                es.edges
                    .iter()
                    .copied()
                    .filter(|e| !o.edges.contains(e))
                    .collect()
            }
            _ => return err(format!("edges have no method `.{name}(...)`"), name_range),
        };
        Ok(Value::Edges(Rc::new(EdgeSet {
            edges: keep,
            desc,
            ..es
        })))
    }

    // --------------------------------------------------------------- index --

    pub fn index(&mut self, v: Value, i: i64, range: TextRange, ir: TextRange) -> EResult<Value> {
        let oob = |n: usize| -> Box<Diagnostic> {
            Box::new(Diagnostic::error(
                format!("index {i} is out of range (length {n})"),
                ir,
            ))
        };
        if i < 0 {
            return Err(oob(0));
        }
        let i = i as usize;
        match &v {
            Value::List(l) | Value::Tuple(l) => l.get(i).cloned().ok_or_else(|| oob(l.len())),
            Value::Faces(fs) => {
                let fs = self.faces_now(fs, range)?;
                self.warn(
                    Diagnostic::warning("selecting a face by index is unstable", range).with_help(
                        "prefer a generator name or a selector such as `.max(z)` (spec §8)",
                    ),
                );
                let f = *fs.faces.get(i).ok_or_else(|| oob(fs.faces.len()))?;
                Ok(Value::Faces(Rc::new(FaceSet {
                    faces: vec![f],
                    desc: self.text(range).into(),
                    ..fs
                })))
            }
            Value::Edges(es) => {
                let es = self.edges_now(es, range)?;
                self.warn(Diagnostic::warning(
                    "selecting an edge by index is unstable",
                    range,
                ));
                let e = *es.edges.get(i).ok_or_else(|| oob(es.edges.len()))?;
                Ok(Value::Edges(Rc::new(EdgeSet {
                    edges: vec![e],
                    desc: self.text(range).into(),
                    ..es
                })))
            }
            o => err(format!("{} cannot be indexed", o.type_name()), range),
        }
    }

    // ----------------------------------------------------------- functions --

    pub fn builtin_call(&mut self, name: &str, args: CallArgs, range: TextRange) -> EResult<Value> {
        let pos: Vec<(Value, TextRange)> = args
            .iter()
            .filter(|(l, _, _)| l.is_none())
            .map(|(_, v, r)| (v.clone(), *r))
            .collect();
        let lab = |l: &str| {
            args.iter()
                .find(|(n, _, _)| n.as_deref() == Some(l))
                .map(|(_, v, r)| (v.clone(), *r))
        };
        let get = |i: usize, l: &str| lab(l).or_else(|| pos.get(i).cloned());
        let need = |i: usize, l: &str| -> EResult<(Value, TextRange)> {
            get(i, l)
                .ok_or_else(|| Box::new(Diagnostic::error(format!("`{name}` needs `{l}`"), range)))
        };
        let num = |v: &Value, r: TextRange| -> EResult<Num> { self.num_of(v, r, "number") };
        let same = |n: Num, v: f64| Value::Num(Num { v, dim: n.dim });
        match name {
            "abs" | "floor" | "ceil" | "round" => {
                let (v, r) = need(0, "x")?;
                let n = num(&v, r)?;
                let f = match name {
                    "abs" => n.v.abs(),
                    "floor" => n.v.floor(),
                    "ceil" => n.v.ceil(),
                    _ => n.v.round(),
                };
                Ok(same(n, f))
            }
            "min" | "max" => {
                let items: Vec<(Value, TextRange)> = if pos.len() == 1 {
                    match &pos[0].0 {
                        Value::List(l) => l.iter().map(|v| (v.clone(), pos[0].1)).collect(),
                        _ => pos.clone(),
                    }
                } else {
                    pos.clone()
                };
                let mut best: Option<Num> = None;
                for (v, r) in items {
                    let n = num(&v, r)?;
                    best = Some(match best {
                        None => n,
                        Some(b) => {
                            let Some((dim, x, y)) = Num::unify(b, n) else {
                                return err(
                                    format!(
                                        "unit error: `{name}` of {} and {}",
                                        b.dim.name(),
                                        n.dim.name()
                                    ),
                                    r,
                                );
                            };
                            let pick = if (name == "min") == (y < x) { y } else { x };
                            Num { v: pick, dim }
                        }
                    });
                }
                best.map(Value::Num).ok_or_else(|| {
                    Box::new(Diagnostic::error(format!("`{name}` of nothing"), range))
                })
            }
            "clamp" => {
                let (x, r) = need(0, "x")?;
                let (lo, rl) = need(1, "min")?;
                let (hi, rh) = need(2, "max")?;
                let (x, lo, hi) = (num(&x, r)?, num(&lo, rl)?, num(&hi, rh)?);
                let (d, a, b) = Num::unify(x, lo)
                    .ok_or_else(|| Box::new(Diagnostic::error("unit error in `clamp`", range)))?;
                let (_, a2, c) = Num::unify(Num { v: a, dim: d }, hi)
                    .ok_or_else(|| Box::new(Diagnostic::error("unit error in `clamp`", range)))?;
                Ok(Value::Num(Num {
                    v: a2.max(b).min(c),
                    dim: d,
                }))
            }
            "sqrt" => {
                let (v, r) = need(0, "x")?;
                let n = num(&v, r)?;
                let Some(d) = n.dim.sqrt() else {
                    return err(format!("unit error: sqrt of {}", n.dim.name()), r);
                };
                if n.v < 0.0 {
                    return err("sqrt of a negative value", r);
                }
                Ok(Value::Num(Num {
                    v: n.v.sqrt(),
                    dim: d,
                }))
            }
            "sin" | "cos" | "tan" => {
                let (v, r) = need(0, "a")?;
                let a = self.to_angle(&v, r)?;
                Ok(Value::num(match name {
                    "sin" => a.sin(),
                    "cos" => a.cos(),
                    _ => a.tan(),
                }))
            }
            "asin" | "acos" => {
                let (v, r) = need(0, "x")?;
                let x = self.to_number(&v, r)?;
                Ok(Value::Num(Num::angle(if name == "asin" {
                    x.asin()
                } else {
                    x.acos()
                })))
            }
            "atan2" => {
                let (y, ry) = need(0, "y")?;
                let (x, rx) = need(1, "x")?;
                let (_, a, b) = Num::unify(num(&y, ry)?, num(&x, rx)?)
                    .ok_or_else(|| Box::new(Diagnostic::error("unit error in `atan2`", range)))?;
                Ok(Value::Num(Num::angle(a.atan2(b))))
            }
            "len" => {
                let (v, r) = need(0, "x")?;
                Ok(Value::num(match &v {
                    Value::List(l) | Value::Tuple(l) => l.len(),
                    Value::Str(s) => s.chars().count(),
                    o => return err(format!("`len` of {}", o.type_name()), r),
                } as f64))
            }
            "sum" => {
                let (v, r) = need(0, "x")?;
                let Value::List(l) = v else {
                    return err("`sum` takes a list", r);
                };
                let mut acc = Value::num(0.0);
                for x in l.iter() {
                    acc = self.binop(
                        makeshift_syntax::SyntaxKind::PLUS,
                        acc,
                        x.clone(),
                        range,
                        range,
                    )?;
                }
                Ok(acc)
            }
            "range" => {
                let (a, ra) = need(0, "start")?;
                let (s, e) = match get(1, "end") {
                    Some((b, rb)) => (self.to_number(&a, ra)?, self.to_number(&b, rb)?),
                    None => (0.0, self.to_number(&a, ra)?),
                };
                Ok(Value::list(
                    ((s as i64)..(e as i64))
                        .map(|i| Value::num(i as f64))
                        .collect(),
                ))
            }
            "lerp" => {
                let (a, _) = need(0, "a")?;
                let (b, _) = need(1, "b")?;
                let (t, _) = need(2, "t")?;
                use makeshift_syntax::SyntaxKind::*;
                let d = self.binop(MINUS, b, a.clone(), range, range)?;
                let s = self.binop(STAR, d, t, range, range)?;
                self.binop(PLUS, a, s, range, range)
            }
            "str" => {
                let (v, _) = need(0, "x")?;
                if let Some((d, rd)) = lab("digits") {
                    let digits = self.to_count(&d, rd)?;
                    if let Value::Num(n) = v {
                        let x = if n.dim == Dim::ANGLE {
                            n.v.to_degrees()
                        } else {
                            n.v
                        };
                        return Ok(Value::Str(format!("{x:.digits$}").into()));
                    }
                }
                Ok(Value::Str(v.display().into()))
            }
            "grid" => {
                let (c, rc) = need(0, "count")?;
                let ct = self.tuple_n(&c, 2, rc, "count:")?;
                let (cols, rows) = (self.to_count(&ct[0], rc)?, self.to_count(&ct[1], rc)?);
                let (p, rp) = need(1, "pitch")?;
                let (px, py) = match &p {
                    Value::Tuple(t) if t.len() == 2 => {
                        (self.to_length(&t[0], rp)?, self.to_length(&t[1], rp)?)
                    }
                    _ => {
                        let l = self.to_length(&p, rp)?;
                        (l, l)
                    }
                };
                let at = match get(2, "at") {
                    Some((Value::Tuple(t), r)) if t.len() == 3 => {
                        let v = self.to_vec3(&Value::Tuple(t), r)?;
                        Some(v)
                    }
                    Some((v, r)) => {
                        let p = self.to_point2(&v, r, Some(&Frame::XY))?;
                        Some([p[0], p[1], f64::NAN])
                    }
                    None => None,
                };
                let mut out = Vec::new();
                for j in 0..rows {
                    for i in 0..cols {
                        let x = (i as f64 - (cols as f64 - 1.0) / 2.0) * px;
                        let y = (j as f64 - (rows as f64 - 1.0) / 2.0) * py;
                        out.push(match at {
                            Some(a) if !a[2].is_nan() => Value::point3([a[0] + x, a[1] + y, a[2]]),
                            Some(a) => Value::point2([a[0] + x, a[1] + y]),
                            None => Value::point2([x + 0.0, y + 0.0]),
                        });
                    }
                }
                Ok(Value::list(out))
            }
            "polar" => {
                let (c, rc) = need(0, "count")?;
                let n = self.to_count(&c, rc)?;
                let (rv, rr) = need(1, "r")?;
                let rad = self.to_length(&rv, rr)?;
                let start = match get(2, "start") {
                    Some((v, r)) => self.to_angle(&v, r)?,
                    None => 0.0,
                };
                if n == 0 {
                    return Ok(Value::list(vec![]));
                }
                Ok(Value::list(
                    (0..n)
                        .map(|k| {
                            let t = start + TAU * k as f64 / n as f64;
                            Value::point2([rad * t.cos(), rad * t.sin()])
                        })
                        .collect(),
                ))
            }
            "distance" | "angle" | "corner" => self.measure(name, &pos, range),
            "intersect" => {
                let (a, _) = need(0, "a")?;
                let (b, _) = need(1, "b")?;
                if !crate::eval::is_region(&a) || !crate::eval::is_region(&b) {
                    return err(
                        "`intersect(a, b)` intersects sketch regions; to intersect bodies use the `intersect` feature",
                        range,
                    );
                }
                self.region_op(RegionKind::Intersection, a, b, range)
            }
            "edge" => {
                let (a, ra) = need(0, "a")?;
                let (b, rb) = need(1, "b")?;
                let (Value::Faces(fa), Value::Faces(fb)) = (&a, &b) else {
                    return err("`edge(a, b)` takes two faces or face sets", range);
                };
                let (fa, fb) = (self.faces_now(fa, ra)?, self.faces_now(fb, rb)?);
                if fa.body != fb.body {
                    return err("`edge(a, b)`: the faces belong to different bodies", range);
                }
                let shape = self.step_shape(fa.body, fa.step);
                let e = shared_edges(&*self.k, shape, &fa.faces, &fb.faces)
                    .map_err(|e| Box::new(Diagnostic::error(e.message, range)))?;
                Ok(Value::Edges(Rc::new(EdgeSet {
                    body: fa.body,
                    step: fa.step,
                    edges: e,
                    desc: self.text(range).into(),
                })))
            }
            _ => err(format!("unknown function `{name}`"), range),
        }
    }

    /// The profile items `s.only(...)` names: entities or region results
    /// of the sketch `s`, or lists of them.
    fn only_items(
        &self,
        s: &Rc<sketch::SketchVal>,
        v: &Value,
        r: TextRange,
        out: &mut Vec<Item>,
    ) -> EResult<()> {
        let mine = |it: &Item| {
            s.items.iter().any(|x| match (x, it) {
                (Item::Entity(a), Item::Entity(b)) => Rc::ptr_eq(a, b),
                (Item::Region(a), Item::Region(b)) => Rc::ptr_eq(a, b),
                _ => false,
            })
        };
        let item = match v {
            Value::List(l) => {
                for x in l.iter() {
                    self.only_items(s, x, r, out)?;
                }
                return Ok(());
            }
            Value::Entity(e) => {
                if e.construction {
                    return err("construction geometry is not part of a profile", r);
                }
                Item::Entity(e.clone())
            }
            Value::Region(rv) => Item::Region(rv.clone()),
            o => {
                return err(
                    format!(
                        "`.only(...)` takes entities of the sketch, found {}",
                        o.type_name()
                    ),
                    r,
                );
            }
        };
        if !mine(&item) {
            return err(
                format!(
                    "not an entity of sketch `{}`",
                    s.name.as_deref().unwrap_or("?")
                ),
                r,
            );
        }
        out.push(item);
        Ok(())
    }

    /// A region of the finished sketch `s`, for extrude/cut and region
    /// arithmetic.
    fn sketch_region(&self, s: &sketch::SketchVal, node: sketch::RegionNode) -> Value {
        Value::Region(Rc::new(sketch::RegionVal {
            node: Rc::new(node),
            frame: s.frame,
            on_face: s.on_face,
            consumed: std::cell::Cell::new(false),
        }))
    }

    /// Registers a new entity with the open sketch.
    pub fn add_entity(&mut self, e: Entity) -> Rc<Entity> {
        let e = Rc::new(e);
        if let Some(s) = self.sketch_mut() {
            e.on_face.set(s.on_face);
            s.items.push(Item::Entity(e.clone()));
        }
        e
    }
}

/// Members of a straight entity edge (`r.bottom`, `p.edges[0]`): those of
/// a `line` (§6.3).
const EDGE_MEMBERS: &[&str] = &["start", "end", "mid", "length", "angle"];

fn entity_members(e: &Entity) -> &'static [&'static str] {
    match e.props {
        Props::Point { .. } => &["x", "y", "bounds"],
        Props::Line { .. } => &["start", "end", "mid", "length", "angle", "bounds"],
        Props::Arc { .. } => &["start", "end", "center", "r", "bounds"],
        Props::Circle { .. } | Props::Teardrop { .. } => &["center", "d", "r", "bounds"],
        Props::Rect { .. } => &[
            "left", "right", "top", "bottom", "corners", "center", "w", "h", "bounds",
        ],
        Props::Slot { .. } => &["start", "end", "bounds"],
        Props::Polygon { .. } => &["corners", "edges", "bounds"],
        Props::Polyline { .. } => &["points", "segments", "bounds"],
        Props::Text { .. } | Props::Svg { .. } | Props::Offset => &["bounds"],
    }
}

/// `x`, `-z`, … for a direction along a world axis.
fn axis_text(n: Vec3) -> Option<&'static str> {
    const AXES: [(Vec3, &str); 6] = [
        ([1.0, 0.0, 0.0], "x"),
        ([-1.0, 0.0, 0.0], "-x"),
        ([0.0, 1.0, 0.0], "y"),
        ([0.0, -1.0, 0.0], "-y"),
        ([0.0, 0.0, 1.0], "z"),
        ([0.0, 0.0, -1.0], "-z"),
    ];
    AXES.iter()
        .find(|(a, _)| dot(*a, n) > NORMAL_TOL.cos())
        .map(|(_, t)| *t)
}

/// The item with the smallest distance. Items within 1e-6 mm of it are
/// tied and decided by `second` (smaller wins), then by the lowest index,
/// so the result never depends on iteration order.
fn nearest(items: &[u32], dist: &[f64], second: impl Fn(u32) -> f64) -> Option<u32> {
    let best = dist.iter().copied().fold(f64::INFINITY, f64::min);
    if !best.is_finite() {
        return None;
    }
    items
        .iter()
        .zip(dist)
        .filter(|(_, d)| **d <= best + 1e-6)
        .map(|(&i, _)| (second(i), i))
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
        .map(|(_, i)| i)
}

/// Elements whose score is within 1e-6 of the best (ties are kept, so
/// coplanar split faces stay together).
fn extreme(items: &[u32], score: impl Fn(u32) -> f64) -> Vec<u32> {
    let best = items
        .iter()
        .map(|&i| score(i))
        .fold(f64::NEG_INFINITY, f64::max);
    let mut v: Vec<(f64, u32)> = items
        .iter()
        .map(|&i| (score(i), i))
        .filter(|(s, _)| *s >= best - 1e-6)
        .collect();
    v.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    v.into_iter().map(|(_, i)| i).collect()
}
