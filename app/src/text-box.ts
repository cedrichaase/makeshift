// Editing a picked `text` from the viewport (design doc §5.8): its ink box
// with a corner handle on each corner, and a bar below it.
//
// - The bar holds the string, the font and the size (the cap height). The
//   string previews as it is typed; Enter or leaving the field writes it,
//   Esc puts it back. The font list shows each name in its own face, and
//   hovering a font previews it; a click writes it. The size is written on
//   Enter.
// - A corner handle scales the text about the opposite corner: `size:` and
//   `at:` together. The cap height snaps to the grid (Alt: 0.01 mm). The
//   glyphs follow the pointer; the release writes it.
// - Nothing is written that doesn't evaluate (spec §13 "No broken
//   commits"); a value that is computed says so in the status bar.

import { BufferGeometry, Float32BufferAttribute, LineBasicMaterial, LineSegments, Vector3 } from "three/webgpu";
import { fontFile } from "./bridge";
import { applyChanges } from "./edge-ops";
import { parseValue } from "./edge-tool";
import type { TextChange } from "./editor";
import type { PlaneFrame, SketchRow, TextRow } from "./mesh";
import { MIN_MM, formatLiteral } from "./numbers";
import type { PreviewResult } from "./preview-loop";
import type { P2 } from "./sketch-snap";
import { snap } from "./sketch-text";
import { planTextEdit, sameFont, scaleText, type TextWant } from "./text-edit";
import type { Viewport } from "./viewport";

export interface TextBoxDeps {
  viewport: Viewport;
  container: HTMLElement;
  doc(): string;
  /** Map a position in the last rendered source to the current document. */
  mapPos(pos: number, assoc: number): number;
  apply(changes: TextChange[]): void | Promise<void>;
  preview(source: string): Promise<PreviewResult>;
  restore(): void;
  status(text: string, error?: boolean): void;
  grid(): number;
  toPlane(x: number, y: number, f: PlaneFrame): P2 | null;
  /** Draw this candidate of the sketch instead of the rendered one (null: the rendered one). */
  candidate(row: SketchRow | null): void;
  /** A drag starts or ends (to hide the other handles). */
  dragging(on: boolean): void;
  /** The fonts `font:` takes, in the evaluator's order. */
  fonts(): Promise<string[]>;
  /** A font was picked: new texts use it too. */
  fontPicked(font: string): void;
}

const SVG = "http://www.w3.org/2000/svg";

/** Corners counter-clockwise from the lower left. */
type Box = [P2, P2, P2, P2];

export class TextBox {
  private readonly d: TextBoxDeps;
  private row: SketchRow | null = null;
  private entity = -1;
  private t: TextRow | null = null;
  private busy = false;
  /** Bumped by every live preview, so only the newest one is shown. */
  private seq = 0;
  /** The scale being dragged: drawn until the render of the written one. */
  private live: { pivot: P2; k: number } | null = null;
  private readonly outline: SVGSVGElement;
  private readonly poly: SVGPolygonElement;
  private readonly corners: HTMLElement[];
  private readonly bar: HTMLElement;
  private readonly input: HTMLInputElement;
  private readonly fontButton: HTMLButtonElement;
  private readonly list: HTMLElement;
  private readonly size: HTMLInputElement;
  /** Font name → the CSS family its file was loaded as. */
  private readonly faces = new Map<string, string>();
  private facesLoading: Promise<void> | null = null;

  constructor(d: TextBoxDeps) {
    this.d = d;
    this.outline = document.createElementNS(SVG, "svg");
    this.outline.classList.add("sketch-frame");
    this.poly = document.createElementNS(SVG, "polygon");
    this.outline.append(this.poly);
    d.container.append(this.outline);
    this.corners = [0, 1, 2, 3].map((k) => {
      const h = document.createElement("div");
      h.className = "sketch-frame-corner";
      h.title = "drag to scale the text (Alt: off the grid)";
      h.style.cursor = k % 2 ? "nwse-resize" : "nesw-resize";
      this.attach(h, k);
      d.container.append(h);
      return h;
    });

    this.bar = document.createElement("div");
    this.bar.className = "context-bar text-bar";
    // a press in the bar is not a press on the model
    this.bar.addEventListener("pointerdown", (e) => e.stopPropagation());
    this.input = document.createElement("input");
    this.input.type = "text";
    this.input.className = "text-string";
    this.input.spellcheck = false;
    this.input.title = "the text (Enter: write, Esc: put back)";
    this.input.addEventListener("input", () => void this.livePreview({ string: this.input.value }));
    this.input.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Enter") {
        e.preventDefault();
        void this.commitString();
      } else if (e.key === "Escape") {
        e.preventDefault();
        this.revert();
        this.input.blur();
      }
    });
    this.input.addEventListener("focusout", () => {
      if (this.t && this.input.value !== this.t.string && !this.busy) void this.commitString();
    });

    this.fontButton = document.createElement("button");
    this.fontButton.className = "text-font";
    this.fontButton.title = "font";
    this.fontButton.addEventListener("click", () => void this.toggleList());
    this.list = document.createElement("div");
    this.list.className = "font-list";
    this.list.hidden = true;
    this.list.addEventListener("pointerleave", () => {
      if (!this.list.hidden) this.revert();
    });

    const sizeLabel = document.createElement("label");
    sizeLabel.className = "text-size";
    sizeLabel.title = "cap height: how tall a capital H is (Enter: write)";
    this.size = document.createElement("input");
    this.size.type = "text";
    this.size.inputMode = "decimal";
    this.size.size = 5;
    this.size.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Enter") {
        e.preventDefault();
        void this.commitSize();
      } else if (e.key === "Escape") {
        e.preventDefault();
        this.fill();
        this.size.blur();
      }
    });
    this.size.addEventListener("focusout", () => this.fill());
    sizeLabel.append("H ", this.size, " mm");

    const fontWrap = document.createElement("div");
    fontWrap.className = "text-font-wrap";
    fontWrap.append(this.fontButton, this.list);
    this.bar.append(this.input, fontWrap, sizeLabel);
    d.container.append(this.bar);
    window.addEventListener("pointerdown", (e) => {
      if (!this.list.hidden && !this.bar.contains(e.target as Node)) this.closeList();
    });
    d.viewport.frameHooks.push(() => this.place());
    this.show(null, null);
  }

  /** The text being edited, if any. */
  get text(): TextRow | null {
    return this.t;
  }

  /** A field of the bar has the keyboard (the sketch tool's keys stay out of it). */
  get editing(): boolean {
    return this.bar.contains(document.activeElement) || !this.list.hidden;
  }

  /** Edit entity `entity` of `row` if it is a text (null hides it all). Keeps what is being typed. */
  show(row: SketchRow | null, entity: number | null): void {
    if (this.busy) return;
    const t = (row && entity !== null && row.entities?.[entity]?.text) || null;
    const same = t && row?.name === this.row?.name && entity === this.entity;
    this.row = t ? row : null;
    this.entity = t ? entity! : -1;
    this.t = t;
    this.live = null;
    this.showDraft(null);
    const hidden = !t;
    this.outline.style.display = hidden ? "none" : "";
    for (const h of this.corners) h.hidden = hidden || !t!.size_lit;
    this.bar.hidden = hidden;
    if (!t) {
      this.closeList();
      if (this.bar.contains(document.activeElement)) (document.activeElement as HTMLElement).blur();
    } else if (!same || !this.bar.contains(document.activeElement)) this.fill();
    this.place();
  }

  /** Put the keyboard in the string field, its text selected (a text just placed: typing replaces it). */
  focusString(): void {
    if (!this.t) return;
    this.input.focus();
    this.input.select();
  }

  /** The bar's fields as the text is now. */
  private fill(): void {
    const t = this.t;
    if (!t) return;
    if (document.activeElement !== this.input) this.input.value = t.string;
    this.input.disabled = !t.string_span;
    this.input.title = t.string_span ? "the text (Enter: write, Esc: put back)" : (t.string_note ?? "");
    this.fontButton.textContent = t.font;
    this.fontButton.style.fontFamily = this.family(t.font);
    this.fontButton.disabled = !!t.font_note;
    this.fontButton.title = t.font_note ?? "font";
    this.size.value = formatLiteral(t.size, 1);
    this.size.disabled = !t.size_lit;
    this.size.title = t.size_note ?? "";
  }

  private family(font: string): string {
    const f = this.faces.get(font);
    return f ? `"${f}", system-ui` : "";
  }

  // -------------------------------------------------------------------------
  // Placing the box and the bar

  private box(): Box | null {
    const t = this.t;
    if (!t) return null;
    const [[x0, y0], [x1, y1]] = t.bounds;
    const b: Box = [
      [x0, y0],
      [x1, y0],
      [x1, y1],
      [x0, y1],
    ];
    const l = this.live;
    return l ? (b.map((p) => [l.pivot[0] + l.k * (p[0] - l.pivot[0]), l.pivot[1] + l.k * (p[1] - l.pivot[1])]) as Box) : b;
  }

  private place(): void {
    const row = this.row;
    const b = this.box();
    if (!row || !b) return;
    const v = this.d.viewport;
    const r = this.d.container.getBoundingClientRect();
    const pts = b.map((p) => {
      const s = v.toClient(world(row.frame, p));
      return { x: s.x - r.left, y: s.y - r.top };
    });
    this.poly.setAttribute("points", pts.map((p) => `${p.x},${p.y}`).join(" "));
    pts.forEach((p, k) => {
      this.corners[k].style.left = `${p.x}px`;
      this.corners[k].style.top = `${p.y}px`;
    });
    // below the box, or above it when there is no room below
    const cx = pts.reduce((s, p) => s + p.x, 0) / 4;
    const lo = Math.max(...pts.map((p) => p.y));
    const hi = Math.min(...pts.map((p) => p.y));
    const h = this.bar.offsetHeight || 36;
    const below = lo + 16 + h <= r.height;
    const w = this.bar.offsetWidth || 300;
    this.bar.style.left = `${Math.min(Math.max(cx - w / 2, 8), Math.max(8, r.width - w - 8))}px`;
    this.bar.style.top = `${below ? lo + 16 : Math.max(8, hi - 16 - h)}px`;
  }

  // -------------------------------------------------------------------------
  // The font list

  private async toggleList(): Promise<void> {
    if (!this.list.hidden) return this.closeList();
    const t = this.t;
    if (!t) return;
    const fonts = await this.d.fonts();
    this.list.replaceChildren(
      ...fonts.map((f) => {
        const b = document.createElement("button");
        b.textContent = f;
        b.dataset.font = f;
        b.classList.toggle("active", sameFont(f, t.font));
        b.addEventListener("pointerenter", () => void this.livePreview({ font: f }));
        b.addEventListener("click", () => {
          this.closeList();
          void this.commit({ font: f }, `font ${f}`).then((ok) => ok && this.d.fontPicked(f));
        });
        return b;
      }),
    );
    this.list.hidden = false;
    // upwards when there is no room for it below the bar
    const r = this.d.container.getBoundingClientRect();
    const b = this.bar.getBoundingClientRect();
    this.list.classList.toggle("up", b.bottom + this.list.offsetHeight + 8 > r.bottom && b.top - r.top > r.bottom - b.bottom);
    void this.loadFaces(fonts).then(() => {
      for (const b of this.list.querySelectorAll<HTMLButtonElement>("button")) b.style.fontFamily = this.family(b.dataset.font!);
      if (this.t) this.fontButton.style.fontFamily = this.family(this.t.font);
    });
  }

  private closeList(): void {
    this.list.hidden = true;
  }

  /** Load every bundled font into the page once, so each name shows in its own face. */
  private loadFaces(fonts: string[]): Promise<void> {
    this.facesLoading ??= (async () => {
      await Promise.all(
        fonts.map(async (f, i) => {
          try {
            const data = await fontFile(f);
            if (!data) return;
            const family = `makeshift-font-${i}`;
            const face = new FontFace(family, data);
            await face.load();
            document.fonts.add(face);
            this.faces.set(f, family);
          } catch {
            // shown in the UI font instead
          }
        }),
      );
    })();
    return this.facesLoading;
  }

  // -------------------------------------------------------------------------
  // Previewing and writing

  /** Show what `want` would give, without writing it; the newest request wins. */
  private async livePreview(want: TextWant): Promise<void> {
    const t = this.t;
    const row = this.row;
    if (!t || !row || this.busy) return;
    const doc = this.d.doc();
    const plan = planTextEdit(doc, t, want, this.d.mapPos);
    if (!Array.isArray(plan) || (want.string !== undefined && !want.string.trim())) return;
    const seq = ++this.seq;
    const res = await this.d.preview(applyChanges(doc, plan));
    if (seq !== this.seq || this.busy || this.row !== row) return;
    const cand = res.ok ? res.sketches?.find((s) => s.name === row.name && !s.repeated) : null;
    this.d.candidate(cand ?? null);
  }

  /** Back to the text as rendered: the preview and the fields. */
  private revert(): void {
    this.seq++;
    this.d.candidate(null);
    this.d.restore();
    if (this.t) this.input.value = this.t.string;
    this.fill();
  }

  private async commitString(): Promise<void> {
    const s = this.input.value;
    if (!this.t || s === this.t.string) return;
    if (!s.trim()) {
      this.d.status("a text needs at least one visible character", true);
      return this.revert();
    }
    if (!(await this.commit({ string: s }, `"${s}"`))) this.revert();
  }

  private async commitSize(): Promise<void> {
    const t = this.t;
    if (!t) return;
    const v = parseValue(this.size.value, t.size);
    if (v === null || v < MIN_MM) {
      this.size.select();
      return this.d.status(`not a size: ${this.size.value}`, true);
    }
    if (await this.commit({ size: v }, `size ${formatLiteral(v, 1)} mm`)) this.size.blur();
  }

  /** Preview, then write `want`; false if it wasn't written (the status bar says why). */
  private async commit(want: TextWant, what: string): Promise<boolean> {
    const t = this.t;
    const row = this.row;
    if (!t || !row || this.busy) return false;
    const doc = this.d.doc();
    const plan = planTextEdit(doc, t, want, this.d.mapPos);
    if (!plan || !Array.isArray(plan)) {
      this.d.status(plan ? `can't change the text here: ${plan.note}` : "the text was edited since the last render: try again", true);
      return false;
    }
    if (!plan.length) {
      this.revert();
      return true;
    }
    this.seq++;
    this.busy = true;
    const res = await this.d.preview(applyChanges(doc, plan));
    this.busy = false;
    if (!res.ok) {
      this.d.candidate(null);
      this.d.restore();
      if (!res.stale) this.d.status(`${what}: ${res.message ?? "does not evaluate"}`, true);
      return false;
    }
    if (this.d.doc() !== doc) {
      this.d.status("the text changed meanwhile: try again", true);
      return false;
    }
    await this.d.apply(plan);
    return true;
  }

  // -------------------------------------------------------------------------
  // Scaling with a corner

  private attach(h: HTMLElement, k: number): void {
    h.addEventListener("pointerdown", (e) => {
      const t = this.t;
      const row = this.row;
      if (!t || !row || this.busy || e.button > 0) return;
      e.preventDefault();
      e.stopPropagation();
      if (!t.size_lit) return this.d.status(`can't scale the text: ${t.size_note ?? "its size is computed"}`, true);
      try {
        h.setPointerCapture(e.pointerId);
      } catch {
        // synthetic events (self-test) have no active pointer to capture
      }
      this.drag(h, row, t, k);
    });
  }

  private drag(h: HTMLElement, row: SketchRow, t: TextRow, k: number): void {
    const box = this.box()!;
    // a text whose `at:` can't be written scales about its anchor
    const pivot: P2 = t.at_note ? t.at : box[(k + 2) % 4];
    const corner = box[k];
    const g: P2 = [corner[0] - pivot[0], corner[1] - pivot[1]];
    const len2 = g[0] * g[0] + g[1] * g[1];
    const glyphs = row.entities?.[this.entity]?.glyphs ?? [];
    this.d.dragging(true);
    this.closeList();
    let want: { size: number; at: P2 } | null = null;
    const move = (ev: PointerEvent) => {
      const q = this.d.toPlane(ev.clientX, ev.clientY, row.frame);
      if (!q || len2 <= 0) return;
      // uniform, along the diagonal through the pivot
      const s = ((q[0] - pivot[0]) * g[0] + (q[1] - pivot[1]) * g[1]) / len2;
      const grid = ev.altKey ? 0.01 : this.d.grid();
      const size = Math.max(snap(t.size * s, grid), grid);
      want = scaleText(t, pivot, size / t.size);
      const kk = want.size / t.size;
      this.live = { pivot, k: kk };
      this.showDraft(glyphs.map((loop) => loop.map((p) => [pivot[0] + kk * (p[0] - pivot[0]), pivot[1] + kk * (p[1] - pivot[1])] as P2)));
      this.place();
      this.d.viewport.showHud(ev.clientX, ev.clientY, `H ${formatLiteral(want.size, 1)} mm`);
    };
    const up = (ev: PointerEvent) => {
      h.removeEventListener("pointermove", move);
      h.removeEventListener("pointerup", up);
      h.removeEventListener("pointercancel", up);
      this.d.viewport.hideHud();
      const w = want;
      const done = () => {
        this.live = null;
        this.showDraft(null);
        this.d.dragging(false);
        this.place();
      };
      if (ev.type === "pointercancel" || !w || Math.abs(w.size - t.size) < 0.005) return done();
      void this.commit({ size: w.size, at: w.at }, `size ${formatLiteral(w.size, 1)} mm`).then(done);
    };
    h.addEventListener("pointermove", move);
    h.addEventListener("pointerup", up);
    h.addEventListener("pointercancel", up);
  }

  /** The glyphs as they will be, while a corner is dragged (null clears them). */
  private showDraft(loops: P2[][] | null): void {
    const g = this.d.viewport.overlays;
    const old = g.children.find((o) => o.userData.textDraft);
    if (old) {
      g.remove(old);
      (old as LineSegments).geometry.dispose();
    }
    const row = this.row;
    if (loops && row) {
      const pos: number[] = [];
      const lift = new Vector3(...row.frame.n).multiplyScalar(0.1);
      for (const loop of loops) {
        for (let i = 0; i < loop.length; i++) {
          for (const p of [loop[i], loop[(i + 1) % loop.length]]) {
            const w = world(row.frame, p).add(lift);
            pos.push(w.x, w.y, w.z);
          }
        }
      }
      const lg = new BufferGeometry();
      lg.setAttribute("position", new Float32BufferAttribute(pos, 3));
      const l = new LineSegments(lg, new LineBasicMaterial({ color: 0xff9f3c, depthTest: false, transparent: true }));
      l.renderOrder = 10;
      l.userData.textDraft = true;
      g.add(l);
    }
    this.d.viewport.requestRender();
  }
}

function world(f: PlaneFrame, p: P2): Vector3 {
  return new Vector3(...f.origin).addScaledVector(new Vector3(...f.u), p[0]).addScaledVector(new Vector3(...f.v), p[1]);
}
