// Turning and scaling a whole sketch with the Select tool (design doc
// §5.4): the selected sketch gets a frame, its box in the sketch plane.
//
// - A corner handle scales it uniformly about the opposite corner. The
//   width snaps to the grid; Alt: free.
// - The knob above the frame turns it about the frame's centre, with the
//   rotation detents of design doc §5.5 (Alt: 1°). Double-clicking the
//   knob turns it a quarter turn.
// - Dragging shows the sketch transformed; the release rewrites every
//   literal (points, angles, lengths: `planTransform`) after a preview
//   render, so a turn or scale that breaks the model is not written.
// - What can't be turned or scaled from the viewport (computed values,
//   constraints, text for turning) says why in the status bar.

import { Vector3 } from "three/webgpu";
import { applyChanges } from "./edge-ops";
import type { TextChange } from "./editor";
import type { PlaneFrame, SketchRow } from "./mesh";
import { formatLiteral } from "./numbers";
import type { PreviewResult } from "./preview-loop";
import { lineAngle, snapAngle } from "./sketch-lines";
import { planTransform, sketchBounds, xformPoint, type P2, type Xform } from "./sketch-snap";
import { snap } from "./sketch-text";
import type { Viewport } from "./viewport";

export interface SketchFrameDeps {
  viewport: Viewport;
  container: HTMLElement;
  doc(): string;
  mapPos(pos: number, assoc: number): number;
  apply(changes: TextChange[]): void | Promise<void>;
  preview(source: string): Promise<PreviewResult>;
  restore(): void;
  status(text: string, error?: boolean): void;
  grid(): number;
  toPlane(x: number, y: number, f: PlaneFrame): P2 | null;
  /** Show the sketch's overlays transformed (null: as rendered). */
  transform(row: SketchRow, t: Xform | null): void;
  /** A drag starts or ends (to hide the other handles). */
  dragging(on: boolean): void;
}

/** Corners counter-clockwise from the bottom left. */
type Box = [P2, P2, P2, P2];

const SVG = "http://www.w3.org/2000/svg";

export class SketchFrame {
  private readonly d: SketchFrameDeps;
  private row: SketchRow | null = null;
  private box: Box | null = null;
  /** The transform being dragged, shown until the render of the written one. */
  private live: Xform | null = null;
  private busy = false;
  private readonly outline: SVGSVGElement;
  private readonly poly: SVGPolygonElement;
  private readonly corners: HTMLElement[];
  private readonly knob: HTMLElement;

  constructor(d: SketchFrameDeps) {
    this.d = d;
    this.outline = document.createElementNS(SVG, "svg");
    this.outline.classList.add("sketch-frame");
    this.poly = document.createElementNS(SVG, "polygon");
    this.outline.append(this.poly);
    d.container.append(this.outline);
    this.corners = [0, 1, 2, 3].map((k) => {
      const h = document.createElement("div");
      h.className = "sketch-frame-corner";
      h.title = "drag to scale the sketch (Alt: off the grid)";
      h.style.cursor = k % 2 ? "nesw-resize" : "nwse-resize";
      this.attach(h, k);
      d.container.append(h);
      return h;
    });
    this.knob = document.createElement("div");
    this.knob.className = "sketch-frame-rot";
    this.knob.title = "drag to turn the sketch (Alt: 1° steps); double-click: a quarter turn";
    this.attach(this.knob, -1);
    this.knob.addEventListener("dblclick", (e) => {
      e.stopPropagation();
      const row = this.row;
      const c = this.center();
      if (row && c && !this.busy) void this.commit(row, { c, deg: 90, s: 1 });
    });
    d.container.append(this.knob);
    d.viewport.frameHooks.push(() => this.place());
    this.show(null);
  }

  /** Frame `row` (null hides it). */
  show(row: SketchRow | null): void {
    if (this.busy) return;
    this.row = row;
    this.live = null;
    const b = row && sketchBounds(row);
    this.box = b && [b[0], [b[1][0], b[0][1]], b[1], [b[0][0], b[1][1]]];
    const hidden = !this.box;
    this.outline.style.display = hidden ? "none" : "";
    for (const h of [...this.corners, this.knob]) h.hidden = hidden;
    this.place();
  }

  private center(): P2 | null {
    const b = this.box;
    return b && [(b[0][0] + b[2][0]) / 2, (b[0][1] + b[2][1]) / 2];
  }

  private place(): void {
    const row = this.row;
    const b = this.box;
    if (!row || !b) return;
    const v = this.d.viewport;
    const r = this.d.container.getBoundingClientRect();
    const sc = (p: P2) => {
      const s = v.toClient(world(row.frame, this.live ? xformPoint(this.live, p) : p));
      return { x: s.x - r.left, y: s.y - r.top };
    };
    const pts = b.map(sc);
    this.poly.setAttribute("points", pts.map((p) => `${p.x},${p.y}`).join(" "));
    pts.forEach((p, k) => {
      this.corners[k].style.left = `${p.x}px`;
      this.corners[k].style.top = `${p.y}px`;
    });
    const c = sc(this.center()!);
    const top = sc([(b[2][0] + b[3][0]) / 2, b[2][1]]);
    let dx = top.x - c.x;
    let dy = top.y - c.y;
    const l = Math.hypot(dx, dy);
    [dx, dy] = l > 1 ? [dx / l, dy / l] : [0, -1];
    this.knob.style.left = `${top.x + dx * 30}px`;
    this.knob.style.top = `${top.y + dy * 30}px`;
  }

  // -------------------------------------------------------------------------
  // Dragging

  /** Handle `k`: a corner (0–3), or the knob (−1). */
  private attach(h: HTMLElement, k: number): void {
    h.addEventListener("pointerdown", (e) => {
      const row = this.row;
      if (!row || !this.box || this.busy || e.button > 0) return;
      e.preventDefault();
      e.stopPropagation();
      const note = !row.moves?.length ? (row.move_note ?? "it has nothing to move") : k < 0 ? row.turn_note : row.scale_note;
      if (note) return this.d.status(`can't ${k < 0 ? "turn" : "scale"} ${row.name}: ${note}`, true);
      try {
        h.setPointerCapture(e.pointerId);
      } catch {
        // synthetic events (self-test) have no active pointer to capture
      }
      this.drag(h, e, row, k);
    });
  }

  private drag(h: HTMLElement, e0: PointerEvent, row: SketchRow, k: number): void {
    const f = row.frame;
    const box = this.box!;
    const c = this.center()!;
    const q0 = this.d.toPlane(e0.clientX, e0.clientY, f);
    if (!q0) return;
    const w0 = box[2][0] - box[0][0];
    const h0 = box[2][1] - box[0][1];
    /** The transform the pointer at `q` asks for, and the HUD text. */
    const want = (q: P2, fine: boolean): { t: Xform; hud: string } => {
      if (k < 0) {
        const deg = snapAngle(lineAngle(c, q) - lineAngle(c, q0), [], fine);
        return { t: { c, deg, s: 1 }, hud: `${deg}°` };
      }
      // uniform, about the opposite corner, along the diagonal
      const a = box[(k + 2) % 4];
      const g: P2 = [box[k][0] - a[0], box[k][1] - a[1]];
      const len2 = g[0] * g[0] + g[1] * g[1];
      let s = len2 > 0 ? ((q[0] - a[0]) * g[0] + (q[1] - a[1]) * g[1]) / len2 : 1;
      // the larger side lands on the grid
      const side = Math.max(w0, h0);
      const grid = fine ? 0.01 : this.d.grid();
      if (side > 0) s = Math.max(snap(s * side, grid), grid) / side;
      return { t: { c: a, deg: 0, s }, hud: `${fmt(w0 * s)} × ${fmt(h0 * s)} mm` };
    };
    this.d.dragging(true);
    let last: Xform | null = null;
    const move = (ev: PointerEvent) => {
      const q = this.d.toPlane(ev.clientX, ev.clientY, f);
      if (!q) return;
      const { t, hud } = want(q, ev.altKey);
      last = t;
      this.live = t;
      this.d.transform(row, t);
      this.place();
      this.d.viewport.showHud(ev.clientX, ev.clientY, hud);
    };
    const up = (ev: PointerEvent) => {
      h.removeEventListener("pointermove", move);
      h.removeEventListener("pointerup", up);
      h.removeEventListener("pointercancel", up);
      this.d.viewport.hideHud();
      const t = last;
      if (ev.type === "pointercancel" || !t || (t.deg === 0 && Math.abs(t.s - 1) < 1e-9)) return this.reset(row);
      void this.commit(row, t);
    };
    h.addEventListener("pointermove", move);
    h.addEventListener("pointerup", up);
    h.addEventListener("pointercancel", up);
  }

  /** Preview, then write the transform `t` of `row`. */
  private async commit(row: SketchRow, t: Xform): Promise<void> {
    const doc = this.d.doc();
    const plan = planTransform(doc, row, t, (p, a) => this.d.mapPos(p, a));
    const what = t.deg ? "turn" : "scale";
    if (!plan || "note" in plan) {
      this.d.status(plan ? `can't ${what} ${row.name}: ${plan.note}` : `${row.name} was edited since the last render: try again`, true);
      return this.reset(row);
    }
    this.busy = true;
    this.live = t;
    this.d.transform(row, t);
    const res = await this.d.preview(applyChanges(doc, plan));
    this.busy = false;
    if (!res.ok) {
      this.d.restore();
      if (!res.stale) this.d.status(`${what} ${row.name}: ${res.message ?? "does not evaluate"}`, true);
      return this.reset(row);
    }
    if (this.d.doc() !== doc) {
      this.d.status("the text changed meanwhile: try again", true);
      return this.reset(row);
    }
    this.d.dragging(false);
    await this.d.apply(plan);
  }

  private reset(row: SketchRow): void {
    this.live = null;
    this.d.transform(row, null);
    this.d.dragging(false);
    this.place();
  }
}

function world(f: PlaneFrame, p: P2): Vector3 {
  return new Vector3(...f.origin).addScaledVector(new Vector3(...f.u), p[0]).addScaledVector(new Vector3(...f.v), p[1]);
}

function fmt(v: number): string {
  return formatLiteral(Math.round(v * 100) / 100, 1);
}
