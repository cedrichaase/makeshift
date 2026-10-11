//! Face provenance for the GUI (spec §8, §13): for each face of a body's
//! final shape, the generator reference that names it, the feature that
//! made it, and, where a single literal drives it, the text edit a
//! push/pull of that face becomes.
//!
//! The faces come from [`Timeline::face_origins`], the inverse of
//! reference resolution, so a face is labelled `plate.end` exactly when
//! `plate.end` would resolve to it at the end of the body.
//!
//! [`Timeline::face_origins`]: makeshift_kernel::naming::Timeline::face_origins

use std::collections::HashMap;

use makeshift_kernel::{Kernel, KernelError};
use makeshift_syntax::TextRange;

use crate::eval::{LabelSource, Lit, StepMeta};
use crate::{Body, Outcome};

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
}

/// A push/pull of a face as text edits (§13). `terms[0]` is the literal
/// that drives the face; the rest move with it (a primitive's `at:`, so
/// the opposite face stays put).
#[derive(Clone, Debug, PartialEq)]
pub struct Driver {
    pub terms: Vec<Term>,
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
    if b.shape.is_none() {
        return Ok(Vec::new());
    }
    // A feature statement evaluated more than once (a loop, or a macro
    // called twice) has one literal for several faces: not draggable.
    let mut uses: HashMap<TextRange, usize> = HashMap::new();
    for m in outcome.bodies.iter().flat_map(|b| &b.meta) {
        *uses.entry(m.range).or_default() += 1;
    }
    let origins = b.timeline.face_origins(k)?;
    Ok(origins
        .into_iter()
        .map(|o| {
            let first = o.first()?;
            let meta = &b.meta[first.step];
            let reference = reference(b, first.step, &first.key, &outcome.entity_names);
            let (driver, why_not) = if o.iter().any(|x| x.step != first.step) {
                (None, Some("several features made this face".to_string()))
            } else if o.len() > 1 {
                (
                    None,
                    Some("the face has several generator names".to_string()),
                )
            } else if uses.get(&meta.range).copied().unwrap_or(0) > 1 {
                (
                    None,
                    Some("this feature runs more than once (a loop or a repeated macro)".into()),
                )
            } else {
                match driver(meta, &first.key) {
                    Ok(d) => (Some(d), None),
                    Err(why) => (None, Some(why)),
                }
            };
            Some(FaceSource {
                reference,
                feature: meta.range,
                step: first.step,
                driver,
                why_not,
            })
        })
        .collect())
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
        let arg = match part {
            "line" | "arc" | "circle" => entity,
            _ => format!("{entity}.{part}"),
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
fn driver(m: &StepMeta, key: &str) -> Result<Driver, String> {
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
                return Err("`size:` is not written out".into());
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
                    return Err(
                        "only a cylinder along the default `axis: z` can keep its opposite face"
                            .into(),
                    );
                }
                terms.push(vec_term(m, "at", 2, c, "h")?);
            }
            terms
        }
        ("cylinder", "side") | ("sphere", "surface") => match label(m, "d") {
            Some(_) => vec![num_term(m, "d", 2.0)?],
            None => vec![num_term(m, "r", 1.0)?],
        },
        _ => {
            return Err(format!(
                "dragging a `{}` face is not supported yet (`push` is not implemented)",
                m.op
            ));
        }
    };
    // A linked number that is a param too would be one literal edited
    // twice (or a global change the opposite face can't follow): refuse.
    if let Some(p) = terms[1..].iter().find_map(|t| t.param.as_ref()) {
        return Err(format!(
            "keeping the opposite face would change parameter `{p}`"
        ));
    }
    Ok(Driver { terms })
}
