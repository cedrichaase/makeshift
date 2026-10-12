// The Parameters drawer (design doc §7.4, spec §2 doc comments, §5 param
// labels): every top-level `param` with its `##` doc comment, as a slider
// when it has `min:` and `max:`, a number field (stepping by `step:`)
// otherwise, a picker for `options: [...]` and fastener presets, a switch for
// booleans. Changing one rewrites the param's default literal in the text
// (only the number, so its unit stays as written), previewed first: a value
// that does not evaluate is never committed, the last one that did is
// (spec §13 "No broken commits"). It never creates, renames or deletes a param.

import type { ParamRow, ParamValue } from "./edit-services";
import type { TextChange } from "./editor";
import { applyChanges } from "./edge-ops";
import { PreviewLoop, type PreviewResult } from "./preview-loop";

const FASTENERS = ["m2", "m2_5", "m3", "m4", "m5", "m6"];

export type Control =
  | { kind: "slider"; min: number; max: number; step: number; value: number; unit: string }
  | { kind: "number"; step: number | null; min: number | null; max: number | null; value: number; unit: string }
  | { kind: "choice"; options: string[]; value: string }
  | { kind: "toggle"; value: boolean }
  | { kind: "fixed"; text: string };

/** A label's number in the unit of the param's default; null if it is not a plain number. */
function inUnit(row: ParamRow, v: ParamValue | null): number | null {
  const n = row.value.num;
  const m = v?.num;
  if (!n || !m) return null;
  // a bare number in a length (angle) slot means mm (deg), base 1 (spec §2)
  if (m.dim !== "number" && n.dim !== "number" && m.dim !== n.dim) return null;
  return (m.value * m.base) / n.base;
}

/** The smallest change a value can show: 0.01 mm, 0.1°, 0.01 (spec §13 "Rounding"), in the default's unit. */
export function resolution(row: ParamRow): number {
  const n = row.value.num;
  if (!n) return 0.01;
  return (n.dim === "angle" ? 0.1 : 0.01) / n.base;
}

/** A round step giving about 100 slider positions. Pure, for testing. */
export function niceStep(span: number, min: number): number {
  if (!(span > 0)) return min;
  const raw = span / 100;
  const p = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 5, 10].map((k) => k * p).find((s) => s >= raw) ?? raw;
  return Math.max(step, min);
}

/** How the drawer shows a param. Pure, for testing. */
export function controlFor(row: ParamRow): Control {
  const v = row.value;
  if (row.options?.length) return { kind: "choice", options: row.options.map((o) => o.text), value: v.text };
  if (v.text === "true" || v.text === "false") return { kind: "toggle", value: v.text === "true" };
  if (FASTENERS.includes(v.text)) return { kind: "choice", options: FASTENERS, value: v.text };
  const n = v.num;
  if (!n) return { kind: "fixed", text: v.text };
  const min = inUnit(row, row.min);
  const max = inUnit(row, row.max);
  // `step: 0.5` steps by 0.5 in the default's unit; a step with a unit converts
  const stepLabel = row.step?.num
    ? row.step.num.dim === "number"
      ? row.step.num.value
      : inUnit(row, row.step)
    : null;
  const res = resolution(row);
  if (min !== null && max !== null && max > min) {
    return { kind: "slider", min, max, step: stepLabel ?? niceStep(max - min, res), value: n.value, unit: n.unit };
  }
  return { kind: "number", step: stepLabel, min, max, value: n.value, unit: n.unit };
}

/** Format a value of the default's unit, rounded to `res`, the shortest way. Pure, for testing. */
export function formatValue(v: number, res: number): string {
  const decimals = Math.max(0, Math.ceil(-Math.log10(res) - 1e-9));
  let s = (Math.round(v / res) * res).toFixed(decimals);
  if (s.includes(".")) s = s.replace(/0+$/, "").replace(/\.$/, "");
  return s === "-0" ? "0" : s;
}

/** The edit that sets a numeric param to `v` (in its default's unit), clamped to min/max. Pure, for testing. */
export function planNumber(row: ParamRow, v: number): TextChange[] {
  const n = row.value.num;
  if (!n) return [];
  const c = controlFor(row);
  if (c.kind === "slider") v = Math.min(c.max, Math.max(c.min, v));
  else if (c.kind === "number") {
    if (c.min !== null) v = Math.max(c.min, v);
    if (c.max !== null) v = Math.min(c.max, v);
  }
  const insert = formatValue(v, resolution(row));
  const current = formatValue(n.value, resolution(row));
  return insert === current ? [] : [{ from: n.from, to: n.to, insert }];
}

/** The edit that sets a param's default to `text` (an option, a fastener, true/false). Pure, for testing. */
export function planText(row: ParamRow, text: string): TextChange[] {
  return text === row.value.text ? [] : [{ from: row.value.from, to: row.value.to, insert: text }];
}

export interface CustomizerDeps {
  container: HTMLElement;
  toggle: HTMLElement;
  doc(): string;
  params(source: string): Promise<ParamRow[]>;
  apply(changes: TextChange[]): void | Promise<void>;
  /** Render a candidate source into the viewport (not the editor). */
  preview(source: string): Promise<PreviewResult>;
  /** Back to the last real render. */
  restore(): void;
  status(text: string, error?: boolean): void;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls = "", text = ""): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text) e.textContent = text;
  return e;
}

export class Customizer {
  readonly panel: HTMLElement;
  private rows: ParamRow[] = [];
  private source = "";
  /** A control is being dragged: don't rebuild under it. */
  private busy = false;
  private seq = 0;

  constructor(private readonly d: CustomizerDeps) {
    this.panel = el("div", "params-panel");
    this.panel.hidden = true;
    d.container.append(this.panel);
    d.toggle.addEventListener("click", () => this.setOpen(this.panel.hidden));
  }

  get isOpen(): boolean {
    return !this.panel.hidden;
  }

  setOpen(open: boolean): void {
    this.panel.hidden = !open;
    this.d.toggle.classList.toggle("active", open);
    if (open) void this.refresh();
  }

  /** The text changed: re-read the params (only while the drawer is open). */
  async refresh(): Promise<void> {
    if (!this.isOpen) return;
    const mine = ++this.seq;
    const src = this.d.doc();
    const rows = await this.d.params(src);
    if (mine !== this.seq || this.busy || this.d.doc() !== src) return;
    this.rows = rows;
    this.source = src;
    this.render();
  }

  private render(): void {
    this.panel.replaceChildren();
    const head = el("div", "params-head", "Parameters");
    this.panel.append(head);
    if (!this.rows.length) {
      this.panel.append(el("div", "params-empty", "No `param`s in this file. Declare one in the code: param wall = 2mm min: 1mm max: 4mm"));
      return;
    }
    for (const row of this.rows) this.panel.append(this.rowView(row));
  }

  private rowView(row: ParamRow): HTMLElement {
    const box = el("div", "params-row");
    const top = el("div", "params-top");
    const name = el("code", "params-name", row.name);
    const value = el("span", "params-value", row.value.text);
    top.append(name, value);
    box.append(top);
    const c = controlFor(row);
    const show = (v: number) => (value.textContent = `${formatValue(v, resolution(row))}${row.value.num?.unit ?? ""}`);
    if (c.kind === "slider") {
      const s = el("input");
      s.type = "range";
      s.min = String(c.min);
      s.max = String(c.max);
      s.step = String(c.step);
      s.value = String(c.value);
      let loop: PreviewLoop<number> | null = null;
      s.addEventListener("input", () => {
        const v = Number(s.value);
        if (!loop) {
          this.busy = true;
          loop = this.loop(row, c.value);
        }
        show(v);
        loop.request(v);
      });
      s.addEventListener("change", () => {
        const l = loop;
        loop = null;
        if (l) void this.finish(row, l, Number(s.value));
      });
      box.append(s);
    } else if (c.kind === "number") {
      const f = el("input", "params-number");
      f.type = "number";
      f.value = String(c.value);
      f.step = c.step ? String(c.step) : "any";
      if (c.min !== null) f.min = String(c.min);
      if (c.max !== null) f.max = String(c.max);
      f.addEventListener("keydown", (e) => e.stopPropagation());
      f.addEventListener("change", () => {
        const v = Number(f.value);
        if (!Number.isFinite(v)) return;
        this.busy = true;
        const l = this.loop(row, c.value);
        l.request(v);
        void this.finish(row, l, v);
      });
      const unit = el("span", "params-unit", row.value.num?.unit ?? "");
      const line = el("div", "params-line");
      line.append(f, unit);
      box.append(line);
    } else if (c.kind === "choice") {
      const sel = el("select");
      for (const o of c.options) sel.add(new Option(o, o, false, o === c.value));
      if (!c.options.includes(c.value)) sel.add(new Option(c.value, c.value, true, true));
      sel.addEventListener("change", () => void this.commitText(row, sel.value, () => (sel.value = c.value)));
      box.append(sel);
    } else if (c.kind === "toggle") {
      const t = el("input");
      t.type = "checkbox";
      t.checked = c.value;
      t.addEventListener("change", () => void this.commitText(row, String(t.checked), () => (t.checked = c.value)));
      box.append(t);
    } else {
      box.append(el("div", "params-fixed", "set by an expression: edit it in the code"));
    }
    if (row.doc) box.append(el("div", "params-doc", row.doc));
    box.title = `param ${row.name} = ${row.value.text}`;
    return box;
  }

  private loop(row: ParamRow, start: number): PreviewLoop<number> {
    const src = this.source;
    return new PreviewLoop<number>(
      start,
      (v) => formatValue(v, resolution(row)),
      (v) => applyChanges(src, planNumber(row, v)),
      (s) => this.d.preview(s),
    );
  }

  /** Commit the last value that evaluated (spec §13 "No broken commits"). */
  private async finish(row: ParamRow, loop: PreviewLoop<number>, wanted: number): Promise<void> {
    try {
      const good = await loop.settle();
      if (this.d.doc() !== this.source) {
        this.d.restore();
        this.d.status("the text changed meanwhile: try again", true);
        return;
      }
      const plan = planNumber(row, good);
      if (!plan.length) this.d.restore();
      else await this.d.apply(plan);
      const res = resolution(row);
      if (formatValue(good, res) !== formatValue(wanted, res)) {
        this.d.status(
          `${row.name} = ${formatValue(wanted, res)}${row.value.num?.unit ?? ""} does not evaluate (${loop.lastMessage}); ` +
            `kept ${formatValue(good, res)}${row.value.num?.unit ?? ""}`,
          true,
        );
      }
    } finally {
      this.busy = false;
      void this.refresh();
    }
  }

  private async commitText(row: ParamRow, text: string, revert: () => void): Promise<void> {
    const plan = planText(row, text);
    if (!plan.length) return;
    const src = this.source;
    this.busy = true;
    try {
      const res = await this.d.preview(applyChanges(src, plan));
      if (this.d.doc() !== src) {
        this.d.restore();
        revert();
        return this.d.status("the text changed meanwhile: try again", true);
      }
      if (!res.ok) {
        this.d.restore();
        revert();
        if (!res.stale) this.d.status(`${row.name} = ${text} does not evaluate: ${res.message ?? "error"}`, true);
        return;
      }
      await this.d.apply(plan);
    } finally {
      this.busy = false;
      void this.refresh();
    }
  }
}
