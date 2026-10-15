// Text plans for sketching from the viewport (spec §13, design doc §5): new
// sketch blocks, shapes added to them, and the extrude / cut that turns a
// sketch into material. Pure, so the same plan builds the preview source
// during a drag and the final edit.

import type { TextChange } from "./editor";
import { formatLiteral } from "./numbers";

/** A shape drawn in sketch coordinates (mm). */
export type Shape =
  | { kind: "rect"; center: [number, number]; size: [number, number] }
  | { kind: "circle"; center: [number, number]; d: number }
  /** `tip`: the point's direction in degrees from +u, a quarter turn (spec §6.3). */
  | { kind: "teardrop"; center: [number, number]; d: number; tip: number };

const n = (v: number) => formatLiteral(v, 1);

/** The entity statement for a shape (spec §6.3). */
export function shapeLine(s: Shape): string {
  const at = `(${n(s.center[0])}, ${n(s.center[1])})`;
  if (s.kind === "rect") return `rect at: ${at} size: (${n(s.size[0])}, ${n(s.size[1])})`;
  if (s.kind === "circle") return `circle at: ${at} d: ${n(s.d)}`;
  // `tip:` only when it isn't the default, +v (90deg)
  return `teardrop at: ${at} d: ${n(s.d)}${s.tip === 90 ? "" : ` tip: ${n(s.tip)}deg`}`;
}

/** Sizes an imported drawing keeps as they are; outside this it is scaled to {@link SVG_FIT} mm. */
const SVG_KEEP: [number, number] = [5, 200];
const SVG_FIT = 50;

/**
 * The `svg` statement for an imported file (spec §6.3), centred on the
 * plane's origin. It keeps the file's own size (`size`, mm) when that is a
 * plausible part size; otherwise (an icon drawn in pixels, a poster) its
 * longer side is scaled to 50 mm with `w:` or `h:`.
 */
export function svgStatement(literal: string, size: [number, number]): string {
  const [w, h] = size;
  const long = Math.max(w, h);
  if (long >= SVG_KEEP[0] && long <= SVG_KEEP[1]) return `svg ${literal}`;
  return `svg ${literal} ${w >= h ? "w" : "h"}: ${SVG_FIT}`;
}

/** `prefix1`, `prefix2`, … : the first not used as a word anywhere in `doc`. */
export function freshName(doc: string, prefix: string): string {
  for (let i = 1; ; i++) {
    const name = `${prefix}${i}`;
    if (!new RegExp(`\\b${name}\\b`).test(doc)) return name;
  }
}

/** Where a new sketch goes. */
export type SketchTarget =
  | {
      kind: "face";
      /** The `sketch on:` reference and its lazy bindings. */
      reference: string;
      bindings: { at: number; text: string }[];
      /** The face's body: where the block is appended (spec §13). */
      appendAt: number;
      indent: string;
    }
  /** The bed (`xy`) or another datum plane (spec §6.2). */
  | { kind: "bed"; plane?: DatumPlane };

export type DatumPlane = "xy" | "xz" | "yz";

/**
 * A shape, or statements already written out (a chained `line`; a freehand
 * shape's lines and lock, one per line), each line indented and ended.
 */
function entityLines(shape: Shape | string, indent: string): string {
  const text = typeof shape === "string" ? shape : shapeLine(shape);
  return text
    .split("\n")
    .map((l) => `${indent}${l}\n`)
    .join("");
}

/** A new named sketch holding one shape: in the face's body, or at the end of the file on a datum plane. */
export function planNewSketch(doc: string, target: SketchTarget, name: string, shape: Shape | string): TextChange[] {
  if (target.kind === "bed") {
    const tail = doc.length === 0 ? "" : doc.endsWith("\n\n") ? "" : doc.endsWith("\n") ? "\n" : "\n\n";
    return [{ from: doc.length, to: doc.length, insert: `${tail}sketch ${name} on: ${target.plane ?? "xy"}\n${entityLines(shape, "  ")}` }];
  }
  const at = target.appendAt;
  const lead = at > 0 && doc[at - 1] !== "\n" ? "\n" : "";
  const block = `${lead}${target.indent}sketch ${name} on: ${target.reference}\n${entityLines(shape, `${target.indent}  `)}`;
  const out: TextChange[] = [{ from: at, to: at, insert: block }];
  for (const b of target.bindings) out.push({ from: b.at, to: b.at, insert: b.text });
  return out;
}

/** One more shape at the end of an existing sketch block. */
export function planAddShape(doc: string, appendAt: number, indent: string, shape: Shape | string): TextChange[] {
  const lead = appendAt > 0 && doc[appendAt - 1] !== "\n" ? "\n" : "";
  return [{ from: appendAt, to: appendAt, insert: `${lead}${entityLines(shape, indent)}` }];
}

/** What dragging a sketch region along its normal makes (spec §13). */
export type Solid =
  | { kind: "extrude"; by: number }
  | { kind: "cut"; depth: number | "through" };

export function solidLine(sketch: string, s: Solid): string {
  return s.kind === "extrude"
    ? `extrude ${sketch} by: ${n(s.by)}`
    : `cut ${sketch} depth: ${s.depth === "through" ? "through" : n(s.depth)}`;
}

/**
 * Extrude or cut a sketch that lives in a body: a statement at the end of
 * the body. A top-level sketch (on the bed) becomes a new body instead.
 */
export function planSolid(
  doc: string,
  sketch: string,
  s: Solid,
  where: { kind: "body"; appendAt: number; indent: string } | { kind: "new-body"; name: string },
): TextChange[] {
  if (where.kind === "new-body") {
    const tail = doc.endsWith("\n\n") ? "" : doc.endsWith("\n") ? "\n" : "\n\n";
    return [{ from: doc.length, to: doc.length, insert: `${tail}body ${where.name}\n  ${solidLine(sketch, s)}\n` }];
  }
  const lead = where.appendAt > 0 && doc[where.appendAt - 1] !== "\n" ? "\n" : "";
  return [{ from: where.appendAt, to: where.appendAt, insert: `${lead}${where.indent}${solidLine(sketch, s)}\n` }];
}

/**
 * Drag distance along the sketch normal → what to write. Out of the material
 * extrudes; into it cuts (only possible on a face), and reaching the far side
 * (`thickness`) snaps to `through`. Values snap to `grid`; under half a step
 * is nothing.
 */
export function solidFor(travel: number, grid: number, onFace: boolean, thickness: number): Solid | null {
  const v = Math.round(Math.abs(travel) / grid) * grid;
  const r = Math.round(v * 100) / 100;
  if (r <= 0) return null;
  if (travel > 0) return { kind: "extrude", by: r };
  if (!onFace) return null;
  return r >= thickness - 1e-6 ? { kind: "cut", depth: "through" } : { kind: "cut", depth: r };
}

/** Point in polygon (even–odd), for picking sketch regions. */
export function insidePolygon(p: [number, number], poly: [number, number][]): boolean {
  let inside = false;
  for (let i = 0, j = poly.length - 1; i < poly.length; j = i++) {
    const [xi, yi] = poly[i];
    const [xj, yj] = poly[j];
    if (yi > p[1] !== yj > p[1] && p[0] < ((xj - xi) * (p[1] - yi)) / (yj - yi) + xi) inside = !inside;
  }
  return inside;
}

/** Snap a sketch coordinate to the grid (0 = 0.01 mm). */
export function snap(v: number, grid: number): number {
  const step = grid > 0 ? grid : 0.01;
  return Math.round(Math.round(v / step) * step * 100) / 100 + 0;
}

/** Rectangle from two corners; null if it is too thin to mean anything. */
export function rectFrom(a: [number, number], b: [number, number], min: number): Shape | null {
  const w = Math.abs(b[0] - a[0]);
  const h = Math.abs(b[1] - a[1]);
  if (w < min || h < min) return null;
  return { kind: "rect", center: [r2((a[0] + b[0]) / 2), r2((a[1] + b[1]) / 2)], size: [r2(w), r2(h)] };
}

/** Circle from its centre and a point on the rim (the diameter snaps to `grid`). */
export function circleFrom(c: [number, number], rim: [number, number], grid: number, min: number): Shape | null {
  const d = snap(2 * Math.hypot(rim[0] - c[0], rim[1] - c[1]), grid);
  return d < min ? null : { kind: "circle", center: c, d };
}

/** Teardrop from its centre and a point on the rim, like {@link circleFrom}, its point towards `tip` (degrees). */
export function teardropFrom(c: [number, number], rim: [number, number], grid: number, min: number, tip: number): Shape | null {
  const s = circleFrom(c, rim, grid, min);
  return s?.kind === "circle" ? { kind: "teardrop", center: s.center, d: s.d, tip } : null;
}

/** The quarter turn (0, 90, 180 or -90 degrees from +u) nearest the direction `dir`; 90 (+v) for none. */
export function quarterTip(dir: [number, number]): number {
  if (Math.hypot(dir[0], dir[1]) < 1e-9) return 90;
  const q = Math.round(Math.atan2(dir[1], dir[0]) / (Math.PI / 2));
  return q === 2 || q === -2 ? 180 : q * 90 + 0;
}

/**
 * The tip a new teardrop gets on a plane (the sketch frame's `u` and `v` in
 * world coordinates): the quarter turn nearest world up (+z), so a hole
 * drawn on a side of a part printed as modelled needs no support; +v (the
 * default, 90deg) on a plane that faces up or down.
 */
export function defaultTip(u: [number, number, number], v: [number, number, number]): number {
  const [du, dv] = [u[2], v[2]];
  return Math.hypot(du, dv) < 0.1 ? 90 : quarterTip([du, dv]);
}

/**
 * A teardrop's outline (spec §6.3), closed: the circle of diameter `d`
 * round `c`, and two sides tangent to it meeting at the point, `r /
 * sin(angle)` from the centre towards `tip` (degrees). `n` steps on the arc.
 */
export function teardropOutline(c: [number, number], d: number, tip: number, angle = 45, n = 48): [number, number][] {
  const r = d / 2;
  const t = (tip * Math.PI) / 180;
  const a = (angle * Math.PI) / 180;
  // the sides touch the circle where their normal points at the centre
  const side = Math.PI / 2 - a;
  const at = (dir: number, k: number): [number, number] => [c[0] + k * Math.cos(dir), c[1] + k * Math.sin(dir)];
  const pts: [number, number][] = [];
  // from one tangent point the long way round to the other, then the point
  for (let i = 0; i <= n; i++) pts.push(at(t + side + (i / n) * (2 * Math.PI - 2 * side), r));
  pts.push(at(t, r / Math.sin(a)), pts[0]);
  return pts;
}

function r2(x: number): number {
  return Math.round(x * 100) / 100 + 0;
}
