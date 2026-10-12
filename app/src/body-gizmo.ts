// The body gizmo (design doc §4.3, spec §13): with a body selected, three
// axis arrows and a bed-plane square move it, and three rings rotate it.
// A move appends `move by: (…)` at the end of the body (or edits the
// trailing move); a ring appends `rotate axis: <a> angle: <v>` (or edits the
// trailing rotate about the same axis). `rotate` turns about the world axis
// through the origin (spec §7.1), so each ring sits on that axis, around the
// body. While dragging, the body's ghost shows the rigid motion at once; the
// candidate text is evaluated in the background, and the release commits
// the last value that evaluated, as one undoable edit (no broken commits).

import {
  ConeGeometry,
  CylinderGeometry,
  DoubleSide,
  Group,
  Mesh,
  MeshBasicMaterial,
  PlaneGeometry,
  TorusGeometry,
  Vector3,
  type Box3,
  type Object3D,
} from "three/webgpu";
import { type Axis, planMove, planRotate, snapAngle, formatAngle } from "./body-ops";
import type { TextChange } from "./editor";
import { applyChanges } from "./edge-ops";
import type { Rendered } from "./edge-tool";
import { formatLiteral } from "./numbers";
import { PreviewLoop, type PreviewResult } from "./preview-loop";
import type { Item } from "./selection";
import type { PointerTool, Viewport } from "./viewport";

export interface BodyGizmoDeps {
  viewport: Viewport;
  doc(): string;
  rendered(): Rendered | null;
  apply(changes: TextChange[]): void;
  /** Evaluate a candidate source (not shown). */
  check(source: string): Promise<PreviewResult>;
  status(text: string, error?: boolean): void;
}

const AXES: Record<Axis, Vector3> = { x: new Vector3(1, 0, 0), y: new Vector3(0, 1, 0), z: new Vector3(0, 0, 1) };
const COLORS: Record<Axis, number> = { x: 0xe06c75, y: 0x98c379, z: 0x61afef };
/** Move snap (mm); Alt gives 0.01 mm. */
const GRID_MM = 0.5;
/** Arrow length on screen (px). */
const ARROW_PX = 70;

type Handle = { kind: "axis"; axis: Axis } | { kind: "plane" } | { kind: "ring"; axis: Axis };

interface Drag {
  handle: Handle;
  pointerId: number;
  startX: number;
  startY: number;
  moved: boolean;
  /** Axis drag: the travel at the press. Ring drag: the angle at the press. */
  t0: number;
  /** Plane drag: where the press met the plane. */
  p0: Vector3 | null;
  /** Current value: a move (mm) or a rotation (degrees). */
  delta: number[];
  loop: PreviewLoop<number[]>;
  ghost: Group | null;
}

export class BodyGizmo implements PointerTool {
  private readonly d: BodyGizmoDeps;
  private readonly group = new Group();
  private readonly arrows = new Group();
  private body: string | null = null;
  private box: Box3 | null = null;
  private center = new Vector3();
  private drag: Drag | null = null;
  private lastRingTap: { axis: Axis; t: number } | null = null;

  constructor(d: BodyGizmoDeps) {
    this.d = d;
    this.group.visible = false;
    this.group.renderOrder = 10;
    d.viewport.scene.add(this.group);
    d.viewport.gizmo = this;
    // arrows keep their screen size as the view zooms
    d.viewport.frameHooks.push(() => this.scaleArrows());
  }

  /** The selected body (null hides the gizmo). */
  get selectedBody(): string | null {
    return this.body;
  }

  onSelection(items: Item[]): void {
    if (this.drag) return;
    const one = items.length === 1 && items[0].kind === "body" ? items[0].name : null;
    this.body = one;
    this.rebuild();
  }

  afterRender(): void {
    if (!this.drag) this.rebuild();
  }

  // -------------------------------------------------------------------------
  // Geometry

  private rebuild(): void {
    for (const o of [...this.group.children]) this.dispose(o);
    this.group.clear();
    this.arrows.clear();
    this.box = this.body ? this.d.viewport.bodyBox(this.body) : null;
    if (!this.body || !this.box) {
      this.group.visible = false;
      this.d.viewport.requestRender();
      return;
    }
    this.box.getCenter(this.center);
    const mat = (color: number, opacity = 0.9) =>
      new MeshBasicMaterial({ color, transparent: true, opacity, depthTest: false, depthWrite: false, side: DoubleSide });
    // arrows: unit length along +axis, scaled per frame
    for (const axis of ["x", "y", "z"] as Axis[]) {
      const g = new Group();
      const shaft = new Mesh(new CylinderGeometry(0.02, 0.02, 0.8, 8), mat(COLORS[axis]));
      shaft.position.y = 0.4;
      const tip = new Mesh(new ConeGeometry(0.07, 0.2, 16), mat(COLORS[axis]));
      tip.position.y = 0.9;
      // a fat invisible shaft makes the arrow easy to grab
      const grab = new Mesh(new CylinderGeometry(0.09, 0.09, 1, 8), mat(0xffffff, 0));
      grab.position.y = 0.5;
      g.add(shaft, tip, grab);
      for (const m of [shaft, tip, grab]) m.userData.handle = { kind: "axis", axis } satisfies Handle;
      g.quaternion.setFromUnitVectors(new Vector3(0, 1, 0), AXES[axis]);
      this.arrows.add(g);
    }
    const square = new Mesh(new PlaneGeometry(0.22, 0.22), mat(0xffd166, 0.45));
    square.position.set(0.25, 0.25, 0);
    square.userData.handle = { kind: "plane" } satisfies Handle;
    this.arrows.add(square);
    this.arrows.position.copy(this.center);
    this.group.add(this.arrows);
    // rings on the world axes through the origin, around the body
    const corners = [0, 1, 2, 3, 4, 5, 6, 7].map(
      (i) =>
        new Vector3(
          i & 1 ? this.box!.max.x : this.box!.min.x,
          i & 2 ? this.box!.max.y : this.box!.min.y,
          i & 4 ? this.box!.max.z : this.box!.min.z,
        ),
    );
    const tube = 1.5 * this.d.viewport.mmPerPx();
    for (const axis of ["x", "y", "z"] as Axis[]) {
      const a = AXES[axis];
      const r = Math.max(...corners.map((c) => c.clone().sub(a.clone().multiplyScalar(c.dot(a))).length())) * 1.12 + 2;
      const ring = new Group();
      const visible = new Mesh(new TorusGeometry(r, tube, 8, 96), mat(COLORS[axis], 0.75));
      const grab = new Mesh(new TorusGeometry(r, tube * 5, 6, 96), mat(0xffffff, 0));
      for (const m of [visible, grab]) m.userData.handle = { kind: "ring", axis } satisfies Handle;
      ring.add(visible, grab);
      ring.quaternion.setFromUnitVectors(new Vector3(0, 0, 1), a);
      ring.position.copy(a.clone().multiplyScalar(this.center.dot(a)));
      this.group.add(ring);
    }
    this.group.visible = true;
    this.scaleArrows();
    this.d.viewport.requestRender();
  }

  private dispose(o: Object3D): void {
    o.traverse((c) => {
      const m = c as Mesh;
      if (m.isMesh) {
        m.geometry.dispose();
        (m.material as MeshBasicMaterial).dispose();
      }
    });
  }

  private scaleArrows(): void {
    if (!this.group.visible) return;
    this.arrows.scale.setScalar(ARROW_PX * this.d.viewport.mmPerPx());
  }

  // -------------------------------------------------------------------------
  // Input

  down(e: PointerEvent): boolean {
    if (!this.group.visible || !this.body) return false;
    const hit = this.d.viewport.raycast(e.clientX, e.clientY, [this.group]);
    const handle = hit?.object.userData.handle as Handle | undefined;
    if (!hit || !handle) return false;
    if (handle.kind === "ring" && this.lastRingTap?.axis === handle.axis && performance.now() - this.lastRingTap.t < 350) {
      // double-tap a ring: exactly 90° (design doc §4.3)
      this.lastRingTap = null;
      void this.commitChecked(this.plan(handle, [90]), `rotate ${handle.axis} 90°`);
      return true;
    }
    const loop = new PreviewLoop<number[]>(
      [0, 0, 0],
      (v) => v.join(","),
      (v) => {
        const c = this.plan(handle, v);
        return c && c.length ? applyChanges(this.d.doc(), c) : null;
      },
      (src) => this.d.check(src),
    );
    const drag: Drag = {
      handle,
      pointerId: e.pointerId,
      startX: e.clientX,
      startY: e.clientY,
      moved: false,
      t0: 0,
      p0: null,
      delta: handle.kind === "ring" ? [0] : [0, 0, 0],
      loop,
      ghost: null,
    };
    if (handle.kind === "axis") drag.t0 = this.d.viewport.travelAlong(e.clientX, e.clientY, this.center, AXES[handle.axis], e.clientY);
    else if (handle.kind === "plane") drag.p0 = this.d.viewport.rayPlane(e.clientX, e.clientY, this.center, AXES.z);
    else drag.t0 = this.ringAngle(e, handle.axis) ?? 0;
    this.drag = drag;
    return true;
  }

  /** The pointer's angle (radians) around a ring's axis, in the ring's plane. */
  private ringAngle(e: PointerEvent, axis: Axis): number | null {
    const a = AXES[axis];
    const origin = a.clone().multiplyScalar(this.center.dot(a));
    const p = this.d.viewport.rayPlane(e.clientX, e.clientY, origin, a);
    if (!p) return null;
    const u = axis === "x" ? AXES.y : axis === "y" ? AXES.z : AXES.x;
    const v = a.clone().cross(u);
    const r = p.sub(origin);
    return Math.atan2(r.dot(v), r.dot(u));
  }

  move(e: PointerEvent): void {
    const d = this.drag;
    if (!d || e.pointerId !== d.pointerId) return;
    if (!d.moved && Math.hypot(e.clientX - d.startX, e.clientY - d.startY) < 4) return;
    d.moved = true;
    const vp = this.d.viewport;
    const snap = (v: number) => {
      const s = e.altKey ? 0.01 : GRID_MM;
      return Math.round(Math.round(v / s) * s * 100) / 100;
    };
    const h = d.handle;
    if (h.kind === "axis") {
      let t = snap(vp.travelAlong(e.clientX, e.clientY, this.center, AXES[h.axis], d.startY) - d.t0);
      // snap onto the bed (design doc §4.3): within about 8 px of z = 0
      if (h.axis === "z" && this.box && Math.abs(this.box.min.z + t) < 8 * vp.mmPerPx()) t = Math.round(-this.box.min.z * 100) / 100;
      d.delta = [0, 0, 0];
      d.delta["xyz".indexOf(h.axis)] = t;
    } else if (h.kind === "plane") {
      const p = vp.rayPlane(e.clientX, e.clientY, this.center, AXES.z);
      if (!p || !d.p0) return;
      d.delta = [snap(p.x - d.p0.x), snap(p.y - d.p0.y), 0];
    } else {
      const a = this.ringAngle(e, h.axis);
      if (a === null) return;
      let deg = ((a - d.t0) * 180) / Math.PI;
      deg = ((((deg + 180) % 360) + 360) % 360) - 180;
      d.delta = [snapAngle(deg, e.altKey)];
    }
    d.loop.request(d.delta);
    this.showDrag(d, e.clientX, e.clientY);
  }

  private showDrag(d: Drag, x: number, y: number): void {
    const vp = this.d.viewport;
    const bad = d.loop.status(d.delta) === false;
    const v = bad ? d.loop.lastGood : d.delta;
    if (!d.ghost && this.body) {
      d.ghost = vp.bodyGhostMesh(this.body);
      if (d.ghost) vp.scene.add(d.ghost);
    }
    const h = d.handle;
    let text: string;
    if (h.kind === "ring") {
      d.ghost?.quaternion.setFromAxisAngle(AXES[h.axis], (v[0] * Math.PI) / 180);
      text = `rotate ${h.axis}  ${formatAngle(v[0])}°`;
    } else {
      d.ghost?.position.set(v[0], v[1], v[2]);
      this.arrows.position.copy(this.center).add(new Vector3(v[0], v[1], v[2]));
      text = `move  (${v.map((c) => formatLiteral(c, 1)).join(", ")}) mm`;
    }
    if (bad) text += `  · ${d.loop.lastMessage}`;
    vp.showHud(x, y, text);
    vp.requestRender();
  }

  up(_e: PointerEvent, cancelled: boolean): void {
    const d = this.drag;
    if (!d) return;
    void this.finish(d, cancelled);
  }

  private async finish(d: Drag, cancelled: boolean): Promise<void> {
    const vp = this.d.viewport;
    vp.hideHud();
    if (!d.moved) {
      if (d.handle.kind === "ring") this.lastRingTap = { axis: d.handle.axis, t: performance.now() };
      this.endDrag(d);
      return;
    }
    const v = cancelled ? null : await d.loop.settle();
    this.endDrag(d);
    // the kernel rejected the released value: the last one that evaluated is committed
    if (v && d.loop.status(d.delta) === false) this.d.status(`${this.what(d.handle)}: ${d.loop.lastMessage}`, true);
    const changes = v ? this.plan(d.handle, v) : null;
    if (changes?.length) this.d.apply(changes);
  }

  private endDrag(d: Drag): void {
    if (d.ghost) {
      d.ghost.traverse((c) => (c as Mesh).geometry?.dispose());
      this.d.viewport.scene.remove(d.ghost);
    }
    this.drag = null;
    this.arrows.position.copy(this.center);
    this.d.viewport.requestRender();
  }

  private what(h: Handle): string {
    return h.kind === "ring" ? `rotate ${h.axis}` : "move";
  }

  /** The text plan for a value of handle `h` (live document). */
  private plan(h: Handle, v: number[]): TextChange[] | null {
    const r = this.d.rendered();
    const row = r?.data.meta.bodies?.find((b) => b.name === this.body);
    if (!r || !row) return null;
    const at = r.tracker.changes.mapPos(row.append_at, -1);
    const doc = this.d.doc();
    return h.kind === "ring" ? planRotate(doc, at, row.indent, h.axis, v[0]) : planMove(doc, at, row.indent, [v[0], v[1], v[2]]);
  }

  private async commitChecked(changes: TextChange[] | null, what: string): Promise<void> {
    if (!changes?.length) return;
    const res = await this.d.check(applyChanges(this.d.doc(), changes));
    if (!res.ok) {
      if (!res.stale) this.d.status(`${what}: ${res.message ?? "does not evaluate"}`, true);
      return;
    }
    this.d.apply(changes);
  }
}
