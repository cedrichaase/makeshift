// Text plans for moving and rotating a body from the viewport (spec §13,
// design doc §4.3): append `move by: (…)` / `rotate axis: <a> angle: <v>`
// at the end of the body, or edit the trailing statement when it is already
// a move (or a rotate about the same axis). Pure, for tests and previews.

import type { TextChange } from "./editor";
import { formatLiteral } from "./numbers";

export type Axis = "x" | "y" | "z";

const NUM = String.raw`(-?\d+(?:\.\d+)?)(mm|cm|in)?`;
const MOVE = new RegExp(String.raw`^(\s*)move\s+by:\s*\(\s*${NUM}\s*,\s*${NUM}\s*,\s*${NUM}\s*\)\s*(?:#.*)?$`);
const ROTATE = /^(\s*)rotate\s+axis:\s*(x|y|z)\s+angle:\s*(-?\d+(?:\.\d+)?)(deg)?\s*(?:#.*)?$/;
const UNITS: Record<string, number> = { "": 1, mm: 1, cm: 10, in: 25.4 };

interface Lit {
  from: number;
  to: number;
  /** mm, or degrees for an angle. */
  value: number;
  unit: number;
}

export type Trailing =
  | { kind: "move"; from: number; to: number; parts: [Lit, Lit, Lit] }
  | { kind: "rotate"; from: number; to: number; axis: Axis; angle: Lit };

/**
 * The body's last statement line, if it is a `move by:` of three literals
 * or a `rotate axis: angle:` with a literal angle in degrees. `appendAt` is
 * the start of the line after the body's last statement.
 */
export function trailingStatement(doc: string, appendAt: number): Trailing | null {
  let end = appendAt;
  if (end > 0 && doc[end - 1] === "\n") end--;
  const from = doc.lastIndexOf("\n", end - 1) + 1;
  const line = doc.slice(from, end);
  const m = MOVE.exec(line);
  if (m) {
    let at = m[1].length;
    const parts = [0, 1, 2].map((i) => {
      const digits = m[2 + i * 2];
      const unit = m[3 + i * 2] ?? "";
      at = line.indexOf(digits + unit, at);
      const lit = { from: from + at, to: from + at + digits.length, value: Number(digits) * UNITS[unit], unit: UNITS[unit] };
      at += digits.length + unit.length;
      return lit;
    }) as [Lit, Lit, Lit];
    return { kind: "move", from, to: end, parts };
  }
  const r = ROTATE.exec(line);
  if (r) {
    const at = line.lastIndexOf(`${r[3]}${r[4] ?? ""}`);
    return {
      kind: "rotate",
      from,
      to: end,
      axis: r[2] as Axis,
      angle: { from: from + at, to: from + at + r[3].length, value: Number(r[3]), unit: 1 },
    };
  }
  return null;
}

const round2 = (v: number) => Math.round(v * 100) / 100;
const round1 = (v: number) => Math.round(v * 10) / 10;

/** An angle in degrees as written: rounded to 0.1°. */
export function formatAngle(deg: number): string {
  const s = round1(deg).toFixed(1).replace(/\.0$/, "");
  return s === "-0" ? "0" : s;
}

function removeLine(doc: string, t: { from: number; to: number }): TextChange[] {
  return [{ from: t.from, to: doc[t.to] === "\n" ? t.to + 1 : t.to, insert: "" }];
}

function append(doc: string, at: number, text: string): TextChange[] {
  const lead = at > 0 && doc[at - 1] !== "\n" ? "\n" : "";
  return [{ from: at, to: at, insert: `${lead}${text}\n` }];
}

/**
 * Move the body by `delta` (mm): edit a trailing `move` (removing it when
 * it comes back to zero), else append one. [] when nothing changes.
 */
export function planMove(doc: string, appendAt: number, indent: string, delta: [number, number, number]): TextChange[] {
  const d = delta.map(round2);
  if (d.every((v) => v === 0)) return [];
  const t = trailingStatement(doc, appendAt);
  if (t?.kind === "move") {
    const next = t.parts.map((p, i) => round2(p.value + d[i]));
    if (next.every((v) => v === 0)) return removeLine(doc, t);
    return t.parts
      .map((p, i) => ({ p, v: next[i] }))
      .filter(({ p, v }) => Math.abs(v - p.value) > 1e-9)
      .map(({ p, v }) => ({ from: p.from, to: p.to, insert: formatLiteral(v, p.unit) }));
  }
  return append(doc, appendAt, `${indent}move by: (${d.map((v) => formatLiteral(v, 1)).join(", ")})`);
}

/**
 * Rotate the body by `deltaDeg` about world axis `axis` (through the
 * origin, spec §7.1): edit a trailing rotate about the same axis (removing
 * it at 0°), else append one. [] when nothing changes.
 */
export function planRotate(doc: string, appendAt: number, indent: string, axis: Axis, deltaDeg: number): TextChange[] {
  const d = round1(deltaDeg);
  if (d === 0) return [];
  const t = trailingStatement(doc, appendAt);
  if (t?.kind === "rotate" && t.axis === axis) {
    const next = round1(t.angle.value + d);
    if (next === 0) return removeLine(doc, t);
    return [{ from: t.angle.from, to: t.angle.to, insert: formatAngle(next) }];
  }
  return append(doc, appendAt, `${indent}rotate axis: ${axis} angle: ${formatAngle(d)}deg`);
}

/** Snap a rotation (degrees): 15° detents, or 0.1° with `free` (Alt). */
export function snapAngle(deg: number, free: boolean): number {
  return free ? round1(deg) : Math.round(deg / 15) * 15;
}
