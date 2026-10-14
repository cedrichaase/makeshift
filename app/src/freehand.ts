// Freehand tool (design doc §5.2, ADR 0005): a stroke drawn on a face or
// the bed becomes the shape it looks like.
//
// - The stroke is never written: it is input, like a drag in progress.
//   Lifting the pointer asks `makeshift-freehand` (the `freehand` command)
//   what it could be, and the chip below offers the best few, the first
//   one selected and previewed. Picking one writes it like a shape tool
//   would; Esc, another stroke or another tool drops the stroke.
// - Holding still at the end of the stroke (Apple Notes' draw-and-hold)
//   writes the best shape at once, without the chip.
// - "Copy stroke" puts the stroke on the clipboard as `makeshift freehand`
//   reads it, so a miss can be replayed and become a test.

import type { FreehandRow } from "./bridge";

export type P2 = [number, number];

/** How long (ms) the pointer rests at the end of a stroke to take the best shape at once. */
export const HOLD_MS = 500;
/** How far (px) the pointer may drift while it rests. */
export const HOLD_PX = 4;
/** A stroke shorter than this on screen (px) is a tap, not a drawing. */
export const MIN_STROKE_PX = 12;
/** How many shapes the chip offers before "keep freehand". */
const CHOICES = 4;

/** The stroke as `makeshift freehand` reads it, to 0.001 mm. */
export function strokeJson(points: P2[], grid: number): string {
  const r = (v: number) => Math.round(v * 1000) / 1000 + 0;
  return JSON.stringify({ grid, points: points.map(([x, y]) => [r(x), r(y)]) });
}

/** The chip's choices: the best few, with "keep freehand" always last. */
export function choices(rows: FreehandRow[]): FreehandRow[] {
  const shapes = rows.filter((r) => r.kind !== "freehand").slice(0, CHOICES);
  const free = rows.find((r) => r.kind === "freehand");
  return free ? [...shapes, free] : shapes;
}

/** A candidate's outline as a path to draw (closed ones end where they start). */
export function outlinePath(row: FreehandRow): P2[] {
  return row.closed && row.outline.length ? [...row.outline, row.outline[0]] : row.outline;
}

export interface ChipActions {
  /** Show this candidate's outline (null: none). */
  preview(row: FreehandRow | null): void;
  accept(row: FreehandRow): void;
  dismiss(): void;
  copy(): void;
}

/** The suggestion chip shown after a stroke. */
export class FreehandChip {
  private readonly el: HTMLElement;
  private readonly container: HTMLElement;
  private readonly on: ChipActions;
  private rows: FreehandRow[] = [];
  private buttons: HTMLButtonElement[] = [];
  private sel = 0;

  constructor(container: HTMLElement, on: ChipActions) {
    this.container = container;
    this.on = on;
    this.el = document.createElement("div");
    this.el.className = "context-bar freehand-chip";
    this.el.hidden = true;
    // a press on the chip must not start a stroke or an orbit underneath
    this.el.addEventListener("pointerdown", (e) => e.stopPropagation());
    container.append(this.el);
  }

  get open(): boolean {
    return !this.el.hidden;
  }

  /** Offer `rows` near client point (x, y); the first is selected and previewed. */
  show(rows: FreehandRow[], x: number, y: number): void {
    this.rows = choices(rows);
    this.el.replaceChildren();
    this.buttons = this.rows.map((row, i) => {
      const b = document.createElement("button");
      b.textContent = row.title;
      b.title = `${row.statements.join("\n")}\n\n(${i + 1}, or Enter for the selected one)`;
      if (row.kind === "freehand") b.className = "keep";
      b.addEventListener("pointerenter", () => this.select(i));
      b.addEventListener("pointerleave", () => this.select(this.sel));
      b.addEventListener("click", () => this.on.accept(row));
      return b;
    });
    const copy = document.createElement("button");
    copy.textContent = "⧉";
    copy.title = "Copy the stroke (for `makeshift freehand`, or to report a miss)";
    copy.addEventListener("click", () => this.on.copy());
    const close = document.createElement("button");
    close.textContent = "✕";
    close.title = "Drop the stroke (Esc)";
    close.addEventListener("click", () => this.on.dismiss());
    this.el.append(...this.buttons, copy, close);
    this.el.hidden = false;
    // beside the end of the stroke, kept inside the viewport
    const r = this.container.getBoundingClientRect();
    const w = this.el.offsetWidth;
    const h = this.el.offsetHeight;
    this.el.style.left = `${Math.max(8, Math.min(x - r.left + 14, r.width - w - 8))}px`;
    this.el.style.top = `${Math.max(8, Math.min(y - r.top + 14, r.height - h - 8))}px`;
    this.sel = 0;
    this.select(0);
  }

  hide(): void {
    this.el.hidden = true;
    this.rows = [];
    this.buttons = [];
  }

  /** Keys while the chip is open: Enter, 1–5, ←/→, Esc. True if handled. */
  key(e: KeyboardEvent): boolean {
    if (!this.open) return false;
    const n = Number(e.key);
    if (Number.isInteger(n) && n >= 1 && n <= this.rows.length) this.on.accept(this.rows[n - 1]);
    else if (e.key === "Enter") this.on.accept(this.rows[this.sel]);
    else if (e.key === "Escape") this.on.dismiss();
    else if (e.key === "ArrowRight" || e.key === "ArrowDown") this.pick(this.sel + 1);
    else if (e.key === "ArrowLeft" || e.key === "ArrowUp") this.pick(this.sel - 1);
    else return false;
    return true;
  }

  private pick(i: number): void {
    this.sel = (i + this.rows.length) % this.rows.length;
    this.select(this.sel);
  }

  /** Preview candidate `i` and mark it. */
  private select(i: number): void {
    this.buttons.forEach((b, k) => b.classList.toggle("active", k === i));
    this.on.preview(this.rows[i] ?? null);
  }
}
