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
//! - [`memo::MemoKernel`] wraps a kernel and reuses op results across
//!   evaluations (the app's persistent kernel, ADR 0002).

pub mod export;
mod ffi;
pub mod memo;
pub mod mesh;
pub mod naming;
pub mod occt;

pub use memo::{MemoKernel, MemoStats};
pub use mesh::Mesh;
pub use occt::OcctKernel;

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub type Vec3 = [f64; 3];
pub type Vec2 = [f64; 2];
/// Index of a face within one shape.
pub type FaceIdx = u32;
/// Index of an edge within one shape.
pub type EdgeIdx = u32;

/// Asks running work to stop. Clones share the flag, so one thread can
/// cancel what another is evaluating (the app cancels a render that a newer
/// edit has made pointless). Cancelled kernel ops fail early, and the
/// evaluator stops at the next statement.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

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

/// One segment of a [`Region`] loop. Consecutive segments must chain
/// (`b` of one is `a` of the next, and the last closes onto the first).
#[derive(Clone, Debug, PartialEq)]
pub enum Seg {
    Line {
        a: Vec2,
        b: Vec2,
        tag: String,
    },
    /// Circular arc from `a` to `b` through `m`.
    Arc {
        a: Vec2,
        m: Vec2,
        b: Vec2,
        tag: String,
    },
    /// Cubic Bézier from `a` to `b` with control points `c1`, `c2` (glyph
    /// outlines).
    Bezier {
        a: Vec2,
        c1: Vec2,
        c2: Vec2,
        b: Vec2,
        tag: String,
    },
}

/// A closed loop of a [`Region`].
#[derive(Clone, Debug, PartialEq)]
pub enum RegionLoop {
    Path(Vec<Seg>),
    Circle {
        center: Vec2,
        radius: f64,
        tag: String,
    },
}

/// A region program instruction (postfix): push a loop's face, or combine
/// the top two entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionOp {
    Loop(u32),
    Union,
    /// second-from-top minus top
    Difference,
    Intersection,
    /// The top two are known to be disjoint: combine without a boolean.
    Disjoint,
}

/// A general planar profile: loops plus a region program that says how
/// their faces combine (spec §6.4). Edge tags survive the booleans, so the
/// faces an extrude sweeps from them are named by tag.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Region {
    pub loops: Vec<RegionLoop>,
    pub program: Vec<RegionOp>,
}

/// A rigid transform, reflection or scaling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Transform {
    Translate(Vec3),
    /// Right-handed rotation by `angle` (radians) about the axis through
    /// `origin` along `axis`.
    Rotate {
        origin: Vec3,
        axis: Vec3,
        angle: f64,
    },
    /// Reflection in the plane through `origin` with normal `normal`.
    Mirror {
        origin: Vec3,
        normal: Vec3,
    },
    /// Scaling about `origin` by `factors` along world x, y and z (all
    /// positive). Unequal factors turn analytic surfaces into B-splines.
    Scale {
        origin: Vec3,
        factors: Vec3,
    },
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

    /// Extrude a [`Region`] on `plane` along its normal by `distance`
    /// (negative goes the other way). `draft` (radians) tapers the sides
    /// inwards as the extrusion grows; negative flares outwards.
    /// Named faces: `start`, `end`, and one entry per edge tag.
    fn extrude_region(
        &mut self,
        plane: &Plane,
        region: &Region,
        distance: f64,
        draft: f64,
    ) -> KResult<OpResult>;
    /// Revolve a [`Region`] about the in-plane axis through `axis_origin`
    /// along `axis_dir` (sketch coordinates) by `angle` radians.
    /// Named faces: `start`/`end` (partial revolves only) and one per tag.
    fn revolve_region(
        &mut self,
        plane: &Plane,
        region: &Region,
        axis_origin: Vec2,
        axis_dir: Vec2,
        angle: f64,
    ) -> KResult<OpResult>;
    /// Extrude coplanar planar faces of `s` along their outward normal
    /// ("pull a face"). The result is a new tool shape, not fused.
    /// Named faces: `start`, `end`, and `edge<i>` per boundary edge `i` of `s`.
    fn extrude_faces(
        &mut self,
        s: ShapeId,
        faces: &[FaceIdx],
        distance: f64,
        draft: f64,
    ) -> KResult<OpResult>;
    /// Named faces: `surface`.
    fn sphere(&mut self, center: Vec3, radius: f64) -> KResult<OpResult>;
    /// Equal-distance chamfer. Named faces: `faces`.
    fn chamfer(&mut self, s: ShapeId, edges: &[EdgeIdx], distance: f64) -> KResult<OpResult>;
    /// A transformed copy. History operand 0 maps every face to its image.
    fn transform(&mut self, s: ShapeId, t: Transform) -> KResult<OpResult>;
    /// Merge coplanar faces and collinear edges (history operand 0).
    fn unify(&mut self, s: ShapeId) -> KResult<OpResult>;
    /// Axis-aligned bounding box.
    fn bbox(&self, s: ShapeId) -> KResult<(Vec3, Vec3)>;
    /// Several shapes as one compound (e.g. the tools of a multi-hole
    /// feature, cut in one boolean). History operand `k` maps part `k`'s
    /// faces and edges to the compound (all `Kept`).
    fn compound(&mut self, parts: &[ShapeId]) -> KResult<OpResult>;
    /// Triangulate with an explicit angular deflection (radians).
    fn mesh_with(&self, s: ShapeId, linear: f64, angular: f64) -> KResult<Mesh>;

    fn faces(&self, s: ShapeId) -> KResult<Vec<FaceInfo>>;
    fn edges(&self, s: ShapeId) -> KResult<Vec<EdgeInfo>>;
    fn face_edges(&self, s: ShapeId, face: FaceIdx) -> KResult<Vec<EdgeIdx>>;
    /// Each edge as a polyline in model space, indexed like [`Kernel::edges`]:
    /// a straight edge gives its two end points, a curve is sampled with the
    /// given linear (mm) and angular (radians) deflection. Degenerated edges
    /// give an empty polyline. Deterministic (single-threaded).
    fn edge_polylines(&self, s: ShapeId, linear: f64, angular: f64) -> KResult<Vec<Vec<Vec3>>>;
    /// Exact shortest distance from `p` to each of `faces`, in order (for
    /// picks and `.near`, spec §8). It never tessellates, so the shape's
    /// triangulation (and so export output) is left alone.
    fn face_distances(&self, s: ShapeId, faces: &[FaceIdx], p: Vec3) -> KResult<Vec<f64>>;
    fn solid_count(&self, s: ShapeId) -> KResult<u32>;
    fn volume(&self, s: ShapeId) -> KResult<f64>;
    /// Total surface area in mm² (all faces of the B-rep).
    fn surface_area(&self, s: ShapeId) -> KResult<f64>;
    fn is_valid(&self, s: ShapeId) -> KResult<bool>;
    /// Whether ops that rebuild a shape the caller already holds (booleans,
    /// fillet, chamfer, shell, unify) check their result with
    /// [`Kernel::is_valid`] and fail if it is invalid. On by default. Each
    /// check costs time in proportion to the whole shape, so a caller that
    /// builds a body in many steps can turn it off and check the result once
    /// (and, if it is invalid, the steps before it). Returns the old setting.
    fn set_check_rebuilds(&mut self, on: bool) -> bool {
        let _ = on;
        true
    }
    /// Whether this kernel's work has been cancelled ([`Cancel`]).
    fn cancelled(&self) -> bool {
        false
    }
    /// Triangulate; `tolerance` is the linear deflection in mm.
    fn mesh(&self, s: ShapeId, tolerance: f64) -> KResult<Mesh>;
    /// Drop a shape handle.
    fn release(&mut self, s: ShapeId);
    /// Drop caches derived from shapes that have been released. Released
    /// shapes free their own entries; this covers caches shared between
    /// shapes.
    fn compact(&mut self) {}
    /// An evaluation is starting: the ops that follow describe a model from
    /// the beginning. A kernel that reuses results across evaluations
    /// ([`MemoKernel`]) counts repeated ops from here.
    fn begin_evaluation(&mut self) {}

    /// Revolve copies of planar faces of `s` about the axis through
    /// `axis_origin` along `axis_dir` (model space) by `angle` radians. The
    /// result is a new tool shape, not fused. Named faces: `start`/`end`
    /// (partial revolves only) and `edge<i>` per boundary edge `i` of `s`.
    fn revolve_faces(
        &mut self,
        s: ShapeId,
        faces: &[FaceIdx],
        axis_origin: Vec3,
        axis_dir: Vec3,
        angle: f64,
    ) -> KResult<OpResult>;
    /// A STEP file (AP214, millimetres) with one product per `(name,
    /// shape)`, as bytes. The same shapes give byte-identical output: the
    /// header carries fixed values instead of a time stamp or user name.
    fn write_step(&self, parts: &[(String, ShapeId)]) -> KResult<Vec<u8>>;
}
