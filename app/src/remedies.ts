// The Fix panel (spec §16.6, research note manufacturing-intent §5): what
// would fix the design-rule findings of the file's `make`s, as one-tap
// rewrites. The backend (`remedies` command, `makeshift_eval::remedy`)
// proposes candidates per finding (thicken a wall, turn the body for
// printing, take the plate's thickness from the stock) and verifies each by
// re-evaluating: the rule now passes, and nothing that passed fails.
// Accepting one applies its edit as one undoable, formatted, flashed edit.
//
// It sits next to Simplify and works the same way: computed after each
// document render at the lowest priority (a render cancels it), a badge
// with the count. It stays out of the way until a file uses it: the
// toolbar button shows only while there is something to fix.

import { invoke } from "@tauri-apps/api/core";
import { inTauri } from "./bridge";
import type { TextChange } from "./editor";

export interface RemedyRow {
  id: string;
  /** The rule it fixes: `fdm/overhang`. */
  rule: string;
  kind: string;
  body: string;
  title: string;
  detail: string;
  /** The rewritten statement as it will read. */
  code: string;
  changes: TextChange[];
  covers: [number, number][];
  /** Whether accepting it changes the geometry. */
  geometry: boolean;
}

export interface RemediesResult {
  remedies: RemedyRow[];
  message: string | null;
  stale: boolean;
}

/**
 * Whether `source` has a `make` statement, the only thing remedies are
 * for: without one there is nothing to ask the backend. Pure, for testing.
 */
export function hasMake(source: string): boolean {
  return /^[ \t]*make[ \t]/m.test(source);
}

/** The verified remedies of `source`, by finding, best first. */
export async function fetchRemedies(source: string): Promise<RemediesResult> {
  if (!inTauri) return { remedies: [], message: "not running inside Tauri", stale: false };
  if (!hasMake(source)) return { remedies: [], message: null, stale: false };
  return invoke<RemediesResult>("remedies", { source });
}

/** One finding: its rule and body, and its remedies, best first. */
export interface Finding {
  rule: string;
  body: string;
  remedies: RemedyRow[];
}

/**
 * Group consecutive remedies of the same finding (rule and body) under it,
 * keeping the command's order. Pure, for testing.
 */
export function findings(list: RemedyRow[]): Finding[] {
  const out: Finding[] = [];
  for (const r of list) {
    const last = out[out.length - 1];
    if (last && last.rule === r.rule && last.body === r.body) last.remedies.push(r);
    else out.push({ rule: r.rule, body: r.body, remedies: [r] });
  }
  return out;
}

/** What accepting changes, for the chip. Pure, for testing. */
export function effect(r: RemedyRow): string {
  return r.geometry ? "changes shape" : "same shape";
}

export interface RemediesDeps {
  container: HTMLElement;
  toggle: HTMLElement;
  doc(): string;
  fetch(source: string): Promise<RemediesResult>;
  apply(changes: TextChange[]): void | Promise<void>;
  /** Highlight the source a remedy is about (live offsets), or clear it. */
  highlight(spans: [number, number][]): void;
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

export class RemediesPanel {
  readonly panel: HTMLElement;
  private readonly badge: HTMLElement;
  private result: RemediesResult = { remedies: [], message: null, stale: false };
  /** The source the list belongs to. */
  private source = "";
  private seq = 0;
  /** The remedy highlighted in the editor, if any. */
  private showing: string | null = null;

  constructor(private readonly d: RemediesDeps) {
    this.panel = el("div", "intents-panel fix-panel");
    this.panel.hidden = true;
    d.container.append(this.panel);
    this.badge = el("span", "badge");
    this.badge.hidden = true;
    d.toggle.append(this.badge);
    d.toggle.hidden = true;
    d.toggle.addEventListener("click", () => this.setOpen(this.panel.hidden));
  }

  get isOpen(): boolean {
    return !this.panel.hidden;
  }

  get count(): number {
    return this.result.remedies.length;
  }

  setOpen(open: boolean): void {
    if (!open) this.endShow();
    this.panel.hidden = !open;
    this.d.toggle.classList.toggle("active", open);
    if (open) {
      this.d.opened();
      this.render();
    } else this.updateToggle();
  }

  /** A render of `source` (the document) succeeded: look for remedies for its findings. */
  async refresh(source: string): Promise<void> {
    const mine = ++this.seq;
    const res = await this.d.fetch(source);
    if (mine !== this.seq || res.stale || this.d.doc() !== source) return;
    this.endShow();
    this.result = res;
    this.source = source;
    const n = findings(res.remedies).length;
    this.badge.hidden = n === 0;
    this.badge.textContent = String(n);
    this.d.toggle.title = n
      ? `Fix: ${n} design-rule finding${n > 1 ? "s" : ""} with a verified fix`
      : "Fix: nothing to fix";
    this.updateToggle();
    if (this.isOpen) this.render();
  }

  /** The text changed: the list is out of date until the next render. */
  invalidate(): void {
    this.seq++;
    this.endShow();
  }

  /** The button shows while there is something to fix, or while the panel is open. */
  private updateToggle(): void {
    this.d.toggle.hidden = this.count === 0 && !this.isOpen;
  }

  private render(): void {
    this.panel.replaceChildren(el("div", "intents-head", "Fix"));
    const list = findings(this.result.remedies);
    if (!list.length) {
      const why =
        this.result.message ??
        "Nothing to fix. Fixes appear when a `make`'s design rules find something: a wall too thin to print, an overhang.";
      this.panel.append(el("div", "intents-empty", why));
      return;
    }
    for (const f of list) {
      const box = el("div", "intent");
      box.append(el("div", "fix-rule", `${f.rule} · ${f.body}`));
      f.remedies.forEach((r, n) => box.append(this.row(r, n > 0)));
      this.panel.append(box);
    }
  }

  private row(r: RemedyRow, alternative: boolean): HTMLElement {
    const row = el("div", alternative ? "intent-row intent-alt" : "intent-row");
    row.dataset.id = r.id;
    const top = el("div", "intent-top");
    const title = el("div", "intent-title", r.title);
    const apply = el("button", "intent-apply", "Apply");
    apply.title = `${r.title} (one undo step)`;
    apply.addEventListener("click", (e) => {
      e.stopPropagation();
      void this.accept(r);
    });
    top.append(title, apply);
    row.append(top, el("span", `intent-chip ${r.geometry ? "near-miss" : "exact"}`, effect(r)));
    row.append(el("pre", "intent-code", r.code));
    if (r.detail) row.append(el("div", "intent-detail", r.detail));
    // Hover (or tap, without a pointer) shows what it is about in the text.
    row.addEventListener("pointerenter", (e) => {
      if (e.pointerType === "mouse") this.show(r);
    });
    row.addEventListener("pointerleave", (e) => {
      if (e.pointerType === "mouse") this.endShow();
    });
    row.addEventListener("click", () => {
      if (this.showing === r.id) this.endShow();
      else this.show(r);
    });
    return row;
  }

  private show(r: RemedyRow): void {
    if (this.d.doc() !== this.source) return;
    this.showing = r.id;
    this.mark(r.id);
    this.d.highlight(r.covers);
  }

  private endShow(): void {
    if (this.showing === null) return;
    this.showing = null;
    this.mark(null);
    this.d.highlight([]);
  }

  private mark(id: string | null): void {
    for (const r of this.panel.querySelectorAll<HTMLElement>(".intent-row")) {
      r.classList.toggle("previewing", r.dataset.id === id);
    }
  }

  private async accept(r: RemedyRow): Promise<void> {
    if (this.d.doc() !== this.source) {
      this.d.status("the text changed since these fixes were found: they will refresh after the next render", true);
      return;
    }
    this.endShow();
    this.invalidate();
    this.result = { remedies: [], message: null, stale: false };
    this.badge.hidden = true;
    this.render();
    await this.d.apply(r.changes);
    this.d.status(`${r.title} — ⌘Z undoes it`);
  }
}
