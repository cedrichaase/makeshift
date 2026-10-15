//! Sketch entity commands (spec §6.3), with `at:` broadcasting.

use makeshift_kernel::Vec2;

use crate::diag::{Diagnostic, EResult, err};
use crate::eval::{Args, Evaluator, LabelSource, Lit};
use crate::provenance::EntityDims;
use crate::sketch::{
    self, AngleLit, Entity, LenLit, NumLit, PointCtl, PointLit, RotLit, SizeLit, XformLits,
};
use crate::svg;
use crate::text;
use crate::value::Value;
use makeshift_syntax::SyntaxKind;
use makeshift_syntax::ast::Expr;

/// Compass anchor → position of `at:` within the bounds, each in −1..1.
pub(crate) fn anchor2(s: &str) -> Option<Vec2> {
    let mut a = [0.0, 0.0];
    if s == "center" {
        return Some(a);
    }
    for p in s.split('_') {
        match p {
            "left" => a[0] = -1.0,
            "right" => a[0] = 1.0,
            "bottom" => a[1] = -1.0,
            "top" => a[1] = 1.0,
            _ => return None,
        }
    }
    Some(a)
}

/// Labels holding a point that moves with the entity.
const POINT_LABELS: &[&str] = &["at", "from", "to", "through"];

/// What moving an entity rewrites (design doc §5.4): every point label that
/// is two plain literal lengths, plus an `at:` to insert where it defaults
/// to the origin. Anything computed (a name, an expression, a param, a
/// broadcast list) is moved in code instead.
fn placement(args: &Args, broadcast: bool) -> Result<Vec<PointLit>, String> {
    if broadcast {
        return Err("its `at:` is a list: move it in code".into());
    }
    if args.head == "polyline" {
        return Err("a polyline's points are moved in code".into());
    }
    let num = plain;
    let mut out = Vec::new();
    for l in args
        .labels
        .iter()
        .filter(|l| POINT_LABELS.contains(&l.name.as_str()))
    {
        let point = match &l.lit {
            Some(Lit::Tuple(v)) if v.len() == 2 => num(&v[0]).zip(num(&v[1])),
            _ => None,
        };
        let Some((x, y)) = point else {
            return Err(format!("`{}:` is computed: move it in code", l.name));
        };
        out.push(PointLit::Tuple { x, y });
    }
    if args.get("at").is_none()
        && matches!(
            args.head.as_str(),
            "point" | "circle" | "teardrop" | "rect" | "polygon" | "text" | "svg"
        )
    {
        let after = args.subject.as_ref().map_or(args.head_range, |(_, r)| *r);
        out.push(PointLit::Missing { at: after.end() });
    }
    Ok(out)
}

/// A label value that is one plain literal length (not a param, not an expression).
fn plain(l: &Option<Lit>) -> Option<NumLit> {
    match l {
        Some(Lit::Num {
            range,
            value,
            unit_mm,
            param: None,
        }) => Some((*range, *value, *unit_mm)),
        _ => None,
    }
}

/// What typing a rectangle's or circle's dimensions rewrites (design doc
/// §6.1): `size: (w, h)`, or `d:` / `r:` (a teardrop's too: they are its
/// circle's), when they are plain literals.
fn sizing(args: &Args) -> Option<Result<SizeLit, String>> {
    let lit = |name: &str| args.labels.iter().find(|l| l.name == name).map(|l| &l.lit);
    Some(match args.head.as_str() {
        "rect" => match lit("size") {
            Some(Some(Lit::Tuple(v))) if v.len() == 2 => match (plain(&v[0]), plain(&v[1])) {
                (Some(w), Some(h)) => Ok(SizeLit::Rect { w, h }),
                _ => Err("`size:` is computed: change it in code".into()),
            },
            _ => Err("`size:` is computed: change it in code".into()),
        },
        "circle" | "teardrop" => {
            let (name, l) = match (lit("d"), lit("r")) {
                (Some(l), _) => ("d", l),
                (None, Some(l)) => ("r", l),
                (None, None) => return None,
            };
            match plain(l) {
                Some(n) => Ok(SizeLit::Circle {
                    n,
                    radius: name == "r",
                }),
                None => Err(format!("`{name}:` is computed: change it in code")),
            }
        }
        _ => return None,
    })
}

/// How each point label is written (design doc §5.4): the value's range,
/// and its literals when it is `(x, y)` or `~(x, y)`.
fn point_ctls(args: &Args) -> Vec<PointCtl> {
    args.labels
        .iter()
        .filter(|l| POINT_LABELS.contains(&l.name.as_str()))
        .map(|l| {
            let (inner, hint) = match &l.expr {
                Expr::Prefix(p) if p.op().is_some_and(|o| o.kind() == SyntaxKind::TILDE) => {
                    (p.operand(), true)
                }
                e => (Some(e.clone()), false),
            };
            let lit = match inner.as_ref().and_then(Lit::of) {
                Some(Lit::Tuple(v)) if v.len() == 2 => {
                    let n = |x: &Option<Lit>| match x {
                        Some(Lit::Num {
                            range,
                            value,
                            unit_mm,
                            ..
                        }) => Some((*range, *value, *unit_mm)),
                        _ => None,
                    };
                    n(&v[0]).zip(n(&v[1]))
                }
                _ => None,
            };
            PointCtl {
                label: l.name.clone(),
                range: l.range,
                lit,
                hint,
            }
        })
        .collect()
}

/// A string written as one literal without interpolation: its range,
/// quotes included.
fn plain_string(e: &Expr) -> Option<makeshift_syntax::TextRange> {
    let Expr::Literal(l) = e else { return None };
    let t = l.token()?;
    let s = t.text();
    if t.kind() != SyntaxKind::STRING || s.len() < 2 || !s.ends_with('"') {
        return None;
    }
    (!s.replace("{{", "").contains('{')).then(|| t.text_range())
}

/// What editing a `text` from the viewport rewrites (design doc §5.8).
fn text_lits(args: &Args) -> sketch::TextLits {
    let label = |name: &str| args.labels.iter().find(|l| l.name == name);
    let string = args
        .subject_expr
        .as_ref()
        .and_then(plain_string)
        .ok_or_else(|| "the string is computed: change it in code".to_string());
    let font = match label("font") {
        None => Ok(None),
        Some(l) => plain_string(&l.expr)
            .map(Some)
            .ok_or_else(|| "`font:` is computed: change it in code".to_string()),
    };
    let size = label("size")
        .and_then(|l| plain(&l.lit))
        .ok_or_else(|| "`size:` is computed: change it in code".to_string());
    let at = match label("at") {
        None => Ok(None),
        Some(l) => match &l.lit {
            Some(Lit::Tuple(v)) if v.len() == 2 => plain(&v[0]).zip(plain(&v[1])).map(Some),
            _ => None,
        }
        .ok_or_else(|| "`at:` is computed: move it in code".to_string()),
    };
    let insert_at = args
        .labels
        .iter()
        .filter(|l| l.name != "construction")
        .map(|l| l.range.end())
        .max()
        .unwrap_or_else(|| {
            args.subject
                .as_ref()
                .map_or(args.head_range, |(_, r)| *r)
                .end()
        });
    sketch::TextLits {
        string,
        font,
        size,
        at,
        insert_at,
    }
}

/// What rotating a rectangle rewrites (design doc §5.5).
fn rotation(args: &Args, pivot: Vec2) -> Result<RotLit, String> {
    let insert_at = args
        .labels
        .iter()
        .filter(|l| ["at", "size", "anchor", "round"].contains(&l.name.as_str()))
        .map(|l| l.range.end())
        .max()
        .unwrap_or(args.head_range.end());
    let angle = match args.labels.iter().find(|l| l.name == "angle") {
        None => None,
        Some(l) => Some(
            crate::locks::angle_value(&l.expr)
                .ok_or_else(|| "`angle:` is computed: rotate it in code".to_string())?,
        ),
    };
    Ok(RotLit {
        angle,
        insert_at,
        pivot,
    })
}

/// What turning and scaling the whole sketch rewrites in an entity besides
/// its points (design doc §5.4): its angle labels (rect, polygon, svg, an
/// arc's `start:` / `end:`) and its lengths (sizes, radii, widths). A
/// computed value refuses that transform; it is changed in code instead.
fn xform_lits(args: &Args, broadcast: bool, props: &sketch::Props) -> XformLits {
    if broadcast {
        let m = "its `at:` is a list: change it in code".to_string();
        return XformLits {
            angles: Err(m.clone()),
            lengths: Err(m),
        };
    }
    let label = |name: &str| args.labels.iter().find(|l| l.name == name);
    // a label that is missing goes after the last one written
    let insert_at = args
        .labels
        .iter()
        .filter(|l| l.name != "construction")
        .map(|l| l.range.end())
        .max()
        .unwrap_or_else(|| {
            args.subject
                .as_ref()
                .map_or(args.head_range, |(_, r)| *r)
                .end()
        });
    let angle = |name: &'static str| -> Result<AngleLit, String> {
        match label(name) {
            None => Ok(AngleLit::Missing {
                label: name,
                at: insert_at,
            }),
            Some(l) => crate::locks::angle_value(&l.expr)
                .map(AngleLit::Lit)
                .ok_or_else(|| format!("`{name}:` is computed: turn it in code")),
        }
    };
    let length = |name: &str| -> Result<Option<LenLit>, String> {
        match label(name) {
            None => Ok(None),
            Some(l) => plain(&l.lit)
                .map(|n| Some(LenLit::Lit(n)))
                .ok_or_else(|| format!("`{name}:` is computed: scale it in code")),
        }
    };
    let angles = (|| {
        Ok(match args.head.as_str() {
            "rect" | "polygon" | "svg" => vec![angle("angle")?],
            "arc" if label("at").is_some() => vec![angle("start")?, angle("end")?],
            "text" => return Err("a `text` has no `angle:`: it can't be turned".to_string()),
            _ => Vec::new(),
        })
    })();
    let lengths = (|| {
        let mut out = Vec::new();
        match args.head.as_str() {
            "rect" => {
                let computed = || "`size:` is computed: scale it in code".to_string();
                match label("size").map(|l| &l.lit) {
                    Some(Some(Lit::Tuple(v))) if v.len() == 2 => {
                        for n in v {
                            out.push(LenLit::Lit(plain(n).ok_or_else(computed)?));
                        }
                    }
                    _ => return Err(computed()),
                }
                out.extend(length("round")?);
            }
            "circle" | "arc" | "teardrop" => {
                let d = length("d")?;
                out.extend(if d.is_some() { d } else { length("r")? });
            }
            "slot" => out.extend(length("w")?),
            "polygon" => out.extend(length("d")?),
            "text" => out.extend(length("size")?),
            "svg" => match (length("w")?, length("h")?) {
                (Some(n), _) | (None, Some(n)) => out.push(n),
                (None, None) => {
                    // its own width is the bounds', unless it is turned
                    let turned = !matches!(
                        angle("angle")?,
                        AngleLit::Missing { .. } | AngleLit::Lit((_, 0.0, _))
                    );
                    let sketch::Props::Svg { bounds: (lo, hi) } = props else {
                        return Err("an `svg` made this way is scaled in code".to_string());
                    };
                    if turned {
                        return Err("a turned `svg` needs `w:` to be scaled".to_string());
                    }
                    out.push(LenLit::Missing {
                        label: "w",
                        at: insert_at,
                        mm: hi[0] - lo[0],
                    });
                }
            },
            _ => {}
        }
        Ok(out)
    })();
    XformLits { angles, lengths }
}

impl Evaluator<'_> {
    pub(crate) fn entity(&mut self, args: Args) -> EResult<Value> {
        let frame = self.sketch_frame().expect("sketch context");
        let construction = match args.get("construction") {
            Some((v, r)) => self.to_bool(v, r)?,
            None => false,
        };
        if args.head == "offset" {
            return self.offset_entity(&args, frame, construction);
        }
        // broadcasting: a list of points in `at:` creates one entity each (§6.3)
        let ats: Option<Vec<(Value, makeshift_syntax::TextRange)>> = match args.get("at") {
            Some((Value::List(l), r)) => Some(l.iter().map(|v| (v.clone(), r)).collect()),
            Some((v, r)) => Some(vec![(v.clone(), r)]),
            None => None,
        };
        let broadcast = matches!(args.get("at"), Some((Value::List(_), _)));
        let place = placement(&args, broadcast);
        let size = sizing(&args);
        let points = point_ctls(&args);
        let mut out = Vec::new();
        let count = ats.as_ref().map_or(1, |a| a.len());
        for i in 0..count {
            let at = ats.as_ref().map(|a| a[i].clone());
            let id = self.ids.fresh();
            let at_point = match &at {
                Some((v, r)) => Some(self.to_point2(v, *r, Some(&frame))?),
                None => None,
            };
            let e = self.one_entity(&args, id, frame, at)?;
            let mut e = e;
            e.construction = construction;
            e.place = Some(place.clone());
            e.xform = Some(xform_lits(&args, broadcast, &e.props));
            e.size = size.clone();
            if !broadcast {
                e.points = points.clone();
            }
            if args.head == "text" {
                e.text = Some(if broadcast {
                    Err("its `at:` is a list: change it in code".into())
                } else {
                    Ok(text_lits(&args))
                });
            }
            if args.head == "rect" {
                e.rot = Some(if broadcast {
                    Err("its `at:` is a list: rotate it in code".into())
                } else {
                    rotation(&args, at_point.unwrap_or([0.0, 0.0]))
                });
            }
            if let kind @ ("rect" | "circle" | "line") = e.kind {
                // what dragging a side it sweeps rewrites (§13)
                let anchor = match args.get("anchor") {
                    None => Some([0.0, 0.0]),
                    Some((Value::Symbol(s), _)) => anchor2(s),
                    Some(_) => None,
                };
                let after = args.subject.as_ref().map_or(args.head_range, |(_, r)| *r);
                self.entity_dims.insert(
                    id,
                    EntityDims {
                        kind,
                        stmt: args.range,
                        frame,
                        labels: args
                            .labels
                            .iter()
                            .map(|l| LabelSource {
                                name: l.name.clone(),
                                range: l.range,
                                lit: l.lit.clone(),
                            })
                            .collect(),
                        anchor,
                        at_insert: after.end(),
                        props: e.props.clone(),
                        constrained: false,
                    },
                );
            }
            out.push(Value::Entity(self.add_entity(e)));
        }
        Ok(if broadcast {
            Value::list(out)
        } else {
            out.pop().unwrap_or(Value::None)
        })
    }

    /// `offset <entity> by: d` (§6.3). A list subject (a broadcast entity)
    /// gives one offset per element. The subject is not consumed.
    fn offset_entity(
        &mut self,
        args: &Args,
        frame: crate::geom::Frame,
        construction: bool,
    ) -> EResult<Value> {
        let (sv, sr) = args.subject.clone().ok_or_else(|| {
            Box::new(Diagnostic::error(
                "`offset` needs an entity, as in `offset r by: 2mm`",
                args.head_range,
            ))
        })?;
        let (dv, dr) = args
            .get("by")
            .ok_or_else(|| Box::new(Diagnostic::error("`offset` needs `by:`", args.head_range)))?;
        let d = self.to_length(dv, dr)?;
        if d.abs() < 1e-9 {
            return err("`offset by:` must not be zero", dr);
        }
        let one = |s: &mut Self, v: &Value| -> EResult<Value> {
            let e = match v {
                Value::Entity(e) => e.clone(),
                Value::Region(_) => {
                    return err(
                        "unsupported: `offset` of a region; offset the entities before combining them",
                        sr,
                    );
                }
                o => {
                    return err(
                        format!("`offset` expected a sketch entity, found {}", o.type_name()),
                        sr,
                    );
                }
            };
            if e.frame != frame {
                return err("`offset` takes an entity of this sketch's plane", sr);
            }
            let id = s.ids.fresh();
            let mut ne = sketch::offset(id, frame, &e, d).map_err(|m| {
                let r = if m.contains("needs a closed entity")
                    || m.contains("unsupported: `offset` of")
                {
                    sr
                } else {
                    dr
                };
                Box::new(Diagnostic::error(m, r))
            })?;
            ne.construction = construction;
            // it follows its subject, so a move has nothing of its own to shift
            ne.place = Some(Ok(vec![]));
            ne.xform = Some(XformLits {
                angles: Ok(vec![]),
                lengths: match args.labels.iter().find(|l| l.name == "by") {
                    Some(l) => plain(&l.lit)
                        .map(|n| vec![LenLit::Lit(n)])
                        .ok_or_else(|| "`by:` is computed: scale it in code".to_string()),
                    None => Ok(vec![]),
                },
            });
            Ok(Value::Entity(s.add_entity(ne)))
        };
        match &sv {
            Value::List(l) => {
                let mut out = Vec::new();
                for v in l.iter() {
                    out.push(one(self, v)?);
                }
                Ok(Value::list(out))
            }
            v => one(self, v),
        }
    }

    /// `anchor:`, one of the 9 compass points (default `center`).
    fn anchor_label(&self, args: &Args) -> EResult<Vec2> {
        let Some((v, r)) = args.get("anchor") else {
            return Ok([0.0, 0.0]);
        };
        let s = self.to_symbol(
            v,
            r,
            &[
                "center",
                "top",
                "bottom",
                "left",
                "right",
                "top_left",
                "top_right",
                "bottom_left",
                "bottom_right",
            ],
        )?;
        anchor2(s).ok_or_else(|| Box::new(Diagnostic::error(format!("unknown anchor `{s}`"), r)))
    }

    /// `svg "file.svg"` (§6.3): the file's filled shapes, scaled by `w:` or
    /// `h:`, with the `anchor:` point of their bounds at `at:`.
    fn svg_entity(
        &mut self,
        args: &Args,
        id: u32,
        frame: crate::geom::Frame,
        at: Vec2,
    ) -> EResult<Entity> {
        let (sv, sr) = args.subject.as_ref().ok_or_else(|| {
            Box::new(Diagnostic::error(
                "`svg` needs a file name, as in `svg \"logo.svg\"`",
                args.head_range,
            ))
        })?;
        let Value::Str(file) = sv else {
            return err(
                format!(
                    "`svg` expected a file name string, found {}",
                    sv.type_name()
                ),
                *sr,
            );
        };
        let len = |s: &Self, name: &str| -> EResult<Option<f64>> {
            match args.get(name) {
                Some((v, r)) => Ok(Some(s.to_length(v, r)?)),
                None => Ok(None),
            }
        };
        let place = svg::Place {
            at,
            anchor: self.anchor_label(args)?,
            w: len(self, "w")?,
            h: len(self, "h")?,
            angle: match args.get("angle") {
                Some((v, r)) => self.to_angle(v, r)?,
                None => 0.0,
            },
        };
        let path = svg::resolve(file, self.base_dir.as_deref())
            .map_err(|m| Box::new(Diagnostic::error(m, *sr)))?;
        let d = svg::import(id, &path, place).map_err(|m| {
            let r = if m.contains("`w:`") || m.contains("`h:`") || m.contains("to scale") {
                args.get("w")
                    .or(args.get("h"))
                    .map_or(args.range, |(_, r)| r)
            } else {
                *sr
            };
            Box::new(Diagnostic::error(m, r))
        })?;
        for w in d.warnings {
            self.warn(Diagnostic::warning(w, *sr));
        }
        Ok(sketch::svg(id, frame, d.shapes, d.bounds))
    }

    fn one_entity(
        &mut self,
        args: &Args,
        id: u32,
        frame: crate::geom::Frame,
        at: Option<(Value, makeshift_syntax::TextRange)>,
    ) -> EResult<Entity> {
        let range = args.range;
        let pt = |s: &Self, name: &str| -> EResult<Option<Vec2>> {
            match args.get(name) {
                Some((v, r)) => Ok(Some(s.to_point2(v, r, Some(&frame))?)),
                None => Ok(None),
            }
        };
        let need_pt = |s: &Self, name: &str| -> EResult<Vec2> {
            pt(s, name)?.ok_or_else(|| {
                Box::new(Diagnostic::error(
                    format!("`{}` needs `{name}:`", args.head),
                    args.head_range,
                ))
            })
        };
        let len = |s: &Self, name: &str| -> EResult<Option<f64>> {
            match args.get(name) {
                Some((v, r)) => Ok(Some(s.to_length(v, r)?)),
                None => Ok(None),
            }
        };
        let ang = |s: &Self, name: &str| -> EResult<Option<f64>> {
            match args.get(name) {
                Some((v, r)) => Ok(Some(s.to_angle(v, r)?)),
                None => Ok(None),
            }
        };
        let at_pt = match &at {
            Some((v, r)) => Some(self.to_point2(v, *r, Some(&frame))?),
            None => None,
        };
        let size_err = |m: String| Box::new(Diagnostic::error(m, range));
        let radius = |s: &Self| -> EResult<f64> {
            match (len(s, "d")?, len(s, "r")?) {
                (Some(d), None) => Ok(d / 2.0),
                (None, Some(r)) => Ok(r),
                (Some(_), Some(_)) => err("give either `d:` or `r:`, not both", range),
                (None, None) => err(
                    format!("`{}` needs `d:` or `r:`", args.head),
                    args.head_range,
                ),
            }
        };
        let e = match args.head.as_str() {
            "point" => sketch::point(id, frame, at_pt.unwrap_or([0.0, 0.0])),
            "line" => sketch::line(id, frame, need_pt(self, "from")?, need_pt(self, "to")?)
                .map_err(size_err)?,
            "arc" => {
                if let (Some(a), Some(b)) = (pt(self, "from")?, pt(self, "to")?) {
                    if let Some(m) = pt(self, "through")? {
                        sketch::arc3(id, frame, a, m, b).map_err(size_err)?
                    } else if let Some(r) = len(self, "r")? {
                        sketch::arc_radius(id, frame, a, b, r).map_err(size_err)?
                    } else {
                        return err("`arc from: to:` needs `through:` or `r:`", args.head_range);
                    }
                } else {
                    let c = at_pt
                        .ok_or_else(|| size_err("`arc` needs `from:`/`to:` or `at:`".into()))?;
                    let r =
                        len(self, "r")?.ok_or_else(|| size_err("`arc at:` needs `r:`".into()))?;
                    let s = ang(self, "start")?.unwrap_or(0.0);
                    let e = ang(self, "end")?
                        .ok_or_else(|| size_err("`arc at:` needs `end:`".into()))?;
                    sketch::arc_center(id, frame, c, r, s, e).map_err(size_err)?
                }
            }
            "circle" => sketch::circle(id, frame, at_pt.unwrap_or([0.0, 0.0]), radius(self)?)
                .map_err(size_err)?,
            "teardrop" => {
                let tip = ang(self, "tip")?.unwrap_or(std::f64::consts::FRAC_PI_2);
                let angle = ang(self, "angle")?.unwrap_or(std::f64::consts::FRAC_PI_4);
                let cap = len(self, "cap")?;
                sketch::teardrop(
                    id,
                    frame,
                    at_pt.unwrap_or([0.0, 0.0]),
                    radius(self)?,
                    tip,
                    angle,
                    cap,
                )
                .map_err(size_err)?
            }
            "rect" => {
                let (sv, sr) = args
                    .get("size")
                    .ok_or_else(|| size_err("`rect` needs `size:`".into()))?;
                let st = self.tuple_n(sv, 2, sr, "size:")?;
                let size = [self.to_length(&st[0], sr)?, self.to_length(&st[1], sr)?];
                let anchor = self.anchor_label(args)?;
                let round = len(self, "round")?.unwrap_or(0.0);
                let angle = ang(self, "angle")?.unwrap_or(0.0);
                sketch::rect(
                    id,
                    frame,
                    at_pt.unwrap_or([0.0, 0.0]),
                    size,
                    anchor,
                    round,
                    angle,
                )
                .map_err(size_err)?
            }
            "slot" => {
                let w = len(self, "w")?.ok_or_else(|| size_err("`slot` needs `w:`".into()))?;
                sketch::slot(id, frame, need_pt(self, "from")?, need_pt(self, "to")?, w)
                    .map_err(size_err)?
            }
            "polygon" => {
                let (sv, sr) = args
                    .get("sides")
                    .ok_or_else(|| size_err("`polygon` needs `sides:`".into()))?;
                let sides = self.to_count(sv, sr)?;
                let d = len(self, "d")?.ok_or_else(|| size_err("`polygon` needs `d:`".into()))?;
                let flats = match args.get("across") {
                    Some((v, r)) => self.to_symbol(v, r, &["corners", "flats"])? == "flats",
                    None => false,
                };
                let angle = ang(self, "angle")?.unwrap_or(0.0);
                sketch::polygon(
                    id,
                    frame,
                    sides,
                    at_pt.unwrap_or([0.0, 0.0]),
                    d,
                    flats,
                    angle,
                )
                .map_err(size_err)?
            }
            "polyline" => {
                let (pv, pr) = args
                    .get("points")
                    .ok_or_else(|| size_err("`polyline` needs `points:`".into()))?;
                let Value::List(l) = pv else {
                    return err(
                        format!(
                            "`points:` expected a list of points, found {}",
                            pv.type_name()
                        ),
                        pr,
                    );
                };
                let mut pts = Vec::new();
                for p in l.iter() {
                    pts.push(self.to_point2(p, pr, Some(&frame))?);
                }
                let closed = match args.get("closed") {
                    Some((v, r)) => self.to_bool(v, r)?,
                    None => false,
                };
                let round = len(self, "round")?.unwrap_or(0.0);
                if round < 0.0 {
                    return err(
                        "`round:` must not be negative",
                        args.get("round").expect("round").1,
                    );
                }
                sketch::polyline(id, frame, pts, closed, round).map_err(|m| {
                    // a radius that doesn't fit is reported at `round:`
                    let r = match args.get("round") {
                        Some((_, r)) if m.starts_with("polyline round:") => r,
                        _ => range,
                    };
                    Box::new(Diagnostic::error(m, r))
                })?
            }
            "text" => {
                let (sv, sr) = args
                    .subject
                    .as_ref()
                    .ok_or_else(|| size_err("`text` needs a string, as in `text \"hi\"`".into()))?;
                let Value::Str(string) = sv else {
                    return err(
                        format!("`text` expected a string, found {}", sv.type_name()),
                        *sr,
                    );
                };
                let font = match args.get("font") {
                    Some((Value::Str(f), _)) => f.to_string(),
                    Some((v, r)) => {
                        return err(
                            format!("`font:` expected a string, found {}", v.type_name()),
                            r,
                        );
                    }
                    None => text::DEFAULT_FONT.to_string(),
                };
                let size =
                    len(self, "size")?.ok_or_else(|| size_err("`text` needs `size:`".into()))?;
                let align = match args.get("align") {
                    Some((v, r)) => match self.to_symbol(v, r, &["left", "center", "right"])? {
                        "center" => text::Align::Center,
                        "right" => text::Align::Right,
                        _ => text::Align::Left,
                    },
                    None => text::Align::Left,
                };
                let valign = match args.get("valign") {
                    Some((v, r)) => {
                        match self.to_symbol(v, r, &["baseline", "center", "top", "bottom"])? {
                            "center" => text::VAlign::Center,
                            "top" => text::VAlign::Top,
                            "bottom" => text::VAlign::Bottom,
                            _ => text::VAlign::Baseline,
                        }
                    }
                    None => text::VAlign::Baseline,
                };
                let at = at_pt.unwrap_or([0.0, 0.0]);
                let l = text::layout(id, string, &font, at, size, align, valign).map_err(|m| {
                    let r = match args.get("font") {
                        Some((_, r)) if m.starts_with("unknown font") => r,
                        _ => range,
                    };
                    Box::new(Diagnostic::error(m, r))
                })?;
                let font = text::canonical_font(&font).expect("laid out with it");
                let props = sketch::Props::Text {
                    bounds: l.bounds,
                    string: string.to_string(),
                    at,
                    size,
                    font,
                };
                sketch::text(id, frame, l.glyphs, props)
            }
            "svg" => self.svg_entity(args, id, frame, at_pt.unwrap_or([0.0, 0.0]))?,
            other => return err(format!("unknown entity `{other}`"), args.head_range),
        };
        Ok(e)
    }
}
