//! Face provenance for the GUI (spec §8, §13): for each face of a body's
//! final shape, the generator reference that names it, the feature that
//! made it, and, where a single literal drives it, the text edit a
//! push/pull of that face becomes.
//!
//! The faces come from [`Timeline::face_origins`], the inverse of
//! reference resolution, so a face is labelled `plate.end` exactly when
//! `plate.end` would resolve to it at the end of the body.
//!
//! A face with no literal of its own (a side of an extrude not driven by
//! one sketch dimension, a chamfer face, a face several features made) is
//! [`FaceSource::pushable`]: the GUI appends `push <ref> by: <d>` for it,
//! and once a `push` moved a face, dragging it again edits that push.
//!
//! [`Timeline::face_origins`]: makeshift_kernel::naming::Timeline::face_origins

use std::collections::HashMap;

use makeshift_kernel::{Kernel, KernelError, SurfaceKind, Vec2, Vec3};
use makeshift_syntax::{TextRange, TextSize};

use crate::eval::{LabelSource, Lit, StepMeta};
use crate::geom::{self, Frame, dot};
use crate::sketch::Props;
use crate::{Body, Outcome};

/// What a sketch entity statement wrote (spec §13: dragging a side face
/// driven by a single sketch dimension edits that dimension). Recorded for
/// `rect`, `circle` and `line` entities, by entity id.
#[derive(Clone, Debug)]
pub struct EntityDims {
    pub kind: &'static str,
    /// The entity statement (a broadcast or a loop gives several entities
    /// one statement: then its literals are not one face's).
    pub stmt: TextRange,
    pub frame: Frame,
    /// The statement's labels as written.
    pub labels: Vec<LabelSource>,
    /// A rect's anchor as −1/0/+1 per axis; `None` when it is computed.
    pub anchor: Option<Vec2>,
    /// Where `at:` goes when it is not written (after the command word).
    pub at_insert: TextSize,
    /// The evaluated geometry (a rect's angle, a circle's centre).
    pub props: Props,
    /// The sketch has constraints: the solver places the entity, not its
    /// literals.
    pub constrained: bool,
}

/// Where one face came from.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceSource {
    /// The generator reference as a user would write it: `plate.end`,
    /// `b.top`, `boss.side(c)`. Unbound features print as `extrude@12`.
    pub reference: String,
    /// The statement of the feature that generated the face.
    pub feature: TextRange,
    /// Timeline step of that feature within its body.
    pub step: usize,
    /// The push/pull edit, if a single literal drives the face.
    pub driver: Option<Driver>,
    /// Why there is no driver (for the GUI to say so on hover).
    pub why_not: Option<String>,
    /// No literal drives the face, and no expression either: a drag may
    /// append `push <ref> by: <d>` (§13), if the face is planar and a
    /// stable reference names it.
    pub pushable: bool,
}

/// A push/pull of a face as text edits (§13). `terms[0]` is the literal
/// that drives the face; the rest move with it (a primitive's `at:`, so
/// the opposite face stays put).
#[derive(Clone, Debug, PartialEq)]
pub struct Driver {
    pub terms: Vec<Term>,
    /// The main value may cross zero (a coordinate, a push's `by:`);
    /// otherwise it keeps its sign and never reaches zero.
    pub signed: bool,
    /// A `push` statement: a value of zero removes it.
    pub remove: Option<TextRange>,
    /// A curved side swept from a circle: the circle's centre and the
    /// sketch normal (world). `scale` is for a face whose outward normal
    /// points away from the axis (a boss); the GUI flips it for a hole.
    pub radial: Option<(Vec3, Vec3)>,
}

impl Driver {
    fn plain(terms: Vec<Term>) -> Self {
        Driver {
            terms,
            signed: false,
            remove: None,
            radial: None,
        }
    }
}

/// Why a face has no driver, and whether a `push` may stand in.
struct NoDriver {
    why: String,
    /// False when a value is driven by an expression: read-only (§13).
    push: bool,
}

impl NoDriver {
    fn push(why: impl Into<String>) -> Self {
        NoDriver {
            why: why.into(),
            push: true,
        }
    }
    fn read_only(why: impl Into<String>) -> Self {
        NoDriver {
            why: why.into(),
            push: false,
        }
    }
}

impl From<String> for NoDriver {
    /// A label that is not a single literal: the value is driven.
    fn from(why: String) -> Self {
        NoDriver::read_only(why)
    }
}

/// One number to rewrite. Its new value is `value + travel * scale`, where
/// `travel` is how far the face moved along its outward normal (mm).
#[derive(Clone, Debug, PartialEq)]
pub struct Term {
    /// The literal (digits and sign, no unit). Empty when the label does
    /// not exist yet: then the edit inserts `prefix value suffix` here.
    pub range: TextRange,
    pub insert: Option<(String, String)>,
    /// Current value in mm.
    pub value: f64,
    /// mm per unit of the literal as written.
    pub unit_mm: f64,
    pub scale: f64,
    /// The label was a bare `param` name, and `range` is that param's
    /// default literal: the edit is global (§13).
    pub param: Option<String>,
}

/// The source of every face of `outcome.bodies[body]`'s final shape, by
/// face index. Faces no feature named (none in the corpus) are `None`.
pub fn face_sources(
    k: &dyn Kernel,
    outcome: &Outcome,
    body: usize,
) -> Result<Vec<Option<FaceSource>>, KernelError> {
    let b = &outcome.bodies[body];
    let Some(shape) = b.shape else {
        return Ok(Vec::new());
    };
    // A feature statement evaluated more than once (a loop, or a macro
    // called twice) has one literal for several faces: not draggable.
    let mut uses: HashMap<TextRange, usize> = HashMap::new();
    for m in outcome.bodies.iter().flat_map(|b| &b.meta) {
        *uses.entry(m.range).or_default() += 1;
    }
    let mut stmt_uses: HashMap<TextRange, usize> = HashMap::new();
    for d in outcome.entity_dims.values() {
        *stmt_uses.entry(d.stmt).or_default() += 1;
    }
    let once = |m: &StepMeta| uses.get(&m.range).copied().unwrap_or(0) <= 1;
    let infos = k.faces(shape)?;
    let origins = b.timeline.face_origins(k)?;
    Ok(origins
        .into_iter()
        .enumerate()
        .map(|(f, o)| {
            let first = o.first()?;
            let meta = &b.meta[first.step];
            let reference = reference(b, first.step, &first.key, &outcome.entity_names);
            // §13: a face a `push` moved (its `.end`) edits that push, the
            // latest one if it was pushed again
            let last = o.iter().map(|x| x.step).max().unwrap_or(first.step);
            let pushed = o
                .iter()
                .find(|x| x.step == last && x.key == "end" && b.meta[x.step].op == "push");
            let r: Result<Driver, NoDriver> = if let Some(p) = pushed {
                let pm = &b.meta[p.step];
                if once(pm) {
                    push_driver(pm)
                } else {
                    Err(NoDriver::push(
                        "its `push` runs more than once (a loop or a repeated macro)",
                    ))
                }
            } else if o.iter().any(|x| x.step != first.step) {
                Err(NoDriver::push("several features made this face"))
            } else if o.len() > 1 {
                Err(NoDriver::push("the face has several generator names"))
            } else if !once(meta) {
                Err(NoDriver::push(
                    "this feature runs more than once (a loop or a repeated macro)",
                ))
            } else {
                let face = Face {
                    normal: infos[f].normal,
                    planar: infos[f].surface == SurfaceKind::Plane,
                };
                driver(meta, &first.key, face, outcome, &stmt_uses)
            };
            let (driver, why_not, pushable) = match r {
                Ok(d) => (Some(d), None, false),
                Err(n) => (None, Some(n.why), n.push),
            };
            Some(FaceSource {
                reference,
                feature: meta.range,
                step: first.step,
                driver,
                why_not,
                pushable,
            })
        })
        .collect())
}

/// The face being dragged, as the driver needs it.
#[derive(Clone, Copy)]
struct Face {
    normal: Vec3,
    planar: bool,
}

/// §13: dragging a face a `push` moved edits its `by:`. The face moves
/// with `by:` whichever way it was pushed, and may cross zero (out ↔ in);
/// zero removes the statement.
fn push_driver(m: &StepMeta) -> Result<Driver, NoDriver> {
    let t = num_term(m, "by", 1.0)?;
    Ok(Driver {
        terms: vec![t],
        signed: true,
        remove: Some(m.range),
        radial: None,
    })
}

/// `plate.end`, `plate.side(r.left)`, `extrude@12.end`.
fn reference(b: &Body, step: usize, key: &str, entities: &HashMap<u32, String>) -> String {
    let m = &b.meta[step];
    let feature = m
        .name
        .clone()
        .unwrap_or_else(|| format!("{}@{}", m.op, m.line));
    generator_text(&feature, key, entities)
}

/// The reference to the faces feature `feature` generated as `key`:
/// `plate.end`, `plate.side(r.left)`. Unnamed entities print as `#id`.
pub(crate) fn generator_text(feature: &str, key: &str, entities: &HashMap<u32, String>) -> String {
    // sketch edge tags are `{entity id}.{part}` (sketch.rs)
    if let Some((id, part)) = key.split_once('.')
        && let Ok(id) = id.parse::<u32>()
    {
        let entity = entities
            .get(&id)
            .cloned()
            .unwrap_or_else(|| format!("#{id}"));
        // a polyline's segments and a polygon's edges are list members
        let listed = ["segment", "edge"].into_iter().find_map(|m| {
            let k = part.strip_prefix(m)?;
            k.parse::<usize>()
                .ok()
                .map(|k| format!("{entity}.{m}s[{k}]"))
        });
        let arg = match part {
            "line" | "arc" | "circle" => entity,
            _ => listed.unwrap_or_else(|| format!("{entity}.{part}")),
        };
        return format!("{feature}.side({arg})");
    }
    format!("{feature}.{key}")
}

fn label<'m>(m: &'m StepMeta, name: &str) -> Option<&'m LabelSource> {
    m.labels.iter().find(|l| l.name == name)
}

/// The literal of label `name`, as a term moving `scale` per mm of travel.
fn num_term(m: &StepMeta, name: &str, scale: f64) -> Result<Term, String> {
    let l = label(m, name).ok_or_else(|| format!("`{name}:` is not written out"))?;
    match &l.lit {
        Some(Lit::Num {
            range,
            value,
            unit_mm,
            param,
        }) => Ok(Term {
            range: *range,
            insert: None,
            value: *value,
            unit_mm: *unit_mm,
            scale,
            param: param.clone(),
        }),
        _ => Err(format!("`{name}:` is not a single number")),
    }
}

/// Component `i` of a vec3 label, or an insertion of the whole label after
/// label `after` when it is missing (the label is then all zeros).
fn vec_term(m: &StepMeta, name: &str, i: usize, scale: f64, after: &str) -> Result<Term, String> {
    let Some(l) = label(m, name) else {
        let prev = label(m, after).ok_or_else(|| format!("`{after}:` is not written out"))?;
        let parts: Vec<&str> = (0..3).map(|k| if k == i { "\u{0}" } else { "0" }).collect();
        let text = format!(" {name}: ({})", parts.join(", "));
        let (prefix, suffix) = text.split_once('\u{0}').expect("placeholder");
        return Ok(Term {
            range: TextRange::empty(prev.range.end()),
            insert: Some((prefix.to_string(), suffix.to_string())),
            value: 0.0,
            unit_mm: 1.0,
            scale,
            param: None,
        });
    };
    let part = match &l.lit {
        Some(Lit::Tuple(parts)) if parts.len() == 3 || (parts.len() == 2 && i < 2) => {
            parts[i].as_ref()
        }
        _ => None,
    };
    match part {
        Some(Lit::Num {
            range,
            value,
            unit_mm,
            param,
        }) => Ok(Term {
            range: *range,
            insert: None,
            value: *value,
            unit_mm: *unit_mm,
            scale,
            param: param.clone(),
        }),
        _ => Err(format!(
            "`{name}:` {} is not a single number",
            ["x", "y", "z"][i]
        )),
    }
}

/// The text edit for dragging the face generated as `key` by step `m`.
fn driver(
    m: &StepMeta,
    key: &str,
    face: Face,
    outcome: &Outcome,
    stmt_uses: &HashMap<TextRange, usize>,
) -> Result<Driver, NoDriver> {
    let sign = |t: &Term| if t.value < 0.0 { -1.0 } else { 1.0 };
    let terms = match (m.op, key) {
        // §13: an extrude cap edits `by:`. The cap moves with the pointer;
        // a symmetric extrude grows on both sides, so `by:` moves twice as
        // fast. A non-symmetric `.start` sits on the sketch plane, so
        // dragging it thickens the extrude at the `.end`.
        ("extrude", "end" | "start") => {
            let mut t = num_term(m, "by", 1.0)?;
            t.scale = sign(&t) * if m.symmetric { 2.0 } else { 1.0 };
            vec![t]
        }
        // a blind cut's floor: pulling it out of the pocket makes it shallower
        ("cut", "end") => vec![num_term(m, "depth", -1.0)?],
        // §13: a primitive's face edits the matching `size:` component,
        // and `at:` so the opposite face stays put.
        ("box", "left" | "right" | "front" | "back" | "bottom" | "top") => {
            let (i, s) = match key {
                "left" => (0, -1.0),
                "right" => (0, 1.0),
                "front" => (1, -1.0),
                "back" => (1, 1.0),
                "bottom" => (2, -1.0),
                _ => (2, 1.0),
            };
            let size = vec_term(m, "size", i, 1.0, "size")?;
            if size.insert.is_some() {
                return Err(NoDriver::read_only("`size:` is not written out"));
            }
            // the opposite face sits at at − size·(anchor + s)/2 along i
            let c = (m.anchor[i] + s) / 2.0;
            let mut terms = vec![size];
            if c != 0.0 {
                terms.push(vec_term(m, "at", i, c, "size")?);
            }
            terms
        }
        ("cylinder", "top" | "bottom") => {
            let h = num_term(m, "h", 1.0)?;
            // base = at − axis·h·t with t = (anchor_z + 1)/2 (features.rs)
            let t = (m.anchor[2] + 1.0) / 2.0;
            let c = if key == "top" { t } else { -(1.0 - t) };
            let mut terms = vec![h];
            if c != 0.0 {
                if label(m, "axis").is_some() {
                    return Err(NoDriver::push(
                        "only a cylinder along the default `axis: z` can keep its opposite face",
                    ));
                }
                terms.push(vec_term(m, "at", 2, c, "h")?);
            }
            terms
        }
        ("cylinder", "side") | ("sphere", "surface") => match label(m, "d") {
            Some(_) => vec![num_term(m, "d", 2.0)?],
            None => vec![num_term(m, "r", 1.0)?],
        },
        // §13: a side swept from a sketch entity edits that entity's
        // dimension, keeping the opposite side
        ("extrude" | "cut", _) if key.contains('.') => {
            return sketch_driver(key, face, outcome, stmt_uses);
        }
        _ => {
            return Err(NoDriver::push(format!(
                "no single literal drives a `{}` face",
                m.op
            )));
        }
    };
    // A linked number that is a param too would be one literal edited
    // twice (or a global change the opposite face can't follow): refuse.
    if let Some(p) = terms[1..].iter().find_map(|t| t.param.as_ref()) {
        return Err(NoDriver::read_only(format!(
            "keeping the opposite face would change parameter `{p}`"
        )));
    }
    Ok(Driver::plain(terms))
}

/// The literal number `l`, as a term.
fn lit_term(l: Option<&Lit>, scale: f64) -> Option<Term> {
    match l? {
        Lit::Num {
            range,
            value,
            unit_mm,
            param,
        } => Some(Term {
            range: *range,
            insert: None,
            value: *value,
            unit_mm: *unit_mm,
            scale,
            param: param.clone(),
        }),
        Lit::Tuple(_) => None,
    }
}

/// Component `i` of a 2D point label's literal: `None` if the label is not
/// written, `Some(None)` if it is not a literal pair.
fn point_part(d: &EntityDims, name: &str, i: usize) -> Option<Option<Lit>> {
    let l = d.labels.iter().find(|l| l.name == name)?;
    Some(match &l.lit {
        Some(Lit::Tuple(parts)) if parts.len() == 2 => parts[i].clone(),
        _ => None,
    })
}

/// A side of an extrude or cut swept from sketch entity edge `key`
/// (`{id}.{part}`, sketch.rs): the rect's `size:` component (and `at:`, so
/// the opposite side stays put), the circle's `d:` / `r:`, or both end
/// points of a line. Anything the entity's own literals don't drive is a
/// `push`; a dimension written as an expression is read-only.
fn sketch_driver(
    key: &str,
    face: Face,
    outcome: &Outcome,
    stmt_uses: &HashMap<TextRange, usize>,
) -> Result<Driver, NoDriver> {
    let (id, part) = key.split_once('.').expect("entity tag");
    let none = || NoDriver::push("no single sketch dimension drives this side");
    let d = id
        .parse::<u32>()
        .ok()
        .and_then(|id| outcome.entity_dims.get(&id))
        .ok_or_else(none)?;
    if d.constrained {
        return Err(NoDriver::push(
            "the sketch has constraints: its dimensions are changed in code",
        ));
    }
    if stmt_uses.get(&d.stmt).copied().unwrap_or(0) > 1 {
        return Err(NoDriver::push(
            "the entity statement makes several entities (a list or a loop)",
        ));
    }
    let f = &d.frame;
    // a sketch direction (u, v) in world space
    let world = |a: Vec2| geom::add(geom::scale(f.u, a[0]), geom::scale(f.v, a[1]));
    match (d.kind, part) {
        ("rect", "left" | "right" | "top" | "bottom") => {
            let Props::Rect { angle, .. } = d.props else {
                return Err(none());
            };
            if !face.planar {
                return Err(none());
            }
            let (i, sgn) = match part {
                "right" => (0, 1.0),
                "left" => (0, -1.0),
                "top" => (1, 1.0),
                _ => (1, -1.0),
            };
            // the rect's own axis i, in sketch coordinates
            let axis = geom::rot2(if i == 0 { [1.0, 0.0] } else { [0.0, 1.0] }, angle);
            let c = dot(face.normal, world(axis));
            if c.abs() < 0.1 {
                return Err(none());
            }
            // the side moves outward of the rect by `travel · sgn / c` in
            // the sketch plane (c < 1 for a drafted side, < 0 in a hole)
            let k = sgn / c;
            let size = d
                .labels
                .iter()
                .find(|l| l.name == "size")
                .and_then(|l| l.lit.as_ref());
            let w = match size {
                Some(Lit::Tuple(parts)) if parts.len() == 2 => lit_term(parts[i].as_ref(), k),
                _ => None,
            }
            .ok_or_else(|| {
                NoDriver::read_only(format!(
                    "`size:` {} is not a single number",
                    ["width", "height"][i]
                ))
            })?;
            let mut terms = vec![w];
            // the opposite side sits at at + (−sgn − anchor)·size/2 along
            // the axis, so `at:` moves by (sgn + anchor)/2 per unit of size
            let anchor = d.anchor.ok_or_else(|| {
                NoDriver::push("the anchor is computed: the opposite side can't stay put")
            })?;
            let coef = (sgn + anchor[i]) / 2.0 * k;
            let shift = [coef * axis[0], coef * axis[1]];
            let moving: Vec<usize> = (0..2).filter(|&j| shift[j].abs() > 1e-12).collect();
            if !d.labels.iter().any(|l| l.name == "at") {
                if let [j] = moving[..] {
                    let (prefix, suffix) = if j == 0 {
                        (" at: (", ", 0)")
                    } else {
                        (" at: (0, ", ")")
                    };
                    terms.push(Term {
                        range: TextRange::empty(d.at_insert),
                        insert: Some((prefix.to_string(), suffix.to_string())),
                        value: 0.0,
                        unit_mm: 1.0,
                        scale: shift[j],
                        param: None,
                    });
                } else if !moving.is_empty() {
                    return Err(NoDriver::push(
                        "a turned rect without `at:` keeps its opposite side in code",
                    ));
                }
            } else {
                for j in moving {
                    let t = point_part(d, "at", j)
                        .flatten()
                        .and_then(|p| lit_term(Some(&p), shift[j]))
                        .filter(|t| t.param.is_none())
                        .ok_or_else(|| {
                            NoDriver::push("`at:` is computed: the opposite side can't stay put")
                        })?;
                    terms.push(t);
                }
            }
            Ok(Driver::plain(terms))
        }
        ("circle", "circle") => {
            let Props::Circle { c, .. } = d.props else {
                return Err(none());
            };
            let (name, scale) = if d.labels.iter().any(|l| l.name == "d") {
                ("d", 2.0)
            } else {
                ("r", 1.0)
            };
            let lit = d
                .labels
                .iter()
                .find(|l| l.name == name)
                .and_then(|l| l.lit.as_ref());
            let t = lit_term(lit, scale)
                .ok_or_else(|| NoDriver::read_only(format!("`{name}:` is not a single number")))?;
            Ok(Driver {
                terms: vec![t],
                signed: false,
                remove: None,
                radial: Some((geom::add(f.origin, world(c)), f.n)),
            })
        }
        ("line", "line") => {
            if !face.planar {
                return Err(none());
            }
            // the side's normal in the sketch plane; moving the face by
            // `travel` moves its trace by travel / |m| along m / |m|
            let m = [dot(face.normal, f.u), dot(face.normal, f.v)];
            let len2 = m[0] * m[0] + m[1] * m[1];
            if len2 < 0.01 {
                return Err(none());
            }
            let shift = [m[0] / len2, m[1] / len2];
            let mut terms = Vec::new();
            for name in ["from", "to"] {
                for j in 0..2 {
                    if shift[j].abs() < 1e-12 {
                        continue;
                    }
                    let t = point_part(d, name, j)
                        .flatten()
                        .and_then(|p| lit_term(Some(&p), shift[j]))
                        .filter(|t| t.param.is_none())
                        .ok_or_else(|| {
                            NoDriver::push(format!(
                                "`{name}:` is not a plain point: the line is moved in code"
                            ))
                        })?;
                    terms.push(t);
                }
            }
            Ok(Driver {
                terms,
                signed: true,
                remove: None,
                radial: None,
            })
        }
        _ => Err(none()),
    }
}
