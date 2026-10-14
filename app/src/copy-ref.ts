// ⌘C / Ctrl+C in the viewport: copy the reference of the selected faces,
// edges or body (spec §8), to paste into the code. The reference is the
// one the GUI would write itself, verified by re-evaluation; one that
// names a feature with no name yet (`cut1.top`) comes with the binding to
// insert first (`cut1 = `, spec §13 lazy naming).

import type { BindingInsert, FaceExpansion, RefResult } from "./bridge";
import type { MeshMeta } from "./mesh";
import { selectionBody, selectionKind, type Item } from "./selection";

/**
 * Whether a key press is Copy: Cmd+C on Apple platforms, Ctrl+C elsewhere,
 * no Shift or Alt. Pure, for testing.
 */
export function copyKey(e: { key: string; metaKey: boolean; ctrlKey: boolean; altKey: boolean; shiftKey: boolean }, mac: boolean): boolean {
  const mod = mac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey;
  return mod && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "c";
}

export interface CopyRef {
  reference: string;
  bindings: BindingInsert[];
}

export interface Resolvers {
  faces(source: string, body: string, faces: number[], expand: FaceExpansion): Promise<RefResult>;
  edges(source: string, body: string, edges: number[]): Promise<RefResult>;
}

/**
 * The reference to copy for `sel` (ids of a render of exactly `source`), or
 * why there is none. Faces and edges must be of one body. Without the
 * backend, a single face or edge falls back to what the render named it.
 */
export async function copyReference(sel: Item[], meta: MeshMeta, source: string, r: Resolvers): Promise<CopyRef | string> {
  const kind = selectionKind(sel);
  if (kind === "none") return "nothing selected";
  if (kind === "mixed") return "select only faces or only edges to copy their reference";
  if (kind === "body") return { reference: (sel[0] as { name: string }).name, bindings: [] };
  const body = selectionBody(sel, meta);
  if (!body) return "select faces or edges of one body to copy their reference";
  const ids = sel.map((s) => (s as { id: number }).id);
  let res: RefResult;
  try {
    res = kind === "faces" ? await r.faces(source, body, ids, "exact") : await r.edges(source, body, ids);
  } catch (e) {
    res = { ok: false, reference: "", edges: [], stability: "pick", bindings: [], message: String(e) };
  }
  if (res.ok) return { reference: res.reference, bindings: res.bindings };
  if (ids.length === 1) {
    if (kind === "faces") {
      const f = meta.faces[ids[0]];
      const own = f?.sketch_on ?? f?.push;
      if (own) return { reference: own.reference, bindings: own.bindings };
    } else {
      const own = meta.edges?.[ids[0]]?.reference;
      if (own) return { reference: own, bindings: [] };
    }
  }
  return `no reference for this selection: ${res.message ?? "unknown"}`;
}

/** The names the bindings introduce: `cut1 = ` → `cut1`. */
export function boundNames(bindings: BindingInsert[]): string[] {
  return bindings.map((b) => b.text.replace(/\s*=\s*$/, "").trim());
}
