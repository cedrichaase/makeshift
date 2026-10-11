// three.js viewport: WebGPURenderer (falls back to its WebGL2 backend), Z-up
// print bed, face picking and the push/pull prototype.
//
// All input goes through Pointer Events so mouse, trackpad, touch and Apple
// Pencil share one code path:
//   mouse:    left-drag empty space = orbit, left-drag an editable face =
//             push/pull, right/middle-drag or shift+left = pan, wheel = zoom
//   trackpad: two-finger scroll = orbit, shift+scroll = pan, pinch = zoom
//             (ctrl+wheel in Chromium/WebKitGTK, GestureEvent in WKWebView)
//   touch:    one finger = orbit or push/pull, two fingers = pinch-zoom + pan
//   pen:      like one finger; hover (iPad M-series) highlights faces

import {
  BufferAttribute,
  BufferGeometry,
  Color,
  DirectionalLight,
  DoubleSide,
  EdgesGeometry,
  GridHelper,
  Group,
  HemisphereLight,
  LineBasicMaterial,
  LineSegments,
  Mesh,
  MeshBasicMaterial,
  MeshStandardMaterial,
  PlaneGeometry,
  Raycaster,
  Scene,
  Vector2,
  Vector3,
  WebGPURenderer,
  Box3,
  BufferGeometry as Geo,
  Float32BufferAttribute,
} from "three/webgpu";
import { CameraRig } from "./camera-rig";
import type { FaceInfo, MeshData } from "./mesh";
import { formatLiteral, pushPullValue, travelFor } from "./numbers";

export interface ViewportCallbacks {
  /** Push/pull released: write `valueMm` into the face's source literal. */
  commitFaceEdit(face: FaceInfo, valueMm: number): boolean;
  hoverChanged(face: FaceInfo | null): void;
  /** A face was clicked or grabbed (or the selection was cleared / re-resolved after a render). */
  selectionChanged(face: FaceInfo | null): void;
  pointerInfo(text: string): void;
}

interface Pick {
  face: FaceInfo;
  point: Vector3;
  triangle: number;
}

interface Drag {
  pointerId: number;
  face: FaceInfo;
  anchor: Vector3;
  normal: Vector3;
  value: number;
  startX: number;
  startY: number;
}

type Mode = "none" | "orbit" | "pan" | "pushpull" | "pinch";

const COLORS = {
  background: 0x1b1e24,
  part: 0xb9c1cc,
  edges: 0x2a2f38,
  hover: 0x7fb8ff,
  selected: 0xff9f3c,
  bed: 0x23272f,
};

/** Snap for push/pull. 0 = no grid (0.01 mm rounding). Alt/Option disables it. */
const GRID_MM = 0.5;
/** Edge overlay is skipped above this, to keep big meshes cheap to load. */
const EDGE_TRI_LIMIT = 300_000;

export class Viewport {
  readonly renderer: WebGPURenderer;
  readonly rig: CameraRig;
  readonly scene = new Scene();
  private readonly container: HTMLElement;
  private readonly hud: HTMLElement;
  private readonly cb: ViewportCallbacks;
  private readonly partGroup = new Group();
  private part: Mesh | null = null;
  private edges: LineSegments | null = null;
  private data: MeshData | null = null;
  private readonly hoverMesh: Mesh;
  private readonly selectMesh: Mesh;
  private hovered: FaceInfo | null = null;
  private selected: FaceInfo | null = null;
  private readonly raycaster = new Raycaster();

  private readonly pointers = new Map<number, { x: number; y: number; type: string }>();
  private mode: Mode = "none";
  private drag: Drag | null = null;
  private pinch: { dist: number; cx: number; cy: number } | null = null;
  private downAt: { x: number; y: number } | null = null;

  private dirty = false;
  private rafPending = false;
  private frameHook: ((t: number) => void) | null = null;
  private hoverQueued: PointerEvent | null = null;
  private readonly frameTimes: number[] = [];
  private lastFrame = 0;
  onFps: ((fps: number) => void) | null = null;

  private constructor(container: HTMLElement, hud: HTMLElement, renderer: WebGPURenderer, cb: ViewportCallbacks) {
    this.container = container;
    this.hud = hud;
    this.renderer = renderer;
    this.cb = cb;
    const { clientWidth: w, clientHeight: h } = container;
    this.rig = new CameraRig(w / Math.max(h, 1));
    this.scene.background = new Color(COLORS.background);

    // Headlight on the camera so every face reads while orbiting.
    this.scene.add(new HemisphereLight(0xffffff, 0x445066, 1.1));
    const key = new DirectionalLight(0xffffff, 1.6);
    key.position.set(-0.4, 0.6, 1);
    this.rig.camera.add(key);
    this.scene.add(this.rig.camera);

    this.scene.add(makeBed());
    this.scene.add(this.partGroup);

    const overlay = (color: number, opacity: number) =>
      new Mesh(
        new BufferGeometry(),
        new MeshBasicMaterial({ color, transparent: true, opacity, side: DoubleSide, depthWrite: false }),
      );
    this.hoverMesh = overlay(COLORS.hover, 0.35);
    this.selectMesh = overlay(COLORS.selected, 0.6);
    this.hoverMesh.renderOrder = 1;
    this.selectMesh.renderOrder = 2;
    this.partGroup.add(this.hoverMesh, this.selectMesh);

    container.prepend(renderer.domElement);
    this.attachInput(renderer.domElement);
    new ResizeObserver(() => this.resize()).observe(container);
    this.resize();
  }

  static async create(
    container: HTMLElement,
    hud: HTMLElement,
    cb: ViewportCallbacks,
    opts: { forceWebGL?: boolean } = {},
  ): Promise<Viewport> {
    const renderer = new WebGPURenderer({ antialias: true, forceWebGL: opts.forceWebGL ?? false });
    renderer.setPixelRatio(window.devicePixelRatio);
    await renderer.init();
    return new Viewport(container, hud, renderer, cb);
  }

  /** "WebGPU" or "WebGL2", whichever backend three.js actually picked. */
  backendName(): string {
    const b = this.renderer.backend as unknown as { isWebGPUBackend?: boolean; isWebGLBackend?: boolean };
    return b.isWebGPUBackend ? "WebGPU" : b.isWebGLBackend ? "WebGL2" : "unknown";
  }

  // -------------------------------------------------------------------------
  // Mesh

  setMesh(data: MeshData, opts: { fit: boolean }): void {
    if (this.part) {
      this.part.geometry.dispose();
      this.partGroup.remove(this.part);
    }
    if (this.edges) {
      this.edges.geometry.dispose();
      this.partGroup.remove(this.edges);
      this.edges = null;
    }
    const geo = new BufferGeometry();
    // The typed arrays are views on the IPC buffer: no copy until upload.
    geo.setAttribute("position", new BufferAttribute(data.positions, 3));
    geo.setAttribute("normal", new BufferAttribute(data.normals, 3));
    geo.setIndex(new BufferAttribute(data.indices, 1));
    geo.computeBoundingBox();
    geo.computeBoundingSphere();
    this.part = new Mesh(
      geo,
      new MeshStandardMaterial({ color: COLORS.part, roughness: 0.65, metalness: 0.0, side: DoubleSide }),
    );
    this.partGroup.add(this.part);
    if (data.indices.length / 3 <= EDGE_TRI_LIMIT) {
      this.edges = new LineSegments(new EdgesGeometry(geo, 25), new LineBasicMaterial({ color: COLORS.edges }));
      this.partGroup.add(this.edges);
    }
    this.data = data;

    // Keep the selection if the same face still exists; drop the push/pull
    // preview offset now that the real geometry has arrived.
    // Names are not unique (a split face, a loop), so prefer the same id.
    const prev = this.selected;
    const same = (f: FaceInfo) => prev !== null && f.name === prev.name && f.body === prev.body;
    const byId = prev ? data.meta.faces[prev.id] : undefined;
    const sel = byId && same(byId) ? byId : data.meta.faces.find(same);
    this.selected = sel ?? null;
    if (prev) this.cb.selectionChanged(this.selected);
    this.hovered = null;
    this.setOverlay(this.selectMesh, this.selected);
    this.setOverlay(this.hoverMesh, null);
    this.selectMesh.position.set(0, 0, 0);
    this.hideHud();
    if (opts.fit) this.fit();
    this.requestRender();
  }

  /** World point → client (CSS pixel) coordinates. */
  toClient(p: Vector3): { x: number; y: number } {
    const v = p.clone().project(this.rig.camera);
    const r = this.renderer.domElement.getBoundingClientRect();
    return { x: r.left + ((v.x + 1) / 2) * r.width, y: r.top + ((1 - v.y) / 2) * r.height };
  }

  get triangleCount(): number {
    return this.data ? this.data.indices.length / 3 : 0;
  }

  setDimmed(dimmed: boolean): void {
    this.container.classList.toggle("dimmed", dimmed);
  }

  fit(): void {
    const box = this.part?.geometry.boundingBox?.clone() ?? new Box3(new Vector3(-50, -50, 0), new Vector3(50, 50, 50));
    this.rig.fit(box);
    this.requestRender();
  }

  /** Highlight geometry: a copy of the face's triangles, nudged along their normals. */
  private setOverlay(target: Mesh, face: FaceInfo | null): void {
    target.geometry.dispose();
    const d = this.data;
    if (!face || !d) {
      target.geometry = new Geo();
      target.visible = false;
      return;
    }
    const out: number[] = [];
    const eps = 0.02;
    for (let t = 0; t < d.faceIds.length; t++) {
      if (d.faceIds[t] !== face.id) continue;
      for (let k = 0; k < 3; k++) {
        const v = d.indices[t * 3 + k] * 3;
        out.push(
          d.positions[v] + d.normals[v] * eps,
          d.positions[v + 1] + d.normals[v + 1] * eps,
          d.positions[v + 2] + d.normals[v + 2] * eps,
        );
      }
    }
    const g = new Geo();
    g.setAttribute("position", new Float32BufferAttribute(out, 3));
    target.geometry = g;
    target.visible = true;
  }

  // -------------------------------------------------------------------------
  // Picking

  private ndc(clientX: number, clientY: number): Vector2 {
    const r = this.renderer.domElement.getBoundingClientRect();
    return new Vector2(((clientX - r.left) / r.width) * 2 - 1, -((clientY - r.top) / r.height) * 2 + 1);
  }

  pick(clientX: number, clientY: number): Pick | null {
    if (!this.part || !this.data) return null;
    this.raycaster.setFromCamera(this.ndc(clientX, clientY), this.rig.camera);
    const hit = this.raycaster.intersectObject(this.part, false)[0];
    if (!hit || hit.faceIndex == null) return null;
    const id = this.data.faceIds[hit.faceIndex];
    const face = this.data.meta.faces[id];
    return face ? { face, point: hit.point.clone(), triangle: hit.faceIndex } : null;
  }

  // -------------------------------------------------------------------------
  // Input

  private attachInput(el: HTMLCanvasElement): void {
    el.addEventListener("contextmenu", (e) => e.preventDefault());
    el.addEventListener("pointerdown", (e) => this.onDown(e));
    el.addEventListener("pointermove", (e) => this.onMove(e));
    el.addEventListener("pointerup", (e) => this.onUp(e, false));
    el.addEventListener("pointercancel", (e) => this.onUp(e, true));
    el.addEventListener("pointerleave", (e) => {
      if (!this.pointers.has(e.pointerId)) this.setHover(null);
    });
    el.addEventListener("wheel", (e) => this.onWheel(e), { passive: false });
    // WebKit (WKWebView/Safari) reports trackpad and iPad pinches as GestureEvents.
    let lastScale = 1;
    el.addEventListener("gesturestart", ((e: Event & { scale: number }) => {
      e.preventDefault();
      lastScale = 1;
    }) as EventListener);
    el.addEventListener("gesturechange", ((e: Event & { scale: number; clientX: number; clientY: number }) => {
      e.preventDefault();
      // Touch pinches are handled by pointer events; this only fires usefully for the trackpad.
      if (this.mode === "pinch") return;
      this.rig.zoom(lastScale / e.scale, this.ndc(e.clientX, e.clientY));
      lastScale = e.scale;
      this.requestRender();
    }) as EventListener);
    el.addEventListener("gestureend", (e) => e.preventDefault());
    window.addEventListener("keydown", (e) => {
      if (e.key === "Escape" && this.drag) this.cancelDrag();
      if (e.key === "f" && document.activeElement === document.body) this.fit();
    });
  }

  private describePointer(e: PointerEvent): void {
    if (e.pointerType === "pen") {
      const state = e.buttons ? "down" : "hover";
      this.cb.pointerInfo(
        `pen ${state} p=${e.pressure.toFixed(2)} tilt=${e.tiltX}°,${e.tiltY}° twist=${e.twist}°`,
      );
    } else {
      this.cb.pointerInfo(e.pointerType);
    }
  }

  private onDown(e: PointerEvent): void {
    try {
      this.renderer.domElement.setPointerCapture(e.pointerId);
    } catch {
      // synthetic events (self-test) have no active pointer to capture
    }
    this.pointers.set(e.pointerId, { x: e.clientX, y: e.clientY, type: e.pointerType });
    this.describePointer(e);

    if (this.pointers.size === 2 && e.pointerType === "touch") {
      if (this.drag) this.cancelDrag();
      const [a, b] = [...this.pointers.values()];
      this.mode = "pinch";
      this.pinch = { dist: Math.hypot(a.x - b.x, a.y - b.y), cx: (a.x + b.x) / 2, cy: (a.y + b.y) / 2 };
      return;
    }
    if (this.pointers.size !== 1) return;

    this.downAt = { x: e.clientX, y: e.clientY };
    const isMouse = e.pointerType === "mouse";
    if (isMouse && (e.button === 1 || e.button === 2 || (e.button === 0 && e.shiftKey))) {
      this.mode = "pan";
      return;
    }
    if (isMouse && e.button !== 0) return;
    const hit = this.pick(e.clientX, e.clientY);
    if (hit?.face.edit) {
      this.startDrag(e, hit);
    } else {
      this.mode = "orbit";
    }
  }

  private onMove(e: PointerEvent): void {
    const p = this.pointers.get(e.pointerId);
    if (!p) {
      // hover: mouse, or a pen hovering over an iPad (M-series)
      if (e.pointerType === "pen") this.describePointer(e);
      this.queueHover(e);
      return;
    }
    const dx = e.clientX - p.x;
    const dy = e.clientY - p.y;
    p.x = e.clientX;
    p.y = e.clientY;
    if (e.pointerType === "pen") this.describePointer(e);
    const h = this.renderer.domElement.clientHeight;
    switch (this.mode) {
      case "orbit":
        // Horizontal is inverted: dragging right turns the model right.
        this.rig.orbit(-dx, dy, h);
        break;
      case "pan":
        this.rig.pan(dx, dy, h);
        break;
      case "pushpull":
        if (this.drag?.pointerId === e.pointerId) this.updateDrag(e);
        break;
      case "pinch": {
        if (this.pointers.size < 2 || !this.pinch) break;
        const [a, b] = [...this.pointers.values()];
        const dist = Math.hypot(a.x - b.x, a.y - b.y);
        const cx = (a.x + b.x) / 2;
        const cy = (a.y + b.y) / 2;
        this.rig.pan(cx - this.pinch.cx, cy - this.pinch.cy, h);
        if (dist > 0 && this.pinch.dist > 0) this.rig.zoom(this.pinch.dist / dist, this.ndc(cx, cy));
        this.pinch = { dist, cx, cy };
        break;
      }
      default:
        return;
    }
    this.requestRender();
  }

  private onUp(e: PointerEvent, cancelled: boolean): void {
    if (!this.pointers.delete(e.pointerId)) return;
    if (this.drag?.pointerId === e.pointerId) {
      if (cancelled) this.cancelDrag();
      else this.finishDrag(e);
    } else if (this.mode === "orbit" && this.downAt && !cancelled) {
      // A click (not a drag) selects the face under the pointer.
      if (Math.hypot(e.clientX - this.downAt.x, e.clientY - this.downAt.y) < 4) {
        const hit = this.pick(e.clientX, e.clientY);
        this.selected = hit?.face ?? null;
        this.setOverlay(this.selectMesh, this.selected);
        this.cb.selectionChanged(this.selected);
        this.requestRender();
      }
    }
    // After a pinch, wait for all fingers to lift before starting a new gesture.
    if (this.pointers.size === 0) {
      this.mode = "none";
      this.pinch = null;
      this.downAt = null;
    } else if (this.mode === "pinch") {
      this.mode = "none";
    }
  }

  private onWheel(e: WheelEvent): void {
    e.preventDefault();
    const scale = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? 400 : 1;
    const dx = e.deltaX * scale;
    const dy = e.deltaY * scale;
    const ndc = this.ndc(e.clientX, e.clientY);
    // Classic mouse wheels report legacy wheelDelta in multiples of 120;
    // trackpads report pixel deltas (wheelDeltaY == -3 * deltaY in WebKit).
    const legacy = (e as unknown as { wheelDeltaY?: number }).wheelDeltaY ?? 0;
    const isMouseWheel = dx === 0 && legacy !== 0 && legacy % 120 === 0;
    if (e.ctrlKey) {
      this.rig.zoom(Math.exp(dy * 0.01), ndc); // trackpad pinch (Chromium/WebKitGTK)
    } else if (isMouseWheel) {
      this.rig.zoom(Math.exp(dy * 0.0015), ndc);
    } else if (e.shiftKey) {
      this.rig.pan(-dx, -dy, this.renderer.domElement.clientHeight);
    } else {
      this.rig.orbit(-dx, -dy, this.renderer.domElement.clientHeight);
    }
    this.requestRender();
  }

  private queueHover(e: PointerEvent): void {
    // Raycasting is O(triangles) without a BVH; do it at most once per frame.
    const first = this.hoverQueued === null;
    this.hoverQueued = e;
    if (first) {
      requestAnimationFrame(() => {
        const ev = this.hoverQueued!;
        this.hoverQueued = null;
        if (this.mode !== "none") return;
        this.setHover(this.pick(ev.clientX, ev.clientY)?.face ?? null);
      });
    }
  }

  private setHover(face: FaceInfo | null): void {
    if (face?.id === this.hovered?.id && face?.name === this.hovered?.name) return;
    this.hovered = face;
    this.setOverlay(this.hoverMesh, face && face.id !== this.selected?.id ? face : null);
    this.renderer.domElement.style.cursor = face?.edit ? "grab" : "default";
    this.cb.hoverChanged(face);
    this.requestRender();
  }

  // -------------------------------------------------------------------------
  // Push/pull: drag a face along its normal; the release rewrites the text.

  private startDrag(e: PointerEvent, hit: Pick): void {
    this.mode = "pushpull";
    this.selected = hit.face;
    this.setOverlay(this.selectMesh, hit.face);
    this.cb.selectionChanged(hit.face);
    this.setOverlay(this.hoverMesh, null);
    this.drag = {
      pointerId: e.pointerId,
      face: hit.face,
      anchor: hit.point,
      normal: new Vector3(...hit.face.normal).normalize(),
      value: hit.face.edit!.value_mm,
      startX: e.clientX,
      startY: e.clientY,
    };
    this.renderer.domElement.style.cursor = "grabbing";
    this.updateDrag(e);
  }

  /** Travel along the face normal (mm) closest to the pointer ray. */
  private travelAt(e: PointerEvent, d: Drag): number {
    this.raycaster.setFromCamera(this.ndc(e.clientX, e.clientY), this.rig.camera);
    const { origin: o, direction: dir } = this.raycaster.ray;
    const w = o.clone().sub(d.anchor);
    const b = dir.dot(d.normal);
    const denom = 1 - b * b;
    if (denom < 1e-4) {
      // Looking straight down the normal: fall back to vertical screen motion.
      const h = this.renderer.domElement.clientHeight;
      const mmPerPx = (2 * this.rig.distance * Math.tan((this.rig.camera.fov * Math.PI) / 360)) / h;
      return (d.startY - e.clientY) * mmPerPx;
    }
    return (w.dot(d.normal) - b * w.dot(dir)) / denom;
  }

  private updateDrag(e: PointerEvent): void {
    const d = this.drag!;
    const edit = d.face.edit!;
    const travel = this.travelAt(e, d);
    d.value = pushPullValue(edit, travel, e.altKey ? 0 : GRID_MM);
    const shown = travelFor(edit, d.value);
    this.selectMesh.position.copy(d.normal).multiplyScalar(shown);
    const delta = d.value - edit.value_mm;
    this.showHud(
      e.clientX,
      e.clientY,
      `${d.face.name}  ${formatLiteral(d.value, 1)} mm  (${delta >= 0 ? "+" : ""}${formatLiteral(delta, 1)})`,
    );
    this.requestRender();
  }

  private finishDrag(_e: PointerEvent): void {
    const d = this.drag!;
    this.drag = null;
    this.mode = "none";
    this.renderer.domElement.style.cursor = "default";
    this.hideHud();
    const changed = Math.abs(d.value - d.face.edit!.value_mm) > 1e-9;
    // Keep the preview offset until the re-rendered mesh replaces it, so the
    // face does not snap back for a frame.
    if (!changed || !this.cb.commitFaceEdit(d.face, d.value)) {
      this.selectMesh.position.set(0, 0, 0);
    }
    this.requestRender();
  }

  private cancelDrag(): void {
    this.drag = null;
    this.mode = this.pointers.size ? this.mode : "none";
    this.selectMesh.position.set(0, 0, 0);
    this.hideHud();
    this.requestRender();
  }

  private showHud(x: number, y: number, text: string): void {
    const r = this.container.getBoundingClientRect();
    this.hud.textContent = text;
    this.hud.style.display = "block";
    this.hud.style.left = `${x - r.left + 16}px`;
    this.hud.style.top = `${y - r.top + 16}px`;
  }

  private hideHud(): void {
    this.hud.style.display = "none";
  }

  // -------------------------------------------------------------------------
  // Rendering (on demand; continuous only while `frameHook` is set)

  requestRender(): void {
    this.dirty = true;
    if (this.rafPending) return;
    this.rafPending = true;
    requestAnimationFrame((t) => this.frame(t));
  }

  private frame(t: number): void {
    this.rafPending = false;
    if (this.frameHook) this.frameHook(t);
    if (!this.dirty && !this.frameHook) return;
    this.dirty = false;
    this.renderer.render(this.scene, this.rig.camera);
    if (this.lastFrame && t - this.lastFrame < 250) {
      this.frameTimes.push(t - this.lastFrame);
      if (this.frameTimes.length >= 30) {
        const avg = this.frameTimes.reduce((a, b) => a + b, 0) / this.frameTimes.length;
        this.onFps?.(1000 / avg);
        this.frameTimes.length = 0;
      }
    }
    this.lastFrame = t;
    if (this.frameHook) this.requestRender();
  }

  /** Render every frame for `ms`, calling `perFrame` first; resolves with frame intervals. */
  runContinuous(ms: number, perFrame: (t: number) => void): Promise<number[]> {
    return new Promise((resolve) => {
      const intervals: number[] = [];
      let start = 0;
      let last = 0;
      this.frameHook = (t) => {
        if (!start) start = t;
        if (last) intervals.push(t - last);
        last = t;
        perFrame(t);
        if (intervals.length > 0 && t - start >= ms) {
          this.frameHook = null;
          resolve(intervals);
        }
      };
      this.requestRender();
    });
  }

  private resize(): void {
    const w = this.container.clientWidth;
    const h = this.container.clientHeight;
    if (!w || !h) return;
    this.renderer.setSize(w, h, false);
    this.rig.setAspect(w / h);
    this.requestRender();
  }
}

/** 220 × 220 mm print bed with a 10 mm grid on the XY plane, plus axes. */
function makeBed(): Group {
  const g = new Group();
  const plate = new Mesh(new PlaneGeometry(220, 220), new MeshBasicMaterial({ color: COLORS.bed }));
  plate.position.z = -0.05;
  g.add(plate);
  const grid = new GridHelper(220, 22, 0x3a4150, 0x2c313b);
  grid.rotation.x = Math.PI / 2; // GridHelper is XZ; make it XY (Z up)
  g.add(grid);
  const axes = new BufferGeometry();
  axes.setAttribute("position", new Float32BufferAttribute([0, 0, 0.01, 30, 0, 0.01, 0, 0, 0.01, 0, 30, 0.01], 3));
  axes.setAttribute("color", new Float32BufferAttribute([1, 0.3, 0.3, 1, 0.3, 0.3, 0.3, 1, 0.3, 0.3, 1, 0.3], 3));
  g.add(new LineSegments(axes, new LineBasicMaterial({ vertexColors: true })));
  return g;
}
