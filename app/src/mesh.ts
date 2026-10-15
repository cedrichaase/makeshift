// Decoder for the binary mesh payload produced by `src-tauri/src/mesh.rs`.
// The typed arrays are zero-copy views into the IPC ArrayBuffer.

/** A number that moves with a face edit (e.g. a box's `at:`). */
export interface LinkedEdit {
  /** UTF-16 span of the literal; `from === to` with `insert` set means "insert here". */
  from: number;
  to: number;
  value_mm: number;
  unit_mm: number;
  /** Change of the value per mm of face travel. */
  scale: number;
  insert: { prefix: string; suffix: string } | null;
}

export interface FaceEdit {
  /** UTF-16 span of the numeric literal (sign included, no unit) in the rendered source. */
  from: number;
  to: number;
  value_mm: number;
  unit_mm: number;
  /** Change of the value per mm of face travel (negative when it shrinks). */
  scale: number;
  /** Other numbers rewritten in the same edit. */
  linked: LinkedEdit[];
  /** The value is a `param`'s default: dragging changes it everywhere it is used. */
  param?: string | null;
  /** How often that param is referenced. */
  uses?: number;
  /** The value may cross zero (a coordinate, a `push`'s `by:`). */
  signed?: boolean;
  /** A `push` statement (UTF-16 span): dragging it to 0 removes its line. */
  remove?: Span | null;
  /** A side swept from a circle: `scale` is for a boss; flipped where the face looks at the axis. */
  radial?: { center: [number, number, number]; axis: [number, number, number] } | null;
}

export interface Span {
  from: number;
  to: number;
}

/** A sketch plane in world space (spec §6.2): `origin + a·u + b·v`, normal `n`. */
export interface PlaneFrame {
  origin: [number, number, number];
  u: [number, number, number];
  v: [number, number, number];
  n: [number, number, number];
}

/** A reference naming one face, plus the lazy bindings it needs, in source order (spec §13). */
export interface FaceRef {
  reference: string;
  bindings: { at: number; text: string }[];
}

/** A material region of a sketch profile, in the sketch's (u, v) coordinates (mm). */
export interface Region2 {
  outer: [number, number][];
  holes: [number, number][][];
}

/** An evaluated sketch block (spec §6). */
export interface SketchRow {
  /** Null for an anonymous `sketch on: …`. */
  name: string | null;
  /** The enclosing body; null at top level. */
  body: string | null;
  span: Span;
  /** UTF-16 start of the line after the block's last statement. */
  append_at: number;
  indent: string;
  frame: PlaneFrame;
  regions: Region2[];
  /** Evaluated more than once (loop, macro): not editable from the viewport. */
  repeated: boolean;
  /** The profile's rectangles and circles, for centring on them. Absent in older payloads. */
  shapes?: SketchShape[];
  /** What dragging the whole sketch rewrites; empty when it can't move, and `move_note` says why. */
  moves?: PointEdit[];
  move_note?: string | null;
  /** What turning the whole sketch rewrites besides `moves` (angles); `turn_note` says why it can't. */
  turns?: XformEdit[];
  turn_note?: string | null;
  /** What scaling the whole sketch rewrites besides `moves` (lengths); `scale_note` says why it can't. */
  scales?: XformEdit[];
  scale_note?: string | null;
  /** Every entity (lines, arcs, …), for drawing, picking and editing them. Absent in older payloads. */
  entities?: EntityRow[];
  /** The block's `constrain` statements, with the locks among them. */
  constraints?: ConstraintRow[];
  /** Remaining degrees of freedom of a constrained sketch; null without constraints. */
  dof?: number | null;
  /** A constrained sketch's `~` hint components with their solved values. */
  hints?: HintRow[];
}

/** One sketch entity in frame (u, v) coordinates. */
export interface EntityRow {
  kind: string;
  name: string | null;
  construction: boolean;
  /** Line, arc, slot: [start, end]; rect: corners; circle: centre; point: the point. */
  ends: [number, number][];
  path: [number, number][];
  closed: boolean;
  points: PointRow[];
  rot: RotRow | null;
  rot_note: string | null;
  /** A `text`'s glyph contours, closed (its `path` is empty). */
  glyphs?: [number, number][][];
  /** A `text`'s values and how they are written (design doc §5.8). */
  text?: TextRow;
}

/**
 * A `text` entity: what it shows, and the literals editing it rewrites. A
 * `*_note` says why a value can't be changed from the viewport; a span
 * that is null without a note is a label not written yet.
 */
export interface TextRow {
  string: string;
  font: string;
  /** Cap height (mm). */
  size: number;
  /** The anchor, `at:`. */
  at: [number, number];
  /** Ink box: lower left, upper right. */
  bounds: [[number, number], [number, number]];
  /** The string literal, quotes included. */
  string_span: Span | null;
  string_note: string | null;
  /** The `font:` literal, quotes included. */
  font_span: Span | null;
  font_note: string | null;
  size_lit: NumSpan | null;
  size_note: string | null;
  at_lit: [NumSpan, NumSpan] | null;
  at_note: string | null;
  /** Where a label that is not written goes. */
  insert_at: number;
}

/** A point label: its value expression's span, and its literals when it is `(x, y)` / `~(x, y)`. */
export interface PointRow {
  label: string;
  span: Span;
  x: NumSpan | null;
  y: NumSpan | null;
  hint: boolean;
}

/** A rectangle's `angle:` (value_mm / unit_mm in degrees) or where to insert one; pivot = `at:`. */
export interface RotRow {
  angle: NumSpan | null;
  insert_at: number;
  pivot: [number, number];
  deg: number;
}

export interface ConstraintRow {
  span: Span;
  lock: LockRow | null;
}

export interface LockRow {
  kind: "length" | "horizontal" | "vertical" | "angle" | "perpendicular" | "corner";
  lines: string[];
  /** mm for a length; degrees (unit_mm = degrees per unit) for an angle or corner. */
  value: NumSpan | null;
  driven: boolean;
}

export interface HintRow {
  lit: NumSpan | null;
  hint: number;
  value: number;
  free: boolean;
}

/**
 * `size`: the literals typing the shape's size rewrites (design doc §6.1), a
 * rectangle's `size: (w, h)` or a circle's `d:` (`r:` when `radius`); empty
 * when it can't, and `size_note` says why. Absent in older payloads.
 */
export type SketchShape =
  | {
      kind: "rect";
      center: [number, number];
      corners: [[number, number], [number, number], [number, number], [number, number]];
      size?: NumSpan[];
      size_note?: string | null;
    }
  /** A circle, or a `teardrop` as its circle with `tip` its point's direction (radians from +u). */
  | { kind: "circle"; center: [number, number]; r: number; size?: NumSpan[]; radius?: boolean; size_note?: string | null; tip?: number };

/** A numeric literal: span of the digits and sign (not the unit), value in mm, mm per unit. */
export interface NumSpan {
  from: number;
  to: number;
  value_mm: number;
  unit_mm: number;
}

/** A point literal `(x, y)` a sketch move shifts; `insert`: write `at: (x, y)` at `x.from`. */
export interface PointEdit {
  x: NumSpan;
  y: NumSpan;
  insert: boolean;
}

/**
 * An angle (degrees; `unit_mm` = degrees per unit) or a length a turn or
 * scale of a whole sketch rewrites; `insert`: write `<insert>: …` at
 * `lit.from`, `lit.value_mm` being its current value.
 */
export interface XformEdit {
  lit: NumSpan;
  insert: string | null;
}

export interface FaceInfo {
  id: number;
  normal: [number, number, number];
  /** Generator reference, e.g. `plate.end` (spec §8). */
  name: string;
  body: string;
  /** The statement of the feature that generated the face. */
  feature: Span | null;
  edit: FaceEdit | null;
  /** Why the face is not draggable. */
  note: string | null;
  /** Planar faces: the frame `sketch on:` this face would use. */
  plane?: PlaneFrame | null;
  /** Planar faces: how to name it in `sketch on:`. */
  sketch_on?: FaceRef | null;
  /** No literal drives the face, but it is planar and named: a drag appends `push <reference> by: <d>` (spec §13). */
  push?: FaceRef | null;
}

export interface Diag {
  severity: "error" | "warning";
  /** UTF-16 span in the rendered source. */
  from: number;
  to: number;
  message: string;
  label: string | null;
  help: string | null;
}

/** One B-rep edge (spec §8: edges are named through their two faces). */
export interface EdgeRow {
  id: number;
  body: string;
  /** Global ids (`meta.faces`) of the two adjacent faces; equal for a seam. */
  faces: [number, number];
  curve: "line" | "circle" | "other";
  seam: boolean;
  /** Best stable reference for this edge alone, e.g. `edge(b.top, b.front)`. */
  reference: string | null;
}

/** Where the GUI inserts statements into a body (spec §13). */
export interface BodyRow {
  name: string;
  /** The whole `body` block (UTF-16). */
  span: Span;
  /** UTF-16 offset of the start of the line after the body's last statement. */
  append_at: number;
  /** Indentation of the body's statements, e.g. `"  "`. */
  indent: string;
  /** Exported (spec §11), so shown by default. Absent in older payloads (= true). */
  exported?: boolean;
}

/** A reference expression in the source and what it resolved to at the end of its body (spec §8). */
export interface RefSpan {
  /** UTF-16 span in the rendered source. */
  from: number;
  to: number;
  faces: number[];
  edges: number[];
}

export interface MeshMeta {
  source_kind: string;
  /** False: evaluation failed and the mesh is empty; keep showing the last good one. */
  ok: boolean;
  /** Skipped because a newer request was waiting; drop it. */
  stale: boolean;
  faces: FaceInfo[];
  /** Absent in payloads from before edges were sent. */
  edges?: EdgeRow[];
  bodies?: BodyRow[];
  refs?: RefSpan[];
  sketches?: SketchRow[];
  diagnostics: Diag[];
  eval_us: number;
  render_us: number;
}

export interface MeshData {
  positions: Float32Array;
  normals: Float32Array;
  indices: Uint32Array;
  /** Face id per triangle. */
  faceIds: Uint32Array;
  /** Edge segments, 6 floats each: (x0, y0, z0, x1, y1, z1). */
  edgePoints: Float32Array;
  /** Edge id (`meta.edges`) per segment. */
  edgeIds: Uint32Array;
  meta: MeshMeta;
  byteLength: number;
}

const MAGIC = 0x3148534d; // "MSH1" little-endian
const HEADER = 24;

export function decodeMesh(buf: ArrayBuffer): MeshData {
  const dv = new DataView(buf);
  if (buf.byteLength < HEADER || dv.getUint32(0, true) !== MAGIC) {
    throw new Error("not a makeshift mesh payload");
  }
  const version = dv.getUint32(4, true);
  if (version !== 1 && version !== 2) throw new Error(`unsupported mesh payload version ${version}`);
  const v = dv.getUint32(8, true);
  const i = dv.getUint32(12, true);
  const metaLen = dv.getUint32(16, true);
  // v2: edge segment count in the formerly reserved word.
  const e = version === 2 ? dv.getUint32(20, true) : 0;
  let off = HEADER;
  const positions = new Float32Array(buf, off, v * 3);
  off += v * 12;
  const normals = new Float32Array(buf, off, v * 3);
  off += v * 12;
  const indices = new Uint32Array(buf, off, i);
  off += i * 4;
  const faceIds = new Uint32Array(buf, off, i / 3);
  off += (i / 3) * 4;
  const edgePoints = new Float32Array(buf, off, e * 6);
  off += e * 24;
  const edgeIds = new Uint32Array(buf, off, e);
  off += e * 4;
  const meta = JSON.parse(new TextDecoder().decode(new Uint8Array(buf, off, metaLen))) as MeshMeta;
  return { positions, normals, indices, faceIds, edgePoints, edgeIds, meta, byteLength: buf.byteLength };
}

/** Test helper / browser fallback: encode a mesh the way the Rust side does. */
export function encodeMesh(
  m: Omit<MeshData, "byteLength" | "edgePoints" | "edgeIds"> & { edgePoints?: Float32Array; edgeIds?: Uint32Array },
): ArrayBuffer {
  const edgePoints = m.edgePoints ?? new Float32Array();
  const edgeIds = m.edgeIds ?? new Uint32Array();
  const metaBytes = new TextEncoder().encode(JSON.stringify(m.meta));
  const pad = (4 - (metaBytes.length % 4)) % 4;
  const len =
    HEADER +
    4 * (m.positions.length + m.normals.length + m.indices.length + m.faceIds.length + edgePoints.length + edgeIds.length) +
    metaBytes.length +
    pad;
  const buf = new ArrayBuffer(len);
  const dv = new DataView(buf);
  dv.setUint32(0, MAGIC, true);
  dv.setUint32(4, 2, true);
  dv.setUint32(8, m.positions.length / 3, true);
  dv.setUint32(12, m.indices.length, true);
  dv.setUint32(16, metaBytes.length, true);
  dv.setUint32(20, edgeIds.length, true);
  let off = HEADER;
  for (const arr of [m.positions, m.normals, m.indices, m.faceIds, edgePoints, edgeIds]) {
    new Uint8Array(buf, off, arr.byteLength).set(new Uint8Array(arr.buffer, arr.byteOffset, arr.byteLength));
    off += arr.byteLength;
  }
  new Uint8Array(buf, off, metaBytes.length).set(metaBytes);
  return buf;
}
