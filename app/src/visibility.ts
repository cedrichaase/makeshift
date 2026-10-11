// Body visibility (design doc §4.5): exported bodies are shown by default,
// the others (cutters, helpers) are hidden. Toggles are view state: they
// never touch the `.shift` text.

import type { MeshData, MeshMeta } from "./mesh";

/** Every body of a render, in source order, with whether it is exported. */
export function bodyList(meta: MeshMeta): { name: string; exported: boolean }[] {
  const out = (meta.bodies ?? []).map((b) => ({ name: b.name, exported: b.exported ?? true }));
  // Bodies with faces but no row (older payloads) count as exported.
  for (const f of meta.faces) if (!out.some((b) => b.name === f.body)) out.push({ name: f.body, exported: true });
  return out;
}

/** Per-body overrides of the default (exported = visible), keyed by name. */
export class BodyVisibility {
  private readonly overrides = new Map<string, boolean>();
  /** Body names of the document's previous render; null before its first. */
  private known: Set<string> | null = null;

  /**
   * A new render arrived. Bodies it adds to the document (a sketch extruded
   * from the viewport, a block just typed) are shown even if not exported:
   * what you just made should not vanish.
   */
  rendered(meta: MeshMeta): void {
    const names = bodyList(meta).map((b) => b.name);
    if (this.known) for (const n of names) if (!this.known.has(n)) this.set(n, true, meta);
    this.known = new Set(names);
  }

  visible(name: string, meta: MeshMeta): boolean {
    return this.overrides.get(name) ?? bodyList(meta).find((b) => b.name === name)?.exported ?? true;
  }

  hidden(meta: MeshMeta): Set<string> {
    return new Set(bodyList(meta).filter((b) => !this.visible(b.name, meta)).map((b) => b.name));
  }

  toggle(name: string, meta: MeshMeta): void {
    this.set(name, !this.visible(name, meta), meta);
  }

  /** Overrides equal to the default are dropped, so "back to default" is clean. */
  set(name: string, visible: boolean, meta: MeshMeta): void {
    const def = bodyList(meta).find((b) => b.name === name)?.exported ?? true;
    if (visible === def) this.overrides.delete(name);
    else this.overrides.set(name, visible);
  }

  /** Exported only (the default), every body, or one body alone. */
  preset(which: "exported" | "all" | { solo: string }, meta: MeshMeta): void {
    this.overrides.clear();
    if (which === "exported") return;
    for (const b of bodyList(meta)) this.set(b.name, which === "all" || b.name === which.solo, meta);
  }

  get isDefault(): boolean {
    return this.overrides.size === 0;
  }

  /** A new document: its bodies start at the default. */
  reset(): void {
    this.overrides.clear();
    this.known = null;
  }
}

/**
 * `data` without the triangles and edge segments of `hidden` bodies, with
 * the vertices compacted (so bounds and fit only see what is shown). Face
 * and edge ids and `meta` are unchanged. Returns `data` itself when nothing
 * is hidden. Pure, for testing.
 */
export function onlyVisible(data: MeshData, hidden: Set<string>): MeshData {
  if (!hidden.size) return data;
  const faces = data.meta.faces;
  const edges = data.meta.edges ?? [];
  const keepTri: number[] = [];
  for (let t = 0; t < data.faceIds.length; t++) {
    const body = faces[data.faceIds[t]]?.body;
    if (body === undefined || !hidden.has(body)) keepTri.push(t);
  }
  const remap = new Int32Array(data.positions.length / 3).fill(-1);
  const indices = new Uint32Array(keepTri.length * 3);
  const faceIds = new Uint32Array(keepTri.length);
  let n = 0;
  keepTri.forEach((t, i) => {
    faceIds[i] = data.faceIds[t];
    for (let k = 0; k < 3; k++) {
      const v = data.indices[t * 3 + k];
      if (remap[v] < 0) remap[v] = n++;
      indices[i * 3 + k] = remap[v];
    }
  });
  const positions = new Float32Array(n * 3);
  const normals = new Float32Array(n * 3);
  for (let v = 0; v < remap.length; v++) {
    const to = remap[v];
    if (to < 0) continue;
    positions.set(data.positions.subarray(v * 3, v * 3 + 3), to * 3);
    normals.set(data.normals.subarray(v * 3, v * 3 + 3), to * 3);
  }
  const keepSeg: number[] = [];
  for (let s = 0; s < data.edgeIds.length; s++) {
    const body = edges[data.edgeIds[s]]?.body;
    if (body === undefined || !hidden.has(body)) keepSeg.push(s);
  }
  const edgePoints = new Float32Array(keepSeg.length * 6);
  const edgeIds = new Uint32Array(keepSeg.length);
  keepSeg.forEach((s, i) => {
    edgePoints.set(data.edgePoints.subarray(s * 6, s * 6 + 6), i * 6);
    edgeIds[i] = data.edgeIds[s];
  });
  return { ...data, positions, normals, indices, faceIds, edgePoints, edgeIds };
}

/** Only the triangles and edges of `body` (for drawing it as a ghost). */
export function onlyBody(data: MeshData, body: string): MeshData {
  return onlyVisible(data, new Set(bodyList(data.meta).map((b) => b.name).filter((n) => n !== body)));
}
