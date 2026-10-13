// The Simplify panel (ADR 0003, design doc principle 1): what the literals
// the viewport wrote probably mean, as one-tap rewrites. The backend
// (`intents` command, `makeshift_eval::intent`) finds coincidences (a rect
// drawn flush with another, eight lines that are almost a regular octagon),
// writes the source that states them, and verifies each by re-evaluating:
// "same shape" ones keep the model identical, "changes shape" ones (near
// misses) say how far the drawing moves. Accepting one applies its edit as
// one undoable, formatted, flashed edit; nothing is written otherwise.
//
// The list is computed after each document render, at the lowest priority
// (a render cancels it), so the toolbar badge shows how many there are.

import { invoke } from "@tauri-apps/api/core";
import { inTauri } from "./bridge";
import type { TextChange } from "./editor";
import { applyChanges } from "./edge-ops";
import type { PreviewResult } from "./preview-loop";

export interface IntentRow {
  id: string;
  kind: string;
  /** `exact`: same shape; `near-miss`: changes it slightly. */
  class: "exact" | "near-miss";
  score: number;
  title: string;
  detail: string;
  /** The rewritten statement as it will read. */
  code: string;
  changes: TextChange[];
  covers: [number, number][];
  group: string | null;
  moved: number | null;
  volume_change: number | null;
}

export interface IntentsResult {
  intents: IntentRow[];
  message: string | null;
  stale: boolean;
}

/** The verified intents of `source`, best first. */
export async function fetchIntents(source: string): Promise<IntentsResult> {
  if (!inTauri) return { intents: [], message: "not running inside Tauri", stale: false };
  return invoke<IntentsResult>("intents", { source });
}

/** One card: the best intent of a group, and its alternatives. */
export interface Card {
  main: IntentRow;
  alternatives: IntentRow[];
}

/** Fold alternatives (same group) under the best of them; keeps the ranking. Pure, for testing. */
export function cards(list: IntentRow[]): Card[] {
  const out: Card[] = [];
  const byGroup = new Map<string, Card>();
  for (const i of list) {
    const g = i.group ? byGroup.get(i.group) : undefined;
    if (g) {
      g.alternatives.push(i);
      continue;
    }
    const c = { main: i, alternatives: [] };
    out.push(c);
    if (i.group) byGroup.set(i.group, c);
  }
  return out;
}

/** What accepting changes, for the chip. Pure, for testing. */
export function effect(i: IntentRow): string {
  if (i.class === "exact") return "same shape";
  const parts = ["changes shape"];
  if (i.moved !== null) parts.push(`moves ≤ ${i.moved.toFixed(2)} mm`);
  if (i.volume_change !== null) {
    const v = Math.round(i.volume_change);
    parts.push(`${v >= 0 ? "+" : "−"}${Math.abs(v).toLocaleString("en-US")} mm³`);
  }
  return parts.join(" · ");
}

export interface IntentsDeps {
  container: HTMLElement;
  toggle: HTMLElement;
  doc(): string;
  fetch(source: string): Promise<IntentsResult>;
  apply(changes: TextChange[]): void | Promise<void>;
  /** Highlight the source an intent is about (live offsets), or clear it. */
  highlight(span: [number, number] | null): void;
  /** Render a candidate source into the viewport (not the editor). */
  preview(source: string): Promise<PreviewResult>;
  /** Back to the last real render. */
  restore(): void;
  status(text: string, error?: boolean): void;
  /** The panel opened (close other drawers). */
  opened(): void;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls = "", text = ""): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text) e.textContent = text;
  return e;
}

export class IntentsPanel {
  readonly panel: HTMLElement;
  private readonly badge: HTMLElement;
  private result: IntentsResult = { intents: [], message: null, stale: false };
  /** The source the list belongs to. */
  private source = "";
  private seq = 0;
  /** The intent shown in the viewport, if any. */
  private previewing: string | null = null;

  constructor(private readonly d: IntentsDeps) {
    this.panel = el("div", "intents-panel");
    this.panel.hidden = true;
    d.container.append(this.panel);
    this.badge = el("span", "badge");
    this.badge.hidden = true;
    d.toggle.append(this.badge);
    d.toggle.addEventListener("click", () => this.setOpen(this.panel.hidden));
  }

  get isOpen(): boolean {
    return !this.panel.hidden;
  }

  get count(): number {
    return cards(this.result.intents).length;
  }

  setOpen(open: boolean): void {
    if (!open) this.endPreview();
    this.panel.hidden = !open;
    this.d.toggle.classList.toggle("active", open);
    if (open) {
      this.d.opened();
      this.render();
    }
  }

  /** A render of `source` (the document) succeeded: look for intents in it. */
  async refresh(source: string): Promise<void> {
    const mine = ++this.seq;
    const res = await this.d.fetch(source);
    if (mine !== this.seq || res.stale || this.d.doc() !== source) return;
    this.endPreview();
    this.result = res;
    this.source = source;
    const n = this.count;
    this.badge.hidden = n === 0;
    this.badge.textContent = String(n);
    this.d.toggle.title = n
      ? `Simplify: ${n} likely intent${n > 1 ? "s" : ""} in what you drew`
      : "Simplify: nothing to simplify";
    if (this.isOpen) this.render();
  }

  /** The text changed: the list is out of date until the next render. */
  invalidate(): void {
    this.seq++;
    this.endPreview();
  }

  private render(): void {
    this.panel.replaceChildren();
    this.panel.append(el("div", "intents-head", "Simplify"));
    const list = cards(this.result.intents);
    if (!list.length) {
      const why =
        this.result.message ??
        "Nothing to simplify. Suggestions appear when what you drew lines up: a rect flush with another, lines that form a regular polygon.";
      this.panel.append(el("div", "intents-empty", why));
      return;
    }
    for (const c of list) this.panel.append(this.cardView(c));
  }

  private cardView(c: Card): HTMLElement {
    const box = el("div", "intent");
    box.append(this.row(c.main, false));
    for (const alt of c.alternatives) box.append(this.row(alt, true));
    return box;
  }

  private row(i: IntentRow, alternative: boolean): HTMLElement {
    const row = el("div", alternative ? "intent-row intent-alt" : "intent-row");
    row.dataset.id = i.id;
    const top = el("div", "intent-top");
    const title = el("div", "intent-title", alternative ? `or: ${i.title}` : i.title);
    const apply = el("button", "intent-apply", "Apply");
    apply.title = `${i.title} (one undo step)`;
    apply.addEventListener("click", (e) => {
      e.stopPropagation();
      void this.accept(i);
    });
    top.append(title, apply);
    const chip = el("span", `intent-chip ${i.class}`, effect(i));
    row.append(top, chip);
    if (!alternative) row.append(el("pre", "intent-code", i.code));
    if (!alternative) row.append(el("div", "intent-detail", i.detail));
    // Hover (or tap, without a pointer) shows what it is about and, for a
    // near miss, the changed shape.
    row.addEventListener("pointerenter", (e) => {
      if (e.pointerType === "mouse") void this.showPreview(i);
    });
    row.addEventListener("pointerleave", (e) => {
      if (e.pointerType === "mouse") this.endPreview();
    });
    row.addEventListener("click", () => {
      if (this.previewing === i.id) this.endPreview();
      else void this.showPreview(i);
    });
    return row;
  }

  private async showPreview(i: IntentRow): Promise<void> {
    if (this.d.doc() !== this.source) return;
    this.previewing = i.id;
    this.mark(i.id);
    this.d.highlight(i.covers[0] ?? null);
    if (i.class !== "near-miss") return;
    const res = await this.d.preview(applyChanges(this.source, i.changes));
    if (this.previewing !== i.id) return;
    if (!res.ok && !res.stale) this.d.status(`preview failed: ${res.message ?? "error"}`, true);
  }

  private endPreview(): void {
    if (this.previewing === null) return;
    const wasNear = this.result.intents.find((i) => i.id === this.previewing)?.class === "near-miss";
    this.previewing = null;
    this.mark(null);
    this.d.highlight(null);
    if (wasNear) this.d.restore();
  }

  private mark(id: string | null): void {
    for (const r of this.panel.querySelectorAll<HTMLElement>(".intent-row")) {
      r.classList.toggle("previewing", r.dataset.id === id);
    }
  }

  private async accept(i: IntentRow): Promise<void> {
    if (this.d.doc() !== this.source) {
      this.d.status("the text changed since these suggestions were made: they will refresh after the next render", true);
      return;
    }
    this.endPreview();
    this.invalidate();
    this.result = { intents: [], message: null, stale: false };
    this.badge.hidden = true;
    this.render();
    await this.d.apply(i.changes);
    this.d.status(`${i.title} — ⌘Z undoes it`);
  }
}
