// Text plans for lines, points and locks in sketches (spec §13, design doc
// §5.2, §5.4–§5.6): chained `line` segments, dragging the literal (or `~`
// hint) that controls a point, rotating lines, slots and rectangles, and
// adding and removing lock constraints. Pure, so the same plan builds the
// preview source during a drag and the final edit.

import type { TextChange } from "./editor";
import { applyChanges } from "./edge-ops";
import type { EntityRow, LockRow, NumSpan, PointRow, RotRow, SketchRow } from "./mesh";
import { formatLiteral, parseLiteral } from "./numbers";
import { freshName } from "./sketch-text";

export type P2 = [number, number];
/** Map a position in the rendered source to the current document. */
export type MapPos = (pos: number, assoc: number) => number;
const same: MapPos = (p) => p;

export function r2(x: number): number {
  return Math.round(x * 100) / 100 + 0;
}
function r1(x: number): number {
  return Math.round(x * 10) / 10 + 0;
}
const n = (v: number) => formatLiteral(r2(v), 1);

/** `(x, y)`, or `~(x, y)` for a hint, rounded to 0.01 mm. */
export function pointText(p: P2, hint = false): string {
  return `${hint ? "~" : ""}(${n(p[0])}, ${n(p[1])})`;
}

/** An angle in degrees, rounded to 0.1°, as written after `==` or `angle:`. */
export function degText(deg: number): string {
  return `${formatLiteral(r1(deg), 1)}deg`;
}

// ---------------------------------------------------------------------------
// Drawing connected lines

/** The chain being drawn with the line tool. */
export interface Chain {
  first: P2;
  last: P2;
  /** Names of the chain's first and latest line; null before the first segment. */
  firstLine: string | null;
  lastLine: string | null;
  segments: number;
}

/**
 * The next segment of a chain (design doc §5.2): a named `line` whose
 * `from:` is the previous line's end. Closing writes `to: l1.start`.
 */
export function nextSegment(doc: string, chain: Chain, to: P2 | "close"): { name: string; text: string } {
  const name = freshName(doc, "l");
  const from = chain.lastLine ? `${chain.lastLine}.end` : pointText(chain.first);
  const end = to === "close" ? `${chain.firstLine}.start` : pointText(to);
  return { name, text: `${name} = line from: ${from} to: ${end}` };
}

// ---------------------------------------------------------------------------
// Angles

/** A line's angle against the sketch's u axis, degrees in (-180, 180]. */
export function lineAngle(a: P2, b: P2): number {
  return (Math.atan2(b[1] - a[1], b[0] - a[0]) * 180) / Math.PI;
}

/** The inside angle at `at` between the directions to `p` and `q`, degrees in [0, 180]. */
export function cornerAngle(at: P2, p: P2, q: P2): number {
  const u = [p[0] - at[0], p[1] - at[1]];
  const v = [q[0] - at[0], q[1] - at[1]];
  const c = (u[0] * v[0] + u[1] * v[1]) / Math.max(Math.hypot(u[0], u[1]) * Math.hypot(v[0], v[1]), 1e-300);
  return (Math.acos(Math.max(-1, Math.min(1, c))) * 180) / Math.PI;
}

/**
 * Snap a dragged angle (design doc §5.5): strong detents within 6° of
 * every right angle to the sketch axes and to `refs` (adjacent lines),
 * else 15° steps; `fine` gives 1° steps.
 */
export function snapAngle(deg: number, refs: number[], fine: boolean): number {
  if (fine) return norm(Math.round(deg));
  for (const base of [0, ...refs]) {
    const k = Math.round((deg - base) / 90);
    const t = base + k * 90;
    if (Math.abs(deg - t) < 6) return norm(r1(t));
  }
  return norm(Math.round(deg / 15) * 15);
}

function norm(deg: number): number {
  let d = deg % 360;
  if (d <= -180) d += 360;
  if (d > 180) d -= 360;
  return r1(d) + 0;
}

/** `a` plus `len` in direction `deg`. */
export function polar(a: P2, len: number, deg: number): P2 {
  const t = (deg * Math.PI) / 180;
  return [a[0] + len * Math.cos(t), a[1] + len * Math.sin(t)];
}

export function rotateAbout(p: P2, c: P2, deg: number): P2 {
  const t = (deg * Math.PI) / 180;
  const [x, y] = [p[0] - c[0], p[1] - c[1]];
  return [c[0] + x * Math.cos(t) - y * Math.sin(t), c[1] + x * Math.sin(t) + y * Math.cos(t)];
}

// ---------------------------------------------------------------------------
// Which literal controls a point

/** The label holding an entity's start (0) or end (1). */
function labelFor(e: EntityRow, end: number): string {
  if (e.kind === "line" || e.kind === "slot" || e.kind === "arc") return end === 0 ? "from" : "to";
  return "at";
}

export type Control = { entity: number; point: PointRow } | { note: string };

/**
 * The point label whose literal (or hint) places an entity's start or end
 * (spec §13 "Drag a sketch point"). References to another line's end
 * (`from: l1.end`) are followed to that line's `to:`; anything else
 * computed says so.
 */
export function controller(row: SketchRow, entity: number, end: number, text: (s: { from: number; to: number }) => string): Control {
  const ents = row.entities ?? [];
  for (let depth = 0; depth < 32; depth++) {
    const e = ents[entity];
    if (!e) return { note: "the sketch changed: try again" };
    const label = labelFor(e, end);
    const p = e.points.find((q) => q.label === label);
    if (!p) return { note: `the ${e.kind}'s \`${label}:\` is not written: change it in code` };
    if (p.x && p.y) return { entity, point: p };
    const src = text(p.span).trim();
    const m = /^([A-Za-z_]\w*)\.(start|end)$/.exec(src);
    const next = m ? ents.findIndex((o) => o.name === m[1] && ["line", "arc", "slot"].includes(o.kind)) : -1;
    if (!m || next < 0) return { note: `\`${label}: ${src}\` is computed: change it in code` };
    entity = next;
    end = m[2] === "start" ? 0 : 1;
  }
  return { note: "the points refer to each other in a loop" };
}

/** Rewrite a point label's literals to `p`; null if the source changed under them. */
export function setPoint(doc: string, point: PointRow, p: P2, mapPos: MapPos = same): TextChange[] | null {
  const out: TextChange[] = [];
  for (const [lit, v] of [
    [point.x, p[0]],
    [point.y, p[1]],
  ] as [NumSpan | null, number][]) {
    if (!lit) return null;
    const from = mapPos(lit.from, 1);
    const to = mapPos(lit.to, -1);
    if (parseLiteral(doc.slice(from, to)) === null) return null;
    const text = formatLiteral(r2(v), lit.unit_mm);
    if (text !== doc.slice(from, to)) out.push({ from, to, insert: text });
  }
  return out;
}

/** Move an entity's start or end to `p` (spec §13): the plan, or why it can't. */
export function planPointMove(
  doc: string,
  row: SketchRow,
  entity: number,
  end: number,
  p: P2,
  text: (s: { from: number; to: number }) => string,
  mapPos: MapPos = same,
): TextChange[] | { note: string } {
  const c = controller(row, entity, end, text);
  if ("note" in c) return c;
  return setPoint(doc, c.point, p, mapPos) ?? { note: "the sketch was edited since the last render: try again" };
}

/** Rewrite a rectangle's `angle:` (or insert one), rounded to 0.1°. */
export function planRectAngle(doc: string, rot: RotRow, deg: number, mapPos: MapPos = same): TextChange[] | null {
  const d = norm(deg);
  if (!rot.angle) {
    const at = mapPos(rot.insert_at, -1);
    return [{ from: at, to: at, insert: ` angle: ${degText(d)}` }];
  }
  const from = mapPos(rot.angle.from, 1);
  const to = mapPos(rot.angle.to, -1);
  if (parseLiteral(doc.slice(from, to)) === null) return null;
  const per = rot.angle.unit_mm;
  const text = per === 1 ? formatLiteral(r1(d), 1) : String(Number((d / per).toFixed(4)));
  return [{ from, to, insert: text }];
}

// ---------------------------------------------------------------------------
// Locks (design doc §5.6)

export type LockKind = LockRow["kind"];
export interface LockSpec {
  kind: LockKind;
  lines: string[];
  /** mm for a length, degrees for an angle or a corner. */
  value?: number;
}

export function lockStatement(l: LockSpec): string {
  const [a, b] = l.lines;
  switch (l.kind) {
    case "length":
      return `constrain ${a}.length == ${n(l.value ?? 0)}`;
    case "horizontal":
    case "vertical":
      return `constrain ${l.kind}(${a})`;
    case "angle":
      return `constrain ${a}.angle == ${degText(l.value ?? 0)}`;
    case "perpendicular":
      return `constrain perpendicular(${a}, ${b})`;
    case "corner":
      return `constrain corner(${a}, ${b}) == ${degText(l.value ?? 0)}`;
  }
}

/** The lock for a line's angle (horizontal at 0° and 180°, vertical at ±90°, else `l.angle == v`). */
export function angleLock(line: string, deg: number): LockSpec {
  const m = ((r1(deg) % 180) + 180) % 180;
  if (m < 0.05 || m > 179.95) return { kind: "horizontal", lines: [line] };
  if (Math.abs(m - 90) < 0.05) return { kind: "vertical", lines: [line] };
  return { kind: "angle", lines: [line], value: r1(deg) };
}

/** The lock for the corner between two chained lines (perpendicular at 90°). */
export function cornerLock(a: string, b: string, deg: number): LockSpec {
  return Math.abs(r1(deg) - 90) < 0.05 ? { kind: "perpendicular", lines: [a, b] } : { kind: "corner", lines: [a, b], value: r1(deg) };
}

const FAMILY: Record<LockKind, string> = {
  length: "length",
  horizontal: "angle",
  vertical: "angle",
  angle: "angle",
  perpendicular: "corner",
  corner: "corner",
};

/** The constraint (index into `row.constraints`) locking the same dimension as `spec`, if any. */
export function findLock(row: SketchRow, family: "length" | "angle" | "corner", lines: string[]): number {
  return (row.constraints ?? []).findIndex(
    (c) =>
      !!c.lock &&
      FAMILY[c.lock.kind] === family &&
      c.lock.lines.length === lines.length &&
      (c.lock.lines.every((l, i) => l === lines[i]) || (lines.length === 2 && c.lock.lines[0] === lines[1] && c.lock.lines[1] === lines[0])),
  );
}

/** Entity indices of the line chain containing `entity`: lines joined by `.start` / `.end` references. */
export function chainOf(row: SketchRow, entity: number, text: (s: { from: number; to: number }) => string): number[] {
  const ents = row.entities ?? [];
  const adj = new Map<number, Set<number>>();
  const link = (a: number, b: number) => {
    if (!adj.has(a)) adj.set(a, new Set());
    if (!adj.has(b)) adj.set(b, new Set());
    adj.get(a)!.add(b);
    adj.get(b)!.add(a);
  };
  ents.forEach((e, i) => {
    if (e.kind !== "line") return;
    for (const p of e.points) {
      if (p.x) continue;
      const m = /^([A-Za-z_]\w*)\.(start|end)$/.exec(text(p.span).trim());
      const j = m ? ents.findIndex((o) => o.name === m[1] && o.kind === "line") : -1;
      if (j >= 0 && j !== i) link(i, j);
    }
  });
  const seen = new Set([entity]);
  const todo = [entity];
  while (todo.length) for (const j of adj.get(todo.pop()!) ?? []) if (!seen.has(j)) (seen.add(j), todo.push(j));
  return [...seen].sort((a, b) => a - b);
}

/**
 * Lock a dimension (spec §13): append the `constrain` line at the end of
 * the sketch and turn the free end points of the chain(s) of the locked
 * lines into `~` hints; the chain's first point stays plain. `lines` are
 * entity indices of the locked lines.
 */
export function planLock(
  doc: string,
  row: SketchRow,
  spec: LockSpec,
  lines: number[],
  text: (s: { from: number; to: number }) => string,
  mapPos: MapPos = same,
): TextChange[] {
  const at = mapPos(row.append_at, -1);
  const lead = at > 0 && doc[at - 1] !== "\n" ? "\n" : "";
  const out: TextChange[] = [{ from: at, to: at, insert: `${lead}${row.indent}${lockStatement(spec)}\n` }];
  const chain = new Set(lines.flatMap((l) => chainOf(row, l, text)));
  const first = Math.min(...chain);
  for (const i of chain) {
    for (const p of row.entities![i].points) {
      if (!p.x || p.hint || (i === first && p.label === "from")) continue;
      const pos = mapPos(p.span.from, 1);
      out.push({ from: pos, to: pos, insert: "~" });
    }
  }
  return out;
}

/** Change a lock's literal value (typing into a locked label); null if it has none. */
export function planLockValue(doc: string, lock: LockRow, value: number, mapPos: MapPos = same): TextChange[] | null {
  if (!lock.value || lock.driven) return null;
  const from = mapPos(lock.value.from, 1);
  const to = mapPos(lock.value.to, -1);
  if (parseLiteral(doc.slice(from, to)) === null) return null;
  const angle = lock.kind === "angle" || lock.kind === "corner";
  const per = lock.value.unit_mm;
  const insert = !angle ? formatLiteral(r2(value), per) : per === 1 ? formatLiteral(r1(value), 1) : String(Number((value / per).toFixed(4)));
  return [{ from, to, insert }];
}

/** The start of `pos`'s line and the start of the next line (or the end). */
function lineOf(doc: string, from: number, to: number): [number, number] {
  const a = doc.lastIndexOf("\n", from - 1) + 1;
  const nl = doc.indexOf("\n", to);
  return [a, nl < 0 ? doc.length : nl + 1];
}

/**
 * Unlock (spec §13): remove that `constrain` line. When it was the last
 * one, every hint becomes a plain value again, written as its solved
 * position so nothing moves.
 */
export function planUnlock(doc: string, row: SketchRow, index: number, mapPos: MapPos = same): TextChange[] {
  const c = row.constraints![index];
  const [a, b] = lineOf(doc, mapPos(c.span.from, 1), mapPos(c.span.to, -1));
  const out: TextChange[] = [{ from: a, to: b, insert: "" }];
  if ((row.constraints ?? []).length > 1) return out;
  const tildes = new Set<number>();
  for (const h of row.hints ?? []) {
    if (!h.lit) continue;
    const from = mapPos(h.lit.from, 1);
    const to = mapPos(h.lit.to, -1);
    const v = formatLiteral(r2(h.value), h.lit.unit_mm);
    if (v !== doc.slice(from, to)) out.push({ from, to, insert: v });
    let k = from - 1;
    while (k >= 0 && /[\s(]/.test(doc[k])) k--;
    if (doc[k] === "~") tildes.add(k);
  }
  // `~(x, y)`: the tilde sits before the tuple, which the scan from `y` doesn't reach
  for (const e of row.entities ?? []) for (const p of e.points) if (p.hint) tildes.add(mapPos(p.span.from, 1));
  for (const k of tildes) if (doc[k] === "~") out.push({ from: k, to: k + 1, insert: "" });
  return out;
}

/**
 * Rewrite every hint to its solved value, rounded (spec §13: after a drag
 * in a constrained sketch the text says what the picture shows).
 */
export function planSettleHints(doc: string, row: SketchRow, mapPos: MapPos = same): TextChange[] {
  const out: TextChange[] = [];
  for (const h of row.hints ?? []) {
    if (!h.lit) continue;
    const from = mapPos(h.lit.from, 1);
    const to = mapPos(h.lit.to, -1);
    const v = formatLiteral(r2(h.value), h.lit.unit_mm);
    if (parseLiteral(doc.slice(from, to)) !== null && v !== doc.slice(from, to)) out.push({ from, to, insert: v });
  }
  return out;
}

/** A lazy binding for an unnamed entity (spec §13): insert `name = ` at the start of its statement. */
export function planName(doc: string, e: EntityRow, name: string, mapPos: MapPos = same): TextChange[] | null {
  const p = e.points[0];
  if (!p) return null;
  const at = doc.lastIndexOf("\n", mapPos(p.span.from, 1) - 1) + 1;
  let k = at;
  while (doc[k] === " " || doc[k] === "\t") k++;
  return [{ from: k, to: k, insert: `${name} = ` }];
}

/** Points the constraints leave free (design doc §5.4: drawn as small arrows). */
export function freePoints(row: SketchRow, text: (s: { from: number; to: number }) => string): P2[] {
  const free = new Set((row.hints ?? []).filter((h) => h.free && h.lit).map((h) => h.lit!.from));
  if (!free.size) return [];
  const out: P2[] = [];
  (row.entities ?? []).forEach((e, i) => {
    e.ends.slice(0, e.kind === "rect" ? 0 : 2).forEach((p, end) => {
      const c = controller(row, i, end, text);
      if ("point" in c && (free.has(c.point.x!.from) || free.has(c.point.y!.from))) out.push(p);
    });
  });
  return out.filter((p, i) => out.findIndex((q) => Math.hypot(q[0] - p[0], q[1] - p[1]) < 1e-6) === i);
}

// ---------------------------------------------------------------------------
// Composing two plans

/**
 * One set of changes to `doc` doing `first`, then `second` (which is
 * relative to the text after `first`). Overlapping and touching changes are
 * merged, the rest stay apart, so the edit stays minimal.
 */
export function composeChanges(doc: string, first: TextChange[], second: TextChange[]): TextChange[] {
  const mid = applyChanges(doc, first);
  const c1 = [...first].sort((a, b) => a.from - b.from);
  let shift = 0;
  const placed = c1.map((c) => {
    const p = { from: c.from, to: c.to, mFrom: c.from + shift, mTo: c.from + shift + c.insert.length };
    shift += c.insert.length - (c.to - c.from);
    return p;
  });
  const spans = [...placed.map((p) => [p.mFrom, p.mTo]), ...second.map((c) => [c.from, c.to])].sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  const groups: [number, number][] = [];
  for (const [a, b] of spans) {
    const g = groups[groups.length - 1];
    if (g && a <= g[1]) g[1] = Math.max(g[1], b);
    else groups.push([a, b]);
  }
  const back = (m: number, start: boolean): number => {
    let d = 0;
    for (const p of placed) {
      if (m < p.mFrom) break;
      if (m <= p.mTo) return start ? p.from : p.to;
      d += p.mTo - p.mFrom - (p.to - p.from);
    }
    return m - d;
  };
  return groups.map(([a, b]) => {
    const inside = second.filter((c) => c.from >= a && c.to <= b).map((c) => ({ from: c.from - a, to: c.to - a, insert: c.insert }));
    return { from: back(a, true), to: back(b, false), insert: applyChanges(mid.slice(a, b), inside) };
  });
}
