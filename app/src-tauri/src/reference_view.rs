//! The reference ghost, the deviation heatmap and the ghost's face rows
//! (concept `docs/design/reverse-engineering.md` §3.13, T15).
//!
//! UNCOMPILED: this module was written without a cargo run (see the T15
//! report). Every spot that needs a compiler's opinion is marked
//! `// UNCOMPILED:`.
//!
//! The logic of `place_reference` and `vertex_deviation` is the CLI's
//! (`makeshift-cli/src/{compare,reference,render_view}.rs`). It should move
//! to `makeshift-eval` (a `reverse.rs`) so the CLI and the app share it;
//! the functions here are written with the signatures proposed for that
//! move:
//!
//! ```text
//! pub fn place_reference(k: &mut dyn Kernel, d: &ReferenceDecl) -> Result<(ShapeId, f64), String>
//! pub fn vertex_deviation(reference: &Mesh, points: &[[f64; 3]]) -> Result<Vec<f64>, String>
//! pub fn refine(positions, triangles, max_edge) // heatmap mesh refinement
//! ```
//!
//! Wire format of the `reference_view` payload (little-endian, 4-byte
//! aligned; keep in sync with `app/src/reference-view.ts`):
//!
//! ```text
//! 0   [u8; 4]  magic "MSR1"
//! 4   u32      json_len (before padding)
//! 8   u32      ghost_vertices (G)
//! 12  u32      ghost_indices  (Gi, a multiple of 3)
//! 16  u32      body_vertices  (B)   0 without `heat`
//! 20  u32      body_indices   (Bi)
//! 24  u32      deviations     (D)   0 or B
//! 28  u8[json_len] JSON `ViewMeta`, zero-padded to 4 bytes
//!     f32[3G]  ghost positions
//!     u32[Gi]  ghost indices
//!     u32[Gi/3] ghost face id per triangle (index into `meta.faces`)
//!     f32[3B]  heat-body positions
//!     u32[Bi]  heat-body indices
//!     f32[D]   signed deviation per heat-body vertex (mm, + outside the reference)
//! ```

use makeshift_eval::{AfterStep, Options, ReferenceDecl};
use makeshift_kernel::{Kernel, Mesh, ShapeId, Surface, Transform};
use makeshift_reverse::bvh::Bvh;
use serde::Serialize;

use crate::model::{self, Engine};

const MAGIC: &[u8; 4] = b"MSR1";
/// The ghost's tessellation: as the viewport's.
const GHOST_LINEAR: f64 = model::LINEAR_MM;
/// Triangles of the heat body past this are not split further.
const REFINE_MAX_TRIS: usize = 400_000;
const REFINE_PASSES: usize = 8;
const REFINE_DIVISIONS: f64 = 150.0;

/// One face of the ghost, for the Inspect row. Numbers only; the frontend
/// words them (`app/src/reference-inspect.ts`).
#[derive(Serialize, Default)]
pub struct FaceRow {
    /// `plane`, `cylinder`, `cone`, `sphere`, `torus` or `other`.
    pub kind: &'static str,
    pub radius: Option<f64>,
    /// Cone half angle or cylinder sweep, in degrees.
    pub angle: Option<f64>,
    pub normal: Option<[f64; 3]>,
    pub axis: Option<[f64; 3]>,
    /// A plane's signed distance from the origin along its normal.
    pub offset: Option<f64>,
    /// A torus' minor radius.
    pub minor: Option<f64>,
    pub concave: bool,
    pub area: f64,
}

/// The JSON part of the payload.
#[derive(Serialize, Default)]
pub struct ViewMeta {
    pub ok: bool,
    pub message: Option<String>,
    pub body: String,
    /// The reference file as written in the statement.
    pub file: String,
    pub line: u32,
    pub tol: f64,
    /// How many `reference` statements the body has (the first is drawn).
    pub statements: usize,
    /// Bounding box of the placed reference.
    pub bbox: Option<([f64; 3], [f64; 3])>,
    pub faces: Vec<FaceRow>,
    /// Notes for the user: `scale`/`mirror` after the statement are not followed.
    pub notes: Vec<String>,
}

/// The reference of body `body`'s first `reference` statement, placed as the
/// statement says and carried by the rigid steps after it.
///
/// UNCOMPILED: `Transform` is assumed to be exported by `makeshift_kernel`
/// (the CLI uses `makeshift_kernel::Transform`); `ReferenceDecl::carried()`
/// returns `Vec<Transform>`.
pub fn place_reference(k: &mut dyn Kernel, d: &ReferenceDecl) -> Result<(ShapeId, f64), String> {
    let Some(path) = d.path.clone() else {
        return Err(format!("reference \"{}\": a relative file name needs the document saved first", d.file));
    };
    let bytes = std::fs::read(&path).map_err(|e| format!("reference file \"{}\": {e}", d.file))?;
    let imp = k.read_step(&bytes).map_err(|e| format!("reference \"{}\": {}", d.file, e.message))?;
    let solid = if let Some(p) = &d.product {
        let mut found = imp.solids.iter().filter(|s| s.product.as_deref() == Some(p.as_str()));
        match (found.next(), found.next()) {
            (Some(s), None) => s,
            (None, _) => return Err(format!("\"{}\" has no product \"{p}\"", d.file)),
            _ => return Err(format!("\"{}\" has several solids of product \"{p}\"; pick one with `solid:`", d.file)),
        }
    } else {
        let n = d.solid.unwrap_or(1);
        imp.solids
            .get(n.saturating_sub(1))
            .ok_or_else(|| format!("\"{}\": no solid {n}; the file has {}", d.file, imp.solids.len()))?
    };
    let mut s = solid.result.shape;
    let mut apply = |k: &mut dyn Kernel, s: ShapeId, t: Transform| -> Result<ShapeId, String> {
        k.transform(s, t).map(|r| r.shape).map_err(|e| format!("placing the reference: {}", e.message))
    };
    // `rotate:` is radians, about world X then Y then Z through the origin
    for (i, a) in d.rotate.iter().enumerate() {
        if *a != 0.0 {
            let mut axis = [0.0; 3];
            axis[i] = 1.0;
            s = apply(k, s, Transform::Rotate { origin: [0.0; 3], axis, angle: *a })?;
        }
    }
    if d.move_by != [0.0; 3] {
        s = apply(k, s, Transform::Translate(d.move_by))?;
    }
    for t in d.carried() {
        s = apply(k, s, t)?;
    }
    Ok((s, d.tol))
}

/// Signed distance (mm, negative inside the reference) of each point to the
/// reference mesh.
pub fn vertex_deviation(reference: &Mesh, points: &[[f64; 3]]) -> Result<Vec<f64>, String> {
    let rm = makeshift_reverse::Mesh::new(
        reference.positions.clone(),
        reference.triangles.clone(),
        reference.face_of_tri.clone(),
    )
    .map_err(|e| format!("mesh: {e}"))?;
    let bvh = Bvh::new(&rm)?;
    Ok(points.iter().map(|&p| bvh.signed_nearest(p).map_or(0.0, |n| n.distance)).collect())
}

/// Split triangles whose longest edge exceeds `max_edge` into four (midpoint
/// split), so a per-vertex colour does not smear over a whole face. T
/// junctions are left (same geometry; the midpoint gets its own distance).
pub fn refine(positions: &mut Vec<[f64; 3]>, triangles: &mut Vec<[u32; 3]>, max_edge: f64) {
    let len = |p: &Vec<[f64; 3]>, a: u32, b: u32| {
        let (a, b) = (p[a as usize], p[b as usize]);
        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
    };
    for _ in 0..REFINE_PASSES {
        let mut next = Vec::with_capacity(triangles.len());
        let mut split_any = false;
        for &[a, b, c] in triangles.iter() {
            let longest = len(positions, a, b).max(len(positions, b, c)).max(len(positions, c, a));
            if longest <= max_edge || next.len() + 4 > REFINE_MAX_TRIS {
                next.push([a, b, c]);
                continue;
            }
            split_any = true;
            let mut mid = |p: &mut Vec<[f64; 3]>, x: u32, y: u32| {
                let (x, y) = (p[x as usize], p[y as usize]);
                p.push([(x[0] + y[0]) / 2.0, (x[1] + y[1]) / 2.0, (x[2] + y[2]) / 2.0]);
                (p.len() - 1) as u32
            };
            let (ab, bc, ca) = (mid(positions, a, b), mid(positions, b, c), mid(positions, c, a));
            next.extend([[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]]);
        }
        *triangles = next;
        if !split_any {
            break;
        }
    }
}

fn row(s: &Surface, area: f64) -> FaceRow {
    let deg = f64::to_degrees;
    let mut r = FaceRow { kind: "other", area, ..Default::default() };
    // UNCOMPILED: the `Surface` variants beyond the five named ones (the enum
    // may have an `Other`); the catch-all arm covers them.
    match *s {
        Surface::Plane { origin, normal } => {
            r.kind = "plane";
            r.normal = Some(normal);
            r.offset = Some(origin[0] * normal[0] + origin[1] * normal[1] + origin[2] * normal[2]);
        }
        Surface::Cylinder { axis, radius, sweep, concave, .. } => {
            r.kind = "cylinder";
            r.axis = Some(axis);
            r.radius = Some(radius);
            r.angle = Some(deg(sweep));
            r.concave = concave;
        }
        Surface::Cone { axis, half_angle, concave, .. } => {
            r.kind = "cone";
            r.axis = Some(axis);
            r.angle = Some(deg(half_angle));
            r.concave = concave;
        }
        Surface::Sphere { radius, concave, .. } => {
            r.kind = "sphere";
            r.radius = Some(radius);
            r.concave = concave;
        }
        Surface::Torus { axis, major, minor, concave, .. } => {
            r.kind = "torus";
            r.axis = Some(axis);
            r.radius = Some(major);
            r.minor = Some(minor);
            r.concave = concave;
        }
        #[allow(unreachable_patterns)]
        _ => {}
    }
    r
}

/// Build the payload for `body` of `source`. `heat`: also the body's final
/// mesh with its signed deviation per vertex.
///
/// UNCOMPILED: `Outcome::bodies[i].shape` is `Option<ShapeId>` (as
/// `model::render_with` uses it); `outcome.references[i].body` indexes
/// `outcome.bodies`.
pub fn view(k: &mut Engine, source: &str, body: &str, heat: bool) -> Vec<u8> {
    let mut meta = ViewMeta { body: body.to_string(), ..Default::default() };
    let mut parts = Parts::default();
    match build(k, source, body, heat, &mut meta, &mut parts) {
        Ok(()) => meta.ok = true,
        Err(m) => {
            meta.message = Some(m);
            parts = Parts::default();
        }
    }
    parts.encode(&meta)
}

#[derive(Default)]
struct Parts {
    ghost_pos: Vec<f32>,
    ghost_idx: Vec<u32>,
    ghost_face: Vec<u32>,
    body_pos: Vec<f32>,
    body_idx: Vec<u32>,
    dev: Vec<f32>,
}

fn build(k: &mut Engine, source: &str, body: &str, heat: bool, meta: &mut ViewMeta, p: &mut Parts) -> Result<(), String> {
    let opts = Options { ..crate::files::eval_options() };
    let outcome = makeshift_eval::evaluate(k, source, &opts)
        .map_err(|f| f.diagnostics.first().map(|d| d.message.clone()).unwrap_or_else(|| "evaluation failed".into()))?;
    k.finish();
    let decls: Vec<&ReferenceDecl> = outcome.references.iter().filter(|d| d.body_name == body).collect();
    let d = *decls.first().ok_or_else(|| format!("body `{body}` has no `reference` statement"))?;
    meta.file = d.file.clone();
    meta.line = d.line;
    meta.tol = d.tol;
    meta.statements = decls.len();
    for a in &d.after {
        if let AfterStep::Other { op, line } = a
            && matches!(*op, "scale" | "mirror")
        {
            meta.notes.push(format!("the reference doesn't follow `{op}` (line {line})"));
        }
    }
    let (rs, tol) = place_reference(k, d)?;
    let fail = |e: makeshift_kernel::KernelError| e.message;
    meta.bbox = Some(k.bbox(rs).map_err(fail)?);
    let gm = k.mesh_with(rs, GHOST_LINEAR, model::ANGULAR_RAD).map_err(fail)?;
    let areas = k.faces(rs).map_err(fail)?;
    let surfaces = k.surfaces(rs).map_err(fail)?;
    meta.faces = surfaces.iter().zip(areas.iter()).map(|(s, f)| row(s, f.area)).collect();
    p.ghost_pos = gm.positions.iter().flat_map(|v| v.map(|c| c as f32)).collect();
    p.ghost_idx = gm.triangles.iter().flatten().copied().collect();
    p.ghost_face = gm.face_of_tri.clone();
    if heat {
        let shape = outcome.bodies.get(d.body).and_then(|b| b.shape).ok_or("the body has no shape")?;
        let (lo, hi) = k.bbox(shape).map_err(fail)?;
        let diag = ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt();
        let lin = (tol / 2.0).clamp(0.01, 0.2);
        let rm = k.mesh_with(rs, lin, model::ANGULAR_RAD).map_err(fail)?;
        let mut bm = k.mesh_with(shape, lin, model::ANGULAR_RAD).map_err(fail)?;
        refine(&mut bm.positions, &mut bm.triangles, diag / REFINE_DIVISIONS);
        let dev = vertex_deviation(&rm, &bm.positions)?;
        p.body_pos = bm.positions.iter().flat_map(|v| v.map(|c| c as f32)).collect();
        p.body_idx = bm.triangles.iter().flatten().copied().collect();
        p.dev = dev.iter().map(|&d| d as f32).collect();
    }
    Ok(())
}

impl Parts {
    fn encode(&self, meta: &ViewMeta) -> Vec<u8> {
        let json = serde_json::to_vec(meta).unwrap_or_default();
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        for n in [
            json.len(),
            self.ghost_pos.len() / 3,
            self.ghost_idx.len(),
            self.body_pos.len() / 3,
            self.body_idx.len(),
            self.dev.len(),
        ] {
            out.extend_from_slice(&(n as u32).to_le_bytes());
        }
        out.extend_from_slice(&json);
        while out.len() % 4 != 0 {
            out.push(0);
        }
        for f in &self.ghost_pos {
            out.extend_from_slice(&f.to_le_bytes());
        }
        for u in self.ghost_idx.iter().chain(&self.ghost_face) {
            out.extend_from_slice(&u.to_le_bytes());
        }
        for f in &self.body_pos {
            out.extend_from_slice(&f.to_le_bytes());
        }
        for u in &self.body_idx {
            out.extend_from_slice(&u.to_le_bytes());
        }
        for f in &self.dev {
            out.extend_from_slice(&f.to_le_bytes());
        }
        out
    }
}

/// A payload that only says why there is no view.
pub fn failed(msg: &str) -> Vec<u8> {
    let meta = ViewMeta { message: Some(msg.to_string()), ..Default::default() };
    Parts::default().encode(&meta)
}
