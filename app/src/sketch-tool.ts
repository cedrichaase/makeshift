// Sketching on faces and the bed, and turning a sketch into material
// (design doc §5, spec §13).
//
// - A tool strip (Select, Rectangle, Circle; keys V, R, C). With a shape
//   tool, a drag that starts on a flat face draws on that face's plane; one
//   that starts on empty space draws on the bed. Fingers only draw while no
//   Pencil has been seen (design doc §8).
// - The first shape writes a named sketch block (in the face's body, or at
//   the end of the file on `xy`); more shapes on the same plane are added to
//   it. Values snap to a grid that follows the zoom.
// - The sketch being worked on (and any named sketch nothing uses yet) is
//   shown filled. Clicking it selects it; outside sketch mode its arrow
//   handle drags along the normal: out = extrude (a new body on the bed), in
//   = cut, past the far side = `depth: through`. Candidates are previewed;
//   the release commits the last one that evaluated. Sketch mode has no
//   handle: there a sketch is only drawn, moved and sized.
// - Sizing (design doc §6.1): a selected sketch shows its size beside the
//   shape (w and h, or ⌀); typing changes it (`sketch-dims.ts`).
// - Sketch mode (design doc §5.1): Sketch in a flat face's context bar
//   locks drawing to that face's plane and turns the camera
//   to face it, animating into an orthographic view. Done, Esc, or turning
//   the sketch into material leaves it and animates back to perspective. A
//   drag that starts off the face leaves it too, and orbits as usual.
// - Moving (design doc §5.3, §5.4): with Select, dragging a visible sketch
//   moves the whole sketch on its plane, rewriting its point literals on
//   release. Its centre snaps to the grid, and to the centre of the face
//   it sits on, a hole in it, or a rectangle or circle of another sketch on
//   the same plane, or to one of a rectangle's centre lines. Dotted guides
//   show what it is centred on. Alt turns all snapping off.
// - Turning and scaling (design doc §5.4): the selected sketch's frame,
//   `sketch-frame.ts`; its overlays turn and scale live while it is dragged.
// - Lines (design doc §5.2): the Line tool (L) draws a chain, one click per
//   point; each segment is written as it is clicked, as a named `line`
//   chained to the previous one (`l2 = line from: l1.end to: (…)`).
//   Clicking the first point again closes it (`to: l1.start`); Esc, Enter
//   or clicking the last point again ends it.
// - Freehand (design doc §5.2, ADR 0005): the Freehand tool (F) draws a
//   stroke, with any pointer; lifting it offers the shapes it looks like
//   (`freehand.ts`), and holding still at its end takes the best at once.
//   Only the chosen shape is written.
// - Text (design doc §5.8): the Text tool (T) places a `text` like a shape,
//   a click at a size for the zoom, a drag at its height. It is then
//   picked, with its string selected; a picked text has its own box and
//   bar instead of the sketch's frame (`text-box.ts`).
// - Datum planes (design doc §5.1): off the model, shapes go on the plane
//   picked in the strip (xy, the bed, by default; or xz / yz).
// - Points, rotation and locks of the picked entity: `sketch-edit.ts`.

import {
  BufferGeometry,
  DoubleSide,
  Float32BufferAttribute,
  Line,
  LineBasicMaterial,
  LineSegments,
  Matrix4,
  Mesh,
  MeshBasicMaterial,
  Shape as ThreeShape,
  ShapeGeometry,
  Vector2,
  Vector3,
} from "three/webgpu";
import { bundledFonts, log, recognizeStroke, type FreehandRow } from "./bridge";
import type { TextChange } from "./editor";
import { FreehandChip, HOLD_MS, HOLD_PX, MIN_STROKE_PX, outlinePath, strokeJson } from "./freehand";
import type { Rendered } from "./edge-tool";
import type { FaceInfo, PlaneFrame, SketchRow } from "./mesh";
import { formatLiteral } from "./numbers";
import { PreviewLoop, type PreviewResult } from "./preview-loop";
import {
  circleFrom,
  freshName,
  insidePolygon,
  planAddShape,
  planNewSketch,
  planSolid,
  rectFrom,
  snap,
  solidFor,
  solidLine,
  type Shape,
  type SketchTarget,
  type Solid,
} from "./sketch-text";
import { applyChanges } from "./edge-ops";
import { faceTargets, planMove, sketchCenter, sketchTargets, snapCenter, type Guide, type P2, type SnapTarget, type Xform } from "./sketch-snap";
import { SketchFrame } from "./sketch-frame";
import { faceExtent } from "./measure";
import { SketchDims } from "./sketch-dims";
import { SketchEdit } from "./sketch-edit";
import { lineAngle, nextSegment, type Chain } from "./sketch-lines";
import type { DatumPlane } from "./sketch-text";
import { TextBox } from "./text-box";
import { DEFAULT_FONT, DEFAULT_STRING, clickSize, textFromDrag, textStatement } from "./text-edit";
import type { PointerTool, Viewport } from "./viewport";

type ToolName = "select" | "line" | "rect" | "circle" | "text" | "freehand";

const BED: PlaneFrame = { origin: [0, 0, 0], u: [1, 0, 0], v: [0, 1, 0], n: [0, 0, 1] };
/** Datum plane frames (spec §6.2). */
const DATUM: Record<DatumPlane, PlaneFrame> = {
  xy: BED,
  xz: { origin: [0, 0, 0], u: [1, 0, 0], v: [0, 0, 1], n: [0, -1, 0] },
  yz: { origin: [0, 0, 0], u: [0, 1, 0], v: [0, 0, 1], n: [1, 0, 0] },
};
/**
 * The drawing tools' cursor: a dot with hairlines, hotspot at its centre,
 * white over a dark outline so it reads on the background and on parts.
 */
const POINT_CURSOR = (() => {
  const hair = "M12 2v6M12 16v6M2 12h6M16 12h6";
  const svg =
    `<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24">` +
    `<path d="${hair}" stroke="#15181d" stroke-width="3" stroke-linecap="round"/>` +
    `<path d="${hair}" stroke="#fff" stroke-width="1.2" stroke-linecap="round"/>` +
    `<circle cx="12" cy="12" r="2.5" fill="#fff" stroke="#15181d" stroke-width="1.2"/>` +
    `</svg>`;
  return `url("data:image/svg+xml,${encodeURIComponent(svg)}") 12 12, crosshair`;
})();

const GRIDS = [0.1, 0.5, 1, 5, 10];

export interface SketchToolDeps {
  viewport: Viewport;
  container: HTMLElement;
  doc(): string;
  rendered(): Rendered | null;
  apply(changes: TextChange[]): void | Promise<void>;
  preview(source: string): Promise<PreviewResult>;
  restore(): void;
  status(text: string, error?: boolean): void;
  /** The tool strip goes here (above the viewport canvas). */
  strip: HTMLElement;
}

/** The plane being drawn on. */
interface Target {
  /** `face:<body>/<name>` or `bed`: shapes on the same key go into the same sketch. */
  key: string;
  frame: PlaneFrame;
  face: FaceInfo | null;
  /** Off the model: the datum plane (spec §6.2). */
  plane?: DatumPlane;
}

/** A freehand stroke being drawn: plane points as drawn (unsnapped), and where the pointer rests. */
interface Stroke {
  target: Target;
  pts: P2[];
  /** Length on screen (px). */
  px: number;
  x: number;
  y: number;
  /** Where the pointer came to rest, and the timer that takes the best shape if it stays. */
  rest: { x: number; y: number };
  timer: number;
  /** Held: the best shape is being taken; the rest of the stroke is ignored. */
  held: boolean;
  /** Dropped (Esc, another stroke or tool): whatever is still being worked out for it is thrown away. */
  dropped: boolean;
}

export class SketchTool implements PointerTool {
  private readonly d: SketchToolDeps;
  private tool: ToolName = "select";
  private readonly buttons = new Map<ToolName, HTMLButtonElement>();
  /** The sketch being worked on: by name, found again in every render. */
  private active: { name: string; key: string } | null = null;
  /** The entity of the active sketch picked with Select (its handles and labels: `sketch-edit.ts`). */
  private picked: { row: string; entity: number } | null = null;
  /** Where the active sketch was picked (its plane), to choose the shape whose size is typed. */
  private pickAt: P2 | null = null;
  private readonly dims: SketchDims;
  private readonly edit: SketchEdit;
  /** Turning and scaling the selected sketch (`sketch-frame.ts`). */
  private readonly frame: SketchFrame;
  /** The picked text's box and bar (`text-box.ts`). */
  private readonly textBox: TextBox;
  /** The font new texts get: the last one picked. */
  private textFont = DEFAULT_FONT;
  /** A text just placed: once it has rendered it is picked and its string field takes the keyboard. */
  private placedText: { sketch: string; count: number } | null = null;
  /** A candidate of a sketch shown instead of the rendered one (text typed, not written yet). */
  private candidate: SketchRow | null = null;
  private fonts: Promise<string[]> | null = null;
  /** The last entity picked and when, to tell a double click. */
  private lastPick: { row: string; entity: number; t: number } | null = null;
  /** The datum plane shapes go on when they start off the model. */
  private plane: DatumPlane = "xy";
  private readonly planeButtons = new Map<DatumPlane, HTMLButtonElement>();
  private readonly dofBadge: HTMLElement;
  /** Line tool: the chain being drawn, and the press that may add a point. */
  private chain: (Chain & { target: Target }) | null = null;
  private linePress: { p: [number, number]; x: number; y: number } | null = null;
  /** Line segments are written one at a time, in order. */
  private lineQueue: Promise<void> = Promise.resolve();
  private drawing: { target: Target; a: [number, number]; b: [number, number]; grid: number } | null = null;
  /** Freehand: the stroke being drawn. */
  private stroke: Stroke | null = null;
  /** Freehand: a lifted stroke whose shapes the chip offers. */
  private offer: { target: Target; pts: P2[]; grid: number } | null = null;
  private readonly chip: FreehandChip;
  private readonly handle: HTMLElement;
  private dragging = false;
  /** Sketch mode: every shape goes on this plane, whatever is under the pointer. */
  private locked: Target | null = null;
  private readonly done: HTMLButtonElement;
  /** Select tool: a press on a visible sketch, a move once it travels. */
  private moving: {
    row: SketchRow;
    start: P2;
    x: number;
    y: number;
    started: boolean;
    /** Can't be moved from the viewport (the status bar said why). */
    refused: boolean;
    c0: P2 | null;
    targets: SnapTarget[];
    delta: P2;
  } | null = null;

  constructor(d: SketchToolDeps) {
    this.d = d;
    for (const [name, label, key, title] of [
      ["select", "↖", "V", "Select (V)"],
      ["line", "╱", "L", "Line (L): click point after point; click the first point to close, Esc or Enter to end"],
      ["rect", "▭", "R", "Rectangle (R): drag corner to corner on a flat face or the bed"],
      ["circle", "◯", "C", "Circle (C): drag from the centre outwards"],
      ["text", "T", "T", "Text (T): click to place a text, or drag up to set its height; then type it"],
      ["freehand", "✎", "F", "Freehand (F): draw a shape by hand and pick what it becomes; hold still at the end to take the best one"],
    ] as const) {
      const b = document.createElement("button");
      b.textContent = label;
      b.title = title;
      b.dataset.key = key;
      b.addEventListener("click", () => this.setTool(name));
      d.strip.append(b);
      this.buttons.set(name, b);
    }
    const planes = document.createElement("div");
    planes.className = "planes";
    for (const p of ["xy", "xz", "yz"] as DatumPlane[]) {
      const b = document.createElement("button");
      b.textContent = p;
      b.title = `Draw off the model on the ${p} plane${p === "xy" ? " (the bed)" : ""}`;
      b.addEventListener("click", () => this.setPlane(p));
      planes.append(b);
      this.planeButtons.set(p, b);
    }
    d.strip.append(planes);
    this.dofBadge = document.createElement("div");
    this.dofBadge.className = "dof";
    this.dofBadge.hidden = true;
    d.strip.append(this.dofBadge);
    this.done = document.createElement("button");
    this.done.textContent = "✓";
    this.done.title = "Done: leave the sketch (Esc)";
    this.done.className = "done";
    this.done.hidden = true;
    this.done.addEventListener("click", () => this.exitSketch());
    d.strip.append(this.done);
    this.handle = document.createElement("div");
    this.handle.className = "extrude-handle";
    this.handle.hidden = true;
    this.handle.title = "drag out to extrude, in to cut";
    d.container.append(this.handle);
    this.chip = new FreehandChip(d.container, {
      preview: (row) => {
        if (this.offer) this.showDraftPath(row ? outlinePath(row) : null, this.offer.target.frame);
      },
      accept: (row) => void this.acceptShape(row),
      dismiss: () => this.dropStroke(),
      copy: () => this.copyStroke(),
    });
    this.attachHandle();
    this.dims = new SketchDims({
      viewport: d.viewport,
      container: d.container,
      doc: d.doc,
      mapPos: (pos, assoc) => d.rendered()?.tracker.changes.mapPos(pos, assoc) ?? pos,
      apply: d.apply,
      preview: d.preview,
      restore: d.restore,
      status: d.status,
    });
    this.edit = new SketchEdit({
      viewport: d.viewport,
      container: d.container,
      doc: d.doc,
      rendered: d.rendered,
      apply: d.apply,
      preview: d.preview,
      restore: d.restore,
      status: d.status,
      grid: () => this.grid(),
      toPlane: (x, y, f) => this.toPlane(x, y, f),
      showDraft: (pts, f) => this.showDraftPath(pts, f),
      dragging: (on) => {
        this.dragging = on;
        if (on) {
          this.dims.show(null, null);
          this.frame.show(null);
        }
      },
    });
    this.frame = new SketchFrame({
      viewport: d.viewport,
      container: d.container,
      doc: d.doc,
      mapPos: (pos, assoc) => d.rendered()?.tracker.changes.mapPos(pos, assoc) ?? pos,
      apply: d.apply,
      preview: d.preview,
      restore: d.restore,
      status: d.status,
      grid: () => this.grid(),
      toPlane: (x, y, f) => this.toPlane(x, y, f),
      transform: (row, t) => this.transformSketch(row, t),
      dragging: (on) => {
        this.dragging = on;
        if (on) {
          this.dims.show(null, null);
          this.edit.show(null, null);
          this.handle.hidden = true;
        }
      },
    });
    this.textBox = new TextBox({
      viewport: d.viewport,
      container: d.container,
      doc: d.doc,
      mapPos: (pos, assoc) => d.rendered()?.tracker.changes.mapPos(pos, assoc) ?? pos,
      apply: d.apply,
      preview: d.preview,
      restore: d.restore,
      status: d.status,
      grid: () => this.grid(),
      toPlane: (x, y, f) => this.toPlane(x, y, f),
      candidate: (row) => {
        this.candidate = row;
        this.redraw();
      },
      dragging: (on) => {
        this.dragging = on;
        if (on) {
          this.dims.show(null, null);
          this.handle.hidden = true;
        }
      },
      fonts: () => (this.fonts ??= bundledFonts().catch(() => [DEFAULT_FONT])),
      fontPicked: (f) => (this.textFont = f),
    });
    this.setPlane("xy");
    this.setTool("select");
    d.viewport.tool = this;
    d.viewport.renderer.domElement.addEventListener("pointermove", (e) => {
      if (!e.buttons) this.hoverLine(e);
    });
    d.viewport.frameHooks.push(() => this.placeHandle());
    d.viewport.beforeClick = (e) => this.click(e);
    window.addEventListener("keydown", (e) => {
      if (document.activeElement !== document.body || e.metaKey || e.ctrlKey || e.altKey) return;
      if (this.chip.key(e)) return e.preventDefault();
      const k = e.key.toLowerCase();
      if (k === "v") this.setTool("select");
      else if (k === "l") this.setTool("line");
      else if (k === "r") this.setTool("rect");
      else if (k === "c") this.setTool("circle");
      else if (k === "t") this.setTool("text");
      else if (k === "f") this.setTool("freehand");
      else if (this.chain && (e.key === "Escape" || e.key === "Enter")) this.endChain();
      else if (e.key === "Escape") {
        this.setTool("select");
        this.active = null;
        this.picked = null;
        this.exitSketch();
        this.redraw();
      }
    });
  }

  setTool(t: ToolName): void {
    if (t !== "line") this.endChain();
    if (t !== this.tool) this.dropStroke();
    this.tool = t;
    for (const [name, b] of this.buttons) b.classList.toggle("active", name === t);
    this.frame.show(t === "select" && !this.pickedText() ? this.activeRow() : null);
    this.showDatum();
    this.d.viewport.renderer.domElement.style.cursor = this.cursor() ?? "default";
  }

  /** Drawing tools show a point, not the viewport's hand over draggable faces. */
  cursor(): string | null {
    return this.tool === "select" ? null : POINT_CURSOR;
  }

  /** The datum plane for shapes drawn off the model (design doc §5.1). */
  setPlane(p: DatumPlane): void {
    this.plane = p;
    for (const [name, b] of this.planeButtons) b.classList.toggle("active", name === p);
    this.showDatum();
  }

  /** A drawing tool off the bed: outline the datum plane shapes go on. */
  private showDatum(): void {
    const g = this.d.viewport.overlays;
    for (const o of [...g.children].filter((o) => o.userData.datum)) {
      g.remove(o);
      (o as Line).geometry.dispose();
    }
    if (this.plane !== "xy" && this.tool !== "select") {
      const f = DATUM[this.plane];
      const s = 100;
      const pos: number[] = [];
      for (const [a, b] of [[-s, -s], [s, -s], [s, s], [-s, s], [-s, -s], [0, -s], [0, s], [-s, -s], [-s, 0], [s, 0]] as P2[]) {
        const w = new Vector3(...f.origin).addScaledVector(new Vector3(...f.u), a).addScaledVector(new Vector3(...f.v), b);
        pos.push(w.x, w.y, w.z);
      }
      const lg = new BufferGeometry();
      lg.setAttribute("position", new Float32BufferAttribute(pos, 3));
      const l = new Line(lg, new LineBasicMaterial({ color: 0x4da3ff, transparent: true, opacity: 0.35 }));
      l.userData.datum = true;
      g.add(l);
    }
    this.d.viewport.requestRender();
  }

  get sketching(): boolean {
    return this.locked !== null;
  }

  /** The sketch picked with Select, for Delete; null while a shape, chain or freehand stroke is being drawn or offered. */
  get selectedSketch(): SketchRow | null {
    return this.drawing || this.chain || this.stroke || this.offer || this.moving?.started ? null : this.activeRow();
  }

  /** Forget the picked sketch (it was deleted). */
  deselect(): void {
    this.active = null;
    this.picked = null;
    this.redraw();
  }

  /**
   * Enter sketch mode on a flat face (design doc §5.1). False for a curved
   * face; a flat face that can't be named yet says so and stays selected.
   */
  sketchOn(face: FaceInfo): boolean {
    if (!face.plane) return false;
    if (!face.sketch_on) {
      this.d.status(`can't name ${face.name} in code yet: sketch on another face`, true);
      return true;
    }
    const key = `face:${face.body}/${face.name}`;
    const again = this.locked?.key === key;
    this.locked = { key, frame: face.plane, face };
    if (this.active?.key !== key) this.active = null;
    if (this.tool === "select") this.setTool("rect");
    this.done.hidden = false;
    this.d.strip.classList.add("sketching");
    this.d.viewport.setQuietSelection(true);
    this.d.status(`sketching on ${face.name}: draw a shape, ✓ or Esc when done`);
    if (!again) this.lookAt(face);
    this.redraw();
    return true;
  }

  /**
   * Add an entity statement written elsewhere (File → Import SVG…): to the
   * sketch on the face being sketched on, or else as a new sketch on the
   * datum plane picked in the strip. It becomes the active sketch, ready to
   * be moved or pulled into a solid. Returns a status line.
   */
  importEntity(text: string, what: string): string {
    const target: Target = this.locked ?? { key: `plane:${this.plane}`, frame: DATUM[this.plane], face: null, plane: this.plane };
    if (!this.locked) this.active = null; // a sketch of its own, not a hole in the last one drawn
    const plan = this.planEntity(target, text);
    if (!plan) return `can't import ${what} here`;
    this.active = plan.active;
    this.pickAt = null;
    void this.d.apply(plan.changes);
    return `imported ${what} into ${plan.active.name}: drag its arrow to extrude it, or drag it to move it`;
  }

  /** Leave sketch mode; the camera animates back to perspective where it is. */
  exitSketch(): void {
    if (!this.locked) return;
    this.locked = null;
    this.done.hidden = true;
    this.d.strip.classList.remove("sketching");
    this.d.viewport.setQuietSelection(false);
    this.setTool("select");
    this.d.viewport.animateCamera({ ortho: false });
    this.redraw();
  }

  /** Face the plane head-on, orthographic, with the face filling about half the view. */
  private lookAt(face: FaceInfo): void {
    const v = this.d.viewport;
    const f = face.plane!;
    const mesh = v.mesh;
    const ext = mesh ? faceExtent(mesh, face.id, f) : null;
    const center = new Vector3(...(ext?.center ?? f.origin));
    let distance: number | undefined;
    if (ext) distance = v.rig.distanceShowing(Math.max(ext.h, ext.w / v.aspect, 1) / 2 / 0.55);
    const pose = v.rig.facing(center, new Vector3(...f.n), new Vector3(...f.u), distance);
    v.animateCamera({ ...pose, ortho: true });
  }

  /** After every real render: redraw the visible sketches and the handle. */
  afterRender(): void {
    if (this.dragging) return;
    this.candidate = null;
    const placed = this.placedText;
    const row = placed && this.activeRow();
    let focus = false;
    if (placed && row?.name === placed.sketch) {
      // the new text is the sketch's last one
      const texts = (row.entities ?? []).flatMap((e, i) => (e.text ? [i] : []));
      if (texts.length > placed.count) {
        this.placedText = null;
        this.picked = { row: row.name, entity: texts[texts.length - 1] };
        this.pickAt = null;
        focus = true;
      }
    }
    this.redraw();
    if (focus) this.textBox.focusString();
  }

  // -------------------------------------------------------------------------
  // Drawing (PointerTool)

  down(e: PointerEvent): boolean | "orbit" {
    // Sketch mode: a drag that starts off the face leaves it and orbits.
    if (this.locked && !this.onLockedFace(e.clientX, e.clientY)) return "orbit";
    if (e.pointerType === "touch" && this.d.viewport.penSeen) return false;
    if (this.tool === "freehand") return this.startStroke(e);
    if (this.tool === "line") {
      const target = this.chain?.target ?? this.targetAt(e.clientX, e.clientY);
      const p = target && this.toPlane(e.clientX, e.clientY, target.frame);
      if (!target || !p) return false;
      this.linePress = { p: this.snapLine(p, target, e.altKey), x: e.clientX, y: e.clientY };
      return true;
    }
    if (this.tool === "select") {
      const row = this.rowAt(e.clientX, e.clientY);
      const start = row && this.toPlane(e.clientX, e.clientY, row.frame);
      if (!row || !start) return false;
      this.moving = { row, start, x: e.clientX, y: e.clientY, started: false, refused: false, c0: null, targets: [], delta: [0, 0] };
      return true;
    }
    const target = this.targetAt(e.clientX, e.clientY);
    if (!target) return false;
    const p = this.toPlane(e.clientX, e.clientY, target.frame);
    if (!p) return false;
    const grid = this.grid();
    const a: [number, number] = [snap(p[0], grid), snap(p[1], grid)];
    this.drawing = { target, a, b: a, grid };
    return true;
  }

  move(e: PointerEvent): void {
    if (this.moving) return this.moveSketch(e);
    if (this.stroke) return this.extendStroke(e);
    if (this.tool === "line") return this.hoverLine(e);
    const dr = this.drawing;
    if (!dr) return;
    const p = this.toPlane(e.clientX, e.clientY, dr.target.frame);
    if (!p) return;
    const grid = e.altKey ? 0 : dr.grid;
    dr.b = [snap(p[0], grid), snap(p[1], grid)];
    if (this.tool === "text") {
      const t = this.textPlace(dr);
      const [x0, y0] = t.at;
      const w = t.size * 2.4;
      this.showDraftPath(
        [
          [x0, y0],
          [x0 + w, y0],
          [x0 + w, y0 + t.size],
          [x0, y0 + t.size],
          [x0, y0],
        ],
        dr.target.frame,
      );
      this.d.viewport.showHud(e.clientX, e.clientY, `H ${formatLiteral(t.size, 1)} mm`);
      return;
    }
    const shape = this.shape();
    this.showDraft(shape, dr.target.frame);
    this.d.viewport.showHud(
      e.clientX,
      e.clientY,
      !shape
        ? ""
        : shape.kind === "rect"
          ? `${formatLiteral(shape.size[0], 1)} × ${formatLiteral(shape.size[1], 1)} mm`
          : `⌀ ${formatLiteral(shape.d, 1)} mm`,
    );
  }

  up(e: PointerEvent, cancelled: boolean): void {
    if (this.moving) return this.endMove(cancelled);
    if (this.stroke) return void this.endStroke(e, cancelled);
    if (this.tool === "line") return this.lineUp(e, cancelled);
    const dr = this.drawing;
    this.drawing = null;
    this.d.viewport.hideHud();
    this.showDraft(null, BED);
    if (!dr || cancelled) return;
    if (this.tool === "text") return this.commitText(dr.target, this.textPlace(dr));
    const shape = this.shape(dr);
    if (!shape) return;
    this.commitShape(dr.target, shape);
  }

  orbitStarted(): void {
    this.exitSketch();
  }

  private onLockedFace(x: number, y: number): boolean {
    const f = this.d.viewport.faceAt(x, y)?.face;
    return !!f && `face:${f.body}/${f.name}` === this.locked?.key;
  }

  private shape(dr = this.drawing): Shape | null {
    if (!dr) return null;
    const min = Math.max(dr.grid / 2, 0.05);
    return this.tool === "circle" ? circleFrom(dr.a, dr.b, dr.grid, min) : rectFrom(dr.a, dr.b, min);
  }

  /** A flat face under the pointer, or the bed if there is nothing; null for a curved face. */
  private targetAt(x: number, y: number): Target | null {
    if (this.locked) return this.locked;
    const hit = this.d.viewport.faceAt(x, y);
    if (!hit) return { key: `plane:${this.plane}`, frame: DATUM[this.plane], face: null, plane: this.plane };
    const f = hit.face;
    if (!f.plane || !f.sketch_on) {
      this.d.status(f.plane ? `can't name ${f.name} in code yet: sketch on another face` : "sketch on a flat face or on the bed", true);
      return null;
    }
    return { key: `face:${f.body}/${f.name}`, frame: f.plane, face: f };
  }

  private toPlane(x: number, y: number, f: PlaneFrame): [number, number] | null {
    const o = new Vector3(...f.origin);
    const p = this.d.viewport.rayPlane(x, y, o, new Vector3(...f.n));
    if (!p) return null;
    p.sub(o);
    return [p.dot(new Vector3(...f.u)), p.dot(new Vector3(...f.v))];
  }

  /** The smallest grid step that is at least ~8 px on screen. */
  private grid(): number {
    const px = this.d.viewport.mmPerPx();
    return GRIDS.find((g) => g / px >= 8) ?? GRIDS[GRIDS.length - 1];
  }

  /**
   * Where and how tall the Text tool's press puts a text: a drag's height
   * is the cap height (on the grid), its lower left the anchor; a click
   * (or a flat drag) a size that reads well at this zoom, at the point.
   */
  private textPlace(dr: NonNullable<typeof this.drawing>): { at: P2; size: number } {
    const min = Math.max(dr.grid, 0.5);
    return textFromDrag(dr.a, dr.b, min, (v) => snap(v, dr.grid)) ?? { at: dr.a, size: clickSize(this.d.viewport.mmPerPx()) };
  }

  /** Write a new text; once it renders it is picked with its string selected, so typing replaces it. */
  private commitText(target: Target, t: { at: P2; size: number }): void {
    const plan = this.planEntity(target, textStatement(DEFAULT_STRING, t.at, t.size, this.textFont));
    if (!plan) return;
    const row = this.activeRow();
    const count = row && row.name === plan.active.name ? (row.entities ?? []).filter((e) => e.text).length : 0;
    this.active = plan.active;
    this.placedText = { sketch: plan.active.name, count };
    this.pickAt = null;
    this.setTool("select");
    this.d.status("text: type it, pick a font and a size below it; drag a corner to scale it");
    void this.d.apply(plan.changes);
  }

  private commitShape(target: Target, shape: Shape): void {
    const plan = this.planEntity(target, shape);
    if (!plan) return;
    this.active = plan.active;
    this.pickAt = shape.center;
    this.d.apply(plan.changes);
  }

  /** Add a shape or an entity statement to the open sketch on `target`'s plane, or start one there. */
  private planEntity(target: Target, shape: Shape | string): { changes: TextChange[]; active: { name: string; key: string } } | null {
    const r = this.d.rendered();
    if (!r) return null;
    const doc = this.d.doc();
    const c = r.tracker.changes;
    const row = this.activeRow(r);
    if (row && this.active?.key === target.key) {
      return { changes: planAddShape(doc, c.mapPos(row.append_at, -1), row.indent, shape), active: this.active };
    }
    let where: SketchTarget = { kind: "bed", plane: target.plane };
    if (target.face) {
      const body = r.data.meta.bodies?.find((b) => b.name === target.face!.body);
      const ref = target.face.sketch_on!;
      if (!body) {
        this.d.status(`no body ${target.face.body} in the last render`, true);
        return null;
      }
      where = {
        kind: "face",
        reference: ref.reference,
        bindings: ref.bindings.map((b) => ({ at: c.mapPos(b.at, 1), text: b.text })),
        appendAt: c.mapPos(body.append_at, -1),
        indent: body.indent,
      };
    }
    const name = freshName(doc, "sketch");
    return { changes: planNewSketch(doc, where, name, shape), active: { name, key: target.key } };
  }

  // -------------------------------------------------------------------------
  // Line tool (design doc §5.2)

  /** Grid snap, then the chain's first point and the active sketch's points within 8 px. */
  private snapLine(p: [number, number], target: Target, fine: boolean): [number, number] {
    const grid = fine ? 0 : this.grid();
    let best: [number, number] = [snap(p[0], grid), snap(p[1], grid)];
    if (fine) return best;
    let dist = 8 * this.d.viewport.mmPerPx();
    const cands: [number, number][] = this.chain ? [this.chain.first] : [];
    const row = this.activeRow();
    if (row && this.active?.key === target.key) for (const e of row.entities ?? []) cands.push(...(e.kind === "rect" ? e.ends : e.ends.slice(0, 2)));
    for (const q of cands) {
      const d = Math.hypot(q[0] - p[0], q[1] - p[1]);
      if (d < dist) [best, dist] = [[r2(q[0]), r2(q[1])], d];
    }
    return best;
  }

  /** The rubber band from the chain's last point, with its length and angle. */
  private hoverLine(e: PointerEvent): void {
    const ch = this.chain;
    if (this.tool !== "line" || !ch) return;
    const q = this.toPlane(e.clientX, e.clientY, ch.target.frame);
    if (!q) return;
    const p = this.snapLine(q, ch.target, e.altKey);
    this.showDraftPath([ch.last, p], ch.target.frame);
    const len = Math.hypot(p[0] - ch.last[0], p[1] - ch.last[1]);
    const closing = ch.segments >= 2 && Math.hypot(p[0] - ch.first[0], p[1] - ch.first[1]) < 1e-6;
    this.d.viewport.showHud(
      e.clientX,
      e.clientY,
      `${formatLiteral(r2(len), 1)} mm  ∠ ${Math.round(lineAngle(ch.last, p) * 10) / 10}°${closing ? "  (close)" : ""}`,
    );
  }

  private lineUp(e: PointerEvent, cancelled: boolean): void {
    const press = this.linePress;
    this.linePress = null;
    if (!press || cancelled) return;
    const target = this.chain?.target ?? this.targetAt(press.x, press.y);
    if (!target) return;
    const q = this.toPlane(e.clientX, e.clientY, target.frame);
    const p = q ? this.snapLine(q, target, e.altKey) : press.p;
    const min = Math.max(this.grid() / 2, 0.05);
    const ch = this.chain;
    if (!ch) {
      this.chain = { target, first: press.p, last: press.p, firstLine: null, lastLine: null, segments: 0 };
      this.d.status("line: click the next point (the first point closes, Esc or Enter ends)");
      if (Math.hypot(p[0] - press.p[0], p[1] - press.p[1]) >= min) this.addSegment(p);
      return;
    }
    if (ch.segments >= 2 && Math.hypot(p[0] - ch.first[0], p[1] - ch.first[1]) < Math.max(min, 1e-6)) this.addSegment("close");
    else if (Math.hypot(p[0] - ch.last[0], p[1] - ch.last[1]) < min) this.endChain();
    else this.addSegment(p);
  }

  /** Write the chain's next segment once the previous one has rendered (they refer to each other by name). */
  private addSegment(to: [number, number] | "close"): void {
    const ch = this.chain!;
    ch.last = to === "close" ? ch.first : to;
    ch.segments++;
    if (to === "close") this.endChain();
    this.lineQueue = this.lineQueue.then(async () => {
      if (!(await this.caughtUp())) return this.d.status("line: the sketch did not evaluate; the chain ends here", true);
      const doc = this.d.doc();
      const seg = nextSegment(doc, ch, to);
      const plan = this.planEntity(ch.target, seg.text);
      if (!plan) return this.abandon(ch);
      const res = await this.d.preview(applyChanges(doc, plan.changes));
      if (!res.ok || this.d.doc() !== doc) {
        this.d.restore();
        if (!res.stale) this.d.status(`line: ${res.message ?? "the text changed meanwhile"}`, true);
        return this.abandon(ch);
      }
      ch.firstLine ??= seg.name;
      ch.lastLine = seg.name;
      this.active = plan.active;
      this.pickAt = null;
      await this.d.apply(plan.changes);
    });
  }

  private abandon(ch: Chain): void {
    if (this.chain === ch) this.endChain();
  }

  /** Wait until the latest text has rendered (up to 10 s); false if it didn't. */
  private async caughtUp(): Promise<boolean> {
    const end = Date.now() + 10000;
    while (Date.now() < end) {
      if (this.d.rendered()?.source === this.d.doc()) return true;
      await new Promise((r) => setTimeout(r, 30));
    }
    return false;
  }

  /** End the line chain (Esc, Enter, clicking its last point, or closing it). */
  endChain(): void {
    if (!this.chain) return;
    this.chain = null;
    this.showDraftPath(null, BED);
    this.d.viewport.hideHud();
  }

  // -------------------------------------------------------------------------
  // Freehand (design doc §5.2, ADR 0005)

  private startStroke(e: PointerEvent): boolean {
    this.dropStroke();
    const target = this.targetAt(e.clientX, e.clientY);
    const p = target && this.toPlane(e.clientX, e.clientY, target.frame);
    if (!target || !p) return false;
    this.stroke = { target, pts: [p], px: 0, x: e.clientX, y: e.clientY, rest: { x: e.clientX, y: e.clientY }, timer: 0, held: false, dropped: false };
    return true;
  }

  private extendStroke(e: PointerEvent): void {
    const st = this.stroke!;
    if (st.held) return;
    // a Pencil reports more points than there are frames
    const all = e.getCoalescedEvents?.() ?? [];
    for (const ev of all.length ? all : [e]) {
      const p = this.toPlane(ev.clientX, ev.clientY, st.target.frame);
      if (!p) continue;
      st.px += Math.hypot(ev.clientX - st.x, ev.clientY - st.y);
      st.x = ev.clientX;
      st.y = ev.clientY;
      st.pts.push(p);
    }
    this.showInk(st.pts, st.target.frame);
    // resting: the timer runs while the pointer stays within a few pixels
    if (Math.hypot(e.clientX - st.rest.x, e.clientY - st.rest.y) > HOLD_PX || !st.timer) {
      st.rest = { x: e.clientX, y: e.clientY };
      clearTimeout(st.timer);
      st.timer = window.setTimeout(() => void this.holdStroke(st), HOLD_MS);
    }
  }

  /**
   * Held still at the end: write the best shape now. If there is none, or
   * it doesn't evaluate, the chip offers them all (at once if the pointer
   * was lifted meanwhile, else when it is).
   */
  private async holdStroke(st: Stroke): Promise<void> {
    if (this.stroke !== st || st.px < MIN_STROKE_PX) return;
    st.held = true;
    const grid = this.grid();
    const rows = await recognizeStroke(st.pts, grid, this.d.doc());
    if (st.dropped) return;
    const lifted = this.stroke !== st;
    const best = rows.find((r) => r.kind !== "freehand");
    if (!best && !lifted) {
      st.held = false;
      return;
    }
    this.stroke = null;
    const offer = { target: st.target, pts: st.pts, grid };
    this.offer = offer;
    if (best && (await this.acceptShape(best))) return;
    if (this.offer === offer && rows.length) this.chip.show(rows, st.x, st.y);
  }

  private async endStroke(e: PointerEvent, cancelled: boolean): Promise<void> {
    const st = this.stroke!;
    clearTimeout(st.timer);
    this.stroke = null;
    if (st.held) return; // holdStroke finishes it
    if (cancelled || st.px < MIN_STROKE_PX) return this.showInk(null, st.target.frame);
    const grid = this.grid();
    const rows = await recognizeStroke(st.pts, grid, this.d.doc());
    if (this.stroke || this.offer) return; // another stroke started meanwhile
    if (!rows.length) {
      this.showInk(null, st.target.frame);
      return this.d.status("freehand: the stroke is too short to read", true);
    }
    this.offer = { target: st.target, pts: st.pts, grid };
    this.chip.show(rows, e.clientX, e.clientY);
  }

  /**
   * Write a chosen shape: like a shape tool, into the open sketch on the
   * stroke's plane or a new one. False if it didn't evaluate (the stroke
   * stays on offer).
   */
  private async acceptShape(row: FreehandRow): Promise<boolean> {
    const offer = this.offer;
    if (!offer) return false;
    const doc = this.d.doc();
    const plan = this.planEntity(offer.target, row.statements.join("\n"));
    if (!plan) {
      this.dropStroke();
      return false;
    }
    const res = await this.d.preview(applyChanges(doc, plan.changes));
    if (this.offer !== offer) return false;
    if (!res.ok || this.d.doc() !== doc) {
      this.d.restore();
      if (!res.stale) this.d.status(`freehand: ${row.title}: ${res.message ?? "the text changed meanwhile"}`, true);
      return false;
    }
    this.dropStroke();
    this.active = plan.active;
    this.pickAt = null;
    this.d.status(`freehand: wrote ${row.title}`);
    await this.d.apply(plan.changes);
    return true;
  }

  /** Forget the stroke and its offer; nothing was written. */
  private dropStroke(): void {
    if (this.stroke) {
      clearTimeout(this.stroke.timer);
      this.stroke.dropped = true;
    }
    this.stroke = null;
    this.offer = null;
    this.chip.hide();
    this.showInk(null, BED);
    this.showDraftPath(null, BED);
  }

  private copyStroke(): void {
    const o = this.offer;
    if (!o) return;
    const json = strokeJson(o.pts, o.grid);
    log(`freehand stroke: ${json}`);
    void navigator.clipboard?.writeText(json).then(
      () => this.d.status("stroke copied: `makeshift freehand -` reads it"),
      () => this.d.status("couldn't copy the stroke; it is in the log", true),
    );
  }

  /** The stroke as drawn, faint (null clears it). */
  private showInk(pts: P2[] | null, f: PlaneFrame): void {
    this.showPath("ink", pts, f, new LineBasicMaterial({ color: 0xd7dae0, transparent: true, opacity: 0.55 }));
  }

  // -------------------------------------------------------------------------
  // Showing sketches

  private activeRow(r = this.d.rendered()): SketchRow | null {
    const name = this.active?.name;
    return (name && r?.data.meta.sketches?.find((s) => s.name === name && !s.repeated)) || null;
  }

  /** The picked entity of the active sketch, if it is a text. */
  private pickedText(): boolean {
    const row = this.activeRow();
    return !!(row && this.picked?.row === row.name && row.entities?.[this.picked.entity]?.text);
  }

  /** The active sketch, and named sketches that nothing uses yet (a candidate drawn in place of its sketch). */
  private visibleRows(): SketchRow[] {
    const r = this.d.rendered();
    const doc = r?.source ?? "";
    const cand = this.candidate;
    return (r?.data.meta.sketches ?? []).map((s) => (cand && s.name === cand.name ? cand : s)).filter(
      (s) =>
        !s.repeated &&
        s.name &&
        (s.regions.length || s.entities?.some((e) => e.path.length > 1)) &&
        (s.name === this.active?.name || (doc.match(new RegExp(`\\b${s.name}\\b`, "g")) ?? []).length === 1),
    );
  }

  private redraw(): void {
    const g = this.d.viewport.overlays;
    for (const o of [...g.children].filter((o) => o.userData.sketch)) {
      g.remove(o);
      (o as Mesh).geometry.dispose();
    }
    if (this.active && !this.activeRow()) this.active = null; // consumed or deleted
    for (const row of this.visibleRows()) {
      const on = row.name === this.active?.name;
      const lift = new Vector3(...row.frame.n).multiplyScalar(0.06);
      const toWorld = (p: [number, number]) =>
        new Vector3(...row.frame.origin)
          .addScaledVector(new Vector3(...row.frame.u), p[0])
          .addScaledVector(new Vector3(...row.frame.v), p[1])
          .add(lift);
      for (const reg of row.regions) {
        const shape = new ThreeShape(reg.outer.map(([x, y]) => new Vector2(x, y)));
        shape.holes = reg.holes.map((h) => new ThreeShape(h.map(([x, y]) => new Vector2(x, y))));
        const sg = new ShapeGeometry(shape);
        const pos = sg.getAttribute("position");
        const out: number[] = [];
        for (let i = 0; i < pos.count; i++) {
          const w = toWorld([pos.getX(i), pos.getY(i)]);
          out.push(w.x, w.y, w.z);
        }
        const fill = new BufferGeometry();
        fill.setAttribute("position", new Float32BufferAttribute(out, 3));
        fill.setIndex(sg.getIndex());
        sg.dispose();
        const m = new Mesh(
          fill,
          new MeshBasicMaterial({ color: on ? 0xff9f3c : 0x7fb8ff, transparent: true, opacity: on ? 0.45 : 0.25, side: DoubleSide, depthWrite: false }),
        );
        m.renderOrder = 5;
        m.userData.sketch = row.name;
        g.add(m);
        const segs: number[] = [];
        for (const loop of [reg.outer, ...reg.holes]) {
          for (let i = 0; i < loop.length; i++) {
            const a = toWorld(loop[i]);
            const b = toWorld(loop[(i + 1) % loop.length]);
            segs.push(a.x, a.y, a.z, b.x, b.y, b.z);
          }
        }
        const lg = new BufferGeometry();
        lg.setAttribute("position", new Float32BufferAttribute(segs, 3));
        const l = new LineSegments(lg, new LineBasicMaterial({ color: on ? 0xff9f3c : 0x7fb8ff }));
        l.userData.sketch = row.name;
        g.add(l);
      }
      // every entity's outline: open lines and arcs, construction geometry
      const sel = this.picked?.row === row.name ? this.picked.entity : -1;
      (row.entities ?? []).forEach((e, i) => {
        if (e.glyphs && i === sel) {
          // the picked text: its glyphs outlined in white
          const segs: number[] = [];
          for (const loop of e.glyphs) {
            for (let k = 0; k < loop.length; k++) {
              for (const p of [loop[k], loop[(k + 1) % loop.length]]) {
                const w = toWorld(p);
                segs.push(w.x, w.y, w.z);
              }
            }
          }
          const lg = new BufferGeometry();
          lg.setAttribute("position", new Float32BufferAttribute(segs, 3));
          const l = new LineSegments(lg, new LineBasicMaterial({ color: 0xffffff }));
          l.renderOrder = 6;
          l.userData.sketch = row.name;
          g.add(l);
        }
        if (e.path.length < 2) return;
        const pts: number[] = [];
        for (const p of e.closed ? [...e.path, e.path[0]] : e.path) {
          const w = toWorld(p);
          pts.push(w.x, w.y, w.z);
        }
        const lg = new BufferGeometry();
        lg.setAttribute("position", new Float32BufferAttribute(pts, 3));
        const color = i === sel ? 0xffffff : e.construction ? 0x8a8f98 : on ? 0xff9f3c : 0x7fb8ff;
        const l = new Line(lg, new LineBasicMaterial({ color, transparent: e.construction, opacity: e.construction ? 0.7 : 1 }));
        l.renderOrder = 6;
        l.userData.sketch = row.name;
        g.add(l);
      });
    }
    const active = this.activeRow();
    this.handle.hidden = !active || this.locked !== null;
    this.placeHandle();
    const picked = active && this.picked?.row === active.name ? active.entities?.[this.picked.entity] : null;
    // sizes for rectangles and circles; lines get their own labels (sketch-edit.ts)
    this.dims.show(picked && picked.kind !== "rect" && picked.kind !== "circle" ? null : active, this.pickAt);
    if (!active || !picked) this.picked = null;
    this.edit.show(active, this.picked && active ? this.picked.entity : null);
    // a picked text has its own box (`text-box.ts`) instead of the sketch's frame
    const text = picked?.text ? this.picked!.entity : null;
    this.textBox.show(this.tool === "select" ? active : null, text);
    this.frame.show(this.tool === "select" && text === null ? active : null);
    this.dofBadge.hidden = active?.dof == null;
    if (active?.dof != null) {
      this.dofBadge.textContent = active.dof ? `${active.dof} DOF` : "fixed";
      this.dofBadge.title = active.dof
        ? `${active.name}: ${active.dof} degree${active.dof === 1 ? "" : "s"} of freedom left; the free points are dotted`
        : `${active.name} is fully constrained`;
    }
    this.d.viewport.requestRender();
  }

  /** The outline being drawn. */
  private showDraft(shape: Shape | null, f: PlaneFrame): void {
    if (!shape) return this.showDraftPath(null, f);
    {
      const pts: [number, number][] = [];
      if (shape.kind === "rect") {
        const [cx, cy] = shape.center;
        const [w, h] = shape.size;
        pts.push([cx - w / 2, cy - h / 2], [cx + w / 2, cy - h / 2], [cx + w / 2, cy + h / 2], [cx - w / 2, cy + h / 2]);
      } else {
        for (let i = 0; i < 64; i++) {
          const t = (i / 64) * 2 * Math.PI;
          pts.push([shape.center[0] + (shape.d / 2) * Math.cos(t), shape.center[1] + (shape.d / 2) * Math.sin(t)]);
        }
      }
      pts.push(pts[0]);
      this.showDraftPath(pts, f);
    }
  }

  /** A draft polyline on a plane (null clears it). */
  private showDraftPath(pts: P2[] | null, f: PlaneFrame): void {
    this.showPath("draft", pts, f, new LineBasicMaterial({ color: 0xff9f3c }));
  }

  /** A polyline overlay on a plane, one per `tag` (null clears it). */
  private showPath(tag: "draft" | "ink", pts: P2[] | null, f: PlaneFrame, material: LineBasicMaterial): void {
    const g = this.d.viewport.overlays;
    const old = g.children.find((o) => o.userData[tag]);
    if (old) {
      g.remove(old);
      (old as Line).geometry.dispose();
    }
    if (pts) {
      const pos: number[] = [];
      for (const [a, b] of pts) {
        const w = new Vector3(...f.origin)
          .addScaledVector(new Vector3(...f.u), a)
          .addScaledVector(new Vector3(...f.v), b)
          .addScaledVector(new Vector3(...f.n), 0.08);
        pos.push(w.x, w.y, w.z);
      }
      const lg = new BufferGeometry();
      lg.setAttribute("position", new Float32BufferAttribute(pos, 3));
      const line = new Line(lg, material);
      line.userData[tag] = true;
      g.add(line);
    }
    this.d.viewport.requestRender();
  }

  /** Select tool: a click inside a visible sketch's region makes it the active one. */
  private click(e: PointerEvent): boolean {
    if (this.tool !== "select") return false;
    if (this.pickEntity(e.clientX, e.clientY, e.pointerType === "mouse" ? 6 : 12)) return true;
    const row = this.rowAt(e.clientX, e.clientY);
    if (row) {
      this.select(row, this.toPlane(e.clientX, e.clientY, row.frame));
      return true;
    }
    if (this.active) {
      this.active = null;
      this.picked = null;
      this.redraw();
    }
    return false;
  }

  /** Pick the sketch entity under the pointer (its handles and labels show); false if there is none. */
  private pickEntity(x: number, y: number, px: number): boolean {
    const hit = this.entityAt(x, y, px);
    if (!hit) return false;
    // picking the same entity again within 400 ms: a double click, which on a text edits its string
    const now = performance.now();
    const last = this.lastPick;
    const again = !!last && last.row === hit.row.name && last.entity === hit.entity && now - last.t < 400;
    this.lastPick = { row: hit.row.name!, entity: hit.entity, t: now };
    this.active = { name: hit.row.name!, key: "" };
    this.picked = { row: hit.row.name!, entity: hit.entity };
    this.pickAt = null;
    this.redraw();
    if (again && this.pickedText()) this.textBox.focusString();
    return true;
  }

  /** The visible sketch entity whose outline passes within `px` of the pointer. */
  private entityAt(x: number, y: number, px: number): { row: SketchRow; entity: number } | null {
    let best: { row: SketchRow; entity: number } | null = null;
    let dist = px * this.d.viewport.mmPerPx();
    for (const row of this.visibleRows()) {
      const p = this.toPlane(x, y, row.frame);
      if (!p) continue;
      (row.entities ?? []).forEach((e, i) => {
        // anywhere in a text's ink box is on it, the gaps between letters too
        if (e.text && inBox(p, e.text.bounds, dist) && (!best || dist > 0)) [best, dist] = [{ row, entity: i }, 0];
        const pts = e.closed ? [...e.path, e.path[0]] : e.path;
        for (let k = 0; k + 1 < pts.length; k++) {
          const d = segDist(p, pts[k], pts[k + 1]);
          if (d < dist) [best, dist] = [{ row, entity: i }, d];
        }
      });
    }
    return best;
  }

  /** The visible sketch whose material is under the pointer. */
  private rowAt(x: number, y: number): SketchRow | null {
    for (const row of this.visibleRows()) {
      const p = this.toPlane(x, y, row.frame);
      if (p && row.regions.some((r) => insidePolygon(p, r.outer) && !r.holes.some((h) => insidePolygon(p, h)))) return row;
      if (p && row.entities?.some((e) => e.text && inBox(p, e.text.bounds, 0))) return row;
    }
    return null;
  }

  private select(row: SketchRow, at: P2 | null): void {
    this.active = { name: row.name!, key: "" };
    this.pickAt = at;
    // the smallest closed entity under the pointer gets its handles (a rectangle's rotation knob)
    let best = -1;
    let area = Infinity;
    if (at)
      (row.entities ?? []).forEach((e, i) => {
        if (e.text) {
          const [[x0, y0], [x1, y1]] = e.text.bounds;
          if (inBox(at, e.text.bounds, 0) && (x1 - x0) * (y1 - y0) < area) [best, area] = [i, (x1 - x0) * (y1 - y0)];
          return;
        }
        if (!e.closed || e.path.length < 3 || !insidePolygon(at, e.path)) return;
        const a = Math.abs(polyArea(e.path));
        if (a < area) [best, area] = [i, a];
      });
    this.picked = best >= 0 ? { row: row.name!, entity: best } : null;
    this.redraw();
  }

  // -------------------------------------------------------------------------
  // Moving a sketch

  private moveSketch(e: PointerEvent): void {
    const mv = this.moving!;
    if (!mv.started) {
      if (Math.hypot(e.clientX - mv.x, e.clientY - mv.y) < 4) return;
      mv.started = true;
      if (!mv.row.moves?.length) {
        mv.refused = true;
        this.d.status(`can't move ${mv.row.name}: ${mv.row.move_note ?? "it has nothing to move"}`, true);
        return;
      }
      this.dragging = true;
      this.dims.show(null, null);
      this.frame.show(null);
      const r = this.d.rendered();
      const f = mv.row.frame;
      mv.c0 = sketchCenter(mv.row);
      mv.targets = r ? [...faceTargets(r.data, f), ...sketchTargets(r.data.meta.sketches ?? [], mv.row, f)] : [];
    }
    if (mv.refused) return;
    const p = this.toPlane(e.clientX, e.clientY, mv.row.frame);
    if (!p) return;
    const grid = e.altKey ? 0 : this.grid();
    const raw: P2 = [p[0] - mv.start[0], p[1] - mv.start[1]];
    let delta: P2 = [snap(raw[0], grid), snap(raw[1], grid)];
    let guides: Guide[] = [];
    let on: string[] = [];
    if (mv.c0) {
      const c0 = mv.c0;
      let c: P2 = [snap(c0[0] + raw[0], grid), snap(c0[1] + raw[1], grid)];
      if (!e.altKey) ({ p: c, guides, on } = snapCenter(c, mv.targets, 8 * this.d.viewport.mmPerPx()));
      delta = [r2(c[0] - c0[0]), r2(c[1] - c0[1])];
    }
    mv.delta = delta;
    this.offsetSketch(mv.row, delta);
    this.showGuides(mv.row.frame, guides);
    const where = mv.c0
      ? `at (${formatLiteral(mv.c0[0] + delta[0], 1)}, ${formatLiteral(mv.c0[1] + delta[1], 1)})`
      : `by (${formatLiteral(delta[0], 1)}, ${formatLiteral(delta[1], 1)})`;
    this.d.viewport.showHud(e.clientX, e.clientY, on.length ? `centred on ${[...new Set(on)].join(" and ")}` : `${mv.row.name} ${where}`);
  }

  private endMove(cancelled: boolean): void {
    const mv = this.moving!;
    this.moving = null;
    this.dragging = false;
    this.d.viewport.hideHud();
    this.showGuides(mv.row.frame, []);
    if (!mv.started) {
      // a press on a line picks the line, inside a region the sketch
      if (!cancelled && !this.pickEntity(mv.x, mv.y, 6)) this.select(mv.row, mv.start);
      return;
    }
    const r = this.d.rendered();
    const [dx, dy] = mv.delta;
    if (cancelled || mv.refused || !r || (dx === 0 && dy === 0)) return this.redraw();
    const plan = planMove(this.d.doc(), mv.row.moves ?? [], mv.delta, (pos, assoc) => r.tracker.changes.mapPos(pos, assoc));
    if (!plan) {
      this.d.status(`${mv.row.name} was edited since the last render: try again`, true);
      return this.redraw();
    }
    // The overlays stay shifted until the render of the moved sketch redraws them.
    this.active = { name: mv.row.name!, key: "" };
    this.pickAt = [mv.start[0] + dx, mv.start[1] + dy];
    this.d.apply(plan);
  }

  /**
   * Show a sketch's overlays turned and scaled (design doc §5.4) while its
   * frame is dragged; the render of the written sketch redraws them, and
   * null (a cancelled or refused drag) redraws them as they are.
   */
  private transformSketch(row: SketchRow, t: Xform | null): void {
    if (!t) return this.redraw();
    const f = row.frame;
    const p = new Vector3(...f.origin).add(this.planeVector(f, t.c));
    const m = new Matrix4()
      .makeTranslation(p.x, p.y, p.z)
      .multiply(new Matrix4().makeRotationAxis(new Vector3(...f.n), (t.deg * Math.PI) / 180))
      .multiply(new Matrix4().makeScale(t.s, t.s, t.s))
      .multiply(new Matrix4().makeTranslation(-p.x, -p.y, -p.z));
    for (const o of this.d.viewport.overlays.children) {
      if (o.userData.sketch !== row.name) continue;
      o.matrixAutoUpdate = false;
      o.matrix.copy(m);
      o.matrixWorldNeedsUpdate = true;
    }
    this.d.viewport.requestRender();
  }

  /** Shift a sketch's overlays (and its handle) while it is dragged; the next render redraws them. */
  private offsetSketch(row: SketchRow, d: P2): void {
    const w = this.planeVector(row.frame, d);
    for (const o of this.d.viewport.overlays.children) if (o.userData.sketch === row.name) o.position.copy(w);
    this.placeHandle();
    this.d.viewport.requestRender();
  }

  private planeVector(f: PlaneFrame, d: P2): Vector3 {
    return new Vector3(...f.u).multiplyScalar(d[0]).addScaledVector(new Vector3(...f.v), d[1]);
  }

  /**
   * Dotted snap guides (design doc §5.3): a circle's centre (a ring around
   * a dot) and a radius, a rectangle's centre line with a mark on each
   * edge. Sized in screen pixels; rebuilt on every move.
   */
  private showGuides(f: PlaneFrame, guides: Guide[]): void {
    const g = this.d.viewport.overlays;
    for (const o of [...g.children].filter((o) => o.userData.guide)) {
      g.remove(o);
      (o as Mesh).geometry.dispose();
    }
    if (!guides.length) return this.d.viewport.requestRender();
    const px = this.d.viewport.mmPerPx();
    const world = (p: P2) => new Vector3(...f.origin).add(this.planeVector(f, p)).addScaledVector(new Vector3(...f.n), 0.1);
    const segs: number[] = [];
    const line = (a: P2, b: P2) => {
      for (const w of [world(a), world(b)]) segs.push(w.x, w.y, w.z);
    };
    const tris: number[] = [];
    const dot = (c: P2, r: number) => {
      const n = 12;
      for (let i = 0; i < n; i++) {
        const t0 = (i / n) * 2 * Math.PI;
        const t1 = ((i + 1) / n) * 2 * Math.PI;
        for (const p of [c, [c[0] + r * Math.cos(t0), c[1] + r * Math.sin(t0)], [c[0] + r * Math.cos(t1), c[1] + r * Math.sin(t1)]] as P2[]) {
          const w = world(p);
          tris.push(w.x, w.y, w.z);
        }
      }
    };
    /** Evenly spaced dots about 6 px apart, one on each end. */
    const dotted = (a: P2, b: P2) => {
      const n = Math.max(1, Math.round(Math.hypot(b[0] - a[0], b[1] - a[1]) / (6 * px)));
      for (let i = 0; i <= n; i++) dot(lerp(a, b, i / n), 1.25 * px);
    };
    const tick = 6 * px;
    for (const gd of guides) {
      if (gd.kind === "radius") {
        const [cx, cy] = gd.c;
        const rim: P2 = [cx + gd.r * Math.SQRT1_2, cy + gd.r * Math.SQRT1_2];
        dotted(gd.c, rim);
        dot(gd.c, 2.5 * px);
        dot(rim, 2.5 * px);
        for (let i = 0; i < 32; i++) {
          const t0 = (i / 32) * 2 * Math.PI;
          const t1 = ((i + 1) / 32) * 2 * Math.PI;
          line([cx + tick * Math.cos(t0), cy + tick * Math.sin(t0)], [cx + tick * Math.cos(t1), cy + tick * Math.sin(t1)]);
        }
      } else {
        dotted(gd.a, gd.b);
        // a short mark along each edge at its midpoint, and a bigger dot on it
        const len = Math.hypot(gd.b[0] - gd.a[0], gd.b[1] - gd.a[1]) || 1;
        const along: P2 = [(-(gd.b[1] - gd.a[1]) / len) * tick, ((gd.b[0] - gd.a[0]) / len) * tick];
        for (const m of [gd.a, gd.b]) {
          line([m[0] - along[0], m[1] - along[1]], [m[0] + along[0], m[1] + along[1]]);
          dot(m, 2.5 * px);
        }
      }
    }
    const style = { color: 0xffd27f, depthTest: false, transparent: true };
    const dg = new BufferGeometry();
    dg.setAttribute("position", new Float32BufferAttribute(tris, 3));
    const dots = new Mesh(dg, new MeshBasicMaterial({ ...style, side: DoubleSide }));
    const lg = new BufferGeometry();
    lg.setAttribute("position", new Float32BufferAttribute(segs, 3));
    const marks = new LineSegments(lg, new LineBasicMaterial(style));
    for (const o of [dots, marks]) {
      o.renderOrder = 10;
      o.userData.guide = true;
      g.add(o);
    }
    this.d.viewport.requestRender();
  }

  // -------------------------------------------------------------------------
  // Extrude / cut handle

  /** The handle sits at the middle of the active sketch's first region. */
  private anchor(): { p: Vector3; n: Vector3; row: SketchRow } | null {
    const row = this.activeRow();
    const reg = row?.regions[0];
    if (!row || !reg) return null;
    let cx = 0;
    let cy = 0;
    for (const [x, y] of reg.outer) {
      cx += x;
      cy += y;
    }
    cx /= reg.outer.length;
    cy /= reg.outer.length;
    const f = row.frame;
    const p = new Vector3(...f.origin).addScaledVector(new Vector3(...f.u), cx).addScaledVector(new Vector3(...f.v), cy);
    const mv = this.moving;
    if (mv?.started && mv.row.name === row.name) p.add(this.planeVector(f, mv.delta));
    return { p, n: new Vector3(...f.n), row };
  }

  private placeHandle(offset = 0): void {
    if (this.handle.hidden) return;
    const a = this.anchor();
    if (!a) return;
    const s = this.d.viewport.toClient(a.p.clone().addScaledVector(a.n, offset));
    const r = this.d.container.getBoundingClientRect();
    this.handle.style.left = `${s.x - r.left}px`;
    this.handle.style.top = `${s.y - r.top}px`;
  }

  /** How far material reaches behind the sketch plane in its body (for `through`). */
  private thickness(row: SketchRow): number {
    const r = this.d.rendered();
    if (!r || !row.body) return Infinity;
    const d = r.data;
    const faces = new Set(d.meta.faces.filter((f) => f.body === row.body).map((f) => f.id));
    const o = new Vector3(...row.frame.origin);
    const n = new Vector3(...row.frame.n);
    const p = new Vector3();
    let deepest = 0;
    for (let t = 0; t < d.faceIds.length; t++) {
      if (!faces.has(d.faceIds[t])) continue;
      for (let k = 0; k < 3; k++) {
        const v = d.indices[t * 3 + k] * 3;
        p.set(d.positions[v], d.positions[v + 1], d.positions[v + 2]);
        deepest = Math.max(deepest, -p.sub(o).dot(n));
      }
    }
    return deepest;
  }

  private planFor(row: SketchRow, s: Solid | null): TextChange[] | null {
    const r = this.d.rendered();
    if (!r || !s) return null;
    const doc = this.d.doc();
    if (!row.body) return planSolid(doc, row.name!, s, { kind: "new-body", name: freshName(doc, "body") });
    const body = r.data.meta.bodies?.find((b) => b.name === row.body);
    if (!body) return null;
    return planSolid(doc, row.name!, s, { kind: "body", appendAt: r.tracker.changes.mapPos(body.append_at, -1), indent: body.indent });
  }

  private attachHandle(): void {
    const h = this.handle;
    h.addEventListener("pointerdown", (e) => {
      const a = this.anchor();
      if (!a) return;
      e.preventDefault();
      e.stopPropagation();
      try {
        h.setPointerCapture(e.pointerId);
      } catch {
        // synthetic events (self-test) have no active pointer to capture
      }
      const row = a.row;
      const onFace = !!row.body;
      const thick = this.thickness(row);
      const key = (s: Solid | null) => (s ? solidLine("x", s) : "none");
      const loop = new PreviewLoop<Solid | null>(
        null,
        key,
        (s) => {
          const plan = this.planFor(row, s);
          return plan ? applyChanges(this.d.doc(), plan) : s === null ? this.d.doc() : null;
        },
        (src) => this.d.preview(src),
      );
      let want: Solid | null = null;
      this.dragging = true;
      const move = (ev: PointerEvent) => {
        const travel = this.d.viewport.travelAlong(ev.clientX, ev.clientY, a.p, a.n, e.clientY);
        want = solidFor(travel, ev.altKey ? 0.01 : this.grid(), onFace, thick);
        const bad = loop.status(want) === false;
        const shown = bad ? loop.lastGood : want;
        const off = !shown ? 0 : shown.kind === "extrude" ? shown.by : shown.depth === "through" ? -thick : -shown.depth;
        this.placeHandle(off);
        this.d.viewport.showHud(
          ev.clientX,
          ev.clientY,
          (want ? solidLine(row.name!, want) : onFace ? "drag out to extrude, in to cut" : "drag up to extrude") +
            (bad ? `  (${loop.lastMessage})` : ""),
        );
        loop.request(want);
      };
      const up = async (ev: PointerEvent) => {
        h.removeEventListener("pointermove", move);
        h.removeEventListener("pointerup", upL);
        h.removeEventListener("pointercancel", upL);
        this.d.viewport.hideHud();
        const v = ev.type === "pointercancel" ? null : await loop.settle();
        this.dragging = false;
        if (!v) {
          this.d.restore();
          this.redraw();
          return;
        }
        if (loop.status(want) === false) this.d.status(`${solidLine(row.name!, want!)}: ${loop.lastMessage}; wrote the last one that worked`, true);
        const plan = this.planFor(row, v);
        if (plan) {
          this.active = null;
          this.exitSketch();
          this.d.apply(plan);
        }
      };
      const upL = (ev: PointerEvent) => void up(ev);
      h.addEventListener("pointermove", move);
      h.addEventListener("pointerup", upL);
      h.addEventListener("pointercancel", upL);
    });
  }
}

function lerp(a: P2, b: P2, t: number): P2 {
  return [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
}

function r2(x: number): number {
  return Math.round(x * 100) / 100 + 0;
}

/** Distance from `p` to the segment `a`–`b`. */
function segDist(p: P2, a: P2, b: P2): number {
  const [dx, dy] = [b[0] - a[0], b[1] - a[1]];
  const l2 = dx * dx + dy * dy;
  const t = l2 > 0 ? Math.max(0, Math.min(1, ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2)) : 0;
  return Math.hypot(p[0] - a[0] - t * dx, p[1] - a[1] - t * dy);
}

/** `p` inside the box `b` (lower left, upper right) grown by `m`. */
function inBox(p: P2, b: [P2, P2], m: number): boolean {
  return p[0] >= b[0][0] - m && p[0] <= b[1][0] + m && p[1] >= b[0][1] - m && p[1] <= b[1][1] + m;
}

function polyArea(p: P2[]): number {
  let a = 0;
  for (let i = 0; i < p.length; i++) {
    const [x0, y0] = p[i];
    const [x1, y1] = p[(i + 1) % p.length];
    a += x0 * y1 - x1 * y0;
  }
  return a / 2;
}
