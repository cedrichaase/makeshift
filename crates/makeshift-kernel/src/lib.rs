//! Geometry kernel abstraction and the OCCT backend (ADR 0001).
//!
//! - [`Kernel`] is the only thing the rest of makeshift talks to. Shapes are
//!   opaque [`ShapeId`] handles; faces and edges are indices that are stable
//!   *within one shape* (never across shapes).
//! - Every operation returns [`OpResult`]: the new shape, a [`History`] that
//!   maps each input face/edge to its fate in the output, and the faces the
//!   op *generated* under caller-visible names (`end`, `start`, a profile
//!   edge tag such as `r.left`, a primitive role such as `top`).
//! - [`naming`] resolves generator references (spec §8) through those
//!   history maps; it is kernel-independent.
//! - [`occt::OcctKernel`] is the OCCT implementation (C++ facade in `cpp/`).

pub mod export;
mod ffi;
pub mod mesh;
pub mod naming;
pub mod occt;

pub use mesh::Mesh;
pub use occt::OcctKernel;

use std::fmt;

pub type Vec3 = [f64; 3];
pub type Vec2 = [f64; 2];
/// Index of a face within one shape.
pub type FaceIdx = u32;
/// Index of an edge within one shape.
pub type EdgeIdx = u32;

/// Opaque handle to a shape owned by a [`Kernel`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ShapeId(pub(crate) u32);

/// A plane for sketch profiles: `v = normal × u_axis`.
#[derive(Clone, Copy, Debug)]
pub struct Plane {
    pub origin: Vec3,
    pub normal: Vec3,
    pub u_axis: Vec3,
}

impl Plane {
    pub const XY: Plane = Plane {
        origin: [0.0; 3],
        normal: [0.0, 0.0, 1.0],
        u_axis: [1.0, 0.0, 0.0],
    };
}

/// One closed loop of a planar profile.
#[derive(Clone, Debug)]
pub enum ProfileLoop {
    /// Closed polyline through `points`; segment `i` goes from `points[i]`
    /// to `points[i+1]` (wrapping) and carries generator tag `tags[i]`.
    Polyline {
        points: Vec<Vec2>,
        tags: Vec<String>,
    },
    Circle {
        center: Vec2,
        radius: f64,
        tag: String,
    },
}

/// A planar profile: the first loop is the outer boundary, the rest are holes.
#[derive(Clone, Debug, Default)]
pub struct Profile {
    pub loops: Vec<ProfileLoop>,
}

impl Profile {
    /// Axis-aligned rectangle with edges tagged `{prefix}left/right/top/bottom`
    /// (top = +v side, as seen looking down the sketch normal).
    pub fn rect(x0: f64, y0: f64, w: f64, h: f64, prefix: &str) -> Profile {
        let t = |s: &str| format!("{prefix}{s}");
        Profile {
            loops: vec![ProfileLoop::Polyline {
                points: vec![[x0, y0], [x0 + w, y0], [x0 + w, y0 + h], [x0, y0 + h]],
                tags: vec![t("bottom"), t("right"), t("top"), t("left")],
            }],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoolOp {
    Fuse,
    Cut,
    Common,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceKind {
    Plane,
    Cylinder,
    Cone,
    Sphere,
    Torus,
    Other(i32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CurveKind {
    Line,
    Circle,
    Other(i32),
    Degenerate,
}

#[derive(Clone, Debug)]
pub struct FaceInfo {
    pub surface: SurfaceKind,
    /// Outward normal at the middle of the face's parameter range.
    pub normal: Vec3,
    pub centroid: Vec3,
    pub area: f64,
    pub bbox: (Vec3, Vec3),
}

#[derive(Clone, Debug)]
pub struct EdgeInfo {
    pub curve: CurveKind,
    pub p0: Vec3,
    pub p1: Vec3,
    pub mid: Vec3,
    pub length: f64,
}

/// What became of one input face (or edge) in the output shape.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fate {
    /// Present unchanged, at this index in the output.
    Kept(u32),
    /// Replaced by these output sub-shapes (one = trimmed/changed, several = split).
    Modified(Vec<u32>),
    /// Reported deleted by the kernel.
    Deleted,
    /// Neither deleted, modified, nor present: a kernel history gap.
    Vanished,
}

#[derive(Clone, Debug)]
pub struct SubShapeHistory {
    pub fate: Fate,
    /// Output faces generated from this sub-shape (e.g. a fillet face from an edge).
    pub generated_faces: Vec<FaceIdx>,
    pub generated_edges: Vec<EdgeIdx>,
}

impl SubShapeHistory {
    /// Output sub-shapes (same kind) that continue this one.
    pub fn descendants(&self) -> &[u32] {
        match &self.fate {
            Fate::Kept(i) => std::slice::from_ref(i),
            Fate::Modified(v) => v,
            Fate::Deleted | Fate::Vanished => &[],
        }
    }
}

/// History of one input operand of an op.
#[derive(Clone, Debug)]
pub struct OperandHistory {
    pub input: ShapeId,
    pub faces: Vec<SubShapeHistory>,
    pub edges: Vec<SubShapeHistory>,
}

impl OperandHistory {
    /// Map a set of input faces to the set of output faces that continue them.
    pub fn map_faces(&self, faces: &[FaceIdx]) -> Vec<FaceIdx> {
        let mut out: Vec<FaceIdx> = faces
            .iter()
            .flat_map(|&f| self.faces[f as usize].descendants().iter().copied())
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// Per-op history map: one entry per input operand (none for primitives
/// and extrude, whose inputs are not shapes the caller holds).
#[derive(Clone, Debug, Default)]
pub struct History {
    pub operands: Vec<OperandHistory>,
    /// Kernel quirks observed while extracting history (spike instrumentation).
    pub diagnostics: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct OpResult {
    pub shape: ShapeId,
    pub history: History,
    /// Faces of `shape` generated by this op, by generator name or role.
    pub named: Vec<(String, Vec<FaceIdx>)>,
}

impl OpResult {
    pub fn named(&self, tag: &str) -> Option<&[FaceIdx]> {
        self.named
            .iter()
            .find(|(t, _)| t == tag)
            .map(|(_, f)| f.as_slice())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct KernelError {
    pub op: &'static str,
    pub message: String,
}

impl fmt::Display for KernelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for KernelError {}

pub type KResult<T> = Result<T, KernelError>;

/// The geometry kernel interface. No kernel types leak past it.
pub trait Kernel {
    /// Axis-aligned box with its minimum corner at `origin`.
    /// Named faces: `left right front back bottom top` (−X +X −Y +Y −Z +Z).
    fn make_box(&mut self, origin: Vec3, size: Vec3) -> KResult<OpResult>;
    /// Named faces: `top bottom side`.
    fn cylinder(&mut self, base: Vec3, axis: Vec3, radius: f64, height: f64) -> KResult<OpResult>;
    /// Extrude a planar profile along the plane normal by `distance`.
    /// Named faces: `start`, `end`, and one entry per profile edge tag.
    fn extrude(&mut self, plane: &Plane, profile: &Profile, distance: f64) -> KResult<OpResult>;
    /// History operands: `[a, b]`.
    fn boolean(&mut self, op: BoolOp, a: ShapeId, b: ShapeId) -> KResult<OpResult>;
    fn fillet(&mut self, s: ShapeId, edges: &[EdgeIdx], radius: f64) -> KResult<OpResult>;
    /// Hollow the solid inwards, removing `open` faces.
    fn shell(&mut self, s: ShapeId, open: &[FaceIdx], thickness: f64) -> KResult<OpResult>;

    fn faces(&self, s: ShapeId) -> KResult<Vec<FaceInfo>>;
    fn edges(&self, s: ShapeId) -> KResult<Vec<EdgeInfo>>;
    fn face_edges(&self, s: ShapeId, face: FaceIdx) -> KResult<Vec<EdgeIdx>>;
    fn solid_count(&self, s: ShapeId) -> KResult<u32>;
    fn volume(&self, s: ShapeId) -> KResult<f64>;
    fn is_valid(&self, s: ShapeId) -> KResult<bool>;
    /// Triangulate; `tolerance` is the linear deflection in mm.
    fn mesh(&self, s: ShapeId, tolerance: f64) -> KResult<Mesh>;
    /// Drop a shape handle.
    fn release(&mut self, s: ShapeId);
}
