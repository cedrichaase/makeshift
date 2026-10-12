// Fillet / chamfer from the viewport (design doc §4.2, spec §13): the context
// bar for edge selections and fillet faces, and the edge handle.
//
// - Selecting edges asks the Rust side for the most stable reference
//   (`select_reference`); a fillet/chamfer statement already written for that
//   reference is edited instead of appending a new one.
// - Dragging the handle into the material sets the radius / distance. While
//   dragging, candidate sources are rendered off-editor (latest wins) and
//   shown as a preview; the release commits the last value that evaluated,
//   as one undoable edit (no broken commits). Dragging to 0 removes the line.
// - The context bar toggles Fillet | Chamfer, offers Loop / Parallel, takes a
//   typed value, and deletes.

import { selectFaces, selectReference, type Expansion, type RefResult } from "./bridge";
import type { ChangeTracker, TextChange } from "./editor";
import {
  LABEL,
  applyChanges,
  edgeOpAt,
  findEdgeOp,
  handleFactor,
  planAppend,
  planRemove,
  planToggle,
  planValue,
  type EdgeOpKind,
  type EdgeOpLine,
} from "./edge-ops";
import type { MeshData, Span } from "./mesh";
import type { PreviewResult } from "./preview-loop";
import { edgeLength } from "./measure";
import { formatLiteral } from "./numbers";
import { selectionBody, selectionKind, type Item } from "./selection";
import type { EdgeFrame, Viewport } from "./viewport";

/** The snap for radius / distance drags; Alt gives 0.01 mm. */
const GRID_MM = 0.5;

export interface Rendered {
  data: MeshData;
  tracker: ChangeTracker;
  /** The exact source `data` was rendered from. */
  source: string;
}

export interface EdgeToolDeps {
  viewport: Viewport;
  /** `#viewport`: the handle and the bar are positioned inside it. */
  container: HTMLElement;
  doc(): string;
  rendered(): Rendered | null;
  /** Apply as one undoable viewport edit (flashed in the editor). */
  apply(changes: TextChange[]): void;
  /** Render a candidate source and show it as a preview. */
  preview(source: string): Promise<PreviewResult>;
  /** Show the last real render again (after a preview that is not committed). */
  restore(): void;
  status(text: string, error?: boolean): void;
  showInCode(span: Span): void;
}

type Context =
  | {
      kind: "edges";
      body: string;
      edges: number[];
      /** Null while `select_reference` runs. */
      ref: RefResult | null;
    }
  | { kind: "op"; body: string }
  /** Faces: only the Same feature / Shared chips (design doc §3.3). */
  | { kind: "faces"; body: string; faces: number[]; ref?: string };

export class EdgeTool {
  private readonly d: EdgeToolDeps;
  private readonly bar: HTMLElement;
  private readonly handle: HTMLElement;
  private ctx: Context | null = null;
  /** Default kind for a new statement; remembered for the session. */
  private kind: EdgeOpKind = "fillet";
  /** The last expansion result, reused when the viewport reports its edges back. */
  private expanded: RefResult | null = null;
  /** After a commit: select the faces of the statement starting here once it renders. */
  private reselectAt: number | null = null;
  private dragging = false;
  private seq = 0;

  constructor(d: EdgeToolDeps) {
    this.d = d;
    this.bar = el("div", "context-bar");
    this.handle = el("div", "edge-handle");
    this.bar.hidden = true;
    this.handle.hidden = true;
    d.container.append(this.bar, this.handle);
    this.attachHandle();
    d.viewport.frameHooks.push(() => this.placeHandle());
    window.addEventListener("keydown", (e) => {
      if (document.activeElement !== document.body) return;
      if ((e.key === "Delete" || e.key === "Backspace") && this.op()) {
        e.preventDefault();
        this.remove();
      }
    });
  }

  /** The bar is showing (an edge selection, or the faces of a fillet/chamfer). */
  get active(): boolean {
    return this.ctx !== null && this.ctx.kind !== "faces";
  }

  // -------------------------------------------------------------------------
  // Selection → context

  onSelection(items: Item[], at: { x: number; y: number } | null): void {
    if (this.dragging) return;
    const r = this.d.rendered();
    const meta = r?.data.meta;
    const kind = selectionKind(items);
    const body = meta ? selectionBody(items, meta) : null;
    const prev = this.ctx;
    this.ctx = null;
    if (r && meta && body && kind === "edges") {
      const edges = items.map((i) => (i as { id: number }).id);
      // The same edges again (e.g. the real mesh shown after a preview): keep the reference.
      const same = prev?.kind === "edges" && prev.ref && sameSet(prev.edges, edges) ? prev.ref : null;
      const reused = same ?? (this.expanded && sameSet(this.expanded.edges, edges) ? this.expanded : null);
      this.ctx = { kind: "edges", body, edges, ref: reused };
      if (!reused) void this.resolve(r, body, edges);
    } else if (r && meta && body && kind === "faces" && this.opOfFaces(items, r)) {
      this.ctx = { kind: "op", body };
    } else if (r && meta && body && kind === "faces") {
      this.ctx = { kind: "faces", body, faces: items.map((i) => (i as { id: number }).id) };
    }
    if (at) this.anchorBar(at);
    this.render();
  }

  /** Call after every real render (the viewport already carried the selection over). */
  afterRender(r: Rendered): void {
    if (this.reselectAt === null) return;
    const at = this.reselectAt;
    this.reselectAt = null;
    // The statement just written made these faces (spec §7.1 `.faces`).
    const faces = r.data.meta.faces.filter((f) => f.feature && lineStart(r.source, f.feature.from) === at);
    if (faces.length) this.d.viewport.setSelection(faces.map((f) => ({ kind: "face", id: f.id })));
  }

  private async resolve(r: Rendered, body: string, edges: number[], expand: Expansion | null = null): Promise<void> {
    const mine = ++this.seq;
    let res: RefResult;
    try {
      res = await selectReference(r.source, body, edges, expand, null);
    } catch (e) {
      res = { ok: false, reference: "", edges, stability: "pick", binding: null, message: String(e) };
    }
    if (!res.ok && !expand && edges.length === 1) {
      // Outside Tauri or on failure: the render's own single-edge reference.
      const own = r.data.meta.edges?.[edges[0]]?.reference;
      if (own) res = { ok: true, reference: own, edges, stability: "generator", binding: null, message: null };
    }
    if (mine !== this.seq) return;
    if (!res.ok) {
      this.d.status(`no reference for this selection: ${res.message ?? "unknown"}`, true);
      return;
    }
    if (expand) {
      this.expanded = res;
      this.d.viewport.setSelection(res.edges.map((id) => ({ kind: "edge", id })));
      return;
    }
    if (this.ctx?.kind === "edges" && sameSet(this.ctx.edges, edges)) {
      this.ctx.ref = res;
      this.render();
    }
  }

  /**
   * Same feature / Shared for selected faces (design doc §3.3): the faces of
   * the feature, shown with their reference, or the edges between two face
   * sets, which then get the fillet/chamfer bar with that reference.
   */
  private async widenFaces(r: Rendered, body: string, faces: number[], how: "feature" | "shared"): Promise<void> {
    const mine = ++this.seq;
    let res: RefResult;
    try {
      res = await selectFaces(r.source, body, faces, how);
    } catch (e) {
      res = { ok: false, reference: "", edges: [], stability: "pick", binding: null, message: String(e) };
    }
    if (mine !== this.seq) return;
    if (!res.ok) {
      this.d.status(`${how === "feature" ? "Same feature" : "Shared"}: ${res.message ?? "no reference"}`, true);
      return;
    }
    if (how === "shared") {
      this.expanded = res;
      this.d.viewport.setSelection(res.edges.map((id) => ({ kind: "edge", id })));
      return;
    }
    const ids = res.faces ?? [];
    this.d.viewport.setSelection(ids.map((id) => ({ kind: "face", id })));
    if (this.ctx?.kind === "faces" && sameSet(this.ctx.faces, ids)) {
      this.ctx.ref = res.reference;
      this.render();
    }
  }

  /** The fillet/chamfer statement the current context edits, if it exists (live document). */
  private op(): EdgeOpLine | null {
    const ctx = this.ctx;
    const r = this.d.rendered();
    if (!ctx || !r || ctx.kind === "faces") return null;
    const doc = this.d.doc();
    if (ctx.kind === "op") {
      const items = this.d.viewport.selected;
      return this.opOfFaces(items, r);
    }
    if (!ctx.ref) return null;
    const span = this.bodySpan(r, ctx.body);
    return span ? findEdgeOp(doc, span, ctx.ref.reference) : null;
  }

  /** All selected faces come from one fillet/chamfer statement: that statement. */
  private opOfFaces(items: Item[], r: Rendered): EdgeOpLine | null {
    const starts = new Set<number>();
    for (const it of items) {
      const f = it.kind === "face" ? r.data.meta.faces[it.id] : null;
      if (!f?.feature) return null;
      starts.add(r.tracker.changes.mapPos(f.feature.from, 1));
    }
    if (starts.size !== 1) return null;
    return edgeOpAt(this.d.doc(), [...starts][0]);
  }

  private bodySpan(r: Rendered, body: string): { from: number; to: number } | null {
    const row = r.data.meta.bodies?.find((b) => b.name === body);
    if (!row) return null;
    const c = r.tracker.changes;
    return { from: c.mapPos(row.span.from, 1), to: c.mapPos(row.append_at, 1) };
  }

  // -------------------------------------------------------------------------
  // Text plans

  /** Changes (live document) that make the statement say `kind` with `valueMm`; [] when nothing to do. */
  private plan(valueMm: number, kind: EdgeOpKind): TextChange[] | null {
    const ctx = this.ctx;
    const r = this.d.rendered();
    if (!ctx || !r) return null;
    const doc = this.d.doc();
    const op = this.op();
    if (op) {
      if (valueMm <= 0) return planRemove(doc, op);
      if (!op.value) return null;
      return [...planValue(op, valueMm), ...(kind !== op.kind ? planToggle(op) : [])];
    }
    if (ctx.kind !== "edges" || !ctx.ref || valueMm <= 0) return valueMm <= 0 ? [] : null;
    const row = r.data.meta.bodies?.find((b) => b.name === ctx.body);
    if (!row) return null;
    const c = r.tracker.changes;
    const binding = ctx.ref.binding ? { at: c.mapPos(ctx.ref.binding.at, 1), text: ctx.ref.binding.text } : null;
    return planAppend(doc, c.mapPos(row.append_at, -1), row.indent, kind, ctx.ref.reference, valueMm, binding);
  }

  /** Commit after checking that the result evaluates (no broken commits). */
  private async commitChecked(changes: TextChange[] | null, what: string): Promise<void> {
    if (!changes) return;
    if (!changes.length) {
      this.d.restore();
      return;
    }
    const res = await this.d.preview(applyChanges(this.d.doc(), changes));
    if (!res.ok) {
      this.d.restore();
      if (!res.stale) this.d.status(`${what}: ${res.message ?? "does not evaluate"}`, true);
      return;
    }
    this.commit(changes);
  }

  private commit(changes: TextChange[]): void {
    const op = this.op();
    // Where the edited statement starts after the edit, to select its faces.
    const appended = !op && changes[0]?.from === changes[0]?.to ? changes[0] : null;
    this.d.apply(changes);
    if (appended) {
      const lead = appended.insert.startsWith("\n") ? 1 : 0;
      // A lazy binding inserted before the append point shifts it.
      const shift = changes.slice(1).reduce((n, c) => (c.from <= appended.from ? n + c.insert.length : n), 0);
      this.reselectAt = appended.from + shift + lead;
    } else if (op && !changes.some((c) => c.from === op.from && c.insert === "")) {
      this.reselectAt = op.from;
    }
  }

  private remove(): void {
    const op = this.op();
    if (op) this.d.apply(planRemove(this.d.doc(), op));
  }

  private setKind(kind: EdgeOpKind): void {
    this.kind = kind;
    const op = this.op();
    if (op && op.kind !== kind) void this.commitChecked(planToggle(op), kind);
    this.render();
  }

  // -------------------------------------------------------------------------
  // Context bar

  private anchorBar(at: { x: number; y: number }): void {
    const r = this.d.container.getBoundingClientRect();
    this.bar.style.left = `${Math.max(8, Math.min(at.x - r.left - 40, r.width - 340))}px`;
    this.bar.style.top = `${Math.max(8, Math.min(at.y - r.top + 28, r.height - 56))}px`;
  }

  private render(): void {
    const ctx = this.ctx;
    this.bar.replaceChildren();
    if (!ctx) {
      this.bar.hidden = true;
      this.handle.hidden = true;
      return;
    }
    if (ctx.kind === "faces") {
      // Faces: widen them (design doc §3.3); Shared turns them into edges.
      const r = this.d.rendered();
      if (ctx.faces.length === 1) {
        const b = button("Same feature", () => r && void this.widenFaces(r, ctx.body, ctx.faces, "feature"));
        b.title = "all faces of this feature (e.g. boss.sides)";
        this.bar.append(b);
      } else {
        const b = button("Shared", () => r && void this.widenFaces(r, ctx.body, ctx.faces, "shared"));
        b.title = "the edges between these faces (edge(a, b)), to fillet or chamfer";
        this.bar.append(b);
      }
      if (ctx.ref) {
        const ref = el("span", "ref");
        ref.textContent = ctx.ref;
        ref.title = "the reference these faces have in code (spec §8)";
        this.bar.append(ref);
      }
      this.bar.hidden = false;
      this.handle.hidden = true;
      return;
    }
    const op = this.op();
    const kind = op?.kind ?? this.kind;

    const seg = el("div", "segmented");
    for (const k of ["fillet", "chamfer"] as EdgeOpKind[]) {
      const b = button(k === "fillet" ? "Fillet" : "Chamfer", () => this.setKind(k));
      b.classList.toggle("active", k === kind);
      seg.append(b);
    }
    this.bar.append(seg);

    // The value: an input when it is a literal, the expression when it is driven.
    const label = el("label", "value");
    label.append(`${LABEL[kind]} `);
    if (op && !op.value) {
      const code = el("code", "driven");
      code.textContent = op.valueText;
      code.title = "driven by an expression: edit it in code";
      label.append(code);
    } else {
      const input = document.createElement("input");
      input.type = "text";
      input.inputMode = "decimal";
      input.size = 5;
      input.placeholder = "0";
      input.value = op?.value ? formatLiteral(op.value.mm, 1) : "";
      input.addEventListener("keydown", (e) => {
        if (e.key === "Enter") {
          const v = parseValue(input.value, op?.value?.mm ?? 0);
          if (v === null) return this.d.status(`not a length: ${input.value}`, true);
          input.blur();
          void this.commitChecked(this.plan(v, kind), `${kind} ${formatLiteral(v, 1)} mm`);
        } else if (e.key === "Escape") input.blur();
        e.stopPropagation();
      });
      label.append(input, " mm");
    }
    this.bar.append(label);

    if (ctx.kind === "edges" && ctx.edges.length === 1) {
      // The edge's size (design doc §3.1): a full circle shows its diameter.
      const mesh = this.d.viewport.mesh;
      const row = mesh?.meta.edges?.[ctx.edges[0]];
      if (mesh && row) {
        const { length, closed } = edgeLength(mesh, this.d.viewport.edgeSegments(row.id));
        const size = el("span", "dims");
        size.textContent =
          closed && row.curve === "circle" ? `⌀ ${formatLiteral(round2(length / Math.PI), 1)} mm` : `${formatLiteral(round2(length), 1)} mm`;
        size.title = closed && row.curve === "circle" ? "diameter of the edge" : "length of the edge";
        this.bar.append(size);
      }
      const titles = {
        loop: "all edges of the face",
        parallel: "all straight edges of this feature parallel to this one",
        feature: "all edges of this feature (F.edges)",
      };
      for (const [name, how] of [
        ["Loop", "loop"],
        ["Parallel", "parallel"],
        ["Same feature", "feature"],
      ] as const) {
        const r = this.d.rendered();
        const b = button(name, () => r && void this.resolve(r, ctx.body, ctx.edges, how));
        b.title = titles[how];
        this.bar.append(b);
      }
    }
    if (op) {
      this.bar.append(button("Code", () => this.d.showInCode(op), "show the statement in the editor"));
      this.bar.append(button("Delete", () => this.remove(), "remove this statement (Delete)"));
    }
    const ref = el("span", "ref");
    ref.textContent = ctx.kind === "edges" ? (ctx.ref?.reference ?? "…") : (op?.reference ?? "");
    if (ctx.kind === "edges" && ctx.ref?.stability === "pick") ref.classList.add("fragile");
    ref.title = "the reference written into the code (spec §8)";
    this.bar.append(ref);
    this.bar.hidden = false;

    this.handle.hidden = !(ctx.kind === "edges" && ctx.ref && !(op && !op.value));
    this.handle.textContent = "";
    this.placeHandle();
  }

  // -------------------------------------------------------------------------
  // Edge handle

  private frame(): EdgeFrame | null {
    return this.ctx?.kind === "edges" ? this.d.viewport.edgeFrame(this.ctx.edges[0]) : null;
  }

  private placeHandle(offsetMm?: number): void {
    if (this.handle.hidden) return;
    const f = this.frame();
    if (!f) {
      this.handle.hidden = true;
      return;
    }
    const op = this.dragging ? null : this.op();
    const kind = op?.kind ?? this.kind;
    const v = offsetMm ?? (op?.value?.mm ?? 0) * handleFactor(kind, f.dihedral);
    const p = this.d.viewport.toClient(f.mid.clone().addScaledVector(f.inward, v));
    const r = this.d.container.getBoundingClientRect();
    this.handle.style.left = `${p.x - r.left}px`;
    this.handle.style.top = `${p.y - r.top}px`;
  }

  private attachHandle(): void {
    const h = this.handle;
    h.addEventListener("pointerdown", (e) => {
      const f = this.frame();
      const ctx = this.ctx;
      if (!f || ctx?.kind !== "edges" || !ctx.ref) return;
      e.preventDefault();
      e.stopPropagation();
      try {
        h.setPointerCapture(e.pointerId);
      } catch {
        // synthetic events (self-test) have no active pointer to capture
      }
      const op = this.op();
      const kind = op?.kind ?? this.kind;
      const k = handleFactor(kind, f.dihedral);
      const start = op?.value?.mm ?? 0;
      // Results per value: true = evaluates, false = kernel error.
      const known = new Map<number, boolean>([[start, true]]);
      let lastGood = start;
      let lastMessage = "";
      let want = start;
      let inflight: Promise<void> | null = null;
      this.dragging = true;
      h.classList.add("dragging");

      const pump = (): void => {
        if (inflight || known.has(want)) return;
        const v = want;
        const changes = this.plan(v, kind);
        if (!changes) return;
        inflight = this.d.preview(applyChanges(this.d.doc(), changes)).then((res) => {
          inflight = null;
          if (!res.stale) known.set(v, res.ok);
          if (res.ok) lastGood = v;
          else if (!res.stale) lastMessage = res.message ?? "does not evaluate";
          pump();
        });
      };

      const move = (ev: PointerEvent): void => {
        const travel = this.d.viewport.travelAlong(ev.clientX, ev.clientY, f.mid, f.inward, e.clientY);
        const step = ev.altKey ? 0.01 : GRID_MM;
        let v = Math.round(Math.max(0, travel / k) / step) * step;
        v = Math.round(v * 100) / 100;
        want = v;
        const shown = known.get(v) === false ? lastGood : v;
        this.placeHandle(shown * k);
        const bad = known.get(v) === false;
        this.d.viewport.showHud(
          ev.clientX,
          ev.clientY,
          v === 0 ? `${kind}: remove` : `${LABEL[kind]} ${formatLiteral(shown, 1)} mm${bad ? `  (max ≈ ${formatLiteral(lastGood, 1)}: ${lastMessage})` : ""}`,
        );
        pump();
      };

      const up = async (ev: PointerEvent): Promise<void> => {
        h.removeEventListener("pointermove", move);
        h.removeEventListener("pointerup", upListener);
        h.removeEventListener("pointercancel", upListener);
        h.classList.remove("dragging");
        this.d.viewport.hideHud();
        const cancelled = ev.type === "pointercancel";
        while (inflight) await inflight;
        if (!cancelled && !known.has(want)) {
          pump();
          while (inflight) await inflight;
        }
        this.dragging = false;
        const v = known.get(want) ? want : lastGood;
        if (cancelled || v === start) {
          this.d.restore();
          this.placeHandle();
          return;
        }
        if (known.get(want) === false) this.d.status(`${kind} clamped to ${formatLiteral(v, 1)} mm: ${lastMessage}`, true);
        const changes = this.plan(v, kind);
        if (changes?.length) this.commit(changes);
        else this.d.restore();
      };
      const upListener = (ev: PointerEvent) => void up(ev);
      h.addEventListener("pointermove", move);
      h.addEventListener("pointerup", upListener);
      h.addEventListener("pointercancel", upListener);
    });
  }
}

/** A typed value: `2.5`, `2.5mm`, `0.1in`, `1cm`, `+0.5` / `-0.5` relative to `current`. */
export function parseValue(text: string, current: number): number | null {
  const m = /^\s*([+-])?\s*(\d+(?:\.\d+)?|\.\d+)\s*(mm|cm|in)?\s*$/.exec(text);
  if (!m) return null;
  const n = Number(m[2]) * { mm: 1, cm: 10, in: 25.4 }[m[3] ?? "mm"]!;
  const v = m[1] === "+" ? current + n : m[1] === "-" ? current - n : n;
  return Math.round(Math.max(0, v) * 100) / 100;
}

function round2(v: number): number {
  return Math.round(v * 100) / 100;
}

function sameSet(a: number[], b: number[]): boolean {
  return a.length === b.length && [...a].sort((x, y) => x - y).every((x, i) => x === [...b].sort((p, q) => p - q)[i]);
}

function lineStart(doc: string, pos: number): number {
  return doc.lastIndexOf("\n", pos - 1) + 1;
}

function el(tag: string, cls: string): HTMLElement {
  const e = document.createElement(tag);
  e.className = cls;
  return e;
}

function button(text: string, onClick: () => void, title = ""): HTMLButtonElement {
  const b = document.createElement("button");
  b.textContent = text;
  if (title) b.title = title;
  b.addEventListener("click", (e) => {
    e.stopPropagation();
    onClick();
  });
  return b;
}
