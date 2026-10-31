//! The reference ghost, the deviation heatmap and the ghost's face rows
//! (concept `docs/design/reverse-engineering.md` §3.13, T15).
//!
//! Placing the reference, the vertex deviation and the refinement are
//! `makeshift_eval::reverse`'s, shared with the CLI (`compare --heatmap`,
//! `render --png --ghost --heatmap`).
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

use makeshift_eval::reverse::{self, REFINE_DIVISIONS};
use makeshift_eval::{Options, ReferenceDecl};
use makeshift_kernel::{Cancel, Kernel, KernelError, Surface};
use serde::Serialize;

use crate::model::{self, Engine};

const MAGIC: &[u8; 4] = b"MSR1";
/// The ghost's tessellation: as the viewport's.
const GHOST_LINEAR: f64 = model::LINEAR_MM;
/// The heat body is not refined past this many triangles.
const REFINE_MAX_TRIS: usize = 400_000;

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

fn row(s: &Surface, area: f64) -> FaceRow {
    let deg = f64::to_degrees;
    let mut r = FaceRow { kind: "other", area, ..Default::default() };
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
        Surface::Other { .. } => {}
    }
    r
}

/// Build the payload for `body` of `source`. `heat`: also the body's final
/// mesh with its signed deviation per vertex.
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
    // a cancelled render leaves its token on the kernel; this job is not one
    k.inner_mut().set_cancel(Cancel::new());
    let opts = Options { ..crate::files::eval_options() };
    let outcome = makeshift_eval::evaluate(k, source, &opts)
        .map_err(|f| f.diagnostics.first().map(|d| d.message.clone()).unwrap_or_else(|| "evaluation failed".into()))?;
    // every shape of `outcome` was used by this evaluation, so it survives
    k.finish();
    let decls: Vec<&ReferenceDecl> = outcome.references.iter().filter(|d| d.body_name == body).collect();
    let d = *decls.first().ok_or_else(|| format!("body `{body}` has no `reference` statement"))?;
    meta.file = d.file.clone();
    meta.line = d.line;
    meta.tol = d.tol;
    meta.statements = decls.len();
    for (op, line) in reverse::not_followed(d) {
        meta.notes.push(format!("the reference doesn't follow `{op}` (line {line})"));
    }
    let rs = reverse::place_reference(k, d)?;
    let fail = |e: KernelError| e.to_string();
    meta.bbox = Some(k.bbox(rs).map_err(fail)?);
    let gm = k.mesh_with(rs, GHOST_LINEAR, model::ANGULAR_RAD).map_err(fail)?;
    let areas = k.faces(rs).map_err(fail)?;
    let surfaces = k.surfaces(rs).map_err(fail)?;
    meta.faces = surfaces.iter().zip(areas.iter()).map(|(s, f)| row(s, f.area)).collect();
    p.ghost_pos = gm.positions.iter().flat_map(|v| v.map(|c| c as f32)).collect();
    p.ghost_idx = gm.triangles.iter().flatten().copied().collect();
    p.ghost_face = gm.face_of_tri;
    if heat {
        let shape = outcome.bodies.get(d.body).and_then(|b| b.shape).ok_or("the body has no shape")?;
        let (lo, hi) = k.bbox(shape).map_err(fail)?;
        let diag = ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt();
        let lin = (d.tol / 2.0).clamp(0.01, 0.2);
        let rm = k.mesh_with(rs, lin, model::ANGULAR_RAD).map_err(fail)?;
        let mut bm = k.mesh_with(shape, lin, model::ANGULAR_RAD).map_err(fail)?;
        reverse::refine(&mut bm.positions, &mut bm.triangles, &mut Vec::new(), diag / REFINE_DIVISIONS, REFINE_MAX_TRIS);
        let dev = reverse::vertex_deviation(&rm, &bm.positions)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The payload `app/src/reference-view.test.ts` decodes, as hex: keep
    /// both sides on these bytes.
    const FIXTURE: &str = include_str!("../../src/fixtures/reference-view.hex");

    fn tiny() -> Vec<u8> {
        let meta = ViewMeta {
            ok: true,
            body: "b".into(),
            file: "x.step".into(),
            line: 3,
            tol: 0.05,
            statements: 1,
            bbox: Some(([0.0, 0.0, 0.0], [1.0, 1.0, 0.0])),
            faces: vec![FaceRow { kind: "plane", normal: Some([0.0, 0.0, 1.0]), offset: Some(0.0), area: 0.5, ..Default::default() }],
            notes: vec!["n".into()],
            ..Default::default()
        };
        let parts = Parts {
            ghost_pos: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            ghost_idx: vec![0, 1, 2],
            ghost_face: vec![0],
            body_pos: vec![0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 2.0, 0.0],
            body_idx: vec![0, 1, 2],
            dev: vec![0.25, -0.5, 0.0],
        };
        parts.encode(&meta)
    }

    fn u32_at(b: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
    }

    #[test]
    fn payload_layout() {
        let b = tiny();
        assert_eq!(&b[..4], b"MSR1");
        let json_len = u32_at(&b, 4) as usize;
        let counts: Vec<u32> = (0..5).map(|i| u32_at(&b, 8 + 4 * i)).collect();
        assert_eq!(counts, [3, 3, 3, 3, 3]);
        let json: serde_json::Value = serde_json::from_slice(&b[28..28 + json_len]).unwrap();
        assert_eq!(json["body"], "b");
        assert_eq!(json["message"], serde_json::Value::Null);
        assert_eq!(json["faces"][0]["kind"], "plane");
        assert_eq!(json["faces"][0]["radius"], serde_json::Value::Null);
        assert_eq!(json["bbox"][1][0], 1.0);
        let at = 28 + json_len.div_ceil(4) * 4;
        // ghost 9 f32, indices 3, face ids 1, heat 9 f32, indices 3, deviations 3
        assert_eq!(b.len(), at + 4 * (9 + 3 + 1 + 9 + 3 + 3));
        assert_eq!(f32::from_le_bytes(b[at + 12..at + 16].try_into().unwrap()), 1.0);
        let dev0 = b.len() - 12;
        assert_eq!(f32::from_le_bytes(b[dev0 + 4..dev0 + 8].try_into().unwrap()), -0.5);
    }

    #[test]
    fn payload_matches_the_frontend_fixture() {
        let hex: String = tiny().iter().map(|x| format!("{x:02x}")).collect();
        if std::env::var_os("MAKESHIFT_WRITE_FIXTURE").is_some() {
            let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../src/fixtures/reference-view.hex");
            std::fs::write(path, format!("{hex}\n")).unwrap();
        }
        assert_eq!(FIXTURE.trim(), hex, "rerun with MAKESHIFT_WRITE_FIXTURE=1 and check the TS test");
    }

    #[test]
    fn failure_payload_is_empty_meshes() {
        let b = failed("no file");
        let json_len = u32_at(&b, 4) as usize;
        assert_eq!((0..5).map(|i| u32_at(&b, 8 + 4 * i)).sum::<u32>(), 0);
        assert_eq!(b.len(), 28 + json_len.div_ceil(4) * 4);
        let json: serde_json::Value = serde_json::from_slice(&b[28..28 + json_len]).unwrap();
        assert_eq!(json["ok"], false);
        assert_eq!(json["message"], "no file");
    }

    /// End to end on the engine: our own STEP export of a box (D5), drawn
    /// as the reference of the same box moved after the statement.
    #[test]
    fn view_places_and_carries_the_reference() {
        let dir = std::env::temp_dir().join(format!("makeshift-reference-view-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let step = dir.join("b.step");
        let base = "body b\n  base = box size: (10, 20, 30)\n";
        let mut k = model::new_engine();
        let o = makeshift_eval::evaluate(&mut k, base, &Options::default()).unwrap();
        let shape = o.bodies[0].shape.unwrap();
        std::fs::write(&step, k.write_step(&[("b".into(), shape)]).unwrap()).unwrap();
        let src = format!(
            "{base}  reference \"{}\" tol: 0.05mm\n  move by: (0, 0, 5)\n  scale by: 1\n",
            step.display()
        );
        let b = view(&mut k, &src, "b", true);
        let json_len = u32_at(&b, 4) as usize;
        let meta: serde_json::Value = serde_json::from_slice(&b[28..28 + json_len]).unwrap();
        assert_eq!(meta["ok"], true, "{meta}");
        assert_eq!(meta["faces"].as_array().unwrap().len(), 6);
        assert!(meta["faces"].as_array().unwrap().iter().all(|f| f["kind"] == "plane"));
        assert_eq!(meta["statements"], 1);
        assert_eq!(meta["notes"].as_array().unwrap().len(), 1, "{meta}");
        // carried by the move after the statement
        let z0 = meta["bbox"][0][2].as_f64().unwrap();
        let z1 = meta["bbox"][1][2].as_f64().unwrap();
        assert!((z1 - z0 - 30.0).abs() < 1e-6, "{meta}");
        let counts: Vec<u32> = (0..5).map(|i| u32_at(&b, 8 + 4 * i)).collect();
        assert!(counts[0] > 0 && counts[1] % 3 == 0);
        // the heat body is the same box in the same place: no deviation
        assert_eq!(counts[2], counts[4]);
        assert!(counts[2] > 8, "refined: {counts:?}");
        let dev0 = b.len() - 4 * counts[4] as usize;
        for c in b[dev0..].chunks(4) {
            let d = f32::from_le_bytes(c.try_into().unwrap());
            assert!(d.abs() < 1e-3, "deviation {d}");
        }
        // a body without a statement: a message, no meshes
        let b = view(&mut k, base, "b", false);
        let json_len = u32_at(&b, 4) as usize;
        let meta: serde_json::Value = serde_json::from_slice(&b[28..28 + json_len]).unwrap();
        assert_eq!(meta["ok"], false);
        assert_eq!(b.len(), 28 + json_len.div_ceil(4) * 4);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
