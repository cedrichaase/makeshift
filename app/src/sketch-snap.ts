// Moving a sketch on its plane, and where it snaps (design doc §5.3, §5.4):
// - centred on the face it sits on, a hole in it, or a rectangle or circle
//   of another sketch on the same plane, or on one of their centre lines;
// - flush with a straight edge of the face (its outline or a hole's);
// - on a quarter line of the face, when the sketch fits twice across it;
// - mirrored across one of the face's centre lines from an identical
//   sketch (drawn, or under an extrude or cut) on the same face.
// Snaps write literals, not constraints. Pure, so the snap and the text
// plan are unit-tested.

import type { TextChange } from "./editor";
import type { MeshData, NumSpan, PlaneFrame, PointEdit, Region2, SketchRow, XformEdit } from "./mesh";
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
  /** Centred between two opposite edges (or on a quarter line): the line across, edge to edge. */
  | { kind: "axis"; a: P2; b: P2 }
  /** Flush with a face edge: the edge. */
  | { kind: "edge"; a: P2; b: P2 }
  /** Mirrored: the mirror line (`a`–`b`), and the two centres it swaps (`from`, the other sketch; `to`). */
  | { kind: "mirror"; a: P2; b: P2; from: P2; to: P2 }
  /** A line that can be snapped to, shown faintly while dragging (centre and quarter lines). */
  | { kind: "helper"; a: P2; b: P2 };

export interface Snapped {
  p: P2;
  guides: Guide[];
  /** "centred on b.top", "flush with an edge of b.top"… for the HUD; empty when nothing snapped. */
  on: string[];
  /** Faint lines of the face under the sketch, shown while dragging whether snapped or not. */
  helpers: Guide[];
}

/** A face on the sketch's plane, in its (u, v) coordinates. */
export interface FaceGeom {
  label: string;
  outer: P2[];
  holes: P2[][];
  /** The middle of the face's box, and the box's axes: along its longest straight edge, and across. */
  c: P2;
  axes: [P2, P2];
  /** Half the box's size along each axis. */
  half: [number, number];
  /** Straight B-rep edges; `out` points away from the face's material. */
  edges: { a: P2; b: P2; out: P2 }[];
}

/** Another sketch the moving one may mirror: its centre and shape. */
export interface Partner {
  label: string;
  c: P2;
  shape: ShapeSig;
}

/** What a drag snaps against, gathered once when it starts. */
export interface SnapScene {
  targets: SnapTarget[];
  faces: FaceGeom[];
  partners: Partner[];
}

/** The sketch being moved, as it was at the press. */
export interface Mover {
  c0: P2;
  /** Every point of its outline (regions and entities), for its extent. */
  outline: P2[];
  shape: ShapeSig | null;
}

/** A line the centre can snap onto: `dot(c, n) = off`, while `|dot(c - o, d)| <= half`. */
interface LineSnap {
  n: P2;
  off: number;
  d: P2;
  o: P2;
  half: number;
  guide: Guide;
  on: string;
}

interface PointSnap {
  p: P2;
  guides: Guide[];
  on: string;
}

/**
 * Snap the moving sketch's centre `p`: onto a point (a centre, a mirrored
 * position) when one is within `tol` (mm), else onto up to two lines that
 * cross (centre lines, face edges, quarter lines).
 */
export function snapSketch(p: P2, m: Mover, scene: SnapScene, tol: number): Snapped {
  const face = parentFace(p, scene.faces);
  const helpers: Guide[] = [];
  const points: PointSnap[] = [];
  const lines: LineSnap[] = [];
  for (const t of scene.targets) {
    if (t.kind === "circle") points.push({ p: t.c, guides: [{ kind: "radius", c: t.c, r: t.r }], on: `centred on ${t.label}` });
    else {
      const axes = axesOf(t);
      points.push({ p: t.c, guides: axes.map((ax) => ax.guide), on: `centred on ${t.label}` });
      for (const ax of axes) lines.push({ n: ax.n, off: dot(ax.c, ax.n), d: ax.d, o: ax.c, half: ax.half, guide: ax.guide, on: `centred on ${t.label}` });
    }
  }
  for (const f of scene.faces) {
    const centre = [0, 1].map((k) => faceLine(f, k, 0));
    points.push({ p: f.c, guides: centre.map((l) => l.guide), on: `centred on ${f.label}` });
    lines.push(...centre.map((l) => ({ ...l, on: `centred on ${f.label}` })));
  }
  if (face) {
    /** The sketch's extent along `n`, from its centre. */
    const ext = (n: P2): [number, number] => {
      let lo = 0;
      let hi = 0;
      for (const q of m.outline) {
        const s = dot(sub(q, m.c0), n);
        lo = Math.min(lo, s);
        hi = Math.max(hi, s);
      }
      return [lo, hi];
    };
    for (const k of [0, 1]) {
      const centre = faceLine(face, k, 0).guide;
      helpers.push({ kind: "helper", a: centre.a, b: centre.b });
      // a quarter line is the middle of one half: offered when two of the sketch fit across
      const [lo, hi] = ext(face.axes[1 - k]);
      if (hi - lo > face.half[1 - k] + 1e-6) continue;
      for (const side of [-0.5, 0.5]) {
        const l = faceLine(face, k, side);
        lines.push({ ...l, on: `on a quarter line of ${face.label}` });
        helpers.push({ kind: "helper", a: l.guide.a, b: l.guide.b });
      }
    }
    for (const e of face.edges) {
      // the sketch's own extreme along `out` touches the edge, while the two overlap along it
      const d = norm(sub(e.b, e.a));
      const [, hi] = ext(e.out);
      const [lo2, hi2] = ext(d);
      const len = Math.hypot(e.b[0] - e.a[0], e.b[1] - e.a[1]);
      lines.push({
        n: e.out,
        off: dot(e.a, e.out) - hi,
        d,
        o: sub(scale(add(e.a, e.b), 0.5), scale(d, (lo2 + hi2) / 2)),
        half: len / 2 + (hi2 - lo2) / 2,
        guide: { kind: "edge", a: e.a, b: e.b },
        on: `flush with an edge of ${face.label}`,
      });
    }
    if (m.shape)
      for (const pt of scene.partners) {
        if (!insidePoly(pt.c, face.outer)) continue;
        for (const k of [0, 1]) {
          // across the centre line along axis k
          const n = face.axes[1 - k];
          const t = dot(sub(pt.c, face.c), n);
          if (Math.abs(t) < tol || !sameShape(m.shape, pt.shape, face.axes[k])) continue;
          const to = sub(pt.c, scale(n, 2 * t));
          const g = faceLine(face, k, 0).guide;
          points.push({ p: to, guides: [{ kind: "mirror", a: g.a, b: g.b, from: pt.c, to }], on: `mirroring ${pt.label} across ${face.label}` });
        }
      }
  }

  let best: PointSnap | null = null;
  let bestD = tol;
  for (const s of points) {
    const d = Math.hypot(p[0] - s.p[0], p[1] - s.p[1]);
    if (d < bestD || (!best && d <= bestD)) [best, bestD] = [s, d];
  }
  if (best) return { p: [...best.p], guides: best.guides, on: [best.on], helpers };

  const near = (q: P2, skip: LineSnap | null) => {
    let pick: LineSnap | null = null;
    let pickD = tol;
    for (const l of lines) {
      if (skip && Math.abs(dot(l.n, skip.n)) > 0.99) continue;
      const d = Math.abs(dot(q, l.n) - l.off);
      if (d <= pickD && Math.abs(dot(sub(q, l.o), l.d)) <= l.half + 1e-9) [pick, pickD] = [l, d];
    }
    return pick;
  };
  const first = near(p, null);
  if (!first) return { p, guides: [], on: [], helpers };
  let q = add(p, scale(first.n, first.off - dot(p, first.n)));
  const second = near(q, first);
  if (second) {
    // slide along the first line onto the second
    const t = (second.off - dot(q, second.n)) / dot(first.d, second.n);
    q = add(q, scale(first.d, t));
  }
  const hit = second ? [first, second] : [first];
  return { p: q, guides: hit.map((l) => l.guide), on: [...new Set(hit.map((l) => l.on))], helpers };
}

/** Snap a bare point (no extent, nothing to mirror) to centres and centre lines. */
export function snapCenter(p: P2, targets: SnapTarget[], tol: number): Snapped {
  return snapSketch(p, { c0: p, outline: [], shape: null }, { targets, faces: [], partners: [] }, tol);
}

/** The face whose outline the point is in (the smallest, if they nest). */
function parentFace(p: P2, faces: FaceGeom[]): FaceGeom | null {
  let best: FaceGeom | null = null;
  let size = Infinity;
  for (const f of faces) {
    if (!insidePoly(p, f.outer)) continue;
    const a = Math.abs(area(f.outer));
    if (a < size) [best, size] = [f, a];
  }
  return best;
}

/**
 * The line along axis `k` of a face's box, `at` half sizes across it: 0 is
 * a centre line, ±0.5 a quarter line.
 */
function faceLine(f: FaceGeom, k: number, at: number): Omit<LineSnap, "on" | "guide"> & { guide: { kind: "axis"; a: P2; b: P2 } } {
  const d = f.axes[k];
  const n = f.axes[1 - k];
  const o = add(f.c, scale(n, at * f.half[1 - k]));
  return { n, off: dot(o, n), d, o, half: f.half[k], guide: { kind: "axis", a: sub(o, scale(d, f.half[k])), b: add(o, scale(d, f.half[k])) } };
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

/** Every point of a sketch's regions and entities. */
export function sketchOutline(row: SketchRow): P2[] {
  return [...row.regions.flatMap((r) => r.outer), ...(row.entities ?? []).flatMap((e) => e.path)].map((p) => [p[0], p[1]] as P2);
}

/** The sketch as a drag starts; null when it has no centre. */
export function moverOf(row: SketchRow): Mover | null {
  const c0 = sketchCenter(row);
  return c0 ? { c0, outline: sketchOutline(row), shape: shapeSig(row.regions, c0) } : null;
}

// ---------------------------------------------------------------------------
// Same shape

/**
 * A sketch's material, enough to tell copies apart: area, second moments
 * about the centroid, and where its centre (`sketchCenter`) sits from the
 * centroid.
 */
export interface ShapeSig {
  area: number;
  /** ∫x², ∫y², ∫xy about the centroid. */
  m: [number, number, number];
  off: P2;
}

/** The signature of `regions` with centre `c`; null without material. */
export function shapeSig(regions: Region2[], c: P2): ShapeSig | null {
  const s = [0, 0, 0, 0, 0, 0]; // area, ∫x, ∫y, ∫x², ∫y², ∫xy
  const addLoop = (poly: [number, number][], sign: number) => {
    const t = [0, 0, 0, 0, 0, 0];
    for (let i = 0; i < poly.length; i++) {
      const [x0, y0] = poly[i];
      const [x1, y1] = poly[(i + 1) % poly.length];
      const cr = x0 * y1 - x1 * y0;
      t[0] += cr / 2;
      t[1] += ((x0 + x1) * cr) / 6;
      t[2] += ((y0 + y1) * cr) / 6;
      t[3] += ((x0 * x0 + x0 * x1 + x1 * x1) * cr) / 12;
      t[4] += ((y0 * y0 + y0 * y1 + y1 * y1) * cr) / 12;
      t[5] += ((x0 * y1 + 2 * x0 * y0 + 2 * x1 * y1 + x1 * y0) * cr) / 24;
    }
    // whatever way a loop runs, outlines add and holes take away
    const k = sign * Math.sign(t[0]);
    for (let i = 0; i < 6; i++) s[i] += k * t[i];
  };
  for (const r of regions) {
    addLoop(r.outer, 1);
    for (const h of r.holes) addLoop(h, -1);
  }
  const [a, sx, sy, xx, yy, xy] = s;
  if (!(a > 1e-9)) return null;
  const cx = sx / a;
  const cy = sy / a;
  return { area: a, m: [xx - a * cx * cx, yy - a * cy * cy, xy - a * cx * cy], off: [c[0] - cx, c[1] - cy] };
}

/** `a` is `b` moved, or `b` mirrored across a line along `axis` (a unit vector). */
export function sameShape(a: ShapeSig, b: ShapeSig, axis: P2): boolean {
  const n: P2 = [-axis[1], axis[0]];
  const close = (x: number, y: number, unit: number) => Math.abs(x - y) <= 1e-3 * unit + 1e-6;
  const size = Math.max(a.area, b.area);
  if (!close(a.area, b.area, size)) return false;
  const mUnit = Math.max(...a.m.map(Math.abs), ...b.m.map(Math.abs));
  const len = Math.sqrt(size);
  // moments and centre offset along the axis and across it
  const along = (s: ShapeSig) => {
    const [xx, yy, xy] = s.m;
    const q = (u: P2, v: P2) => u[0] * v[0] * xx + u[1] * v[1] * yy + (u[0] * v[1] + u[1] * v[0]) * xy;
    return { dd: q(axis, axis), nn: q(n, n), dn: q(axis, n), od: dot(s.off, axis), on: dot(s.off, n) };
  };
  const fa = along(a);
  const fb = along(b);
  if (!close(fa.dd, fb.dd, mUnit) || !close(fa.nn, fb.nn, mUnit) || !close(fa.od, fb.od, len)) return false;
  const moved = close(fa.dn, fb.dn, mUnit) && close(fa.on, fb.on, len);
  const mirrored = close(fa.dn, -fb.dn, mUnit) && close(fa.on, -fb.on, len);
  return moved || mirrored;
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
 * Other sketches on `frame`'s plane (drawn ones, and those under an
 * extrude or cut) with their centres and shapes, in its coordinates.
 */
export function sketchPartners(rows: SketchRow[], self: SketchRow, frame: PlaneFrame): Partner[] {
  const out: Partner[] = [];
  for (const row of rows) {
    if (row === self || (row.name !== null && row.name === self.name) || row.repeated || !coplanar(frame, row.frame)) continue;
    const map = (p: P2) => toFrame(frame, fromFrame(row.frame, p));
    const c = sketchCenter(row);
    if (!c) continue;
    const regions = row.regions.map((r) => ({ outer: r.outer.map(map), holes: r.holes.map((h) => h.map(map)) }));
    const shape = shapeSig(regions, map(c));
    if (shape) out.push({ label: row.name ?? "sketch", c: map(c), shape });
  }
  return out;
}

/** A face's loops on a plane: the outline, its holes, and its straight B-rep edges. */
export interface FaceLoops {
  label: string;
  outer: P2[];
  holes: P2[][];
  straight: [P2, P2][];
}

/** The loops of every face on `frame`'s plane, from the B-rep edges in the payload. */
export function faceLoops(d: MeshData, frame: PlaneFrame): FaceLoops[] {
  const out: FaceLoops[] = [];
  for (const f of d.meta.faces) {
    if (!f.plane || !coplanar(frame, f.plane)) continue;
    const edges = new Set((d.meta.edges ?? []).filter((e) => !e.seam && e.faces.includes(f.id)).map((e) => e.id));
    const segs: [P2, P2][] = [];
    const byEdge = new Map<number, [P2, P2][]>();
    for (let i = 0; i < d.edgeIds.length; i++) {
      if (!edges.has(d.edgeIds[i])) continue;
      const o = i * 6;
      const e = d.edgePoints;
      const s: [P2, P2] = [toFrame(frame, [e[o], e[o + 1], e[o + 2]]), toFrame(frame, [e[o + 3], e[o + 4], e[o + 5]])];
      segs.push(s);
      byEdge.set(d.edgeIds[i], [...(byEdge.get(d.edgeIds[i]) ?? []), s]);
    }
    const ls = loops(segs);
    if (!ls.length) continue;
    const sizes = ls.map((l) => Math.abs(area(l)));
    const k = sizes.indexOf(Math.max(...sizes));
    out.push({ label: f.name, outer: ls[k], holes: ls.filter((_, i) => i !== k), straight: [...byEdge.values()].flatMap(straightRun) });
  }
  return out;
}

/** An edge's segments as one straight piece, end to end; nothing if they bend. */
export function straightRun(segs: [P2, P2][]): [P2, P2][] {
  const pts = segs.flat();
  if (!pts.length) return [];
  // the two points furthest apart are the ends
  const far = (from: P2) => pts.reduce((m, p) => (Math.hypot(p[0] - from[0], p[1] - from[1]) > Math.hypot(m[0] - from[0], m[1] - from[1]) ? p : m), from);
  const b = far(pts[0]);
  const a = far(b);
  const len = Math.hypot(b[0] - a[0], b[1] - a[1]);
  if (len < 1e-6) return [];
  const n: P2 = [-(b[1] - a[1]) / len, (b[0] - a[0]) / len];
  return pts.every((p) => Math.abs(dot(sub(p, a), n)) <= 1e-4 * Math.max(1, len)) ? [[a, b]] : [];
}

/** A face's box, centre lines and straight edges, for edge, quarter and mirror snaps. */
export function faceGeom(f: FaceLoops): FaceGeom {
  const inMaterial = (p: P2) => insidePoly(p, f.outer) && !f.holes.some((h) => insidePoly(p, h));
  const onOuter = (p: P2) => f.outer.some((q) => Math.hypot(p[0] - q[0], p[1] - q[1]) < 1e-3);
  // the box follows the outline's longest straight edge (the frame's u for a round face)
  let axis: P2 = [1, 0];
  let longest = 0;
  for (const [a, b] of f.straight) {
    const len = Math.hypot(b[0] - a[0], b[1] - a[1]);
    if (len > longest + 1e-6 && onOuter(a) && onOuter(b)) [longest, axis] = [len, norm(sub(b, a))];
  }
  // one direction per line, so a face's axes don't depend on which way its edges run
  if (Math.abs(axis[1]) > Math.abs(axis[0])) axis = [-axis[1], axis[0]];
  if (axis[0] < 0) axis = [-axis[0], -axis[1]];
  const across: P2 = [-axis[1], axis[0]];
  const lo: P2 = [Infinity, Infinity];
  const hi: P2 = [-Infinity, -Infinity];
  for (const p of f.outer) {
    const s: P2 = [dot(p, axis), dot(p, across)];
    for (const k of [0, 1]) [lo[k], hi[k]] = [Math.min(lo[k], s[k]), Math.max(hi[k], s[k])];
  }
  const c = add(scale(axis, (lo[0] + hi[0]) / 2), scale(across, (lo[1] + hi[1]) / 2));
  const edges: FaceGeom["edges"] = [];
  for (const [a, b] of f.straight) {
    const len = Math.hypot(b[0] - a[0], b[1] - a[1]);
    const n: P2 = [-(b[1] - a[1]) / len, (b[0] - a[0]) / len];
    const mid = scale(add(a, b), 0.5);
    const eps = Math.min(0.01, len / 10);
    const left = inMaterial(add(mid, scale(n, eps)));
    if (left === inMaterial(add(mid, scale(n, -eps)))) continue; // not on this face's boundary
    edges.push({ a, b, out: left ? scale(n, -1) : n });
  }
  return { label: f.label, outer: f.outer, holes: f.holes, c, axes: [axis, across], half: [(hi[0] - lo[0]) / 2, (hi[1] - lo[1]) / 2], edges };
}

/** What to centre on in faces: rectangular and round holes, and round faces. */
export function faceTargets(fl: FaceLoops[]): SnapTarget[] {
  const out: SnapTarget[] = [];
  for (const f of fl) {
    for (const h of f.holes) {
      const t = classify(h, `hole in ${f.label}`);
      if (t) out.push(t);
    }
    const t = classify(f.outer, f.label);
    if (t?.kind === "circle") out.push(t);
  }
  return out;
}

/** Everything a sketch moved on `frame`'s plane snaps against. */
export function snapScene(d: MeshData | null, rows: SketchRow[], self: SketchRow, frame: PlaneFrame): SnapScene {
  return sceneFrom(d ? faceLoops(d, frame) : [], rows, self, frame);
}

/** `snapScene`, from the loops of the faces on the plane. */
export function sceneFrom(faces: FaceLoops[], rows: SketchRow[], self: SketchRow, frame: PlaneFrame): SnapScene {
  // A sketch under an extrude or cut leaves its own footprint in the face as
  // a hole: not something to centre on or sit flush with when it moves.
  const own = boxOf(self.regions.flatMap((r) => r.outer).map(([u, v]) => toFrame(frame, fromFrame(self.frame, [u, v]))));
  const same = (loop: P2[]) => {
    const b = boxOf(loop);
    return !!own && !!b && [0, 1].every((i) => [0, 1].every((k) => Math.abs(own[i][k] - b[i][k]) < 1e-2));
  };
  const fl = faces.map((f) => {
    const gone = f.holes.filter(same);
    if (!gone.length) return f;
    const onGone = (p: P2) => gone.some((h) => h.some((q) => Math.hypot(p[0] - q[0], p[1] - q[1]) < 1e-3));
    return { ...f, holes: f.holes.filter((h) => !same(h)), straight: f.straight.filter(([a, b]) => !(onGone(a) && onGone(b))) };
  });
  return {
    // a round face's centre comes from its circle (a radius guide), not its box
    targets: [...faceTargets(fl), ...sketchTargets(rows, self, frame)],
    faces: fl.map(faceGeom),
    partners: sketchPartners(rows, self, frame),
  };
}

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
function boxOf(pts: P2[]): [P2, P2] | null {
  if (!pts.length) return null;
  const lo: P2 = [Infinity, Infinity];
  const hi: P2 = [-Infinity, -Infinity];
  for (const p of pts) for (const k of [0, 1]) [lo[k], hi[k]] = [Math.min(lo[k], p[k]), Math.max(hi[k], p[k])];
  return [lo, hi];
}
function insidePoly(p: P2, poly: P2[]): boolean {
  let inside = false;
  for (let i = 0, j = poly.length - 1; i < poly.length; j = i++) {
    const [xi, yi] = poly[i];
    const [xj, yj] = poly[j];
    if (yi > p[1] !== yj > p[1] && p[0] < ((xj - xi) * (p[1] - yi)) / (yj - yi) + xi) inside = !inside;
  }
  return inside;
}
function dot3(a: V3, b: V3): number {
  return a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
}
function sub3(a: V3, b: V3): V3 {
  return [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
}
