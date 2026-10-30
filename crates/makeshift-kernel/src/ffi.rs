//! The cxx bridge to the C++ OCCT facade (`cpp/facade.{h,cpp}`).
//!
//! Everything here is private to the crate: the rest of makeshift only sees
//! the [`crate::Kernel`] trait. Sub-shape indices crossing the bridge are
//! 0-based indices into the shape's `TopTools_IndexedMapOfShape` of faces or
//! edges (built once per shape, so stable for the lifetime of that shape).

use crate::Cancel;

#[cxx::bridge(namespace = "makeshift")]
pub(crate) mod bridge {
    extern "Rust" {
        /// Polled by long OCCT algorithms (their progress indicator's
        /// UserBreak), so a cancelled boolean stops partway.
        type Cancel;
        fn is_cancelled(self: &Cancel) -> bool;
    }

    #[derive(Debug, Clone, Copy, Default)]
    struct V3 {
        x: f64,
        y: f64,
        z: f64,
    }

    /// One segment of a planar profile.
    /// kind 0 = line (x0,y0)->(x1,y1); kind 1 = full circle centre (x0,y0) radius x1.
    /// Consecutive lines with the same `loop_id` form one closed wire; a circle
    /// is a loop of its own. Loop 0 is the outer boundary, the rest are holes.
    #[derive(Debug, Clone)]
    struct ProfileSeg {
        loop_id: u32,
        kind: u8,
        x0: f64,
        y0: f64,
        x1: f64,
        y1: f64,
        tag: String,
    }

    /// A 2D segment for the general profile builder (`extrude_profile`,
    /// `revolve_profile`). kind 0 = line (x0,y0)->(x1,y1); 1 = full circle
    /// centre (x0,y0) radius x1; 2 = arc (x0,y0)->(x1,y1) through (xm,ym);
    /// 3 = cubic Bézier (x0,y0)->(x1,y1) with control points (xm,ym), (xc,yc).
    /// Segments with the same `loop_id` form one closed loop, in order.
    #[derive(Debug, Clone)]
    struct Seg2 {
        loop_id: u32,
        kind: u8,
        x0: f64,
        y0: f64,
        x1: f64,
        y1: f64,
        xm: f64,
        ym: f64,
        xc: f64,
        yc: f64,
        tag: String,
    }

    /// One instruction of a postfix region program over the loops:
    /// op 0 = push the face of loop `arg`; 1 = union; 2 = difference
    /// (second-from-top minus top); 3 = intersection.
    #[derive(Debug, Clone, Copy)]
    struct RegionOp {
        op: u8,
        arg: u32,
    }

    #[derive(Debug, Clone, Copy, Default)]
    struct BBox {
        min: V3,
        max: V3,
    }

    /// Faces of the op's output that carry a generator name / role.
    #[derive(Debug, Clone)]
    struct NamedFaces {
        tag: String,
        faces: Vec<u32>,
    }

    /// History of one input sub-shape (face or edge) of one operand.
    #[derive(Debug, Clone)]
    struct SubHist {
        operand: u8,
        /// 0 = face, 1 = edge
        kind: u8,
        index: u32,
        deleted: bool,
        /// output indices (same kind as input) from Modified()
        modified: Vec<u32>,
        /// output face indices from Generated()
        gen_faces: Vec<u32>,
        /// output edge indices from Generated()
        gen_edges: Vec<u32>,
        /// not deleted, not modified, and found unchanged in the output
        kept: i64,
        /// Modified() returned shapes that are not in the output's map
        lost: u32,
        /// Modified() contained the input shape itself
        self_modified: bool,
        /// the input sub-shape itself is present in the output's map
        present: i64,
    }

    #[derive(Debug, Clone)]
    struct FaceInfo {
        /// GeomAbs_SurfaceType as int (0 plane, 1 cylinder, 2 cone, 3 sphere, 4 torus, ...)
        surface: i32,
        normal: V3,
        centroid: V3,
        area: f64,
        bb_min: V3,
        bb_max: V3,
    }

    #[derive(Debug, Clone)]
    struct EdgeInfo {
        /// GeomAbs_CurveType as int (0 line, 1 circle, ...)
        curve: i32,
        p0: V3,
        p1: V3,
        mid: V3,
        length: f64,
    }

    #[derive(Debug, Default)]
    struct MeshOut {
        /// xyz triples, one per (unwelded) triangulation node
        positions: Vec<f64>,
        /// triangle node indices into `positions`
        indices: Vec<u32>,
        /// owning face index per triangle
        face_of_tri: Vec<u32>,
    }

    /// Polylines of every edge, in edge-map order: edge `i` is
    /// `points[3 * offsets[i] .. 3 * offsets[i + 1]]` (empty if degenerated).
    #[derive(Debug, Default)]
    struct EdgePolylines {
        offsets: Vec<u32>,
        points: Vec<f64>,
    }

    /// What `read_step` found besides the solids, one entry per solid in
    /// `products`, `has_product` and `placed`.
    #[derive(Debug, Default)]
    struct StepReadInfo {
        /// The file's length units as OCCT names them, comma separated.
        units: String,
        products: Vec<String>,
        has_product: Vec<bool>,
        placed: Vec<bool>,
        warnings: Vec<String>,
    }

    /// Surface parameters of one face. kind = GeomAbs_SurfaceType.
    /// Plane: a = location, b = outward normal. Cylinder: a = axis point,
    /// b = axis, r1 = radius. Cone: a = apex, b = axis into the cone,
    /// r1 = half angle. Sphere: a = centre, r1 = radius. Torus: a = centre,
    /// b = axis, r1 = major, r2 = minor radius.
    #[derive(Debug, Clone, Copy, Default)]
    struct SurfaceOut {
        kind: i32,
        a: V3,
        b: V3,
        r1: f64,
        r2: f64,
        sweep: f64,
        concave: bool,
    }

    /// Curve parameters of one edge. kind = GeomAbs_CurveType, -1 degenerated.
    #[derive(Debug, Clone, Copy, Default)]
    struct CurveOut {
        kind: i32,
        p0: V3,
        p1: V3,
        center: V3,
        axis: V3,
        radius: f64,
        sweep: f64,
    }

    /// Section pieces in model space. Piece `i` has kind `kinds[i]` (0 line,
    /// 1 arc a-m-b, 2 sampled polyline), runs from vertex `v0[i]` to `v1[i]`
    /// (indices into `vertices`, -1 if none) through
    /// `points[offsets[i] .. offsets[i + 1]]`.
    #[derive(Debug, Default)]
    struct SectionOut {
        vertices: Vec<V3>,
        kinds: Vec<u8>,
        v0: Vec<i32>,
        v1: Vec<i32>,
        points: Vec<V3>,
        offsets: Vec<u32>,
    }

    #[derive(Debug, Clone, Copy)]
    struct DistPair {
        d: f64,
        a: V3,
        b: V3,
    }

    #[derive(Debug, Clone, Copy)]
    struct Nearest {
        d: f64,
        face: u32,
        ok: bool,
    }

    /// Volume properties; `a1..a3` the principal axes with moments `m1..m3`.
    #[derive(Debug, Clone, Copy)]
    struct InertiaOut {
        mass: f64,
        center: V3,
        a1: V3,
        a2: V3,
        a3: V3,
        m1: f64,
        m2: f64,
        m3: f64,
    }

    unsafe extern "C++" {
        include!("facade.h");

        type Shape;
        /// A list of shapes, for ops that take any number of them.
        type ShapeList;

        /// Face infos by face (same TShape, location and orientation), kept
        /// across shapes: a boolean keeps most faces of its inputs as they
        /// are, so only the new ones need their area integrated.
        type FaceInfoCache;

        fn new_shape_list() -> UniquePtr<ShapeList>;
        fn new_face_info_cache() -> UniquePtr<FaceInfoCache>;
        fn shape_list_push(list: Pin<&mut ShapeList>, s: &Shape);
        /// History operand k = the k-th shape pushed.
        fn make_compound(list: &ShapeList, hist: &mut Vec<SubHist>) -> Result<UniquePtr<Shape>>;

        fn make_box(origin: V3, size: V3, named: &mut Vec<NamedFaces>) -> Result<UniquePtr<Shape>>;
        fn make_cylinder(
            base: V3,
            axis: V3,
            radius: f64,
            height: f64,
            named: &mut Vec<NamedFaces>,
        ) -> Result<UniquePtr<Shape>>;
        fn extrude(
            origin: V3,
            normal: V3,
            u_axis: V3,
            segs: &[ProfileSeg],
            distance: f64,
            named: &mut Vec<NamedFaces>,
            notes: &mut Vec<String>,
        ) -> Result<UniquePtr<Shape>>;
        /// op: 0 fuse, 1 cut, 2 common
        fn boolean_op(
            op: u8,
            a: &Shape,
            b: &Shape,
            hist: &mut Vec<SubHist>,
            cancel: &Cancel,
        ) -> Result<UniquePtr<Shape>>;
        fn fillet(
            s: &Shape,
            edges: &[u32],
            radius: f64,
            hist: &mut Vec<SubHist>,
            cancel: &Cancel,
        ) -> Result<UniquePtr<Shape>>;
        fn shell(
            s: &Shape,
            remove_faces: &[u32],
            thickness: f64,
            hist: &mut Vec<SubHist>,
            cancel: &Cancel,
        ) -> Result<UniquePtr<Shape>>;

        #[allow(clippy::too_many_arguments)]
        fn extrude_profile(
            origin: V3,
            normal: V3,
            u_axis: V3,
            segs: &[Seg2],
            program: &[RegionOp],
            distance: f64,
            draft: f64,
            named: &mut Vec<NamedFaces>,
            notes: &mut Vec<String>,
        ) -> Result<UniquePtr<Shape>>;
        #[allow(clippy::too_many_arguments)]
        fn revolve_profile(
            origin: V3,
            normal: V3,
            u_axis: V3,
            segs: &[Seg2],
            program: &[RegionOp],
            axis_origin: V3,
            axis_dir: V3,
            angle: f64,
            named: &mut Vec<NamedFaces>,
            notes: &mut Vec<String>,
        ) -> Result<UniquePtr<Shape>>;
        fn extrude_faces(
            s: &Shape,
            faces: &[u32],
            distance: f64,
            draft: f64,
            named: &mut Vec<NamedFaces>,
        ) -> Result<UniquePtr<Shape>>;
        fn make_sphere(
            center: V3,
            radius: f64,
            named: &mut Vec<NamedFaces>,
        ) -> Result<UniquePtr<Shape>>;
        fn chamfer(
            s: &Shape,
            edges: &[u32],
            dist: f64,
            hist: &mut Vec<SubHist>,
            cancel: &Cancel,
        ) -> Result<UniquePtr<Shape>>;
        /// kind 0 = translate by a; 1 = rotate about axis (a, b) by angle;
        /// 2 = mirror in the plane through a with normal b.
        fn transform_shape(
            s: &Shape,
            kind: u8,
            a: V3,
            b: V3,
            angle: f64,
            hist: &mut Vec<SubHist>,
        ) -> Result<UniquePtr<Shape>>;
        /// ShapeUpgrade_UnifySameDomain (merge coplanar faces / collinear edges).
        fn unify(s: &Shape, hist: &mut Vec<SubHist>) -> Result<UniquePtr<Shape>>;
        fn bbox(s: &Shape) -> BBox;

        fn face_count(s: &Shape) -> u32;
        fn edge_count(s: &Shape) -> u32;
        fn face_infos(s: &Shape, cache: Pin<&mut FaceInfoCache>) -> Vec<FaceInfo>;
        fn edge_infos(s: &Shape) -> Vec<EdgeInfo>;
        fn face_edges(s: &Shape, face: u32) -> Result<Vec<u32>>;
        fn solid_count(s: &Shape) -> u32;
        fn shell_count(s: &Shape) -> u32;
        fn volume(s: &Shape) -> f64;
        fn surface_area(s: &Shape) -> f64;
        fn is_valid(s: &Shape) -> bool;
        fn tessellate(
            s: &Shape,
            lin_defl: f64,
            ang_defl: f64,
            keep: bool,
            out: &mut MeshOut,
        ) -> Result<()>;
        fn edge_polylines(
            s: &Shape,
            lin_defl: f64,
            ang_defl: f64,
            out: &mut EdgePolylines,
        ) -> Result<()>;

        /// Revolve copies of planar faces of `s` about the axis through
        /// `axis_origin` along `axis_dir` (model space).
        fn revolve_faces(
            s: &Shape,
            faces: &[u32],
            axis_origin: V3,
            axis_dir: V3,
            angle: f64,
            named: &mut Vec<NamedFaces>,
        ) -> Result<UniquePtr<Shape>>;
        /// A STEP AP214 file (mm) with one product per shape, as bytes.
        /// Deterministic: the header has fixed values.
        fn write_step(list: &ShapeList, names: &[String]) -> Result<Vec<u8>>;
        fn face_distances(s: &Shape, faces: &[u32], p: V3) -> Result<Vec<f64>>;

        /// Shapes the facade made, until Rust takes them.
        type ShapeVec;
        fn shape_vec_len(v: &ShapeVec) -> u32;
        fn shape_vec_take(v: Pin<&mut ShapeVec>, i: u32) -> Result<UniquePtr<Shape>>;
        /// Parse STEP bytes: every solid, in file order, in mm.
        fn read_step(
            bytes: &[u8],
            cancel: &Cancel,
            info: &mut StepReadInfo,
        ) -> Result<UniquePtr<ShapeVec>>;
        fn surfaces(s: &Shape) -> Result<Vec<SurfaceOut>>;
        fn curves(s: &Shape) -> Result<Vec<CurveOut>>;
        fn section(s: &Shape, origin: V3, normal: V3, out: &mut SectionOut) -> Result<()>;
        fn min_distance(a: &Shape, b: &Shape) -> Result<Vec<DistPair>>;
        fn nearest(s: &Shape, points: &[V3]) -> Result<Vec<Nearest>>;
        fn inertia(s: &Shape) -> Result<InertiaOut>;
        /// Flat adjacency lists: face `i`'s neighbours are
        /// `result[offsets[i] .. offsets[i + 1]]`.
        fn face_adjacency(s: &Shape, offsets: &mut Vec<u32>) -> Result<Vec<u32>>;
    }
}
