// The `reference_view` command's payload (src-tauri `reference_view.rs`; keep
// the layout in sync): the reference solid placed where the `reference`
// statement puts it, its faces' rows for the inspect hover, and with `heat`
// the body's mesh with its signed deviation per vertex.

import { invoke } from "@tauri-apps/api/core";
import { inTauri } from "./bridge";
import type { FaceRow } from "./reference-inspect";

export interface ViewMeta {
  ok: boolean;
  message: string | null;
  body: string;
  file: string;
  line: number;
  /** `tol:` of the statement (mm). */
  tol: number;
  statements: number;
  bbox: [[number, number, number], [number, number, number]] | null;
  faces: FaceRow[];
  notes: string[];
}

export interface ReferenceView {
  meta: ViewMeta;
  ghost: { positions: Float32Array; indices: Uint32Array; faceIds: Uint32Array };
  /** The body's refined mesh and its deviation, only when asked for (`heat`). */
  heat: { positions: Float32Array; indices: Uint32Array; deviation: Float32Array } | null;
}

const HEADER = 28;

/** Decode the payload; throws a message for a short or foreign buffer. */
export function decodeReferenceView(buf: ArrayBuffer): ReferenceView {
  if (buf.byteLength < HEADER) throw new Error("reference view: empty payload");
  const dv = new DataView(buf);
  const magic = String.fromCharCode(dv.getUint8(0), dv.getUint8(1), dv.getUint8(2), dv.getUint8(3));
  if (magic !== "MSR1") throw new Error(`reference view: bad magic ${magic}`);
  const [jsonLen, gv, gi, bv, bi, dn] = [4, 8, 12, 16, 20, 24].map((o) => dv.getUint32(o, true));
  const need = HEADER + Math.ceil(jsonLen / 4) * 4 + 4 * (3 * gv + gi + gi / 3 + 3 * bv + bi + dn);
  if (buf.byteLength < need) throw new Error("reference view: truncated payload");
  const meta = JSON.parse(new TextDecoder().decode(new Uint8Array(buf, HEADER, jsonLen))) as ViewMeta;
  let at = HEADER + Math.ceil(jsonLen / 4) * 4;
  const f32 = (n: number) => {
    const a = new Float32Array(buf, at, n);
    at += 4 * n;
    return a;
  };
  const u32 = (n: number) => {
    const a = new Uint32Array(buf, at, n);
    at += 4 * n;
    return a;
  };
  const ghost = { positions: f32(3 * gv), indices: u32(gi), faceIds: u32(gi / 3) };
  const hp = f32(3 * bv);
  const hi = u32(bi);
  const dev = f32(dn);
  return { meta, ghost, heat: dn > 0 ? { positions: hp, indices: hi, deviation: dev } : null };
}

/** Ask the backend for `body`'s reference (and heat data). Throws on IPC failure. */
export async function fetchReferenceView(source: string, body: string, heat: boolean): Promise<ReferenceView> {
  if (!inTauri) throw new Error("not running inside Tauri");
  return decodeReferenceView(await invoke<ArrayBuffer>("reference_view", { source, body, heat }));
}
