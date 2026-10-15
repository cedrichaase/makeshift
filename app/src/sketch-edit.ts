// Editing sketch geometry with the Select tool (design doc §5.4–§5.6, spec
// §13): a picked entity of the active sketch shows handles and labels.
//
// - Point handles on a line's, arc's or slot's ends and a circle's centre:
//   dragging rewrites the literal or `~` hint that controls the point
//   (following `from: l1.end` to `l1`'s `to:`).
// - A rotation knob past a line's end (pivot: its start, keeping its
//   length), past a slot's end (pivot: its middle) and above a rectangle
//   (pivot: its `at:`, writing `angle:`). Detents every 15°, strong ones at
//   right angles to the axes and to the adjacent line; Alt: 1°.
// - A line's length, angle and (when it is chained to a line before it)
//   corner labels, each with a lock (design doc §5.6). Tapping the lock
//   appends a `constrain` of the fixed forms and turns the chain's free
//   points into hints, or removes that `constrain`. Typing a value sets it
//   and locks it.
// - In a constrained sketch the remaining degrees of freedom show as dots on
//   the points that are still free, and after every drag or lock every hint
//   is rewritten to its solved position (rounded).
//
// Every edit is preview-rendered first; one that doesn't evaluate is not
// written (the drag holds at the last one that did).

import { Vector3 } from "three/webgpu";
import { applyChanges } from "./edge-ops";
import { parseValue, type Rendered } from "./edge-tool";
import type { TextChange } from "./editor";
import type { EntityRow, PlaneFrame, SketchRow, Span } from "./mesh";
import { formatLiteral } from "./numbers";
import { PreviewLoop, type PreviewResult } from "./preview-loop";
import {
  angleLock,
  composeChanges,
  cornerAngle,
  cornerLock,
  findLock,
  freePoints,
  lineAngle,
  lockStatement,
  planLock,
  planName,
  planPointMove,
  planRectAngle,
  planSettleHints,
  planUnlock,
  polar,
  r2,
  rotateAbout,
  snapAngle,
  type LockSpec,
  type P2,
} from "./sketch-lines";
import { freshName, snap } from "./sketch-text";
import type { Viewport } from "./viewport";

export interface SketchEditDeps {
  viewport: Viewport;
  container: HTMLElement;
  doc(): string;
  rendered(): Rendered | null;
  apply(changes: TextChange[]): void;
  preview(source: string): Promise<PreviewResult>;
  restore(): void;
  status(text: string, error?: boolean): void;
  /** The grid step that follows the zoom. */
  grid(): number;
  toPlane(x: number, y: number, f: PlaneFrame): P2 | null;
  /** A draft outline on the sketch plane while dragging (null clears it). */
  showDraft(pts: P2[] | null, f: PlaneFrame): void;
  /** Called with the edit's own wording when a drag starts and ends (to hide other overlays). */
  dragging(on: boolean): void;
}

type Family = "length" | "angle" | "corner";
/** Entities with one point handle, their `at:` (a teardrop's is its circle's centre). */
const ONE_POINT = ["circle", "teardrop", "point"];

interface Picked {
  /** The sketch: its name (null for an anonymous one) and index in `meta.sketches`. */
  name: string | null;
  index: number;
  entity: number;
}

const LOCKED = "\u{1F512}︎";
const UNLOCKED = "\u{1F513}︎";

export class SketchEdit {
  private readonly d: SketchEditDeps;
  private picked: Picked | null = null;
  /** The active sketch (for its free points), whether or not an entity is picked. */
  private activeRow: SketchRow | null = null;
  private readonly ends: HTMLElement[];
  private readonly knob: HTMLElement;
  private readonly labels: Record<Family, HTMLElement>;
  private free: { p: P2; el: HTMLElement }[] = [];
  private freeFrame: PlaneFrame | null = null;
  private busy = false;
  private editing: HTMLInputElement | null = null;

  constructor(d: SketchEditDeps) {
    this.d = d;
    this.ends = [0, 1].map((k) => {
      const h = document.createElement("div");
      h.className = "sketch-pt";
      h.hidden = true;
      h.title = "drag to move this point";
      this.attachDrag(h, { kind: "point", end: k });
      d.container.append(h);
      return h;
    });
    this.knob = document.createElement("div");
    this.knob.className = "sketch-rot";
    this.knob.hidden = true;
    this.knob.title = "drag to rotate (Alt: 1° steps)";
    this.attachDrag(this.knob, { kind: "rotate", end: 1 });
    d.container.append(this.knob);
    const label = (family: Family): HTMLElement => {
      const l = document.createElement("div");
      l.className = "dim-label line-dim";
      l.hidden = true;
      const val = document.createElement("span");
      val.className = "val";
      val.title = "type to set it (and lock it)";
      const lock = document.createElement("button");
      lock.className = "lock";
      l.append(val, lock);
      l.addEventListener("pointerdown", (e) => e.stopPropagation());
      val.addEventListener("pointerdown", (e) => {
        e.preventDefault();
        this.editLabel(family);
      });
      lock.addEventListener("click", (e) => {
        e.stopPropagation();
        void this.toggleLock(family);
      });
      d.container.append(l);
      return l;
    };
    this.labels = { length: label("length"), angle: label("angle"), corner: label("corner") };
    d.viewport.frameHooks.push(() => this.place());
    window.addEventListener("keydown", (e) => {
      const g = this.geometry();
      if (!g || g.e.kind !== "line" || this.editing || document.activeElement !== document.body) return;
      if (e.metaKey || e.ctrlKey || e.altKey || !/^[0-9.+-]$/.test(e.key)) return;
      e.preventDefault();
      this.editLabel("length", e.key);
    });
  }

  /** An entity of a sketch is picked (shows its handles and labels). */
  get active(): boolean {
    return this.picked !== null;
  }

  /** Pick an entity of `row` (null clears); `row` also becomes the sketch whose free points show. */
  show(row: SketchRow | null, entity: number | null): void {
    const r = this.d.rendered();
    const index = row && r ? (r.data.meta.sketches ?? []).indexOf(row) : -1;
    this.picked = row && entity !== null && index >= 0 ? { name: row.name, index, entity } : null;
    this.activeRow = row;
    this.stopEditing();
    this.render();
  }

  private row(): SketchRow | null {
    const p = this.picked;
    return p ? (this.d.rendered()?.data.meta.sketches?.[p.index] ?? null) : null;
  }

  private text = (s: Span): string => this.d.rendered()?.source.slice(s.from, s.to) ?? "";

  private mapPos = (pos: number, assoc: number): number => this.d.rendered()?.tracker.changes.mapPos(pos, assoc) ?? pos;

  /** The picked entity and its neighbours. */
  private geometry(): { row: SketchRow; e: EntityRow; i: number; prev: number | null } | null {
    const row = this.row();
    const p = this.picked;
    const e = p && row?.entities?.[p.entity];
    if (!row || !p || !e) return null;
    let prev: number | null = null;
    if (e.kind === "line") {
      const a = e.ends[0];
      const j = (row.entities ?? []).findIndex((o, k) => k !== p.entity && o.kind === "line" && Math.hypot(o.ends[1][0] - a[0], o.ends[1][1] - a[1]) < 1e-6);
      prev = j >= 0 ? j : null;
    }
    return { row, e, i: p.entity, prev };
  }

  // -------------------------------------------------------------------------
  // Labels and handles

  private render(): void {
    const g = this.geometry();
    const e = g?.e;
    this.ends.forEach((h, k) => {
      const n = !e ? 0 : ["line", "arc", "slot"].includes(e.kind) ? 2 : ONE_POINT.includes(e.kind) ? 1 : 0;
      h.hidden = k >= n;
    });
    // a sketch of one rectangle turns with its frame's knob (sketch-frame.ts)
    const alone = g?.row.entities?.length === 1;
    this.knob.hidden = !e || !(e.kind === "line" || e.kind === "slot" || (e.kind === "rect" && !!e.rot && !alone));
    for (const [family, l] of Object.entries(this.labels) as [Family, HTMLElement][]) {
      const shown = !!g && e!.kind === "line" && (family !== "corner" || g.prev !== null);
      l.hidden = !shown;
      if (!shown) continue;
      const v = this.value(family)!;
      const lock = this.lockOf(family);
      const c = lock >= 0 ? g!.row.constraints![lock].lock! : null;
      const val = l.querySelector<HTMLElement>(".val")!;
      val.textContent = family === "length" ? `${formatLiteral(r2(v), 1)} mm` : `${family === "corner" ? "∟" : "∠"} ${round1(v)}°`;
      const btn = l.querySelector<HTMLButtonElement>(".lock")!;
      btn.textContent = c?.driven ? "{}" : lock >= 0 ? LOCKED : UNLOCKED;
      btn.title = c?.driven
        ? "driven by an expression: change it in code"
        : lock >= 0
          ? `locked (${this.text(g!.row.constraints![lock].span)}): click to unlock`
          : "click to lock this value";
      l.classList.toggle("locked", lock >= 0);
      l.classList.toggle("driven", !!c?.driven);
    }
    this.renderFree();
    this.place();
    this.d.viewport.requestRender();
  }

  /** Small dots on the points a constrained sketch leaves free (design doc §5.4). */
  private renderFree(): void {
    const row = this.activeRow;
    const pts = row && row.dof ? freePoints(row, this.text) : [];
    while (this.free.length > pts.length) this.free.pop()!.el.remove();
    while (this.free.length < pts.length) {
      const el = document.createElement("div");
      el.className = "dof-pt";
      el.title = "free: the constraints don't fix this point";
      this.d.container.append(el);
      this.free.push({ p: [0, 0], el });
    }
    pts.forEach((p, i) => (this.free[i].p = p));
    this.freeFrame = row?.frame ?? null;
  }

  /** The current value of a line's dimension: mm, or degrees. */
  private value(family: Family): number | null {
    const g = this.geometry();
    if (!g || g.e.kind !== "line") return null;
    const [a, b] = g.e.ends;
    if (family === "length") return Math.hypot(b[0] - a[0], b[1] - a[1]);
    if (family === "angle") return lineAngle(a, b);
    if (g.prev === null) return null;
    return cornerAngle(a, g.row.entities![g.prev].ends[0], b);
  }

  private lockOf(family: Family): number {
    const g = this.geometry();
    if (!g || !g.e.name) return -1;
    if (family !== "corner") return findLock(g.row, family, [g.e.name]);
    const pn = g.prev !== null ? g.row.entities![g.prev].name : null;
    return pn ? findLock(g.row, "corner", [pn, g.e.name]) : -1;
  }

  private place(): void {
    const v = this.d.viewport;
    const box = this.d.container.getBoundingClientRect();
    const put = (el: HTMLElement, s: { x: number; y: number }) => {
      el.style.left = `${s.x - box.left}px`;
      el.style.top = `${s.y - box.top}px`;
    };
    if (this.freeFrame) for (const f of this.free) put(f.el, v.toClient(world(this.freeFrame, f.p)));
    const g = this.geometry();
    if (!g) return;
    const f = g.row.frame;
    const sc = (p: P2) => v.toClient(world(f, p));
    const e = g.e;
    const ends = ONE_POINT.includes(e.kind) ? [e.ends[0]] : e.ends.slice(0, 2);
    ends.forEach((p, k) => put(this.ends[k], sc(p)));
    const dir = (a: { x: number; y: number }, b: { x: number; y: number }) => {
      const l = Math.hypot(b.x - a.x, b.y - a.y) || 1;
      return { x: (b.x - a.x) / l, y: (b.y - a.y) / l };
    };
    if (e.kind === "line" || e.kind === "slot") {
      const [a, b] = [sc(e.ends[0]), sc(e.ends[1])];
      const t = dir(a, b);
      put(this.knob, { x: b.x + t.x * 22, y: b.y + t.y * 22 });
      if (e.kind === "line") {
        const nrm = { x: -t.y, y: t.x };
        put(this.labels.length, { x: (a.x + b.x) / 2 + nrm.x * 18, y: (a.y + b.y) / 2 + nrm.y * 18 });
        put(this.labels.angle, { x: b.x + t.x * 22 - nrm.x * 22, y: b.y + t.y * 22 - nrm.y * 22 });
        if (g.prev !== null) {
          const p = sc(g.row.entities![g.prev].ends[0]);
          const u = dir(a, p);
          const bis = dir({ x: 0, y: 0 }, { x: t.x + u.x, y: t.y + u.y });
          put(this.labels.corner, { x: a.x + bis.x * 34, y: a.y + bis.y * 34 });
        }
      }
    } else if (e.kind === "rect") {
      const c = e.ends;
      const top = sc([(c[2][0] + c[3][0]) / 2, (c[2][1] + c[3][1]) / 2]);
      const mid = sc([(c[0][0] + c[2][0]) / 2, (c[0][1] + c[2][1]) / 2]);
      const t = dir(mid, top);
      put(this.knob, { x: top.x + t.x * 22, y: top.y + t.y * 22 });
    }
  }

  // -------------------------------------------------------------------------
  // Dragging points and rotating

  private attachDrag(h: HTMLElement, how: { kind: "point" | "rotate"; end: number }): void {
    h.addEventListener("pointerdown", (e) => {
      const g = this.geometry();
      if (!g || this.busy) return;
      e.preventDefault();
      e.stopPropagation();
      try {
        h.setPointerCapture(e.pointerId);
      } catch {
        // synthetic events (self-test) have no active pointer to capture
      }
      void this.drag(h, e, g, how);
    });
  }

  private async drag(
    h: HTMLElement,
    e0: PointerEvent,
    g: { row: SketchRow; e: EntityRow; i: number; prev: number | null },
    how: { kind: "point" | "rotate"; end: number },
  ): Promise<void> {
    const { row, e, i } = g;
    const f = row.frame;
    const doc0 = this.d.doc();
    const end = ONE_POINT.includes(e.kind) ? 0 : how.end;
    /** What the pointer at `q` writes, the draft to show and the HUD text. */
    const plan = (q: P2, fine: boolean): { changes: TextChange[]; draft: P2[]; hud: string } | { note: string } => {
      const mv = (k: number, p: P2) => planPointMove(doc0, row, i, k, p, this.text, this.mapPos);
      if (how.kind === "point") {
        const grid = fine ? 0 : this.d.grid();
        const p = this.snapPoint([snap(q[0], grid), snap(q[1], grid)], f, row, i);
        const c = mv(end, p);
        if (!Array.isArray(c)) return c;
        const other = e.ends.length > 1 ? e.ends[1 - end] : null;
        return { changes: c, draft: other && e.kind !== "rect" ? [other, p] : [p], hud: `(${fmt(p[0])}, ${fmt(p[1])})` };
      }
      if (e.kind === "rect") {
        const rot = e.rot!;
        const deg = snapAngle(lineAngle(rot.pivot, q) - 90, [], fine);
        const c = planRectAngle(doc0, rot, deg, this.mapPos);
        if (!c) return { note: "the sketch was edited since the last render: try again" };
        const corners = e.ends.map((p) => rotateAbout(p, rot.pivot, deg - rot.deg));
        return { changes: c, draft: [...corners, corners[0]], hud: `angle ${round1(deg)}°` };
      }
      const [a, b] = e.ends;
      const len = Math.hypot(b[0] - a[0], b[1] - a[1]);
      if (e.kind === "slot") {
        const m: P2 = [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2];
        const deg = snapAngle(lineAngle(m, q), [], fine);
        const na = polar(m, len / 2, deg + 180);
        const nb = polar(m, len / 2, deg);
        const c0 = mv(0, na);
        const c1 = mv(1, nb);
        if (!Array.isArray(c0)) return c0;
        if (!Array.isArray(c1)) return c1;
        return { changes: [...c0, ...c1], draft: [na, nb], hud: `∠ ${round1(deg)}°` };
      }
      const prev = g.prev !== null ? row.entities![g.prev] : null;
      const refs = prev ? [lineAngle(prev.ends[0], prev.ends[1])] : [];
      const deg = snapAngle(lineAngle(a, q), refs, fine);
      const nb = polar(a, len, deg);
      const c = mv(1, nb);
      if (!Array.isArray(c)) return c;
      const corner = prev ? `  ∟ ${round1(cornerAngle(a, prev.ends[0], nb))}°` : "";
      return { changes: c, draft: [a, nb], hud: `∠ ${round1(deg)}°${corner}` };
    };
    const first = plan(this.d.toPlane(e0.clientX, e0.clientY, f) ?? e.ends[end] ?? [0, 0], false);
    if ("note" in first) {
      this.d.status(`can't change ${e.name ?? `the ${e.kind}`}: ${first.note}`, true);
      return;
    }
    const key = (c: TextChange[] | null) => JSON.stringify(c ?? []);
    const solved = new Map<string, SketchRow | undefined>();
    const loop = new PreviewLoop<TextChange[] | null>(
      null,
      key,
      (c) => (c ? applyChanges(doc0, c) : null),
      async (src, c) => {
        const res = await this.d.preview(src);
        if (res.ok) solved.set(key(c), this.sameRow(res.sketches, row));
        return res;
      },
    );
    this.busy = true;
    this.d.dragging(true);
    let want: TextChange[] | null = null;
    let wantNote = "";
    const move = (ev: PointerEvent) => {
      const q = this.d.toPlane(ev.clientX, ev.clientY, f);
      if (!q) return;
      const p = plan(q, ev.altKey);
      if ("note" in p) {
        wantNote = p.note;
        this.d.viewport.showHud(ev.clientX, ev.clientY, p.note);
        return;
      }
      want = p.changes.length ? p.changes : null;
      const bad = loop.status(want) === false;
      this.d.showDraft(p.draft, f);
      this.d.viewport.showHud(ev.clientX, ev.clientY, p.hud + (bad ? `  (${loop.lastMessage})` : ""));
      loop.request(want);
    };
    const done = new Promise<boolean>((resolve) => {
      const up = (ev: PointerEvent) => {
        h.removeEventListener("pointermove", move);
        h.removeEventListener("pointerup", up);
        h.removeEventListener("pointercancel", up);
        resolve(ev.type !== "pointercancel");
      };
      h.addEventListener("pointermove", move);
      h.addEventListener("pointerup", up);
      h.addEventListener("pointercancel", up);
    });
    const ok = await done;
    this.d.viewport.hideHud();
    const v = ok ? await loop.settle() : null;
    this.busy = false;
    this.d.dragging(false);
    this.d.showDraft(null, f);
    if (!v) {
      if (wantNote) this.d.status(wantNote, true);
      this.d.restore();
      this.render();
      return;
    }
    if (loop.status(want) === false) this.d.status(`${loop.lastMessage}; wrote the last one that worked`, true);
    if (this.d.doc() !== doc0) {
      this.d.status("the text changed during the drag: try again", true);
      return this.render();
    }
    this.d.apply(this.settled(doc0, v, solved.get(key(v))));
  }

  /** `first`, then every hint of the candidate's sketch rewritten to its solved value. */
  private settled(doc: string, first: TextChange[], cand: SketchRow | undefined): TextChange[] {
    if (!cand?.hints?.length) return first;
    const settle = planSettleHints(applyChanges(doc, first), cand);
    return settle.length ? composeChanges(doc, first, settle) : first;
  }

  /** The same sketch in a candidate's payload: by name, or by position. */
  private sameRow(rows: SketchRow[] | undefined, row: SketchRow): SketchRow | undefined {
    if (!rows) return undefined;
    if (row.name) return rows.find((s) => s.name === row.name && !s.repeated);
    return rows[this.d.rendered()?.data.meta.sketches?.indexOf(row) ?? -1];
  }

  /** Snap to the other points of the sketch within 8 px (exact), else keep the grid value. */
  private snapPoint(p: P2, _f: PlaneFrame, row: SketchRow, self: number): P2 {
    const tol = 8 * this.d.viewport.mmPerPx();
    let best: P2 = p;
    let dist = tol;
    (row.entities ?? []).forEach((e, k) => {
      if (k === self) return;
      for (const q of e.kind === "rect" ? e.ends : e.ends.slice(0, 2)) {
        const dd = Math.hypot(q[0] - p[0], q[1] - p[1]);
        if (dd < dist) [best, dist] = [[r2(q[0]), r2(q[1])], dd];
      }
    });
    return best;
  }

  // -------------------------------------------------------------------------
  // Locks

  /** Lock with the current value, or unlock (design doc §5.6). */
  private async toggleLock(family: Family): Promise<void> {
    const g = this.geometry();
    if (!g || this.busy) return;
    const lock = this.lockOf(family);
    if (lock >= 0) {
      const c = g.row.constraints![lock];
      if (c.lock?.driven) return this.d.status(`${this.text(c.span)} is driven by an expression: change it in code`, true);
      return void this.commit(planUnlock(this.d.doc(), g.row, lock, this.mapPos), `unlock ${this.text(c.span)}`, null);
    }
    await this.lock(family, this.value(family)!);
  }

  /** Set a line's dimension to `v` and lock it (or change its lock's value). */
  private async lock(family: Family, v: number): Promise<void> {
    const g = this.geometry();
    if (!g) return;
    const doc = this.d.doc();
    const changes: TextChange[] = [];
    let taken = doc;
    const nameOf = (k: number): string | null => {
      const e = g.row.entities![k];
      if (e.name) return e.name;
      const n = freshName(taken, "l");
      const c = planName(doc, e, n, this.mapPos);
      if (!c) return null;
      taken += ` ${n}`;
      changes.push(...c);
      return n;
    };
    const name = nameOf(g.i);
    const prev = family === "corner" && g.prev !== null ? nameOf(g.prev) : null;
    if (!name || (family === "corner" && !prev)) return this.d.status("can't name the line in code: lock it in code", true);
    const spec: LockSpec =
      family === "length" ? { kind: "length", lines: [name], value: r2(v) } : family === "angle" ? angleLock(name, v) : cornerLock(prev!, name, v);
    const existing = this.lockOf(family);
    if (existing >= 0) {
      const c = g.row.constraints![existing];
      if (c.lock?.driven) return this.d.status(`${this.text(c.span)} is driven by an expression: change it in code`, true);
      changes.push({ from: this.mapPos(c.span.from, 1), to: this.mapPos(c.span.to, -1), insert: lockStatement(spec) });
    } else {
      const lines = family === "corner" ? [g.prev!, g.i] : [g.i];
      changes.push(...planLock(doc, g.row, spec, lines, this.text, this.mapPos));
    }
    await this.commit(changes, lockStatement(spec), g.row);
  }

  /** Preview, then write `changes` (settling the sketch's hints when it has constraints). */
  private async commit(changes: TextChange[], what: string, row: SketchRow | null): Promise<boolean> {
    const doc = this.d.doc();
    const cand = applyChanges(doc, changes);
    this.busy = true;
    const res = await this.d.preview(cand);
    this.busy = false;
    if (!res.ok) {
      this.d.restore();
      if (!res.stale) this.d.status(`${what}: ${res.message ?? "does not evaluate"}`, true);
      return false;
    }
    if (this.d.doc() !== doc) {
      this.d.status("the text changed meanwhile: try again", true);
      return false;
    }
    const target = row ?? this.row();
    this.d.apply(target ? this.settled(doc, changes, this.sameRow(res.sketches, target)) : changes);
    return true;
  }

  // -------------------------------------------------------------------------
  // Typing a value

  private editLabel(family: Family, typed?: string): void {
    const g = this.geometry();
    const l = this.labels[family];
    if (!g || l.hidden) return;
    const lock = this.lockOf(family);
    if (lock >= 0 && g.row.constraints![lock].lock?.driven) {
      return this.d.status(`${this.text(g.row.constraints![lock].span)} is driven by an expression: change it in code`, true);
    }
    this.stopEditing();
    const now = this.value(family)!;
    const input = document.createElement("input");
    input.type = "text";
    input.inputMode = "decimal";
    input.size = 6;
    input.value = family === "length" ? formatLiteral(r2(now), 1) : String(round1(now));
    const val = l.querySelector<HTMLElement>(".val")!;
    val.replaceChildren(input, family === "length" ? " mm" : "°");
    l.classList.add("editing");
    this.editing = input;
    input.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") {
        e.preventDefault();
        this.stopEditing();
        this.render();
      } else if (e.key === "Enter") {
        e.preventDefault();
        const v = family === "length" ? parseValue(input.value, now) : parseAngle(input.value, now);
        if (v === null || (family === "length" && v < 0.01)) {
          input.select();
          return this.d.status(`not a ${family === "length" ? "length" : "angle"}: ${input.value}`, true);
        }
        this.stopEditing();
        this.render();
        void this.lock(family, v);
      }
    });
    input.addEventListener("focusout", () => {
      if (this.editing === input) {
        this.stopEditing();
        this.render();
      }
    });
    input.focus();
    if (typed !== undefined) input.value = typed;
    else input.select();
  }

  private stopEditing(): void {
    const input = this.editing;
    if (!input) return;
    this.editing = null;
    for (const l of Object.values(this.labels)) l.classList.remove("editing");
    if (document.activeElement === input) input.blur();
  }
}

/** Degrees: `30`, `30deg`, `30°`, or `+15` / `-15` relative to `current`. */
export function parseAngle(text: string, current: number): number | null {
  const m = /^\s*([+-])?\s*(\d+(?:\.\d+)?|\.\d+)\s*(deg|°)?\s*$/.exec(text);
  if (!m) return null;
  const n = Number(m[2]);
  const v = m[1] === "+" ? current + n : m[1] === "-" ? current - n : n;
  return round1(v);
}

function world(f: PlaneFrame, p: P2): Vector3 {
  return new Vector3(...f.origin).addScaledVector(new Vector3(...f.u), p[0]).addScaledVector(new Vector3(...f.v), p[1]);
}

function round1(x: number): number {
  return Math.round(x * 10) / 10 + 0;
}

function fmt(v: number): string {
  return formatLiteral(r2(v), 1);
}
