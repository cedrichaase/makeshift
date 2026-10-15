// Typing a selected sketch's size (design doc §6.1): labels beside the
// shape (w and h for a rectangle, ⌀ for a circle). With the sketch
// selected, just start typing: the digits go to the first label, Tab moves
// to the next, Enter writes the values, Esc cancels. Clicking a label edits
// it too. Values are checked by a preview render before they are written.

import { Vector3 } from "three/webgpu";
import type { TextChange } from "./editor";
import { applyChanges } from "./edge-ops";
import { parseValue } from "./edge-tool";
import type { SketchRow, SketchShape } from "./mesh";
import { MIN_MM, formatLiteral, parseLiteral } from "./numbers";
import type { PreviewResult } from "./preview-loop";
import type { P2 } from "./sketch-snap";
import { insidePolygon } from "./sketch-text";
import type { Viewport } from "./viewport";

export interface SketchDimsDeps {
  viewport: Viewport;
  container: HTMLElement;
  doc(): string;
  /** Map a position in the last rendered source to the current document. */
  mapPos(pos: number, assoc: number): number;
  apply(changes: TextChange[]): void;
  preview(source: string): Promise<PreviewResult>;
  restore(): void;
  status(text: string, error?: boolean): void;
}

/** The shape whose size is typed: the only one, or the smallest one under `at`. */
export function pickShape(shapes: SketchShape[], at: P2 | null): number | null {
  if (shapes.length === 1) return 0;
  if (!at) return null;
  let best: number | null = null;
  let area = Infinity;
  shapes.forEach((s, i) => {
    const inside = s.kind === "rect" ? insidePolygon(at, s.corners) : Math.hypot(at[0] - s.center[0], at[1] - s.center[1]) <= s.r;
    const a = s.kind === "rect" ? polyArea(s.corners) : Math.PI * s.r * s.r;
    if (inside && a < area) [best, area] = [i, a];
  });
  return best;
}

/** The shape's current dimensions in mm: [w, h] for a rectangle, [d] for a circle. */
export function shapeDims(s: SketchShape): number[] {
  if (s.kind === "circle") return [round2(2 * s.r)];
  const [a, b, c] = s.corners;
  return [round2(Math.hypot(b[0] - a[0], b[1] - a[1])), round2(Math.hypot(c[0] - b[0], c[1] - b[1]))];
}

/**
 * Rewrite a shape's size literals to `dims` (mm, as from {@link shapeDims});
 * null if the source changed under them since the render.
 */
export function planResize(doc: string, s: SketchShape, dims: number[], mapPos: (pos: number, assoc: number) => number): TextChange[] | null {
  const out: TextChange[] = [];
  for (const [i, n] of (s.size ?? []).entries()) {
    const v = round2(s.kind === "circle" && s.radius ? dims[i] / 2 : dims[i]);
    if (Math.abs(v - n.value_mm) < 0.005) continue;
    const from = mapPos(n.from, 1);
    const to = mapPos(n.to, -1);
    if (parseLiteral(doc.slice(from, to)) === null) return null;
    out.push({ from, to, insert: formatLiteral(v, n.unit_mm) });
  }
  return out;
}

/**
 * Where a shape's size labels go before they are pushed out: a rectangle's
 * bottom and right edge midpoints; a circle's rim at its lower right, a
 * teardrop's that far round from its point (lower right when it points up).
 */
export function labelSpots(s: SketchShape): P2[] {
  if (s.kind === "rect") return [mid(s.corners[0], s.corners[1]), mid(s.corners[1], s.corners[2])];
  const a = (s.tip ?? Math.PI / 2) + (5 * Math.PI) / 4;
  return [[s.center[0] + s.r * Math.cos(a), s.center[1] + s.r * Math.sin(a)]];
}

export class SketchDims {
  private readonly d: SketchDimsDeps;
  private readonly labels: HTMLElement[];
  private row: SketchRow | null = null;
  private shape: SketchShape | null = null;
  private inputs: HTMLInputElement[] = [];
  private busy = false;

  constructor(d: SketchDimsDeps) {
    this.d = d;
    this.labels = [0, 1].map((i) => {
      const l = document.createElement("div");
      l.className = "dim-label sketch-dim";
      l.hidden = true;
      l.addEventListener("pointerdown", (e) => {
        e.stopPropagation();
        if (!this.editing) {
          e.preventDefault();
          this.edit(i);
        }
      });
      return l;
    });
    d.container.append(...this.labels);
    d.viewport.frameHooks.push(() => this.place());
    window.addEventListener("keydown", (e) => {
      if (!this.shape || this.editing || document.activeElement !== document.body) return;
      if (e.metaKey || e.ctrlKey || e.altKey || !/^[0-9.+-]$/.test(e.key)) return;
      e.preventDefault();
      this.edit(0, e.key);
    });
  }

  get editing(): boolean {
    return this.inputs.length > 0;
  }

  /** Show the labels of one shape of a sketch (null hides them). Keeps an edit in progress on the same shape. */
  show(row: SketchRow | null, at: P2 | null): void {
    const i = row ? pickShape(row.shapes ?? [], at) : null;
    const shape = row && i !== null ? row.shapes![i] : null;
    if (this.editing && shape && this.shape && sameShape(shape, this.shape)) {
      this.row = row;
      this.place();
      return;
    }
    this.stop();
    this.row = shape ? row : null;
    this.shape = shape;
    this.render();
    this.place();
  }

  private render(): void {
    const s = this.shape;
    const dims = s ? shapeDims(s) : [];
    this.labels.forEach((l, i) => {
      l.hidden = i >= dims.length;
      if (l.hidden) return;
      l.textContent = `${s!.kind === "circle" ? "⌀ " : ""}${formatLiteral(dims[i], 1)} mm`;
      l.title = s!.size?.length ? "type to change (Tab: next, Enter: write)" : (s!.size_note ?? "");
      l.classList.toggle("driven", !s!.size?.length);
    });
  }

  /** Turn the labels into inputs and focus one; `typed` replaces its value. */
  private edit(focus: number, typed?: string): void {
    const s = this.shape;
    if (!s) return;
    if (!s.size?.length) return this.d.status(`can't size ${this.row?.name ?? "the sketch"} here: ${s.size_note ?? "it is computed"}`, true);
    const dims = shapeDims(s);
    this.inputs = dims.map((v, i) => {
      const input = document.createElement("input");
      input.type = "text";
      input.inputMode = "decimal";
      input.size = 6;
      input.value = formatLiteral(v, 1);
      input.addEventListener("keydown", (e) => {
        e.stopPropagation();
        if (e.key === "Enter") {
          e.preventDefault();
          void this.commit();
        } else if (e.key === "Escape") {
          e.preventDefault();
          this.stop();
        } else if (e.key === "Tab" && this.inputs.length > 1) {
          e.preventDefault();
          const next = this.inputs[(i + (e.shiftKey ? this.inputs.length - 1 : 1)) % this.inputs.length];
          next.focus();
          next.select();
        }
      });
      input.addEventListener("focusout", (e) => {
        if (!this.inputs.includes(e.relatedTarget as HTMLInputElement) && !this.busy) this.stop();
      });
      const l = this.labels[i];
      l.replaceChildren(...(s.kind === "circle" ? ["⌀ "] : []), input, " mm");
      l.classList.add("editing");
      return input;
    });
    const f = this.inputs[focus];
    f.focus();
    if (typed !== undefined) f.value = typed;
    else f.select();
    this.place();
  }

  /** Leave editing without writing anything. */
  private stop(): void {
    if (!this.editing) return;
    const inputs = this.inputs;
    this.inputs = [];
    for (const l of this.labels) l.classList.remove("editing");
    if (inputs.some((i) => i === document.activeElement)) (document.activeElement as HTMLElement).blur();
    this.render();
    this.place();
  }

  private async commit(): Promise<void> {
    const s = this.shape;
    if (!s) return;
    const now = shapeDims(s);
    const dims: number[] = [];
    for (const [i, input] of this.inputs.entries()) {
      const v = parseValue(input.value, now[i]);
      if (v === null || v < MIN_MM) {
        input.select();
        return this.d.status(`not a size: ${input.value}`, true);
      }
      dims.push(v);
    }
    const doc = this.d.doc();
    const plan = planResize(doc, s, dims, this.d.mapPos);
    if (!plan) return this.d.status(`${this.row?.name ?? "the sketch"} was edited since the last render: try again`, true);
    const what = s.kind === "circle" ? `⌀ ${formatLiteral(dims[0], 1)} mm` : `${formatLiteral(dims[0], 1)} × ${formatLiteral(dims[1], 1)} mm`;
    if (!plan.length) return this.stop();
    this.busy = true;
    const res = await this.d.preview(applyChanges(doc, plan));
    this.busy = false;
    if (!res.ok) {
      this.d.restore();
      if (!res.stale) this.d.status(`${what}: ${res.message ?? "does not evaluate"}`, true);
      this.inputs[0]?.focus();
      return;
    }
    if (this.d.doc() !== doc) return this.d.status(`${this.row?.name ?? "the sketch"} was edited meanwhile: try again`, true);
    this.stop();
    this.d.apply(plan);
  }

  /** Beside a rectangle's bottom and right edges, or off a circle's rim, pushed away from its centre. */
  private place(): void {
    const s = this.shape;
    const row = this.row;
    if (!s || !row) return;
    const f = row.frame;
    const world = (p: P2) => new Vector3(...f.origin).addScaledVector(new Vector3(...f.u), p[0]).addScaledVector(new Vector3(...f.v), p[1]);
    const v = this.d.viewport;
    const box = this.d.container.getBoundingClientRect();
    const centre = v.toClient(world(s.center));
    const spots = labelSpots(s);
    spots.forEach((p, i) => {
      const m = v.toClient(world(p));
      let dx = m.x - centre.x;
      let dy = m.y - centre.y;
      const len = Math.hypot(dx, dy);
      if (len < 1) [dx, dy] = i === 0 ? [0, 1] : [1, 0];
      else [dx, dy] = [dx / len, dy / len];
      const l = this.labels[i];
      l.style.left = `${m.x - box.left + dx * 22}px`;
      l.style.top = `${m.y - box.top + dy * 22}px`;
    });
  }
}

function sameShape(a: SketchShape, b: SketchShape): boolean {
  return a.kind === b.kind && a.size?.[0]?.from === b.size?.[0]?.from;
}

function mid(a: P2, b: P2): P2 {
  return [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2];
}

function polyArea(p: P2[]): number {
  let a = 0;
  for (let i = 0; i < p.length; i++) {
    const [x0, y0] = p[i];
    const [x1, y1] = p[(i + 1) % p.length];
    a += x0 * y1 - x1 * y0;
  }
  return Math.abs(a) / 2;
}

function round2(x: number): number {
  return Math.round(x * 100) / 100 + 0;
}
