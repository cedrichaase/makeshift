// three.js viewport: WebGPURenderer (falls back to its WebGL2 backend), Z-up
// print bed, face/edge/body selection and push/pull (design doc
// docs/design/interaction.md §3, §4, §8).
//
// All input goes through Pointer Events so mouse, trackpad, touch and Apple
// Pencil share one code path:
//   mouse:    click selects (Shift/Cmd-click toggles, double-click selects the
//             body), left-drag empty space = orbit, left-drag an editable face
//             = push/pull, right/middle-drag or shift+left-drag = pan, wheel =
//             zoom
//   trackpad: two-finger scroll = zoom, shift+scroll = pan, pinch = zoom
//             (ctrl+wheel in Chromium/WebKitGTK, GestureEvent in WKWebView);
//             scrolling never orbits, drag to orbit
//   touch:    tap toggles selection, double-tap selects the body, one finger
//             = orbit (fingers never drag faces), two fingers = pinch + pan
//   pen:      tap toggles, drag an editable face = push/pull, otherwise
//             orbit; hover (iPad M-series) highlights
// Edges win over faces within a screen-space band that is wider for fingers.

import {
  BufferAttribute,
  BufferGeometry,
  Color,
  DirectionalLight,
  DoubleSide,
  EdgesGeometry,
  Matrix4,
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
  Plane,
  type Material,
  BufferGeometry as Geo,
  Float32BufferAttribute,
  AdditiveBlending,
  MeshBasicNodeMaterial,
  QuadMesh,
  type Camera,
  type Object3D,
} from "three/webgpu";
import { color, float } from "three/tsl";
import { outline } from "three/addons/tsl/display/OutlineNode.js";
import { CameraRig, type Pose } from "./camera-rig";
import type { FaceEdit, FaceInfo, MeshData } from "./mesh";
import { PUSH_EDIT, dragEdit, groupTravel, groupValue, planGroup, type GroupPlan } from "./face-push";
import { formatLiteral, pushPullValue, travelFor } from "./numbers";
import { WheelClassifier, notchZoomFactor, pinchZoomFactor, scrollZoomFactor } from "./wheel";
import { PreviewLoop, type PreviewResult } from "./preview-loop";
import { facePrism } from "./prism";
import { EDGE_BAND, clickSelect, remapSelection, sameItem, segmentsNear, type Item } from "./selection";
import { onlyBody, onlyVisible } from "./visibility";

export interface ViewportCallbacks {
  /** Push/pull released: write `valueMm` into the face's source literal. */
  commitFaceEdit(face: FaceInfo, valueMm: number): boolean;
  hoverChanged(item: Item | null): void;
  /**
   * The selection changed: by a click or tap (`at` is where), or carried over
   * to a new render (`at` null).
   */
  selectionChanged(items: Item[], at: { x: number; y: number } | null): void;
  pointerInfo(text: string): void;
  /**
   * Push/pull preview: the source with the face's literal at `valueMm`, or
   * null if there is nothing to render (no backend, stale literal).
   */
  faceEditSource?(face: FaceInfo, valueMm: number): string | null;
  /** Render a candidate source; `data` is its mesh when it evaluates. */
  renderCandidate?(source: string): Promise<PreviewResult & { data?: MeshData }>;
  /** Several selected faces released: write all their values in one text edit. */
  commitFaceGroup?(members: GroupMember[]): boolean;
  /** Group push/pull preview: the source with every face's value, or null. */
  faceGroupSource?(members: GroupMember[]): string | null;
}

/** A face of a group drag and its new value (mm). */
export interface GroupMember {
  face: FaceInfo;
  valueMm: number;
}

interface Pick {
  item: Item;
  /** The face under the pointer, also when an edge won. */
  face: FaceInfo | null;
  point: Vector3;
}

/** Where to put an edge's fillet/chamfer handle (design doc §4.2). */
export interface EdgeFrame {
  /** Middle of the edge, by length. */
  mid: Vector3;
  /** Unit vector into the material, halfway between the two faces. */
  inward: Vector3;
  /** Angle between the two faces' outward normals at `mid` (π/2 for a box edge). */
  dihedral: number;
}

interface Drag {
  pointerId: number;
  face: FaceInfo;
  /** What the drag edits: the face's literal, or a new `push` (sign-corrected for a hole's wall). */
  edit: FaceEdit;
  anchor: Vector3;
  normal: Vector3;
  value: number;
  startX: number;
  startY: number;
  /** The selection before the press: restored if it turns out to be a click. */
  before: Item[];
  /** Candidate renders while dragging; null without a backend. */
  loop: PreviewLoop<number> | null;
  /** Candidate meshes by value (few: a drag visits a handful of grid steps). */
  candidates: Map<number, MeshData>;
  /** The value of the newest candidate that arrived. */
  newest: number | null;
  /** What the ghost shows now, so moves that change nothing don't rebuild it. */
  ghostKey: string;
  /**
   * Several selected faces dragged together (design doc §4.1): `value` is
   * then the travel (mm) and `edit` measures it (`travelFor` = value).
   */
  group: GroupDrag | null;
}

interface GroupDrag {
  plan: GroupPlan;
  /** Every face that moves: the planned ones and those sharing their number. */
  faces: FaceInfo[];
  /** The travel the selection highlight was last moved to. */
  shownTravel: number;
}

type Mode = "none" | "orbit" | "pan" | "pushpull" | "pinch" | "tool";

/**
 * A tool (e.g. a sketch shape) that owns a one-pointer gesture when `down`
 * returns true. `"orbit"` hands the gesture to the orbit instead: once it
 * moves past the click threshold, `orbitStarted` is called and the camera
 * turns; a click does nothing.
 */
export interface PointerTool {
  down(e: PointerEvent): boolean | "orbit";
  move(e: PointerEvent): void;
  up(e: PointerEvent, cancelled: boolean): void;
  orbitStarted?(): void;
  /** The CSS cursor while the tool is armed; null leaves the viewport's own. */
  cursor?(): string | null;
}

const COLORS = {
  background: 0x1b1e24,
  ghost: 0x7fb8ff,
  part: 0xb9c1cc,
  edges: 0x2a2f38,
  hover: 0x7fb8ff,
  selected: 0xff9f3c,
  error: 0xff4d4d,
  modelEdges: 0x15181d,
  bed: 0x23272f,
};

/** Snap for push/pull. 0 = no grid (0.01 mm rounding). Alt/Option disables it. */
const GRID_MM = 0.5;
/** Edge overlay is skipped above this, to keep big meshes cheap to load. */
const EDGE_TRI_LIMIT = 300_000;
/** Candidate meshes kept per push/pull drag. */
const CANDIDATE_CACHE = 8;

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
  /** What is shown and picked: the last real render without its hidden bodies. */
  private data: MeshData | null = null;
  /** The last real render, all bodies. */
  private full: MeshData | null = null;
  /** Bodies not drawn and not pickable (design doc §4.5). */
  private hidden = new Set<string>();
  /** A hidden body drawn as a ghost because the editor's caret is in it. */
  private ghostBody: string | null = null;
  private readonly bodyGhost = new Group();
  private readonly hoverMesh: Mesh;
  private readonly selectMesh: Mesh;
  private readonly hoverEdges: Mesh;
  private readonly selectEdges: Mesh;
  private hovered: Item | null = null;
  /** The selection highlight is offset by a group drag (rebuilt when it ends). */
  private overlayMoved = false;
  /** Faces and edges a reference under the editor's caret resolves to (design doc §3.5). */
  private refFaces: number[] = [];
  private refEdges: number[] = [];
  /** What a context-bar chip would select, while the pointer is over it. */
  private chipFaces: number[] = [];
  private chipEdges: number[] = [];
  /** Where the current error is, in the last good model (spec §13). */
  private readonly errorMesh: Mesh;
  private readonly errorEdges: Mesh;
  private errFaces: number[] = [];
  private errEdges: number[] = [];
  private selection: Item[] = [];
  /** Segment indices per edge id. */
  private edgeSegs: number[][] = [];
  /** Camera distance the edge highlight tubes were built for. */
  private tubeDistance = 0;
  private lastClick: { t: number; x: number; y: number } | null = null;
  private downShift = false;
  /** Showing a candidate mesh during a fillet drag: no overlays, no picking. */
  private previewing = false;
  /**
   * Push/pull preview: the volume a drag adds or removes, as a translucent
   * ghost. Pulling out shows the candidate as a ghost over the current part;
   * pushing in shows the candidate solid with the current part as a ghost,
   * so the part that goes away turns see-through.
   */
  private readonly ghost = new Group();
  /** What the ghost shows now (read by the self-test). */
  ghostShown: "" | "prism" | "candidate" = "";
  private readonly ghostMat = new MeshStandardMaterial({
    color: COLORS.ghost,
    roughness: 0.6,
    transparent: true,
    opacity: 0.28,
    side: DoubleSide,
    depthWrite: false,
    // Surfaces the ghost shares with the solid lose the depth test, so only
    // the added or removed volume shows.
    polygonOffset: true,
    polygonOffsetFactor: 1,
    polygonOffsetUnits: 4,
  });
  /** The quick stand-in for a push inside the solid: drawn through it. */
  private readonly ghostXrayMat = new MeshBasicMaterial({
    color: COLORS.ghost,
    transparent: true,
    opacity: 0.22,
    side: DoubleSide,
    depthWrite: false,
    depthTest: false,
  });
  private readonly ghostLineMat = new LineBasicMaterial({ color: COLORS.ghost, transparent: true, opacity: 0.7 });
  private readonly raycaster = new Raycaster();
  /** What glows: the selection overlays (design doc §3.1). */
  private readonly glowObjects: Object3D[] = [];
  /** One glow quad per camera: the outline pass bakes in the projection. */
  private readonly glow = new Map<Camera, QuadMesh>();

  /** Extra content from outside (the reference layer): ghosts, heatmap, section outlines. */
  private readonly layers = new Group();
  /** Section view: the plane clipping the part, and whatever layers register to be clipped with it. */
  private clip: Plane | null = null;
  private readonly clippables = new Set<Material>();

  private readonly pointers = new Map<number, { x: number; y: number; type: string }>();
  private mode: Mode = "none";
  private drag: Drag | null = null;
  private pinch: { dist: number; cx: number; cy: number } | null = null;
  private wheel = new WheelClassifier();
  private downAt: { x: number; y: number } | null = null;
  /** Where the push/pull HUD goes: the pointer's last position. */
  private hudAt = { x: 0, y: 0 };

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
    this.rig.head.add(key);
    this.scene.add(this.rig.head);

    this.scene.add(makeBed());
    this.scene.add(this.partGroup);
    this.scene.add(this.ghost);
    this.scene.add(this.bodyGhost);
    this.scene.add(this.overlays);
    this.scene.add(this.layers);

    const overlay = (color: number, opacity: number) =>
      new Mesh(
        new BufferGeometry(),
        new MeshBasicMaterial({ color, transparent: true, opacity, side: DoubleSide, depthWrite: false }),
      );
    this.hoverMesh = overlay(COLORS.hover, 0.35);
    this.selectMesh = overlay(COLORS.selected, 0.6);
    this.hoverMesh.renderOrder = 1;
    this.selectMesh.renderOrder = 2;
    this.hoverEdges = overlay(COLORS.hover, 0.95);
    this.selectEdges = overlay(COLORS.selected, 1);
    this.hoverEdges.renderOrder = 3;
    this.selectEdges.renderOrder = 4;
    this.partGroup.add(this.hoverMesh, this.selectMesh, this.hoverEdges, this.selectEdges);
    this.glowObjects.push(this.selectMesh, this.selectEdges);
    this.errorMesh = overlay(COLORS.error, 0.55);
    this.errorEdges = overlay(COLORS.error, 1);
    this.errorMesh.renderOrder = 5;
    this.errorEdges.renderOrder = 6;
    this.partGroup.add(this.errorMesh, this.errorEdges);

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

  /** `hidden`: the bodies to hide from now on (else the current ones), applied before fitting. */
  setMesh(data: MeshData, opts: { fit: boolean; preview?: boolean; hidden?: Set<string> }): void {
    this.clearGhost();
    if (opts.hidden && !opts.preview) this.hidden = new Set(opts.hidden);
    if (this.part) {
      this.part.geometry.dispose();
      this.partGroup.remove(this.part);
    }
    if (this.edges) {
      this.edges.geometry.dispose();
      this.partGroup.remove(this.edges);
      this.edges = null;
    }
    const full = data;
    data = onlyVisible(data, this.hidden);
    this.part = new Mesh(meshGeometry(data), this.partMaterial);
    this.partGroup.add(this.part);
    this.edges = edgeLines(data, this.part.geometry, this.edgeMaterial(data));
    if (this.edges) this.partGroup.add(this.edges);

    if (opts.preview) {
      // A candidate during a drag: geometry only. Picking and selection keep
      // referring to the last real render until it is replaced.
      this.previewing = true;
      for (const m of [this.selectMesh, this.hoverMesh, this.selectEdges, this.hoverEdges, this.errorMesh, this.errorEdges]) m.visible = false;
      this.requestRender();
      return;
    }
    this.previewing = false;
    this.refFaces = [];
    this.refEdges = [];
    this.chipFaces = [];
    this.chipEdges = [];
    this.errFaces = [];
    this.errEdges = [];
    const before = this.data?.meta ?? null;
    this.data = data;
    this.full = full;
    this.rebuildBodyGhost();
    this.edgeSegs = [];
    for (let s = 0; s < data.edgeIds.length; s++) (this.edgeSegs[data.edgeIds[s]] ??= []).push(s);

    // Keep the selection where the same faces and edges still exist (by name,
    // not id: ids change between renders), and drop the push/pull preview
    // offset now that the real geometry has arrived.
    const prev = this.selection;
    this.selection = (before ? remapSelection(prev, before, data.meta) : []).filter((it) => !this.isHidden(it));
    if (prev.length) this.cb.selectionChanged(this.selection, null);
    this.hovered = null;
    this.refreshOverlays();
    this.selectMesh.position.set(0, 0, 0);
    this.hideHud();
    if (opts.fit) this.fit();
    this.requestRender();
  }

  private readonly partMaterial = new MeshStandardMaterial({
    color: COLORS.part,
    roughness: 0.65,
    metalness: 0.0,
    side: DoubleSide,
  });
  private readonly brepEdgeMaterial = new LineBasicMaterial({ color: COLORS.modelEdges });
  private readonly meshEdgeMaterial = new LineBasicMaterial({ color: COLORS.edges });

  /** Real B-rep edges from the kernel, or crease edges found in the mesh. */
  private edgeMaterial(data: MeshData): LineBasicMaterial {
    return data.edgeIds.length ? this.brepEdgeMaterial : this.meshEdgeMaterial;
  }

  /**
   * Hide bodies (design doc §4.5), and draw `ghost` as a translucent,
   * unpickable ghost if it is one of them. A selection on a body that
   * becomes hidden is dropped.
   */
  setVisibility(hidden: Set<string>, ghost: string | null): void {
    const changed = hidden.size !== this.hidden.size || [...hidden].some((b) => !this.hidden.has(b));
    this.hidden = new Set(hidden);
    const g = ghost !== null && hidden.has(ghost) ? ghost : null;
    const ghostChanged = g !== this.ghostBody;
    this.ghostBody = g;
    // While a candidate is previewed, the restore that follows applies it.
    if (changed && this.full && !this.previewing) this.setMesh(this.full, { fit: false });
    else if (ghostChanged) this.rebuildBodyGhost();
  }

  private isHidden(it: Item): boolean {
    const meta = this.data?.meta;
    if (!meta) return false;
    const body = it.kind === "body" ? it.name : it.kind === "face" ? meta.faces[it.id]?.body : meta.edges?.[it.id]?.body;
    return body !== undefined && this.hidden.has(body);
  }

  private rebuildBodyGhost(): void {
    for (const o of this.bodyGhost.children) (o as Mesh | LineSegments).geometry.dispose();
    this.bodyGhost.clear();
    if (this.ghostBody && this.full) {
      const data = onlyBody(this.full, this.ghostBody);
      const mesh = new Mesh(meshGeometry(data), this.ghostMat);
      const lines = edgeLines(data, mesh.geometry, this.ghostLineMat);
      this.bodyGhost.add(mesh, ...(lines ? [lines] : []));
    }
    this.requestRender();
  }

  /** The hidden body drawn as a ghost now, if any (read by the self-test). */
  get ghostedBody(): string | null {
    return this.bodyGhost.children.length ? this.ghostBody : null;
  }

  /** A candidate mesh is shown instead of the last render (read by the self-test). */
  get isPreviewing(): boolean {
    return this.previewing;
  }

  /** Highlight what a reference in the code resolves to (empty lists clear it). */
  showReference(faces: number[], edges: number[]): void {
    if (faces.join() === this.refFaces.join() && edges.join() === this.refEdges.join()) return;
    this.refFaces = faces;
    this.refEdges = edges;
    this.refreshOverlays();
    this.requestRender();
  }

  /**
   * Preview what a selection chip (Loop, Whole feature, …) would select, in
   * the hover colour, apart from the caret's reference (empty lists clear it).
   */
  showChipPreview(faces: number[], edges: number[]): void {
    if (faces.join() === this.chipFaces.join() && edges.join() === this.chipEdges.join()) return;
    this.chipFaces = faces;
    this.chipEdges = edges;
    this.refreshOverlays();
    this.requestRender();
  }

  /**
   * Show where an error is (spec §13): faces and edges of the last good
   * model, in red (empty lists clear it).
   */
  showError(faces: number[], edges: number[]): void {
    if (faces.join() === this.errFaces.join() && edges.join() === this.errEdges.join()) return;
    this.errFaces = faces;
    this.errEdges = edges;
    this.refreshOverlays();
    this.requestRender();
  }

  /** Replace the selection (e.g. with an expansion's edges) without a click. */
  setSelection(items: Item[]): void {
    this.selection = items;
    this.refreshOverlays();
    this.cb.selectionChanged(items, null);
    this.requestRender();
  }

  get selected(): Item[] {
    return this.selection;
  }

  /** The mesh the selection and picking refer to (not a drag preview). */
  get mesh(): MeshData | null {
    return this.data;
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

  /** Sketch mode: the selected face is mostly outline, so shapes drawn on it stay readable. */
  setQuietSelection(quiet: boolean): void {
    (this.selectMesh.material as MeshBasicMaterial).opacity = quiet ? 0.15 : 0.6;
    this.requestRender();
  }

  setDimmed(dimmed: boolean): void {
    this.container.classList.toggle("dimmed", dimmed);
  }

  fit(): void {
    const shown = this.part?.geometry.boundingBox;
    // Everything hidden: frame the middle of the bed.
    const box = shown && !shown.isEmpty() ? shown.clone() : new Box3(new Vector3(-50, -50, 0), new Vector3(50, 50, 50));
    this.rig.fit(box);
    this.requestRender();
  }

  /** Animate the camera to `to` and/or the given projection (design doc §5.1). */
  animateCamera(to: Partial<Pose> & { ortho?: boolean }): void {
    this.rig.animateTo(to);
    this.requestRender();
  }

  /** Viewport width / height. */
  get aspect(): number {
    const { clientWidth: w, clientHeight: h } = this.renderer.domElement;
    return w && h ? w / h : 1;
  }

  private refreshOverlays(): void {
    this.overlayMoved = false;
    this.tubeDistance = 0; // set again if any edge highlight is built
    const faces = new Set<number>();
    const edges: number[] = [];
    for (const it of this.selection) {
      if (it.kind === "face") faces.add(it.id);
      else if (it.kind === "edge") edges.push(it.id);
      else for (const f of this.data?.meta.faces ?? []) if (f.body === it.name) faces.add(f.id);
    }
    this.setOverlay(this.selectMesh, faces);
    this.setEdgeOverlay(this.selectEdges, edges);
    const h = this.hovered && !this.selection.some((s) => sameItem(s, this.hovered!)) ? this.hovered : null;
    this.setOverlay(this.hoverMesh, new Set([...(h?.kind === "face" ? [h.id] : []), ...this.refFaces, ...this.chipFaces]));
    this.setEdgeOverlay(this.hoverEdges, [...(h?.kind === "edge" ? [h.id] : []), ...this.refEdges, ...this.chipEdges]);
    this.setOverlay(this.errorMesh, new Set(this.errFaces));
    this.setEdgeOverlay(this.errorEdges, this.errEdges);
  }

  /**
   * A group drag's preview: the selection highlight with each moving face
   * offset `travel` mm along its own (vertex) normals; a face that is not
   * draggable stays put.
   */
  private moveGroupHighlight(g: GroupDrag, travel: number): void {
    if (travel === g.shownTravel && (this.overlayMoved || travel === 0)) return;
    g.shownTravel = travel;
    const faces = new Set(this.selection.flatMap((it) => (it.kind === "face" ? [it.id] : [])));
    this.setOverlay(this.selectMesh, faces, { faces: new Set(g.faces.map((f) => f.id)), by: travel });
    this.overlayMoved = true;
  }

  /**
   * Highlight geometry: a copy of the faces' triangles, nudged along their
   * normals; the `moved` faces further by `moved.by` mm (a group drag).
   */
  private setOverlay(target: Mesh, faces: Set<number>, moved?: { faces: Set<number>; by: number }): void {
    target.geometry.dispose();
    const d = this.data;
    if (!faces.size || !d) {
      target.geometry = new Geo();
      target.visible = false;
      return;
    }
    const out: number[] = [];
    for (let t = 0; t < d.faceIds.length; t++) {
      if (!faces.has(d.faceIds[t])) continue;
      const eps = 0.02 + (moved?.faces.has(d.faceIds[t]) ? moved.by : 0);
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
    renewMaterial(target);
  }

  /**
   * Thick edge highlight: a thin square prism around every segment (WebGPU
   * lines are always 1 px). The radius follows the zoom (see `frame`).
   */
  private setEdgeOverlay(target: Mesh, edges: number[]): void {
    target.geometry.dispose();
    const d = this.data;
    const segs = edges.flatMap((e) => this.edgeSegs[e] ?? []);
    if (!segs.length || !d) {
      target.geometry = new Geo();
      target.visible = false;
      return;
    }
    const r = this.tubeRadius();
    this.tubeDistance = this.rig.distance;
    // Lift each tube out of the solid along its faces' outward bisector, so it
    // doesn't z-fight with them (which made the selection glow flicker in beads).
    const lift = new Map<number, Vector3>();
    for (const e of edges) {
      const row = d.meta.edges?.[e];
      const n = new Vector3();
      for (const f of new Set(row?.faces ?? [])) n.add(new Vector3(...(d.meta.faces[f]?.normal ?? [0, 0, 0])));
      lift.set(e, n.lengthSq() > 1e-8 ? n.normalize().multiplyScalar(r) : n);
    }
    const pos: number[] = [];
    const a = new Vector3();
    const b = new Vector3();
    for (const s of segs) {
      const o = s * 6;
      const up = lift.get(d.edgeIds[s])!;
      a.set(d.edgePoints[o], d.edgePoints[o + 1], d.edgePoints[o + 2]).add(up);
      b.set(d.edgePoints[o + 3], d.edgePoints[o + 4], d.edgePoints[o + 5]).add(up);
      const dir = b.clone().sub(a);
      if (dir.lengthSq() === 0) continue;
      dir.normalize();
      const helper = Math.abs(dir.z) < 0.9 ? new Vector3(0, 0, 1) : new Vector3(1, 0, 0);
      const u = helper.cross(dir).normalize().multiplyScalar(r);
      const v = dir.clone().cross(u).normalize().multiplyScalar(r);
      // four side quads; extend a little past the ends so polylines join
      const ea = a.clone().addScaledVector(dir, -r);
      const eb = b.clone().addScaledVector(dir, r);
      const ring = [u, v, u.clone().negate(), v.clone().negate()];
      for (let k = 0; k < 4; k++) {
        const p = ring[k];
        const q = ring[(k + 1) % 4];
        const quad = [ea.clone().add(p), eb.clone().add(p), eb.clone().add(q), ea.clone().add(q)];
        for (const i of [0, 1, 2, 0, 2, 3]) pos.push(quad[i].x, quad[i].y, quad[i].z);
      }
    }
    const g = new Geo();
    g.setAttribute("position", new Float32BufferAttribute(pos, 3));
    target.geometry = g;
    target.visible = true;
    renewMaterial(target);
  }

  /** Millimetres per CSS pixel at the orbit target's distance. */
  mmPerPx(): number {
    return this.rig.worldPerPx(this.renderer.domElement.clientHeight || 600);
  }

  private tubeRadius(): number {
    return 1.5 * this.mmPerPx(); // about 3 px wide
  }


  // -------------------------------------------------------------------------
  // Layers (reference ghost, heatmap, section outlines: view state only)

  /** Add an object drawn with the model and never picked by the viewport's own gestures. */
  addLayer(o: Object3D): void {
    this.layers.add(o);
    this.requestRender();
  }

  /** The camera, for a layer's own raycasts. */
  get camera(): Camera {
    return this.rig.camera;
  }

  /** The canvas, for a layer's own pointer listeners. */
  get canvas(): HTMLCanvasElement {
    return this.renderer.domElement;
  }

  /** The viewport position `clientX, clientY` as normalised device coordinates. */
  pointerNdc(clientX: number, clientY: number): Vector2 {
    return this.ndc(clientX, clientY);
  }

  /** The visible part's geometry (indexed positions), for a section outline; null before a render. */
  partGeometry(): BufferGeometry | null {
    return this.part?.geometry ?? null;
  }

  /** The camera pose, to fly from. */
  pose(): Pose {
    return this.rig.pose();
  }

  /**
   * Clip the part, its edges and the layers' registered materials by `plane`
   * (null: no clipping). As three.js: what lies on the negative side of the
   * plane (`normal . p + constant < 0`) is clipped away.
   */
  setClipPlane(plane: Plane | null, materials: Iterable<Material> = []): void {
    this.clip = plane;
    for (const m of materials) this.clippables.add(m);
    const own = [this.partMaterial, this.brepEdgeMaterial, this.meshEdgeMaterial, this.ghostMat, this.ghostLineMat];
    for (const m of [...own, ...this.clippables]) {
      m.clippingPlanes = plane ? [plane] : null;
      m.needsUpdate = true;
    }
    this.requestRender();
  }

  /** The section plane in force, if any. */
  get clipPlane(): Plane | null {
    return this.clip;
  }

  /** Draw again (a layer changed). */
  redraw(): void {
    this.requestRender();
  }

  // -------------------------------------------------------------------------
  // Picking

  private ndc(clientX: number, clientY: number): Vector2 {
    const r = this.renderer.domElement.getBoundingClientRect();
    return new Vector2(((clientX - r.left) / r.width) * 2 - 1, -((clientY - r.top) / r.height) * 2 + 1);
  }

  /** The face under the pointer (raycast). */
  private pickFace(clientX: number, clientY: number): { face: FaceInfo; point: Vector3; distance: number } | null {
    if (!this.part || !this.data || this.previewing) return null;
    this.raycaster.setFromCamera(this.ndc(clientX, clientY), this.rig.camera);
    const hit = this.raycaster.intersectObject(this.part, false)[0];
    if (!hit || hit.faceIndex == null) return null;
    const face = this.data.meta.faces[this.data.faceIds[hit.faceIndex]];
    return face ? { face, point: hit.point.clone(), distance: hit.distance } : null;
  }

  /**
   * What is under the pointer: an edge if one is within the band for this
   * input and not hidden behind the part, else the face (design doc §3.1).
   */
  pick(clientX: number, clientY: number, pointerType = "mouse"): Pick | null {
    const f = this.pickFace(clientX, clientY);
    const d = this.data;
    if (d && !this.previewing && d.edgeIds.length) {
      const band = EDGE_BAND[pointerType] ?? EDGE_BAND.mouse;
      const r = this.renderer.domElement.getBoundingClientRect();
      const m = new Matrix4().multiplyMatrices(this.rig.camera.projectionMatrix, this.rig.camera.matrixWorldInverse);
      const screen = new Float32Array(d.edgeIds.length * 4);
      const p = new Vector3();
      for (let s = 0; s < d.edgeIds.length; s++) {
        for (let k = 0; k < 2; k++) {
          const o = s * 6 + k * 3;
          p.set(d.edgePoints[o], d.edgePoints[o + 1], d.edgePoints[o + 2]).applyMatrix4(m);
          const behind = p.z > 1;
          screen[s * 4 + k * 2] = behind ? NaN : r.left + ((p.x + 1) / 2) * r.width;
          screen[s * 4 + k * 2 + 1] = behind ? NaN : r.top + ((1 - p.y) / 2) * r.height;
        }
      }
      // Depth along the pick ray: also right for the orthographic camera,
      // whose rays don't start at the camera position.
      this.raycaster.setFromCamera(this.ndc(clientX, clientY), this.rig.camera);
      const { origin, direction } = this.raycaster.ray;
      for (const near of segmentsNear(screen, clientX, clientY, band)) {
        const id = d.edgeIds[near.seg];
        const row = d.meta.edges?.[id];
        if (!row || row.seam) continue;
        const o = near.seg * 6;
        const a = new Vector3(d.edgePoints[o], d.edgePoints[o + 1], d.edgePoints[o + 2]);
        const b = new Vector3(d.edgePoints[o + 3], d.edgePoints[o + 4], d.edgePoints[o + 5]);
        const point = a.lerp(b, near.t);
        // Hidden behind the face under the pointer? Its own faces never hide it.
        const visible =
          !f ||
          row.faces.includes(f.face.id) ||
          point.clone().sub(origin).dot(direction) <= f.distance + 0.05 + 0.003 * this.rig.distance;
        if (visible) return { item: { kind: "edge", id }, face: f?.face ?? null, point };
      }
    }
    return f ? { item: { kind: "face", id: f.face.id }, face: f.face, point: f.point } : null;
  }

  /** Segment indices (into `mesh.edgePoints`) of an edge. */
  edgeSegments(edge: number): number[] {
    return this.edgeSegs[edge] ?? [];
  }

  /** Handle placement for an edge: its middle, and the inside bisector of its two faces there. */
  edgeFrame(edge: number): EdgeFrame | null {
    const d = this.data;
    const row = d?.meta.edges?.[edge];
    const segs = this.edgeSegs[edge];
    if (!d || !row || !segs?.length) return null;
    // middle by length
    const pts: Vector3[] = [];
    let total = 0;
    for (const s of segs) {
      const o = s * 6;
      const a = new Vector3(d.edgePoints[o], d.edgePoints[o + 1], d.edgePoints[o + 2]);
      const b = new Vector3(d.edgePoints[o + 3], d.edgePoints[o + 4], d.edgePoints[o + 5]);
      pts.push(a, b);
      total += a.distanceTo(b);
    }
    let mid = pts[0].clone();
    let acc = 0;
    for (let i = 0; i < pts.length; i += 2) {
      const l = pts[i].distanceTo(pts[i + 1]);
      if (acc + l >= total / 2) {
        mid = pts[i].clone().lerp(pts[i + 1], l > 0 ? (total / 2 - acc) / l : 0);
        break;
      }
      acc += l;
    }
    const na = this.normalNear(row.faces[0], mid);
    const nb = this.normalNear(row.faces[1], mid);
    const inward = na.clone().add(nb).negate();
    if (inward.lengthSq() < 1e-8) return null;
    return { mid, inward: inward.normalize(), dihedral: na.angleTo(nb) };
  }

  /** A face's normal at the vertex nearest `p` (vertex normals are smooth within a face). */
  private normalNear(face: number, p: Vector3): Vector3 {
    const d = this.data!;
    let best = Infinity;
    const n = new Vector3(...(d.meta.faces[face]?.normal ?? [0, 0, 1]));
    for (let t = 0; t < d.faceIds.length; t++) {
      if (d.faceIds[t] !== face) continue;
      for (let k = 0; k < 3; k++) {
        const v = d.indices[t * 3 + k] * 3;
        const dist = (d.positions[v] - p.x) ** 2 + (d.positions[v + 1] - p.y) ** 2 + (d.positions[v + 2] - p.z) ** 2;
        if (dist < best) {
          best = dist;
          n.set(d.normals[v], d.normals[v + 1], d.normals[v + 2]);
        }
      }
    }
    return n.normalize();
  }

  /**
   * Travel (mm) along `dir` from `anchor` closest to the pointer ray. When the
   * line points at the camera, vertical screen motion from `startY` instead.
   */
  travelAlong(clientX: number, clientY: number, anchor: Vector3, dir: Vector3, startY: number): number {
    this.raycaster.setFromCamera(this.ndc(clientX, clientY), this.rig.camera);
    const { origin: o, direction: rd } = this.raycaster.ray;
    const w = o.clone().sub(anchor);
    const b = rd.dot(dir);
    const denom = 1 - b * b;
    if (denom < 1e-4) {
      return (startY - clientY) * this.mmPerPx();
    }
    return (w.dot(dir) - b * w.dot(rd)) / denom;
  }

  /** Called on every redraw (e.g. to keep HTML handles on their 3D anchors). */
  readonly frameHooks: (() => void)[] = [];
  /** Gets first refusal on every one-pointer gesture (sketch tools). */
  tool: PointerTool | null = null;
  /** The body gizmo: asked before `tool`; only claims presses on its handles. */
  gizmo: PointerTool | null = null;
  /** Whichever of `gizmo` / `tool` owns the gesture in "tool" mode. */
  private active: PointerTool | null = null;

  /** The nearest of `objects` under the pointer (gizmo handles). */
  raycast(clientX: number, clientY: number, objects: Object3D[]): { object: Object3D; point: Vector3 } | null {
    this.raycaster.setFromCamera(this.ndc(clientX, clientY), this.rig.camera);
    const hit = this.raycaster.intersectObjects(objects, true)[0];
    return hit ? { object: hit.object, point: hit.point.clone() } : null;
  }

  /** The bounding box of a visible body's triangles, or null. */
  bodyBox(name: string): Box3 | null {
    const d = this.data;
    if (!d) return null;
    const box = new Box3();
    const p = new Vector3();
    for (let t = 0; t < d.faceIds.length; t++) {
      if (d.meta.faces[d.faceIds[t]]?.body !== name) continue;
      for (let k = 0; k < 3; k++) {
        const v = d.indices[t * 3 + k] * 3;
        box.expandByPoint(p.set(d.positions[v], d.positions[v + 1], d.positions[v + 2]));
      }
    }
    return box.isEmpty() ? null : box;
  }

  /** One body of the last real render, as a translucent ghost mesh (for previews). */
  bodyGhostMesh(name: string): Group | null {
    return this.full ? this.ghostMeshOf(onlyBody(this.full, name)) : null;
  }

  /** Some triangles (one feature's faces, say) as a translucent ghost mesh with their edges. */
  ghostMeshOf(data: MeshData): Group | null {
    if (!data.indices.length) return null;
    const g = new Group();
    const mesh = new Mesh(meshGeometry(data), this.ghostMat);
    const lines = edgeLines(data, mesh.geometry, this.ghostLineMat);
    g.add(mesh, ...(lines ? [lines] : []));
    return g;
  }
  /** The orbit came from the tool's `"orbit"` and hasn't passed the click threshold yet. */
  private toolOrbit = false;
  /** Gets first refusal on clicks and taps; true = handled (e.g. a sketch region was picked). */
  beforeClick: ((e: PointerEvent) => boolean) | null = null;
  /** Extra scene content owned by tools (sketch outlines, fills). */
  readonly overlays = new Group();
  /** Whether a pen has been seen: then fingers only navigate (design doc §8). */
  penSeen = false;

  /** Where the pointer ray meets the plane through `origin` with normal `n`. */
  rayPlane(clientX: number, clientY: number, origin: Vector3, n: Vector3): Vector3 | null {
    this.raycaster.setFromCamera(this.ndc(clientX, clientY), this.rig.camera);
    const { origin: o, direction: d } = this.raycaster.ray;
    const den = d.dot(n);
    if (Math.abs(den) < 1e-9) return null;
    const t = origin.clone().sub(o).dot(n) / den;
    return t > 0 ? o.clone().addScaledVector(d, t) : null;
  }

  /** The face under the pointer, ignoring edges. */
  faceAt(clientX: number, clientY: number): { face: FaceInfo; point: Vector3 } | null {
    const f = this.pickFace(clientX, clientY);
    return f ? { face: f.face, point: f.point } : null;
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
      else if (e.key === "Escape" && document.activeElement === document.body && this.selection.length) {
        this.selection = [];
        this.refreshOverlays();
        this.cb.selectionChanged([], null);
        this.requestRender();
      }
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
    if (e.pointerType === "pen") this.penSeen = true;

    if (this.pointers.size === 2 && e.pointerType === "touch") {
      if (this.drag) this.cancelDrag();
      if (this.mode === "tool") this.active?.up(e, true);
      const [a, b] = [...this.pointers.values()];
      this.mode = "pinch";
      this.pinch = { dist: Math.hypot(a.x - b.x, a.y - b.y), cx: (a.x + b.x) / 2, cy: (a.y + b.y) / 2 };
      return;
    }
    if (this.pointers.size !== 1) return;

    this.downAt = { x: e.clientX, y: e.clientY };
    const isMouse = e.pointerType === "mouse";
    this.downShift = isMouse && e.button === 0 && e.shiftKey;
    if (isMouse && (e.button === 1 || e.button === 2 || this.downShift)) {
      this.mode = "pan";
      return;
    }
    if (isMouse && e.button !== 0) return;
    // The body gizmo's handles (design doc §4.3) win over everything else.
    if (this.gizmo?.down(e) === true) {
      this.active = this.gizmo;
      this.mode = "tool";
      return;
    }
    const claim = this.tool?.down(e) ?? false;
    if (claim === "orbit") {
      this.mode = "orbit";
      this.toolOrbit = true;
      return;
    }
    if (claim) {
      this.active = this.tool;
      this.mode = "tool";
      return;
    }
    // Fingers never drag faces, only handles (design doc §4.1): a one-finger
    // drag that starts on a face orbits.
    const hit = e.pointerType === "touch" ? null : this.pick(e.clientX, e.clientY, e.pointerType);
    const group = hit?.item.kind === "face" && hit.face ? this.dragGroup(hit.face) : null;
    if (hit?.face && group) {
      this.startDrag(e, hit, hit.face, group);
    } else if (hit?.item.kind === "face" && hit.face && dragEdit(hit.face)) {
      this.startDrag(e, hit, hit.face);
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
        if (this.toolOrbit) {
          if (!this.downAt || Math.hypot(e.clientX - this.downAt.x, e.clientY - this.downAt.y) < 4) return;
          this.toolOrbit = false;
          this.tool?.orbitStarted?.();
        }
        // Horizontal is inverted: dragging right turns the model right.
        this.rig.orbit(-dx, dy, h);
        break;
      case "pan":
        this.rig.pan(dx, dy, h);
        break;
      case "pushpull":
        if (this.drag?.pointerId === e.pointerId) this.updateDrag(e);
        break;
      case "tool":
        this.active?.move(e);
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
    if (this.mode === "tool") {
      this.active?.up(e, cancelled);
    } else if (this.drag?.pointerId === e.pointerId) {
      if (cancelled) this.cancelDrag();
      else void this.finishDrag(e);
    } else if (this.toolOrbit) {
      // The tool turned this press down and never moved: nothing happens.
    } else if ((this.mode === "orbit" || (this.mode === "pan" && this.downShift)) && this.downAt && !cancelled) {
      // A click or tap (not a drag) selects (design doc §3).
      if (Math.hypot(e.clientX - this.downAt.x, e.clientY - this.downAt.y) < 4) this.click(e);
    }
    // After a pinch, wait for all fingers to lift before starting a new gesture.
    this.toolOrbit = false;
    if (this.pointers.size === 0) {
      this.mode = "none";
      this.pinch = null;
      this.downAt = null;
    } else if (this.mode === "pinch") {
      this.mode = "none";
    }
  }

  private click(e: PointerEvent): void {
    if (this.beforeClick?.(e)) return;
    const hit = this.pick(e.clientX, e.clientY, e.pointerType);
    const now = performance.now();
    const last = this.lastClick;
    const double = !!last && now - last.t < 350 && Math.hypot(e.clientX - last.x, e.clientY - last.y) < 8;
    this.lastClick = double ? null : { t: now, x: e.clientX, y: e.clientY };
    // Taps add and remove on touch and pen; clicks replace unless Shift/Cmd/Ctrl.
    const toggle = e.pointerType !== "mouse" || e.shiftKey || e.metaKey || e.ctrlKey;
    if (double && hit?.face) {
      // Double-click/tap anywhere on a body selects it (design doc §3.1).
      // Undo the first click's toggle.
      this.selection = [{ kind: "body", name: hit.face.body }];
    } else {
      this.selection = clickSelect(this.selection, hit?.item ?? null, toggle);
    }
    this.refreshOverlays();
    this.cb.selectionChanged(this.selection, { x: e.clientX, y: e.clientY });
    this.requestRender();
  }

  private onWheel(e: WheelEvent): void {
    e.preventDefault();
    const scale = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? 400 : 1;
    const dx = e.deltaX * scale;
    const dy = e.deltaY * scale;
    const ndc = this.ndc(e.clientX, e.clientY);
    const kind = this.wheel.classify({
      deltaX: e.deltaX,
      deltaY: e.deltaY,
      deltaMode: e.deltaMode,
      wheelDeltaY: (e as unknown as { wheelDeltaY?: number }).wheelDeltaY ?? 0,
      timeStamp: e.timeStamp,
    });
    if (e.ctrlKey) {
      this.rig.zoom(pinchZoomFactor(dy), ndc); // trackpad pinch (Chromium/WebKitGTK)
    } else if (e.shiftKey) {
      this.rig.pan(-dx, -dy, this.renderer.domElement.clientHeight);
    } else if (kind.kind === "mouse") {
      this.rig.zoom(notchZoomFactor(kind.notches), ndc); // about 4% per notch
    } else {
      // A trackpad scroll (or a wheel not recognised as one) zooms too.
      this.rig.zoom(scrollZoomFactor(dy), ndc);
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
        this.setHover(this.pick(ev.clientX, ev.clientY, ev.pointerType));
      });
    }
  }

  private setHover(hit: Pick | null): void {
    const item = hit?.item ?? null;
    if (item === this.hovered || (item && this.hovered && sameItem(item, this.hovered))) return;
    this.hovered = item;
    this.refreshOverlays();
    this.renderer.domElement.style.cursor =
      this.tool?.cursor?.() ??
      (item?.kind === "face" && hit?.face && (dragEdit(hit.face) || this.dragGroup(hit.face)) ? "grab" : "default");
    this.cb.hoverChanged(item);
    this.requestRender();
  }

  // -------------------------------------------------------------------------
  // Push/pull: drag a face along its normal; the release rewrites the text.

  /**
   * The group a press on `face` drags (design doc §4.1): the selection, when
   * it has two or more faces, this one among them, and any of them draggable.
   */
  private dragGroup(face: FaceInfo): GroupPlan | null {
    const meta = this.data?.meta;
    const ids = this.selection.filter((it) => it.kind === "face").map((it) => it.id);
    if (!meta || ids.length < 2 || !ids.includes(face.id)) return null;
    const faces = ids.map((id) => meta.faces[id]).filter((f): f is FaceInfo => !!f);
    return planGroup(faces, face.id, (f) => {
      const edit = dragEdit(f);
      if (!edit) return null;
      const at = this.facePoint(f.id);
      return at ? this.orientEdit(edit, at.point, at.normal) : edit;
    });
  }

  /**
   * A side swept from a circle: `scale` is for a boss; a hole's wall looks
   * at the axis, and pulling it out shrinks the hole. `point` and `normal`
   * are on the face.
   */
  private orientEdit(edit: FaceEdit, point: Vector3, normal: Vector3): FaceEdit {
    if (!edit.radial) return edit;
    const axis = new Vector3(...edit.radial.axis).normalize();
    const out = point.clone().sub(new Vector3(...edit.radial.center));
    out.addScaledVector(axis, -out.dot(axis));
    return out.dot(normal) < 0 ? { ...edit, scale: -edit.scale } : edit;
  }

  /** A vertex of a face and its outward normal there (null if it has no triangles). */
  private facePoint(face: number): { point: Vector3; normal: Vector3 } | null {
    const d = this.data;
    if (!d) return null;
    const t = d.faceIds.indexOf(face);
    if (t < 0) return null;
    const v = d.indices[t * 3] * 3;
    return {
      point: new Vector3(d.positions[v], d.positions[v + 1], d.positions[v + 2]),
      normal: new Vector3(d.normals[v], d.normals[v + 1], d.normals[v + 2]),
    };
  }

  private startDrag(e: PointerEvent, hit: Pick, face: FaceInfo, group: GroupPlan | null = null): void {
    const prev = this.selection;
    this.mode = "pushpull";
    // One face becomes the selection; a group keeps the selection it is.
    if (!group) this.selection = [hit.item];
    this.hovered = null;
    this.refreshOverlays();
    if (!group) this.cb.selectionChanged(this.selection, { x: e.clientX, y: e.clientY });
    // The outward normal where the face was picked (a curved face turns).
    const normal = this.normalNear(face.id, hit.point);
    if (normal.lengthSq() < 0.5) normal.set(...face.normal).normalize();
    // A group drag measures the travel itself (value = travel, from 0).
    const edit = group ? PUSH_EDIT : this.orientEdit(dragEdit(face)!, hit.point, normal);
    const start = edit.value_mm;
    const d: Drag = {
      pointerId: e.pointerId,
      face,
      edit,
      anchor: hit.point,
      normal,
      value: start,
      startX: e.clientX,
      startY: e.clientY,
      before: prev,
      loop: null,
      candidates: new Map(),
      newest: null,
      ghostKey: "",
      group: group && { plan: group, faces: [...group.moved.map((m) => m.face), ...group.shared], shownTravel: 0 },
    };
    const { faceEditSource, faceGroupSource, renderCandidate } = this.cb;
    const g = d.group;
    const source = g
      ? faceGroupSource && ((v: number) => faceGroupSource(this.groupMembers(g, v)))
      : faceEditSource && ((v: number) => faceEditSource(face, v));
    if (source && renderCandidate && source(start) !== null) {
      d.loop = new PreviewLoop<number>(
        start,
        (v) => v.toFixed(2),
        source,
        async (src, v) => {
          const res = await renderCandidate(src);
          if (res.ok && res.data) {
            d.candidates.delete(v);
            d.candidates.set(v, res.data);
            if (d.candidates.size > CANDIDATE_CACHE) d.candidates.delete(d.candidates.keys().next().value!);
            d.newest = v;
          }
          if (this.drag === d) this.showDrag(d);
          return res;
        },
      );
    }
    this.drag = d;
    this.renderer.domElement.style.cursor = "grabbing";
    this.updateDrag(e);
  }

  /** Travel along the face normal (mm) closest to the pointer ray. */
  private travelAt(e: PointerEvent, d: Drag): number {
    return this.travelAlong(e.clientX, e.clientY, d.anchor, d.normal, d.startY);
  }

  /** Each planned face of a group and its value for the group's travel. */
  private groupMembers(g: GroupDrag, travel: number): GroupMember[] {
    return g.plan.moved.map((m) => ({ face: m.face, valueMm: groupValue(m.edit, travel) }));
  }

  private updateDrag(e: PointerEvent): void {
    const d = this.drag!;
    const grid = e.altKey ? 0 : GRID_MM;
    d.value = d.group
      ? groupTravel(
          d.group.plan.moved.map((m) => m.edit),
          this.travelAt(e, d),
          grid,
        )
      : pushPullValue(d.edit, this.travelAt(e, d), grid);
    d.loop?.request(d.value);
    this.hudAt = { x: e.clientX, y: e.clientY };
    this.showDrag(d);
  }

  /**
   * The face, ghost and HUD for the dragged value, or for the last value
   * that evaluated if the kernel rejects it (design doc principle 6).
   */
  private showDrag(d: Drag): void {
    const edit = d.edit;
    const bad = d.loop?.status(d.value) === false;
    const value = bad ? d.loop!.lastGood : d.value;
    const travel = travelFor(edit, value);
    if (d.group) this.moveGroupHighlight(d.group, travel);
    else this.selectMesh.position.copy(d.normal).multiplyScalar(travel);
    this.showGhost(d, value, travel);
    const delta = value - edit.value_mm;
    // A param's default changes everywhere it is used: say so (design doc §4.1).
    const why = bad ? `  · max ≈ ${formatLiteral(value, 1)} mm: ${d.loop!.lastMessage}` : "";
    if (d.group) {
      const { plan, faces } = d.group;
      const params = [...new Set(plan.moved.flatMap((m) => (m.face.edit?.param ? [m.face.edit.param] : [])))];
      const notes = [
        params.length ? `edits param ${params.join(", ")}` : "",
        plan.shared.length ? `${plan.shared.length} follow${plan.shared.length > 1 ? "" : "s"} a shared number` : "",
        plan.fixed.length ? `${plan.fixed.length} not draggable, left in place` : "",
      ].filter(Boolean);
      const sign = value >= 0 ? "+" : "";
      this.showHud(
        this.hudAt.x,
        this.hudAt.y,
        `${faces.length} faces  ${sign}${formatLiteral(value, 1)} mm${notes.map((n) => `  · ${n}`).join("")}${why}`,
      );
    } else if (!d.face.edit && d.face.push) {
      // a new `push` (spec §13): its `by:` is the travel
      this.showHud(this.hudAt.x, this.hudAt.y, `push ${d.face.push.reference}  by ${formatLiteral(value, 1)} mm${why}`);
    } else if (edit.remove && value === 0) {
      this.showHud(this.hudAt.x, this.hudAt.y, `push: remove`);
    } else {
      const what = edit.param ? `${edit.param} =` : edit.remove ? `${d.face.name} push by` : d.face.name;
      const uses = edit.param && (edit.uses ?? 1) > 1 ? `  · used ${edit.uses}×` : "";
      this.showHud(
        this.hudAt.x,
        this.hudAt.y,
        `${what}  ${formatLiteral(value, 1)} mm  (${delta >= 0 ? "+" : ""}${formatLiteral(delta, 1)})${uses}${why}`,
      );
    }
    this.requestRender();
  }

  /**
   * Ghost for a face moved `travel` mm along its normal. Best first: the
   * candidate for this value; a prism swept by the (planar) face, which is
   * instant and exact for most pulls; the newest candidate on the same side;
   * the prism drawn through the part for a push.
   */
  private showGhost(d: Drag, value: number, travel: number): void {
    const moved = Math.abs(travel) >= 1e-9;
    const out = travel > 0;
    let shown: number | null = moved && d.candidates.has(value) ? value : null;
    let prism = false;
    // A group sweeps every flat face that moves, each along its own normal.
    const flat = (d.group?.faces ?? [d.face]).filter((f) => this.facePlanar(f));
    if (moved && shown === null) {
      const sameSide = d.newest !== null && travelFor(d.edit, d.newest) > 0 === out;
      if (out && flat.length) prism = true;
      else if (sameSide) shown = d.newest;
      else prism = flat.length > 0;
    }
    const key = shown !== null ? `c${shown}` : prism ? `p${travel}` : "";
    if (key === d.ghostKey) return;
    d.ghostKey = key;
    this.clearGhost();
    const cand = shown !== null ? d.candidates.get(shown)! : null;
    this.ghostShown = cand ? "candidate" : prism ? "prism" : "";
    if (cand && out) {
      this.addGhost(cand);
    } else if (cand) {
      // Pushing in: the candidate is the solid, the current part the ghost.
      this.part!.visible = false;
      if (this.edges) this.edges.visible = false;
      const solid = new Mesh(meshGeometry(cand), this.partMaterial);
      const lines = edgeLines(cand, solid.geometry, this.edgeMaterial(cand));
      this.ghost.add(solid, ...(lines ? [lines] : []));
      this.addGhost(this.data!);
    } else if (prism) {
      for (const f of flat) {
        const geo = new BufferGeometry();
        const normal = d.group ? new Vector3(...f.normal).normalize() : d.normal;
        const pos = facePrism(this.data!, f.id, normal.clone().multiplyScalar(travel));
        geo.setAttribute("position", new BufferAttribute(pos, 3));
        geo.computeVertexNormals();
        this.ghost.add(new Mesh(geo, out ? this.ghostMat : this.ghostXrayMat));
        this.ghost.add(new LineSegments(new EdgesGeometry(geo, 25), this.ghostLineMat));
      }
    }
  }

  private addGhost(data: MeshData): void {
    const mesh = new Mesh(meshGeometry(data), this.ghostMat);
    const lines = edgeLines(data, mesh.geometry, this.ghostLineMat);
    this.ghost.add(mesh, ...(lines ? [lines] : []));
  }

  private clearGhost(): void {
    // The candidate solid shares the part's materials: dispose geometry only.
    for (const o of this.ghost.children) (o as Mesh | LineSegments).geometry.dispose();
    this.ghost.clear();
    this.ghostShown = "";
    if (this.part) this.part.visible = true;
    if (this.edges) this.edges.visible = true;
  }

  /** Whether all of a face's triangles face its normal (a prism sweep is right for it). */
  private facePlanar(face: FaceInfo): boolean {
    const d = this.data;
    if (!d) return false;
    const [nx, ny, nz] = face.normal;
    let any = false;
    for (let t = 0; t < d.faceIds.length; t++) {
      if (d.faceIds[t] !== face.id) continue;
      for (let k = 0; k < 3; k++) {
        const v = d.indices[t * 3 + k] * 3;
        if (d.normals[v] * nx + d.normals[v + 1] * ny + d.normals[v + 2] * nz < 0.999) return false;
      }
      any = true;
    }
    return any;
  }

  private async finishDrag(e: PointerEvent): Promise<void> {
    const d = this.drag!;
    this.drag = null;
    this.mode = "none";
    this.renderer.domElement.style.cursor = this.tool?.cursor?.() ?? "default";
    this.hideHud();
    if (Math.hypot(e.clientX - d.startX, e.clientY - d.startY) < 4) {
      // Not a drag but a click on a draggable face: select like any click,
      // so double-clicks work there too.
      this.resetDragPreview();
      this.selection = d.before;
      this.click(e);
      return;
    }
    // The GUI never commits a broken model (design doc principle 6): wait
    // for the released value's render, and fall back to the last good one.
    const value = d.loop ? await d.loop.settle() : d.value;
    if (this.drag) return; // a new drag started meanwhile and owns the preview
    const changed = Math.abs(value - d.edit.value_mm) > 1e-9;
    // Keep the preview until the re-rendered mesh replaces it, so the face
    // does not snap back for a frame.
    const committed =
      changed &&
      (d.group
        ? (this.cb.commitFaceGroup?.(this.groupMembers(d.group, value)) ?? false)
        : this.cb.commitFaceEdit(d.face, value));
    if (!committed) this.resetDragPreview();
    this.requestRender();
  }

  private cancelDrag(): void {
    this.drag = null;
    this.mode = this.pointers.size ? this.mode : "none";
    this.resetDragPreview();
    this.hideHud();
  }

  /** Back to the last real render: no face offset, no ghost (e.g. the committed edit failed). */
  resetDragPreview(): void {
    if (this.drag) return;
    this.selectMesh.position.set(0, 0, 0);
    if (this.overlayMoved) this.refreshOverlays();
    this.clearGhost();
    this.requestRender();
  }

  showHud(x: number, y: number, text: string): void {
    const r = this.container.getBoundingClientRect();
    this.hud.textContent = text;
    this.hud.style.display = "block";
    this.hud.style.left = `${x - r.left + 16}px`;
    this.hud.style.top = `${y - r.top + 16}px`;
  }

  hideHud(): void {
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
    // A camera animation draws every frame, including the one that ends it.
    const tweening = this.rig.animating;
    const animating = this.rig.step(performance.now());
    if (!this.dirty && !this.frameHook && !tweening) return;
    this.dirty = false;
    // Keep the edge highlight about 3 px wide as the view zooms.
    if (this.tubeDistance && Math.abs(this.rig.distance / this.tubeDistance - 1) > 0.25) this.refreshOverlays();
    this.draw();
    for (const f of this.frameHooks) f();
    if (this.lastFrame && t - this.lastFrame < 250) {
      this.frameTimes.push(t - this.lastFrame);
      if (this.frameTimes.length >= 30) {
        const avg = this.frameTimes.reduce((a, b) => a + b, 0) / this.frameTimes.length;
        this.onFps?.(1000 / avg);
        this.frameTimes.length = 0;
      }
    }
    this.lastFrame = t;
    if (this.frameHook || animating) this.requestRender();
  }

  /**
   * Draw the scene into the current render target, plus a soft outline glow
   * around the selection overlays while something is selected, added on top
   * of the plain render (one scene render; a `RenderPipeline` drew the scene
   * a second time in its own pass).
   */
  private draw(): void {
    this.renderer.render(this.scene, this.rig.camera);
    if (!this.glowObjects.some((o) => o.visible)) return;
    const autoClear = this.renderer.autoClear;
    this.renderer.autoClear = false;
    this.glowQuad().render(this.renderer);
    this.renderer.autoClear = autoClear;
  }

  /** The selection's outline glow as a full-screen quad, added to what is drawn. */
  private glowQuad(): QuadMesh {
    const cam = this.rig.camera;
    let q = this.glow.get(cam);
    if (!q) {
      const o = outline(this.scene, cam, {
        selectedObjects: this.glowObjects,
        edgeThickness: float(1.6),
        edgeGlow: float(0.9),
        downSampleRatio: 2,
      });
      const c = color(COLORS.selected);
      const m = new MeshBasicNodeMaterial({ transparent: true, blending: AdditiveBlending, depthTest: false, depthWrite: false });
      m.colorNode = o.visibleEdge.mul(c).mul(2.2).add(o.hiddenEdge.mul(c).mul(0.6));
      q = new QuadMesh(m);
      this.glow.set(cam, q);
    }
    return q;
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

/** A mesh's triangles as geometry. The typed arrays are views on the IPC buffer: no copy until upload. */
function meshGeometry(data: MeshData): BufferGeometry {
  const geo = new BufferGeometry();
  geo.setAttribute("position", new BufferAttribute(data.positions, 3));
  geo.setAttribute("normal", new BufferAttribute(data.normals, 3));
  geo.setIndex(new BufferAttribute(data.indices, 1));
  geo.computeBoundingBox();
  geo.computeBoundingSphere();
  return geo;
}

/**
 * Give a highlight overlay whose geometry was just replaced a fresh material.
 * After the geometry swaps, three's WebGPU renderer kept the overlay's old
 * render state and drew nothing for it on the canvas: no selection fill or
 * edge highlight, no hover, no chip preview, no caret reference (it depended
 * on the session; measured in `selftest-chips`). A new material makes it set
 * the overlay up afresh; shaders and pipelines come from its caches.
 */
function renewMaterial(target: Mesh): void {
  const old = target.material as MeshBasicMaterial;
  target.material = old.clone();
  old.dispose();
}

/** The kernel's B-rep edges, or creases found in the mesh (skipped for big meshes). */
function edgeLines(data: MeshData, geo: BufferGeometry, material: LineBasicMaterial): LineSegments | null {
  if (data.edgeIds.length > 0) {
    const eg = new BufferGeometry();
    eg.setAttribute("position", new BufferAttribute(data.edgePoints, 3));
    return new LineSegments(eg, material);
  }
  if (data.indices.length / 3 <= EDGE_TRI_LIMIT) return new LineSegments(new EdgesGeometry(geo, 25), material);
  return null;
}
