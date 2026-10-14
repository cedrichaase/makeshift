// Moving a sketch on its plane, and centring it on what it sits on (design
// doc §5.3, §5.4): the face's outline (or a hole in it) and the rectangles
// and circles of other sketches on the same plane. Snaps write literals, not
// constraints. Pure, so the snap and the text plan are unit-tested.

import type { TextChange } from "./editor";
import type { MeshData, NumSpan, PlaneFrame, PointEdit, SketchRow, XformEdit } from "./mesh";
import { formatLiteral, parseLiteral } from "./numbers";

export type P2 = [number, number];
type V3 = [number, number, number];

/** Something a sketch can be centred on, in the moving sketch's (u, v) coordinates. */
export type SnapTarget =
  | { kind: "circle"; label: string; c: P2; r: number }
  | {
      kind: "rect";
      label: string;
      c: P2;
      /** Counter-clockwise; edge i runs from corner i to corner i + 1. */
      corners: [P2, P2, P2, P2];
    };

/** What the viewport draws to show a snap. */
export type Guide =
  /** Concentric with a circle: its centre and a radius. */
  | { kind: "radius"; c: P2; r: number }
  /** Centred between two opposite edges: the line joining their midpoints. */
  | { kind: "axis"; a: P2; b: P2 };

export interface Snapped {
  p: P2;
  guides: Guide[];
  /** "b.top", "sketch2 (across)"… for the HUD; empty when nothing snapped. */
  on: string[];
}

/**
 * Snap the moving sketch's centre `p` to the centres of `targets` (both
 * axes), or else to a rectangle's centre lines (one or two of them, the
 * point inside the rectangle along the line). `tol` is in mm.
 */
export function snapCenter(p: P2, targets: SnapTarget[], tol: number): Snapped {
  let best: SnapTarget | null = null;
  let bestD = tol;
  for (const t of targets) {
    const d = Math.hypot(p[0] - t.c[0], p[1] - t.c[1]);
    if (d <= bestD) {
      best = t;
      bestD = d;
    }
  }
  if (best) {
    const guides: Guide[] =
      best.kind === "circle" ? [{ kind: "radius", c: best.c, r: best.r }] : axesOf(best).map((ax) => ax.guide);
    return { p: [...best.c], guides, on: [best.label] };
  }
  const lines = targets.flatMap((t) => (t.kind === "rect" ? axesOf(t).map((ax) => ({ ...ax, label: t.label })) : []));
  const near = (q: P2, skip: (typeof lines)[number] | null) => {
    let pick: (typeof lines)[number] | null = null;
    let pickD = tol;
    for (const l of lines) {
      if (skip && Math.abs(dot(l.n, skip.n)) > 0.99) continue;
      const rel = sub(q, l.c);
      const d = Math.abs(dot(rel, l.n));
      if (d <= pickD && Math.abs(dot(rel, l.d)) <= l.half + 1e-9) {
        pick = l;
        pickD = d;
      }
    }
    return pick;
  };
  const first = near(p, null);
  if (!first) return { p, guides: [], on: [] };
  let q = add(p, scale(first.n, -dot(sub(p, first.c), first.n)));
  const second = near(q, first);
  if (second) {
    // slide along the first line onto the second
    const t = -dot(sub(q, second.c), second.n) / dot(first.d, second.n);
    q = add(q, scale(first.d, t));
  }
  const hit = second ? [first, second] : [first];
  return { p: q, guides: hit.map((l) => l.guide), on: hit.map((l) => l.label) };
}

/** A rectangle's two centre lines: through its centre, parallel to a pair of edges. */
function axesOf(t: Extract<SnapTarget, { kind: "rect" }>) {
  const k = t.corners;
  const mid = (i: number): P2 => scale(add(k[i], k[(i + 1) % 4]), 0.5);
  // The line joining the midpoints of edges i and i + 2 (bottom–top, then right–left).
  return [0, 1].map((i) => {
    const a = mid(i);
    const b = mid(i + 2);
    const len = Math.hypot(b[0] - a[0], b[1] - a[1]);
    const d: P2 = len > 0 ? [(b[0] - a[0]) / len, (b[1] - a[1]) / len] : [1, 0];
    return { c: t.c, d, n: [-d[1], d[0]] as P2, half: len / 2, guide: { kind: "axis", a, b } as Guide };
  });
}

/** The point of a sketch that gets centred: its only shape's centre, or the middle of its regions. */
export function sketchCenter(row: SketchRow): P2 | null {
  const shapes = row.shapes ?? [];
  if (shapes.length === 1) return [...shapes[0].center];
  let u0 = Infinity;
  let u1 = -Infinity;
  let v0 = Infinity;
  let v1 = -Infinity;
  for (const reg of row.regions)
    for (const [u, v] of reg.outer) {
      u0 = Math.min(u0, u);
      u1 = Math.max(u1, u);
      v0 = Math.min(v0, v);
      v1 = Math.max(v1, v);
    }
  if (u0 > u1) return shapes.length ? [...shapes[0].center] : null;
  return [(u0 + u1) / 2, (v0 + v1) / 2];
}

// ---------------------------------------------------------------------------
// Targets

/** Same plane and facing the same way. */
export function coplanar(a: PlaneFrame, b: PlaneFrame): boolean {
  return dot3(a.n, b.n) > 0.9999 && Math.abs(dot3(sub3(b.origin, a.origin), a.n)) < 1e-3;
}

/** World point → (u, v) of `f`. */
function toFrame(f: PlaneFrame, w: V3): P2 {
  const r = sub3(w, f.origin);
  return [dot3(r, f.u), dot3(r, f.v)];
}

function fromFrame(f: PlaneFrame, p: P2): V3 {
  return [0, 1, 2].map((k) => f.origin[k] + f.u[k] * p[0] + f.v[k] * p[1]) as V3;
}

/** Rectangles and circles of other sketches on `frame`'s plane, in its coordinates. */
export function sketchTargets(rows: SketchRow[], self: SketchRow, frame: PlaneFrame): SnapTarget[] {
  const out: SnapTarget[] = [];
  for (const row of rows) {
    if (row === self || row.repeated || !coplanar(frame, row.frame)) continue;
    const label = row.name ?? "sketch";
    const map = (p: P2) => toFrame(frame, fromFrame(row.frame, p));
    for (const s of row.shapes ?? []) {
      if (s.kind === "circle") out.push({ kind: "circle", label, c: map(s.center), r: s.r });
      else out.push({ kind: "rect", label, c: map(s.center), corners: s.corners.map(map) as [P2, P2, P2, P2] });
    }
  }
  return out;
}

/**
 * The outline and holes of every face on `frame`'s plane that is a
 * rectangle or a circle, from the B-rep edges in the payload.
 */
export function faceTargets(d: MeshData, frame: PlaneFrame): SnapTarget[] {
  const out: SnapTarget[] = [];
  for (const f of d.meta.faces) {
    if (!f.plane || !coplanar(frame, f.plane)) continue;
    const edges = new Set((d.meta.edges ?? []).filter((e) => !e.seam && e.faces.includes(f.id)).map((e) => e.id));
    const segs: [P2, P2][] = [];
    for (let i = 0; i < d.edgeIds.length; i++) {
      if (!edges.has(d.edgeIds[i])) continue;
      const o = i * 6;
      const e = d.edgePoints;
      segs.push([toFrame(frame, [e[o], e[o + 1], e[o + 2]]), toFrame(frame, [e[o + 3], e[o + 4], e[o + 5]])]);
    }
    const ls = loops(segs);
    const outer = Math.max(...ls.map((l) => Math.abs(area(l))));
    for (const loop of ls) {
      const t = classify(loop, Math.abs(area(loop)) < outer ? `hole in ${f.name}` : f.name);
      if (t) out.push(t);
    }
  }
  return out;
}

/** Chain segments into closed loops by their end points (open chains are dropped). */
export function loops(segs: [P2, P2][]): P2[][] {
  const key = (p: P2) => `${Math.round(p[0] * 1000)},${Math.round(p[1] * 1000)}`;
  const at = new Map<string, number[]>();
  segs.forEach(([a, b], i) => {
    for (const p of [a, b]) {
      const k = key(p);
      at.set(k, [...(at.get(k) ?? []), i]);
    }
  });
  const used = new Set<number>();
  const out: P2[][] = [];
  for (let s = 0; s < segs.length; s++) {
    if (used.has(s)) continue;
    used.add(s);
    const loop: P2[] = [segs[s][0]];
    let end = segs[s][1];
    const start = key(segs[s][0]);
    let closed = false;
    for (let guard = 0; guard < segs.length; guard++) {
      if (key(end) === start) {
        closed = true;
        break;
      }
      const next = (at.get(key(end)) ?? []).find((i) => !used.has(i));
      if (next === undefined) break;
      used.add(next);
      loop.push(end);
      end = key(segs[next][0]) === key(end) ? segs[next][1] : segs[next][0];
    }
    if (closed && loop.length >= 3) out.push(loop);
  }
  return out;
}

/** A closed loop that is a rectangle or a circle; null for anything else. */
export function classify(loop: P2[], label: string): SnapTarget | null {
  // drop points on a straight run
  const corners = loop.filter((p, i) => {
    const a = loop[(i + loop.length - 1) % loop.length];
    const b = loop[(i + 1) % loop.length];
    const e1 = norm(sub(p, a));
    const e2 = norm(sub(b, p));
    return Math.abs(e1[0] * e2[1] - e1[1] * e2[0]) > 1e-3;
  });
  if (corners.length === 4) {
    const square = corners.every((p, i) => {
      const a = corners[(i + 3) % 4];
      const b = corners[(i + 1) % 4];
      return Math.abs(dot(norm(sub(a, p)), norm(sub(b, p)))) < 1e-3;
    });
    if (!square) return null;
    const ccw = area(corners) > 0 ? corners : [...corners].reverse();
    const c = scale(ccw.reduce((s, p) => add(s, p), [0, 0] as P2), 0.25);
    return { kind: "rect", label, c, corners: ccw as [P2, P2, P2, P2] };
  }
  if (loop.length >= 8) {
    let u0 = Infinity;
    let u1 = -Infinity;
    let v0 = Infinity;
    let v1 = -Infinity;
    for (const [u, v] of loop) {
      u0 = Math.min(u0, u);
      u1 = Math.max(u1, u);
      v0 = Math.min(v0, v);
      v1 = Math.max(v1, v);
    }
    const c: P2 = [(u0 + u1) / 2, (v0 + v1) / 2];
    const r = (u1 - u0 + (v1 - v0)) / 4;
    if (r > 0 && loop.every((p) => Math.abs(Math.hypot(p[0] - c[0], p[1] - c[1]) - r) <= 0.02 * r)) {
      return { kind: "circle", label, c, r };
    }
  }
  return null;
}

// ---------------------------------------------------------------------------
// Text

/**
 * The edit that moves a sketch by `delta` (mm): every point literal shifted
 * in its own unit, a missing `at:` written. `mapPos` maps rendered-source
 * offsets to the current document; null if a literal was edited since.
 */
export function planMove(
  doc: string,
  moves: PointEdit[],
  delta: P2,
  mapPos: (pos: number, assoc: number) => number,
): TextChange[] | null {
  const out: TextChange[] = [];
  for (const m of moves) {
    if (m.insert) {
      const at = mapPos(m.x.from, 1);
      out.push({ from: at, to: at, insert: ` at: (${formatLiteral(delta[0], 1)}, ${formatLiteral(delta[1], 1)})` });
      continue;
    }
    for (const [n, dv] of [
      [m.x, delta[0]],
      [m.y, delta[1]],
    ] as const) {
      if (Math.abs(dv) < 0.005) continue;
      const from = mapPos(n.from, 1);
      const to = mapPos(n.to, -1);
      if (parseLiteral(doc.slice(from, to)) === null) return null;
      out.push({ from, to, insert: formatLiteral(Math.round((n.value_mm + dv) * 100) / 100, n.unit_mm) });
    }
  }
  return out.sort((a, b) => a.from - b.from);
}

// ---------------------------------------------------------------------------
// Turning and scaling a whole sketch (design doc §5.4)

/** Turn by `deg` and scale by `s` about `c`, in sketch coordinates. */
export interface Xform {
  c: P2;
  deg: number;
  s: number;
}

export function xformPoint(t: Xform, p: P2): P2 {
  const a = (t.deg * Math.PI) / 180;
  const [x, y] = [(p[0] - t.c[0]) * t.s, (p[1] - t.c[1]) * t.s];
  return [t.c[0] + x * Math.cos(a) - y * Math.sin(a), t.c[1] + x * Math.sin(a) + y * Math.cos(a)];
}

/** The box around everything drawn in a sketch (regions and entities), or null when it is empty. */
export function sketchBounds(row: SketchRow): [P2, P2] | null {
  const lo: P2 = [Infinity, Infinity];
  const hi: P2 = [-Infinity, -Infinity];
  const add = (p: P2) => {
    lo[0] = Math.min(lo[0], p[0]);
    lo[1] = Math.min(lo[1], p[1]);
    hi[0] = Math.max(hi[0], p[0]);
    hi[1] = Math.max(hi[1], p[1]);
  };
  for (const reg of row.regions) reg.outer.forEach(add);
  for (const e of row.entities ?? []) e.path.forEach(add);
  return lo[0] <= hi[0] ? [lo, hi] : null;
}

/**
 * The text edits that turn and scale a whole sketch: every point literal
 * moves (an `at:` is inserted where it defaults to the origin), angles
 * turn, lengths scale. A refused part gives its note; a literal that no
 * longer reads as one (the text changed since the render) gives null.
 */
export function planTransform(
  doc: string,
  row: SketchRow,
  t: Xform,
  mapPos: (pos: number, assoc: number) => number,
): TextChange[] | { note: string } | null {
  const turning = Math.abs(t.deg) > 1e-9;
  const scaling = Math.abs(t.s - 1) > 1e-9;
  if (!row.moves?.length) return { note: row.move_note ?? "it has nothing to move" };
  if (turning && row.turn_note) return { note: row.turn_note };
  if (scaling && row.scale_note) return { note: row.scale_note };
  const out: TextChange[] = [];
  const put = (n: NumSpan, value: number, text: string): boolean => {
    const from = mapPos(n.from, 1);
    const to = mapPos(n.to, -1);
    if (parseLiteral(doc.slice(from, to)) === null) return false;
    if (Math.abs(value - n.value_mm) > 1e-9) out.push({ from, to, insert: text });
    return true;
  };
  const mm = (v: number, unit: number) => formatLiteral(r2(v), unit);
  for (const m of row.moves) {
    if (m.insert) {
      const at = mapPos(m.x.from, 1);
      const p = xformPoint(t, [0, 0]);
      if (Math.hypot(p[0], p[1]) > 0.005) out.push({ from: at, to: at, insert: ` at: (${mm(p[0], 1)}, ${mm(p[1], 1)})` });
      continue;
    }
    const p = xformPoint(t, [m.x.value_mm, m.y.value_mm]);
    if (!put(m.x, r2(p[0]), mm(p[0], m.x.unit_mm)) || !put(m.y, r2(p[1]), mm(p[1], m.y.unit_mm))) return null;
  }
  const edits: [XformEdit[], (v: number) => number, (v: number, unit: number) => string, string][] = [];
  if (turning) edits.push([row.turns ?? [], (v) => r1(v + t.deg), (v, unit) => (unit === 1 ? formatLiteral(v, 1) : String(Number((v / unit).toFixed(4)))), "deg"]);
  if (scaling) edits.push([row.scales ?? [], (v) => r2(v * t.s), mm, ""]);
  for (const [list, next, text, unit] of edits)
    for (const x of list) {
      const v = next(x.lit.value_mm);
      if (x.insert) {
        const at = mapPos(x.lit.from, 1);
        out.push({ from: at, to: at, insert: ` ${x.insert}: ${text(v, 1)}${unit}` });
      } else if (!put(x.lit, v, text(v, x.lit.unit_mm))) return null;
    }
  return out.sort((a, b) => a.from - b.from);
}

function r1(x: number): number {
  return Math.round(x * 10) / 10 + 0;
}
function r2(x: number): number {
  return Math.round(x * 100) / 100 + 0;
}

// ---------------------------------------------------------------------------

function dot(a: P2, b: P2): number {
  return a[0] * b[0] + a[1] * b[1];
}
function add(a: P2, b: P2): P2 {
  return [a[0] + b[0], a[1] + b[1]];
}
function sub(a: P2, b: P2): P2 {
  return [a[0] - b[0], a[1] - b[1]];
}
function scale(a: P2, s: number): P2 {
  return [a[0] * s, a[1] * s];
}
function norm(a: P2): P2 {
  const l = Math.hypot(a[0], a[1]);
  return l > 0 ? [a[0] / l, a[1] / l] : [0, 0];
}
function area(p: P2[]): number {
  let s = 0;
  for (let i = 0; i < p.length; i++) {
    const [x0, y0] = p[i];
    const [x1, y1] = p[(i + 1) % p.length];
    s += x0 * y1 - x1 * y0;
  }
  return s / 2;
}
function dot3(a: V3, b: V3): number {
  return a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
}
function sub3(a: V3, b: V3): V3 {
  return [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
}
