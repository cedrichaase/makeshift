//! Render mesh and its binary IPC encoding.
//!
//! The bulk data (positions, normals, indices, per-triangle face ids) goes
//! over IPC as raw little-endian bytes, so the webview can wrap it in typed
//! arrays without parsing. The small, structured part (the face table with
//! source spans, diagnostics, timings) rides along as a JSON trailer.
//!
//! All source offsets in the trailer are **UTF-16 code units** (what
//! CodeMirror uses) into the exact source string that was rendered.
//!
//! Layout (all sections 4-byte aligned, little-endian):
//!
//! ```text
//! 0   [u8; 4]  magic "MSH1"
//! 4   u32      version (1)
//! 8   u32      vertex_count  (V)
//! 12  u32      index_count   (I, a multiple of 3)
//! 16  u32      meta_len      (JSON bytes, before padding)
//! 20  u32      reserved (0)
//! 24  f32[3V]  positions (mm, Z up)
//!     f32[3V]  normals
//!     u32[I]   indices
//!     u32[I/3] face id per triangle
//!     u8[meta_len] UTF-8 JSON (`Meta`), zero-padded to 4 bytes
//! ```
//!
//! The stable contract with the frontend is `app/src/mesh.ts`
//! (`decodeMesh`); keep the two in sync.

use serde::Serialize;

pub const MAGIC: &[u8; 4] = b"MSH1";
pub const VERSION: u32 = 1;
pub const HEADER_LEN: usize = 24;

/// A triangle mesh with B-rep-ish face ids, as the viewport needs it.
#[derive(Debug, Clone, Default)]
pub struct Mesh {
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
    pub indices: Vec<u32>,
    /// One entry per triangle, indexing `faces`.
    pub face_ids: Vec<u32>,
    pub faces: Vec<FaceInfo>,
}

/// One pickable B-rep face, from the kernel's history (spec §8): the
/// feature and generator name that made it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FaceInfo {
    pub id: u32,
    /// Outward normal (unit), used for push/pull.
    pub normal: [f32; 3],
    /// The generator reference, e.g. `plate.end`, `b.top` (spec §8), or
    /// `face<i>` if no feature named it.
    pub name: String,
    /// The body the face belongs to.
    pub body: String,
    /// Span of the statement of the feature that generated the face.
    pub feature: Option<Span>,
    /// What a push/pull of this face rewrites, if anything (spec §13).
    pub edit: Option<FaceEdit>,
    /// Why the face is not draggable, when it is not.
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct Span {
    pub from: u32,
    pub to: u32,
}

/// A push/pull target in the source: the literal that drives the face.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FaceEdit {
    /// Span of the numeric literal (sign included, unit suffix excluded).
    pub from: u32,
    pub to: u32,
    /// The literal's value converted to mm.
    pub value_mm: f64,
    /// mm per unit of the literal (`mm` → 1, `cm` → 10, `in` → 25.4).
    pub unit_mm: f64,
    /// How much the value changes per mm of face travel (1 for a cap, 2 for
    /// a symmetric dimension, negative when the value shrinks).
    pub scale: f64,
    /// Other numbers that change with it in the same edit, e.g. a box's
    /// `at:` so the opposite face stays put.
    pub linked: Vec<LinkedEdit>,
}

/// A number that moves with a [`FaceEdit`]: new value = `value_mm +
/// travel * scale`, with `travel` the face travel the main literal implies.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LinkedEdit {
    /// The literal's span; `from == to` with `insert` set means "insert
    /// `prefix value suffix` here" (the label is not written yet).
    pub from: u32,
    pub to: u32,
    pub value_mm: f64,
    pub unit_mm: f64,
    pub scale: f64,
    pub insert: Option<Insert>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Insert {
    pub prefix: String,
    pub suffix: String,
}

/// A diagnostic located in the rendered source (spec §14).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct DiagInfo {
    /// `error` or `warning`.
    pub severity: String,
    pub from: u32,
    pub to: u32,
    pub message: String,
    pub label: Option<String>,
    pub help: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Meta {
    /// What produced the mesh: `eval`, or `bench` for the synthetic
    /// benchmark meshes.
    pub source_kind: String,
    /// The evaluation succeeded. When false the mesh is empty and the
    /// viewport keeps the last good one (spec §13).
    pub ok: bool,
    /// A newer render request arrived before this one started, so it was
    /// skipped. The frontend drops it.
    pub stale: bool,
    pub faces: Vec<FaceInfo>,
    pub diagnostics: Vec<DiagInfo>,
    /// Time spent evaluating (parse, features, kernel ops), microseconds.
    pub eval_us: u64,
    /// Total time for the request (evaluation, meshing, face table),
    /// microseconds.
    pub render_us: u64,
}

impl Mesh {
    pub fn vertex_count(&self) -> usize {
        self.positions.len() / 3
    }
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// Append a flat (unshared-vertex) triangle with the given face id.
    pub fn push_flat_triangle(&mut self, v: [[f32; 3]; 3], n: [f32; 3], face: u32) {
        let base = self.vertex_count() as u32;
        for p in v {
            self.positions.extend_from_slice(&p);
            self.normals.extend_from_slice(&n);
        }
        self.indices.extend_from_slice(&[base, base + 1, base + 2]);
        self.face_ids.push(face);
    }

    /// Encode as the binary payload described in the module docs.
    pub fn encode(&self, meta: &Meta) -> Vec<u8> {
        let meta_json = serde_json::to_vec(meta).expect("meta serializes");
        let pad = (4 - meta_json.len() % 4) % 4;
        let len = HEADER_LEN
            + 4 * (self.positions.len() + self.normals.len() + self.indices.len() + self.face_ids.len())
            + meta_json.len()
            + pad;
        let mut out = Vec::with_capacity(len);
        out.extend_from_slice(MAGIC);
        for v in [
            VERSION,
            self.vertex_count() as u32,
            self.indices.len() as u32,
            meta_json.len() as u32,
            0,
        ] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        extend_f32(&mut out, &self.positions);
        extend_f32(&mut out, &self.normals);
        extend_u32(&mut out, &self.indices);
        extend_u32(&mut out, &self.face_ids);
        out.extend_from_slice(&meta_json);
        out.resize(len, 0);
        out
    }
}

fn extend_f32(out: &mut Vec<u8>, xs: &[f32]) {
    // On little-endian targets (all of ours) this is a straight memcpy.
    for x in xs {
        out.extend_from_slice(&x.to_le_bytes());
    }
}

fn extend_u32(out: &mut Vec<u8>, xs: &[u32]) {
    for x in xs {
        out.extend_from_slice(&x.to_le_bytes());
    }
}

/// The same mesh as plain JSON number arrays. Only used to benchmark against
/// the binary payload.
#[derive(Serialize)]
pub struct MeshJson {
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
    pub indices: Vec<u32>,
    pub face_ids: Vec<u32>,
    pub meta: Meta,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_layout() {
        let mut m = Mesh::default();
        m.push_flat_triangle([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], [0.0, 0.0, 1.0], 0);
        let meta = Meta { source_kind: "t".into(), ok: true, ..Default::default() };
        let bytes = m.encode(&meta);
        assert_eq!(&bytes[0..4], MAGIC);
        assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 3);
        assert_eq!(u32::from_le_bytes(bytes[12..16].try_into().unwrap()), 3);
        let meta_len = u32::from_le_bytes(bytes[16..20].try_into().unwrap()) as usize;
        assert_eq!(bytes.len() % 4, 0);
        let start = HEADER_LEN + 4 * (9 + 9 + 3 + 1);
        let json: serde_json::Value = serde_json::from_slice(&bytes[start..start + meta_len]).unwrap();
        assert_eq!(json["source_kind"], "t");
        // x of the second vertex
        let off = HEADER_LEN + 12;
        assert_eq!(f32::from_le_bytes(bytes[off..off + 4].try_into().unwrap()), 1.0);
    }
}
