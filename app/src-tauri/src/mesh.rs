//! Render mesh and its binary IPC encoding.
//!
//! The bulk data (positions, normals, indices, per-triangle face ids, edge
//! line segments) goes over IPC as raw little-endian bytes, so the webview
//! can wrap it in typed arrays without parsing. The small, structured part
//! (the face, edge and sketch tables with source spans, bodies, diagnostics,
//! timings) rides along as a JSON trailer.
//!
//! All source offsets in the trailer are **UTF-16 code units** (what
//! CodeMirror uses) into the exact source string that was rendered.
//!
//! Layout, version 2 (all sections 4-byte aligned, little-endian):
//!
//! ```text
//! 0   [u8; 4]  magic "MSH1"
//! 4   u32      version (2)
//! 8   u32      vertex_count  (V)
//! 12  u32      index_count   (I, a multiple of 3)
//! 16  u32      meta_len      (JSON bytes, before padding)
//! 20  u32      edge_segment_count (E)
//! 24  f32[3V]  positions (mm, Z up)
//!     f32[3V]  normals
//!     u32[I]   indices
//!     u32[I/3] face id per triangle (index into `meta.faces`)
//!     f32[6E]  edge segments: x0 y0 z0 x1 y1 z1 per segment (mm, model space)
//!     u32[E]   edge id per segment (index into `meta.edges`)
//!     u8[meta_len] UTF-8 JSON (`Meta`), zero-padded to 4 bytes
//! ```
//!
//! Version 1 had no edge sections and a reserved 0 at offset 20.
//!
//! The stable contract with the frontend is `app/src/mesh.ts`
//! (`decodeMesh`); keep the two in sync.

use serde::Serialize;

pub const MAGIC: &[u8; 4] = b"MSH1";
pub const VERSION: u32 = 2;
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
    /// B-rep edges as line segments: six floats (two end points) each.
    pub edge_points: Vec<f32>,
    /// One entry per segment, indexing `Meta::edges`.
    pub edge_ids: Vec<u32>,
}

/// One pickable B-rep edge (seams included, degenerated edges left out).
/// Edge ids are global across bodies, in body order, like face ids.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct EdgeRow {
    pub id: u32,
    pub body: String,
    /// Global face ids (`Meta::faces`) of the two adjacent faces; equal for
    /// a seam.
    pub faces: [u32; 2],
    /// `line`, `circle` or `other`.
    pub curve: String,
    /// The edge is a seam of one closed face (a cylinder's): it has no
    /// segments.
    pub seam: bool,
    /// The best stable reference to just this edge, e.g. `edge(b.top,
    /// b.front)`, or `None` when nothing better than a pick names it.
    pub reference: Option<String>,
}

/// A body block in the source, for appending statements (spec §13).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct BodyRow {
    pub name: String,
    /// The whole `body` statement, header to last statement.
    pub span: Span,
    /// Where a new last statement of the body is inserted: the start of
    /// the line after the body's last statement, or the end of the file.
    pub append_at: u32,
    /// Indentation of the body's statements, e.g. `"  "`.
    pub indent: String,
    /// Exported (spec §11): shown in the viewport by default.
    pub exported: bool,
}

/// A reference expression in the source and what it resolves to at the
/// end of its body (code → viewport highlighting, design doc §3.5).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct RefSpan {
    pub from: u32,
    pub to: u32,
    /// Global face ids.
    pub faces: Vec<u32>,
    /// Global edge ids.
    pub edges: Vec<u32>,
}

/// The answer of the `select_reference` command.
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct RefResult {
    pub ok: bool,
    pub reference: String,
    /// Global edge ids the reference resolves to (empty for faces).
    pub edges: Vec<u32>,
    /// Global face ids it resolves to (`select_faces` with Whole feature).
    pub faces: Vec<u32>,
    /// `generator`, `selector` or `pick` (spec §8).
    pub stability: String,
    /// Bindings to insert first, in source order, when the reference
    /// names an unbound feature or sketch entity (spec §13 lazy naming).
    pub bindings: Vec<BindingInsert>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct BindingInsert {
    /// UTF-16 offset: the start of the feature's statement.
    pub at: u32,
    /// E.g. `"cut1 = "`.
    pub text: String,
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
    /// Planar faces: the frame a `sketch on:` this face gets (spec §6.2),
    /// computed by the evaluator's own frame function.
    pub plane: Option<PlaneFrame>,
    /// Planar faces: the most stable reference naming this face that is
    /// valid in a `sketch on:` appended at the end of its body (spec §8.1),
    /// or `None` when only a pick would name it.
    pub sketch_on: Option<FaceRef>,
    /// No literal drives the face (`edit` is `None`) but it is planar and
    /// named: a drag appends `push <reference> by: <d>` at the end of its
    /// body (spec §13), with the bindings first if any are needed.
    pub push: Option<FaceRef>,
}

/// A sketch frame in world coordinates (mm): `origin`, in-plane axes `u`
/// and `v`, normal `n` (spec §6.2).
#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct PlaneFrame {
    pub origin: [f64; 3],
    pub u: [f64; 3],
    pub v: [f64; 3],
    pub n: [f64; 3],
}

/// A face reference to write, e.g. `b.top`, or `cut1.end` together with the
/// bindings (`cut1 = `, `rect1 = `) that have to be inserted first, in
/// source order (spec §13 lazy naming).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FaceRef {
    pub reference: String,
    pub bindings: Vec<BindingInsert>,
}

/// One evaluated sketch block (spec §6, §13).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SketchRow {
    /// `None` for an anonymous `sketch on: …`.
    pub name: Option<String>,
    /// The enclosing body, `None` at top level.
    pub body: Option<String>,
    /// The whole sketch block, header to last statement.
    pub span: Span,
    /// Where a new last statement of the sketch is inserted: the start of
    /// the line after its last statement, or the end of the file.
    pub append_at: u32,
    /// Indentation of the sketch's statements, e.g. `"    "`.
    pub indent: String,
    /// The sketch's frame (world).
    pub frame: PlaneFrame,
    /// The profile's material regions (spec §6.4) in frame (u, v)
    /// coordinates, mm. Empty when there is no closed profile.
    pub regions: Vec<Region2>,
    /// The block was evaluated more than once (a loop, or a macro called
    /// several times): the GUI must not edit it. Frame and regions are
    /// those of the first evaluation.
    pub repeated: bool,
    /// The profile's rectangles and circles (frame coordinates), for
    /// centring on them (design doc §5.3).
    pub shapes: Vec<SketchShape>,
    /// What dragging the whole sketch rewrites (design doc §5.4); empty
    /// when it can't be moved, and `move_note` says why.
    pub moves: Vec<PointEdit>,
    pub move_note: Option<String>,
    /// The angles that turning the whole sketch rewrites besides `moves`
    /// (design doc §5.4); `turn_note` says why it can't be turned.
    pub turns: Vec<XformEdit>,
    pub turn_note: Option<String>,
    /// The lengths that scaling it rewrites; `scale_note` says why it
    /// can't be scaled.
    pub scales: Vec<XformEdit>,
    pub scale_note: Option<String>,
    /// Every entity, for drawing, picking and editing lines and points
    /// (design doc §5.4–§5.6).
    pub entities: Vec<EntityRow>,
    /// The block's `constrain` statements, with the locks among them.
    pub constraints: Vec<ConstraintRow>,
    /// Remaining degrees of freedom of a constrained sketch (spec §6.5);
    /// `None` without constraints.
    pub dof: Option<u32>,
    /// A constrained sketch's `~` hint components, each with its literal
    /// and solved value (spec §13 "Drag a sketch point").
    pub hints: Vec<HintRow>,
}

/// One sketch entity, in frame (u, v) coordinates (mm).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct EntityRow {
    pub kind: String,
    pub name: Option<String>,
    pub construction: bool,
    /// Line, arc, slot: `[start, end]`; rect: its corners; circle: its
    /// centre; point: the point; otherwise empty.
    pub ends: Vec<[f64; 2]>,
    /// The outline (curves sampled); `closed` joins the last point to the first.
    pub path: Vec<[f64; 2]>,
    pub closed: bool,
    /// Its point labels (`from:`, `to:`, `at:`, `through:`).
    pub points: Vec<PointRow>,
    /// A rectangle's rotation (design doc §5.5): `None` for other kinds.
    pub rot: Option<RotRow>,
    /// Why a rectangle can't be rotated from the viewport.
    pub rot_note: Option<String>,
    /// A `text`'s glyph contours (closed; its `path` is empty).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub glyphs: Vec<Vec<[f64; 2]>>,
    /// A `text`'s values and how they are written (design doc §5.8).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<TextRow>,
}

/// A `text` entity: what it shows, and the literals editing it rewrites.
/// A `*_note` says why its value can't be changed from the viewport.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TextRow {
    pub string: String,
    pub font: String,
    /// Cap height (mm).
    pub size: f64,
    /// The anchor, `at:`.
    pub at: [f64; 2],
    /// Ink box: lower left, upper right.
    pub bounds: [[f64; 2]; 2],
    /// The string literal, quotes included.
    pub string_span: Option<Span>,
    pub string_note: Option<String>,
    /// The `font:` literal, quotes included; `None` with no note: not written.
    pub font_span: Option<Span>,
    pub font_note: Option<String>,
    pub size_lit: Option<NumSpan>,
    pub size_note: Option<String>,
    /// `at:`'s two literals; `None` with no note: not written (the origin).
    pub at_lit: Option<[NumSpan; 2]>,
    pub at_note: Option<String>,
    /// Where a label that is not written goes.
    pub insert_at: u32,
}

/// One point label: the value expression's span (`l1.end`, `~(30, 0)`)
/// and, when it is `(x, y)` or `~(x, y)` of plain literals, those.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PointRow {
    pub label: String,
    pub span: Span,
    pub x: Option<NumSpan>,
    pub y: Option<NumSpan>,
    pub hint: bool,
}

/// A rectangle's `angle:` literal (degrees) or, when `angle` is `None`,
/// where ` angle: …` is inserted; and its pivot (the `at:` point).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct RotRow {
    /// `value_mm` and `unit_mm` hold degrees and degrees per unit here.
    pub angle: Option<NumSpan>,
    pub insert_at: u32,
    pub pivot: [f64; 2],
    pub deg: f64,
}

/// A `constrain` statement; `lock` when it has one of the lock forms.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ConstraintRow {
    pub span: Span,
    pub lock: Option<LockRow>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LockRow {
    /// `length`, `horizontal`, `vertical`, `angle`, `perpendicular`, `corner`.
    pub kind: String,
    pub lines: Vec<String>,
    /// The literal value (mm, or degrees with `unit_mm` = degrees per unit).
    pub value: Option<NumSpan>,
    /// The value is an expression: read-only, not removable from the viewport.
    pub driven: bool,
}

/// A hint component: its literal (when plain), the written and solved values.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct HintRow {
    pub lit: Option<NumSpan>,
    pub hint: f64,
    pub value: f64,
    /// The constraints leave it free to move.
    pub free: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SketchShape {
    /// Corners counter-clockwise from the rectangle's own bottom left.
    /// `size`: the `size: (w, h)` literals typing its size rewrites (design
    /// doc §6.1); empty when it can't, and `size_note` says why.
    Rect { center: [f64; 2], corners: [[f64; 2]; 4], size: Vec<NumSpan>, size_note: Option<String> },
    /// `size`: the `d:` literal, or the `r:` one when `radius` is set.
    /// A `teardrop` is sent as its circle, with `tip` its point's direction
    /// (radians from +u; absent for a plain circle).
    Circle {
        center: [f64; 2],
        r: f64,
        size: Vec<NumSpan>,
        radius: bool,
        size_note: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        tip: Option<f64>,
    },
}

/// A point literal `(x, y)` that a sketch move shifts, or, with `insert`,
/// the place where a missing `at: (x, y)` goes (both spans empty there).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PointEdit {
    pub x: NumSpan,
    pub y: NumSpan,
    pub insert: bool,
}

/// An angle (degrees, `unit_mm` = degrees per unit) or a length literal
/// that turning or scaling a whole sketch rewrites; with `insert`, the
/// label to insert at the empty span, `value_mm` being its current value.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct XformEdit {
    pub lit: NumSpan,
    pub insert: Option<String>,
}

/// A numeric literal: span of the digits and sign (not the unit), value in
/// mm, mm per unit.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct NumSpan {
    pub from: u32,
    pub to: u32,
    pub value_mm: f64,
    pub unit_mm: f64,
}

impl NumSpan {
    pub fn span(&self) -> Span {
        Span { from: self.from, to: self.to }
    }
}

/// A material region as polygons: `outer` counter-clockwise, `holes`
/// clockwise, curves sampled (0.1 mm deflection / 10°), no repeated
/// closing point.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Region2 {
    pub outer: Vec<[f64; 2]>,
    pub holes: Vec<Vec<[f64; 2]>>,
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
    /// The face's value is a bare `param` name: `from`/`to` is then that
    /// param's default literal, and the edit is global (spec §13).
    pub param: Option<String>,
    /// How often the param name is used in the source ("used N×"); 0 when
    /// `param` is `None`.
    pub uses: u32,
    /// The value may cross zero (a coordinate, a `push`'s `by:`).
    pub signed: bool,
    /// A `push` statement: dragging it to zero removes these lines.
    pub remove: Option<Span>,
    /// A side swept from a circle: `scale` is for a boss; the GUI flips it
    /// where the face looks towards the axis (a hole).
    pub radial: Option<Radial>,
}

/// A circle's centre and the sketch normal, in world space.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Radial {
    pub center: [f64; 3],
    pub axis: [f64; 3],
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
    /// A newer render request (or an edit) superseded this one, so it was
    /// skipped or cancelled partway. The frontend drops it.
    pub stale: bool,
    pub faces: Vec<FaceInfo>,
    pub edges: Vec<EdgeRow>,
    pub bodies: Vec<BodyRow>,
    pub refs: Vec<RefSpan>,
    /// Every evaluated sketch block, once each.
    pub sketches: Vec<SketchRow>,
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
        assert_eq!(self.edge_points.len(), 6 * self.edge_ids.len(), "six floats per edge segment");
        let len = HEADER_LEN
            + 4 * (self.positions.len()
                + self.normals.len()
                + self.indices.len()
                + self.face_ids.len()
                + self.edge_points.len()
                + self.edge_ids.len())
            + meta_json.len()
            + pad;
        let mut out = Vec::with_capacity(len);
        out.extend_from_slice(MAGIC);
        for v in [
            VERSION,
            self.vertex_count() as u32,
            self.indices.len() as u32,
            meta_json.len() as u32,
            self.edge_ids.len() as u32,
        ] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        extend_f32(&mut out, &self.positions);
        extend_f32(&mut out, &self.normals);
        extend_u32(&mut out, &self.indices);
        extend_u32(&mut out, &self.face_ids);
        extend_f32(&mut out, &self.edge_points);
        extend_u32(&mut out, &self.edge_ids);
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
    pub edge_points: Vec<f32>,
    pub edge_ids: Vec<u32>,
    pub meta: Meta,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u32_at(b: &[u8], off: usize) -> u32 {
        u32::from_le_bytes(b[off..off + 4].try_into().unwrap())
    }
    fn f32_at(b: &[u8], off: usize) -> f32 {
        f32::from_le_bytes(b[off..off + 4].try_into().unwrap())
    }

    #[test]
    fn encode_layout() {
        let mut m = Mesh::default();
        m.push_flat_triangle([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], [0.0, 0.0, 1.0], 0);
        let meta = Meta { source_kind: "t".into(), ok: true, ..Default::default() };
        let bytes = m.encode(&meta);
        assert_eq!(&bytes[0..4], MAGIC);
        assert_eq!(u32_at(&bytes, 4), 2);
        assert_eq!(u32_at(&bytes, 8), 3);
        assert_eq!(u32_at(&bytes, 12), 3);
        assert_eq!(u32_at(&bytes, 20), 0, "no edge segments");
        let meta_len = u32_at(&bytes, 16) as usize;
        assert_eq!(bytes.len() % 4, 0);
        let start = HEADER_LEN + 4 * (9 + 9 + 3 + 1);
        let json: serde_json::Value = serde_json::from_slice(&bytes[start..start + meta_len]).unwrap();
        assert_eq!(json["source_kind"], "t");
        // x of the second vertex
        assert_eq!(f32_at(&bytes, HEADER_LEN + 12), 1.0);
    }

    /// Version 2: edge segments and their ids sit between the face ids and
    /// the JSON trailer; the header counts the segments.
    #[test]
    fn encode_layout_v2_round_trip() {
        let mut m = Mesh::default();
        m.push_flat_triangle([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], [0.0, 0.0, 1.0], 0);
        m.push_flat_triangle([[1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]], [0.0, 0.0, 1.0], 0);
        m.edge_points = vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.5];
        m.edge_ids = vec![0, 7];
        let meta = Meta {
            source_kind: "t".into(),
            ok: true,
            edges: vec![EdgeRow {
                id: 0,
                body: "b".into(),
                faces: [0, 1],
                curve: "line".into(),
                seam: false,
                reference: Some("edge(b.top, b.front)".into()),
            }],
            bodies: vec![BodyRow {
                name: "b".into(),
                span: Span { from: 0, to: 9 },
                append_at: 10,
                indent: "  ".into(),
                exported: true,
            }],
            refs: vec![RefSpan { from: 1, to: 2, faces: vec![3], edges: vec![] }],
            ..Default::default()
        };
        let bytes = m.encode(&meta);
        let (v, i, meta_len, e) = (
            u32_at(&bytes, 8) as usize,
            u32_at(&bytes, 12) as usize,
            u32_at(&bytes, 16) as usize,
            u32_at(&bytes, 20) as usize,
        );
        assert_eq!((v, i, e), (6, 6, 2));
        let mut off = HEADER_LEN;
        let positions: Vec<f32> = (0..3 * v).map(|k| f32_at(&bytes, off + 4 * k)).collect();
        assert_eq!(positions, m.positions);
        off += 4 * 3 * v;
        let normals: Vec<f32> = (0..3 * v).map(|k| f32_at(&bytes, off + 4 * k)).collect();
        assert_eq!(normals, m.normals);
        off += 4 * 3 * v;
        let indices: Vec<u32> = (0..i).map(|k| u32_at(&bytes, off + 4 * k)).collect();
        assert_eq!(indices, m.indices);
        off += 4 * i;
        let face_ids: Vec<u32> = (0..i / 3).map(|k| u32_at(&bytes, off + 4 * k)).collect();
        assert_eq!(face_ids, m.face_ids);
        off += 4 * (i / 3);
        let segs: Vec<f32> = (0..6 * e).map(|k| f32_at(&bytes, off + 4 * k)).collect();
        assert_eq!(segs, m.edge_points);
        off += 4 * 6 * e;
        let ids: Vec<u32> = (0..e).map(|k| u32_at(&bytes, off + 4 * k)).collect();
        assert_eq!(ids, m.edge_ids);
        off += 4 * e;
        let json: serde_json::Value = serde_json::from_slice(&bytes[off..off + meta_len]).unwrap();
        assert_eq!(bytes.len(), off + meta_len.div_ceil(4) * 4);
        assert!(bytes[off + meta_len..].iter().all(|&b| b == 0));
        let row = &json["edges"][0];
        assert_eq!(row["id"], 0);
        assert_eq!(row["body"], "b");
        assert_eq!(row["faces"], serde_json::json!([0, 1]));
        assert_eq!(row["curve"], "line");
        assert_eq!(row["seam"], false);
        assert_eq!(row["reference"], "edge(b.top, b.front)");
        let body = &json["bodies"][0];
        assert_eq!(body["span"], serde_json::json!({"from": 0, "to": 9}));
        assert_eq!(body["append_at"], 10);
        assert_eq!(body["indent"], "  ");
        assert_eq!(json["refs"][0], serde_json::json!({"from": 1, "to": 2, "faces": [3], "edges": []}));
    }
}
