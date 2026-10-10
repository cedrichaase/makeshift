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
}

export interface Span {
  from: number;
  to: number;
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

export interface MeshMeta {
  source_kind: string;
  /** False: evaluation failed and the mesh is empty; keep showing the last good one. */
  ok: boolean;
  /** Skipped because a newer request was waiting; drop it. */
  stale: boolean;
  faces: FaceInfo[];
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
  if (version !== 1) throw new Error(`unsupported mesh payload version ${version}`);
  const v = dv.getUint32(8, true);
  const i = dv.getUint32(12, true);
  const metaLen = dv.getUint32(16, true);
  let off = HEADER;
  const positions = new Float32Array(buf, off, v * 3);
  off += v * 12;
  const normals = new Float32Array(buf, off, v * 3);
  off += v * 12;
  const indices = new Uint32Array(buf, off, i);
  off += i * 4;
  const faceIds = new Uint32Array(buf, off, i / 3);
  off += (i / 3) * 4;
  const meta = JSON.parse(new TextDecoder().decode(new Uint8Array(buf, off, metaLen))) as MeshMeta;
  return { positions, normals, indices, faceIds, meta, byteLength: buf.byteLength };
}

/** Test helper / browser fallback: encode a mesh the way the Rust side does. */
export function encodeMesh(m: Omit<MeshData, "byteLength">): ArrayBuffer {
  const metaBytes = new TextEncoder().encode(JSON.stringify(m.meta));
  const pad = (4 - (metaBytes.length % 4)) % 4;
  const len =
    HEADER + 4 * (m.positions.length + m.normals.length + m.indices.length + m.faceIds.length) + metaBytes.length + pad;
  const buf = new ArrayBuffer(len);
  const dv = new DataView(buf);
  dv.setUint32(0, MAGIC, true);
  dv.setUint32(4, 1, true);
  dv.setUint32(8, m.positions.length / 3, true);
  dv.setUint32(12, m.indices.length, true);
  dv.setUint32(16, metaBytes.length, true);
  let off = HEADER;
  for (const arr of [m.positions, m.normals, m.indices, m.faceIds]) {
    new Uint8Array(buf, off, arr.byteLength).set(new Uint8Array(arr.buffer, arr.byteOffset, arr.byteLength));
    off += arr.byteLength;
  }
  new Uint8Array(buf, off, metaBytes.length).set(metaBytes);
  return buf;
}
