// Selection model (design doc §3): faces, edges and bodies, with the
// platform rules for adding to a selection. Pure, so it can be tested.

import type { MeshMeta } from "./mesh";

export type Item =
  | { kind: "face"; id: number }
  | { kind: "edge"; id: number }
  | { kind: "body"; name: string };

/** Screen-space pick band around edges, per input (design doc §3.1), CSS px. */
export const EDGE_BAND: Record<string, number> = { mouse: 6, pen: 10, touch: 22 };

export function sameItem(a: Item, b: Item): boolean {
  if (a.kind !== b.kind) return false;
  return a.kind === "body" ? a.name === (b as { name: string }).name : a.id === (b as { id: number }).id;
}

/**
 * A click or tap. `toggle` adds or removes (Shift/Cmd-click on desktop; every
 * tap on touch and pen, design doc §3.2); otherwise the hit replaces the
 * selection. A miss clears. Bodies don't mix with faces and edges.
 */
export function clickSelect(sel: Item[], hit: Item | null, toggle: boolean): Item[] {
  if (!hit) return [];
  if (!toggle) return [hit];
  if (sel.some((s) => sameItem(s, hit))) return sel.filter((s) => !sameItem(s, hit));
  if (hit.kind === "body" || sel.some((s) => s.kind === "body")) return [hit];
  return [...sel, hit];
}

export type SelectionKind = "none" | "faces" | "edges" | "body" | "mixed";

export function selectionKind(sel: Item[]): SelectionKind {
  if (sel.length === 0) return "none";
  const kinds = new Set(sel.map((s) => s.kind));
  if (kinds.size > 1) return "mixed";
  return sel[0].kind === "face" ? "faces" : sel[0].kind === "edge" ? "edges" : "body";
}

/** The body every selected face or edge belongs to, if they share one. */
export function selectionBody(sel: Item[], meta: MeshMeta): string | null {
  const bodies = new Set(
    sel.map((s) => (s.kind === "body" ? s.name : s.kind === "face" ? meta.faces[s.id]?.body : meta.edges?.[s.id]?.body)),
  );
  return bodies.size === 1 ? ([...bodies][0] ?? null) : null;
}

/** A key that survives re-rendering: a face's generator name, an edge's two face names. */
export function itemKey(item: Item, meta: MeshMeta): string | null {
  if (item.kind === "body") return `body:${item.name}`;
  if (item.kind === "face") {
    const f = meta.faces[item.id];
    return f ? `face:${f.body}/${f.name}` : null;
  }
  const e = meta.edges?.[item.id];
  if (!e) return null;
  const names = e.faces.map((id) => meta.faces[id]?.name ?? "?").sort();
  return `edge:${e.body}/${names.join("|")}`;
}

/**
 * Carry a selection over to a new render: same id if it still has the same
 * key (names are not unique), else the first element with that key; items
 * that no longer exist are dropped.
 */
export function remapSelection(sel: Item[], before: MeshMeta, after: MeshMeta): Item[] {
  const out: Item[] = [];
  for (const item of sel) {
    const key = itemKey(item, before);
    if (!key) continue;
    if (item.kind === "body") {
      if (after.faces.some((f) => f.body === item.name)) out.push(item);
      continue;
    }
    const same = itemKey(item, after) === key ? item : null;
    const list = item.kind === "face" ? after.faces : (after.edges ?? []);
    const found =
      same ?? list.map((x) => ({ kind: item.kind, id: x.id }) as Item).find((cand) => itemKey(cand, after) === key) ?? null;
    if (found && !out.some((o) => sameItem(o, found))) out.push(found);
  }
  return out;
}

/** Distance from (px, py) to the segment a–b, and where along it (0..1). */
export function segmentDistance(px: number, py: number, ax: number, ay: number, bx: number, by: number): { d: number; t: number } {
  const dx = bx - ax;
  const dy = by - ay;
  const len2 = dx * dx + dy * dy;
  const t = len2 > 0 ? Math.max(0, Math.min(1, ((px - ax) * dx + (py - ay) * dy) / len2)) : 0;
  return { d: Math.hypot(px - (ax + t * dx), py - (ay + t * dy)), t };
}

/**
 * Edge segments projected to the screen (x0, y0, x1, y1 per segment; NaN when
 * behind the camera) → the segments within `band` px of the pointer, nearest
 * first.
 */
export function segmentsNear(screen: Float32Array, px: number, py: number, band: number): { seg: number; d: number; t: number }[] {
  const out: { seg: number; d: number; t: number }[] = [];
  for (let s = 0; s * 4 < screen.length; s++) {
    const o = s * 4;
    const ax = screen[o];
    if (Number.isNaN(ax)) continue;
    const ay = screen[o + 1];
    const bx = screen[o + 2];
    const by = screen[o + 3];
    if (Math.min(ax, bx) > px + band || Math.max(ax, bx) < px - band) continue;
    if (Math.min(ay, by) > py + band || Math.max(ay, by) < py - band) continue;
    const r = segmentDistance(px, py, ax, ay, bx, by);
    if (r.d <= band) out.push({ seg: s, ...r });
  }
  return out.sort((a, b) => a.d - b.d);
}
