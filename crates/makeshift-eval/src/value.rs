//! Runtime values and dimension-checked numbers (spec §4).

use std::rc::Rc;

use makeshift_kernel::Vec3;

use crate::fastener::Fastener;
use crate::geom::Frame;
use crate::sketch::{EdgeRef, Entity, RegionVal, SketchVal};

/// Physical dimension: powers of length and angle. `number` is (0, 0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dim {
    pub len: i8,
    pub ang: i8,
}

impl Dim {
    pub const NUMBER: Dim = Dim { len: 0, ang: 0 };
    pub const LENGTH: Dim = Dim { len: 1, ang: 0 };
    pub const ANGLE: Dim = Dim { len: 0, ang: 1 };

    pub fn name(self) -> String {
        match (self.len, self.ang) {
            (0, 0) => "number".into(),
            (1, 0) => "length".into(),
            (0, 1) => "angle".into(),
            (2, 0) => "area (length * length)".into(),
            (3, 0) => "volume".into(),
            (-1, 0) => "1/length".into(),
            (l, a) => format!("length^{l} * angle^{a}"),
        }
    }
}

/// A number with a dimension. Lengths are stored in mm, angles in radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Num {
    pub v: f64,
    pub dim: Dim,
}

impl Num {
    pub fn number(v: f64) -> Num {
        Num {
            v,
            dim: Dim::NUMBER,
        }
    }
    pub fn length(mm: f64) -> Num {
        Num {
            v: mm,
            dim: Dim::LENGTH,
        }
    }
    pub fn angle(rad: f64) -> Num {
        Num {
            v: rad,
            dim: Dim::ANGLE,
        }
    }

    /// Bare numbers adopt the other operand's unit (mm, deg) in `+ - <`
    /// and friends (§4). Returns the common dimension and both values in it.
    pub fn unify(a: Num, b: Num) -> Option<(Dim, f64, f64)> {
        if a.dim == b.dim {
            return Some((a.dim, a.v, b.v));
        }
        if a.dim == Dim::NUMBER {
            return Some((b.dim, adopt(a.v, b.dim)?, b.v));
        }
        if b.dim == Dim::NUMBER {
            return Some((a.dim, a.v, adopt(b.v, a.dim)?));
        }
        None
    }
}

/// A bare number taking a unit: mm for lengths, degrees for angles.
fn adopt(v: f64, dim: Dim) -> Option<f64> {
    match (dim.len, dim.ang) {
        (1, 0) => Some(v),
        (0, 1) => Some(v.to_radians()),
        _ => None,
    }
}

/// A face set of a body, valid for the body state after step `step`.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceSet {
    pub body: usize,
    pub step: usize,
    pub faces: Vec<u32>,
    /// Source text of the reference, for messages.
    pub desc: String,
}

/// An edge set of a body state.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeSet {
    pub body: usize,
    pub step: usize,
    pub edges: Vec<u32>,
    pub desc: String,
}

/// A bound feature: a step of a body's timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct FeatureRef {
    pub body: usize,
    pub step: usize,
    pub op: &'static str,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bounds {
    pub min: Vec<f64>,
    pub max: Vec<f64>,
}

/// Names bound by a macro call, reachable as `s.post.top` (§9).
#[derive(Clone, Debug)]
pub struct Namespace {
    pub def: String,
    pub names: Vec<(String, Value)>,
}

#[derive(Clone, Debug)]
pub enum Value {
    None,
    Through,
    Bool(bool),
    Num(Num),
    Str(Rc<str>),
    /// vec2 / vec3 (components are numbers or lengths)
    Tuple(Rc<Vec<Value>>),
    List(Rc<Vec<Value>>),
    Dir(Vec3),
    Plane(Frame),
    /// An enum-like word: `center`, `flats`, `countersink`, `u`, ...
    Symbol(Rc<str>),
    Fastener(&'static Fastener),
    Entity(Rc<Entity>),
    EdgeRef(Rc<EdgeRef>),
    Region(Rc<RegionVal>),
    Sketch(Rc<SketchVal>),
    Feature(Rc<FeatureRef>),
    Faces(Rc<FaceSet>),
    Edges(Rc<EdgeSet>),
    Body(usize),
    Bounds(Rc<Bounds>),
    Namespace(Rc<Namespace>),
}

impl Value {
    pub fn num(v: f64) -> Value {
        Value::Num(Num::number(v))
    }
    pub fn len(mm: f64) -> Value {
        Value::Num(Num::length(mm))
    }
    pub fn point2(p: [f64; 2]) -> Value {
        Value::Tuple(Rc::new(vec![Value::len(p[0]), Value::len(p[1])]))
    }
    pub fn point3(p: Vec3) -> Value {
        Value::Tuple(Rc::new(vec![
            Value::len(p[0]),
            Value::len(p[1]),
            Value::len(p[2]),
        ]))
    }
    pub fn list(v: Vec<Value>) -> Value {
        Value::List(Rc::new(v))
    }

    /// The type name used in messages ("expected length, found angle").
    pub fn type_name(&self) -> String {
        match self {
            Value::None => "none".into(),
            Value::Through => "`through`".into(),
            Value::Bool(_) => "bool".into(),
            Value::Num(n) => n.dim.name(),
            Value::Str(_) => "string".into(),
            Value::Tuple(t) => match t.len() {
                2 => "vec2".into(),
                3 => "vec3".into(),
                n => format!("tuple of {n}"),
            },
            Value::List(_) => "list".into(),
            Value::Dir(_) => "dir".into(),
            Value::Plane(_) => "plane".into(),
            Value::Symbol(s) => format!("`{s}`"),
            Value::Fastener(_) => "fastener".into(),
            Value::Entity(e) => format!("entity ({})", e.kind),
            Value::EdgeRef(_) => "entity edge".into(),
            Value::Region(_) => "region".into(),
            Value::Sketch(_) => "sketch".into(),
            Value::Feature(f) => format!("feature ({})", f.op),
            Value::Faces(_) => "faces".into(),
            Value::Edges(_) => "edges".into(),
            Value::Body(_) => "body".into(),
            Value::Bounds(_) => "bounds".into(),
            Value::Namespace(_) => "macro call".into(),
        }
    }

    /// Text for string interpolation (§2: lengths as mm without unit).
    pub fn display(&self) -> String {
        match self {
            Value::None => "none".into(),
            Value::Through => "through".into(),
            Value::Bool(b) => b.to_string(),
            Value::Num(n) => {
                let v = if n.dim == Dim::ANGLE {
                    n.v.to_degrees()
                } else {
                    n.v
                };
                fmt_num(v)
            }
            Value::Str(s) => s.to_string(),
            Value::Tuple(t) => format!(
                "({})",
                t.iter().map(|v| v.display()).collect::<Vec<_>>().join(", ")
            ),
            Value::List(t) => format!(
                "[{}]",
                t.iter().map(|v| v.display()).collect::<Vec<_>>().join(", ")
            ),
            Value::Symbol(s) => s.to_string(),
            Value::Fastener(f) => f.name.to_string(),
            other => other.type_name(),
        }
    }
}

pub fn fmt_num(v: f64) -> String {
    if v == v.trunc() && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        let s = format!("{v:.6}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}
