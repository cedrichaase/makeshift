// Moving a 3D feature on the face it sits on (design doc §5.4): a selected
// face of an `extrude` or `cut` of a named sketch shows that sketch's
// outline and a move knob at its centre. Dragging the knob moves the sketch
// on its plane with the same snaps as dragging a drawn sketch
// (`sketch-snap.ts`: centres, centre and quarter lines, face edges, the
// mirror of an identical sketch or feature); every feature made from it
// follows. While dragging, the features' faces are drawn as a ghost moved
// by the offset; the candidate text is evaluated in the background, and the
// release commits the last offset that evaluated, as one edit (design doc
// principle 6). Sketches on a datum plane (a body's base) are left to the
// body gizmo; a sketch that can't be moved says why on the first drag.

import { BufferGeometry, Float32BufferAttribute, Group, LineBasicMaterial, LineSegments, Mesh, Vector3 } from "three/webgpu";
import type { TextChange } from "./editor";
import { applyChanges } from "./edge-ops";
import type { Rendered } from "./edge-tool";
import type { MeshData, MeshMeta, PlaneFrame, SketchRow, Span } from "./mesh";
import { formatLiteral } from "./numbers";
import { PreviewLoop, type PreviewResult } from "./preview-loop";
import type { Item } from "./selection";
import { drawGuides } from "./snap-guides";
import { moverOf, planMove, snapScene, snapSketch, type Guide, type Mover, type P2, type SnapScene } from "./sketch-snap";
import { snap } from "./sketch-text";
import type { Viewport } from "./viewport";

export interface FeatureMoveDeps {
  viewport: Viewport;
  /** `#viewport`: the knob is positioned inside it. */
  container: HTMLElement;
  doc(): string;
  rendered(): Rendered | null;
  apply(changes: TextChange[]): void;
  /** Evaluate a candidate source (not shown). */
  check(source: string): Promise<PreviewResult>;
  status(text: string, error?: boolean): void;
  /** Sketch mode is on: no knob. */
  sketching(): boolean;
}

const GRIDS = [0.1, 0.5, 1, 5, 10];

// ---------------------------------------------------------------------------
// Pure helpers

const FEATURE = /^\s*(?:([A-Za-z_]\w*)\s*=\s*)?(extrude|cut)\s+([A-Za-z_]\w*)(?:\.([A-Za-z_]\w*))?/;

/**
 * The sketch a feature statement is made from: `extrude s by: …`,
 * `cut s.r1 depth: …`, or an entity of one sketch named alone (`cut r1 …`).
 * Null for anything else (`extrude a.end`, a push, a fillet).
 */
export function featureSketch(stmt: string, rows: SketchRow[]): SketchRow | null {
  const m = FEATURE.exec(stmt);
  if (!m) return null;
  const name = m[3];
  const own = rows.filter((r) => r.name === name);
  if (own.length === 1) return own[0];
  if (own.length || m[4]) return null;
  const holders = rows.filter((r) => r.entities?.some((e) => e.name === name));
  return holders.length === 1 ? holders[0] : null;
}

/** What the HUD calls a feature: its binding, else `cut pocket`. */
export function featureLabel(stmt: string): string {
  const m = FEATURE.exec(stmt);
  if (!m) return stmt.trim().split(/\s+/).slice(0, 2).join(" ");
  return m[1] ?? `${m[2]} ${m[3]}${m[4] ? `.${m[4]}` : ""}`;
}

/** The features (statement span and label) made from sketch `name`, and the ids of their faces. */
export function featuresOf(meta: MeshMeta, source: string, name: string): { features: { span: Span; label: string }[]; faces: Set<number> } {
  const rows = meta.sketches ?? [];
  const features = new Map<string, { span: Span; label: string }>();
  const faces = new Set<number>();
  for (const f of meta.faces) {
    if (!f.feature) continue;
    const stmt = source.slice(f.feature.from, f.feature.to);
    if (featureSketch(stmt, rows)?.name !== name) continue;
    features.set(`${f.feature.from}:${f.feature.to}`, { span: f.feature, label: featureLabel(stmt) });
    faces.add(f.id);
  }
  return { features: [...features.values()].sort((a, b) => a.span.from - b.span.from), faces };
}

/** A sketch placed on a datum plane (`sketch s on: xy`), not on a face. */
export function onDatum(row: SketchRow, source: string): boolean {
  const head = source.slice(row.span.from, row.span.to).split("\n")[0];
  return /\bon:\s*(xy|xz|yz)\b/.test(head);
}

/** Only the triangles and edge segments of `faces`, vertices compacted. */
export function onlyFaces(data: MeshData, faces: Set<number>): MeshData {
  const edges = data.meta.edges ?? [];
  const remap = new Int32Array(data.positions.length / 3).fill(-1);
  const idx: number[] = [];
  const ids: number[] = [];
  let n = 0;
  for (let t = 0; t < data.faceIds.length; t++) {
    if (!faces.has(data.faceIds[t])) continue;
    ids.push(data.faceIds[t]);
    for (let k = 0; k < 3; k++) {
      const v = data.indices[t * 3 + k];
      if (remap[v] < 0) remap[v] = n++;
      idx.push(remap[v]);
    }
  }
  const positions = new Float32Array(n * 3);
  const normals = new Float32Array(n * 3);
  for (let v = 0; v < remap.length; v++) {
    if (remap[v] < 0) continue;
    positions.set(data.positions.subarray(v * 3, v * 3 + 3), remap[v] * 3);
    normals.set(data.normals.subarray(v * 3, v * 3 + 3), remap[v] * 3);
  }
  const segs: number[] = [];
  for (let s = 0; s < data.edgeIds.length; s++) if (edges[data.edgeIds[s]]?.faces.some((f) => faces.has(f))) segs.push(s);
  const edgePoints = new Float32Array(segs.length * 6);
  segs.forEach((s, i) => edgePoints.set(data.edgePoints.subarray(s * 6, s * 6 + 6), i * 6));
  return {
    ...data,
    positions,
    normals,
    indices: new Uint32Array(idx),
    faceIds: new Uint32Array(ids),
    edgePoints,
    edgeIds: new Uint32Array(segs.map((s) => data.edgeIds[s])),
  };
}

// ---------------------------------------------------------------------------

interface Target {
  row: SketchRow;
  mover: Mover;
  faces: Set<number>;
  labels: string[];
}

interface Drag {
  pointerId: number;
  x: number;
  y: number;
  start: P2;
  moved: boolean;
  refused: boolean;
  scene: SnapScene;
  delta: P2;
  loop: PreviewLoop<P2>;
  ghost: Group | null;
}

export class FeatureMove {
  private readonly d: FeatureMoveDeps;
  private readonly knob: HTMLElement;
  /** The sketch outline under the knob (overlays tagged `featureMove`). */
  private readonly outline = new Group();
  private target: Target | null = null;
  private face: number | null = null;
  private drag: Drag | null = null;
  /** A committed offset, shown until the moved sketch's render redraws everything. */
  private pending: P2 | null = null;

  constructor(d: FeatureMoveDeps) {
    this.d = d;
    this.knob = document.createElement("div");
    this.knob.className = "feature-knob";
    this.knob.hidden = true;
    d.container.append(this.knob);
    this.outline.userData.featureMove = true;
    this.outline.renderOrder = 8;
    d.viewport.overlays.add(this.outline);
    d.viewport.frameHooks.push(() => this.place());
    this.attach();
  }

  /** The sketch the knob moves now (for the self-test). */
  get knobSketch(): string | null {
    return this.knob.hidden ? null : (this.target?.row.name ?? null);
  }

  /** Where the knob is on screen (for the self-test). */
  knobAt(): { x: number; y: number } | null {
    if (this.knob.hidden) return null;
    const r = this.knob.getBoundingClientRect();
    return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
  }

  onSelection(items: Item[]): void {
    if (this.drag) return;
    this.face = items.length === 1 && items[0].kind === "face" ? items[0].id : null;
    this.rebuild();
  }

  afterRender(): void {
    this.pending = null;
    if (!this.drag) this.rebuild();
  }

  /** Sketch mode changed: the knob hides while sketching. */
  refresh(): void {
    if (!this.drag) this.rebuild();
  }

  private rebuild(): void {
    this.target = this.findTarget();
    this.drawOutline();
    this.knob.hidden = !this.target;
    if (this.target) {
      const names = this.target.labels.join(" and ");
      this.knob.title = `drag to move ${names} (moves sketch ${this.target.row.name}); Alt: no snapping`;
    }
    this.place();
    this.d.viewport.requestRender();
  }

  private findTarget(): Target | null {
    const r = this.d.rendered();
    if (this.face === null || !r || this.d.sketching()) return null;
    const meta = r.data.meta;
    const f = meta.faces[this.face];
    if (!f?.feature) return null;
    const row = featureSketch(r.source.slice(f.feature.from, f.feature.to), meta.sketches ?? []);
    if (!row?.name || onDatum(row, r.source)) return null;
    const mover = moverOf(row);
    if (!mover) return null;
    const { features, faces } = featuresOf(meta, r.source, row.name);
    return { row, mover, faces, labels: features.map((x) => x.label) };
  }

  private drawOutline(): void {
    for (const o of [...this.outline.children]) {
      (o as LineSegments).geometry.dispose();
      ((o as LineSegments).material as LineBasicMaterial).dispose();
    }
    this.outline.clear();
    this.outline.position.set(0, 0, 0);
    const t = this.target;
    if (!t) return;
    const f = t.row.frame;
    const segs: number[] = [];
    const w = (p: [number, number]) => this.world(f, p);
    for (const reg of t.row.regions)
      for (const loop of [reg.outer, ...reg.holes])
        loop.forEach((p, i) => {
          for (const q of [w(p), w(loop[(i + 1) % loop.length])]) segs.push(q.x, q.y, q.z);
        });
    const g = new BufferGeometry();
    g.setAttribute("position", new Float32BufferAttribute(segs, 3));
    const lines = new LineSegments(g, new LineBasicMaterial({ color: 0xff9f3c, transparent: true, opacity: 0.8, depthTest: false }));
    lines.renderOrder = 8;
    this.outline.add(lines);
  }

  private world(f: PlaneFrame, p: [number, number]): Vector3 {
    return new Vector3(...f.origin)
      .addScaledVector(new Vector3(...f.u), p[0])
      .addScaledVector(new Vector3(...f.v), p[1])
      .addScaledVector(new Vector3(...f.n), 0.06);
  }

  private place(): void {
    const t = this.target;
    if (this.knob.hidden || !t) return;
    const d = this.drag?.delta ?? this.pending ?? [0, 0];
    const s = this.d.viewport.toClient(this.world(t.row.frame, [t.mover.c0[0] + d[0], t.mover.c0[1] + d[1]]));
    const r = this.d.container.getBoundingClientRect();
    this.knob.style.left = `${s.x - r.left}px`;
    this.knob.style.top = `${s.y - r.top}px`;
  }

  private toPlane(x: number, y: number, f: PlaneFrame): P2 | null {
    const o = new Vector3(...f.origin);
    const p = this.d.viewport.rayPlane(x, y, o, new Vector3(...f.n));
    if (!p) return null;
    p.sub(o);
    return [p.dot(new Vector3(...f.u)), p.dot(new Vector3(...f.v))];
  }

  // -------------------------------------------------------------------------
  // Dragging the knob (fingers too: it's a handle, design doc §8)

  private attach(): void {
    const k = this.knob;
    k.addEventListener("pointerdown", (e) => {
      const t = this.target;
      const r = this.d.rendered();
      const start = t && this.toPlane(e.clientX, e.clientY, t.row.frame);
      if (!t || !r || !start) return;
      e.preventDefault();
      e.stopPropagation();
      try {
        k.setPointerCapture(e.pointerId);
      } catch {
        // synthetic events (self-test) have no active pointer to capture
      }
      const row = t.row;
      const loop = new PreviewLoop<P2>(
        [0, 0],
        (v) => v.join(","),
        (v) => {
          const plan = this.plan(row, v);
          return plan?.length ? applyChanges(this.d.doc(), plan) : null;
        },
        (src) => this.d.check(src),
      );
      this.drag = {
        pointerId: e.pointerId,
        x: e.clientX,
        y: e.clientY,
        start,
        moved: false,
        refused: false,
        scene: snapScene(r.data, r.data.meta.sketches ?? [], row, row.frame),
        delta: [0, 0],
        loop,
        ghost: null,
      };
    });
    k.addEventListener("pointermove", (e) => this.move(e));
    k.addEventListener("pointerup", (e) => void this.finish(e, false));
    k.addEventListener("pointercancel", (e) => void this.finish(e, true));
  }

  private move(e: PointerEvent): void {
    const dr = this.drag;
    const t = this.target;
    if (!dr || !t || e.pointerId !== dr.pointerId) return;
    if (!dr.moved) {
      if (Math.hypot(e.clientX - dr.x, e.clientY - dr.y) < 4) return;
      dr.moved = true;
      if (t.row.repeated || !t.row.moves?.length) {
        dr.refused = true;
        this.d.status(`can't move ${t.labels.join(" and ")}: ${t.row.repeated ? `${t.row.name} is evaluated more than once` : (t.row.move_note ?? "its sketch has nothing to move")}`, true);
        return;
      }
    }
    if (dr.refused) return;
    const p = this.toPlane(e.clientX, e.clientY, t.row.frame);
    if (!p) return;
    const vp = this.d.viewport;
    const px = vp.mmPerPx();
    const grid = e.altKey ? 0 : (GRIDS.find((g) => g / px >= 8) ?? GRIDS[GRIDS.length - 1]);
    const c0 = t.mover.c0;
    let c: P2 = [snap(c0[0] + p[0] - dr.start[0], grid), snap(c0[1] + p[1] - dr.start[1], grid)];
    let guides: Guide[] = [];
    let on: string[] = [];
    if (!e.altKey) {
      const s = snapSketch(c, t.mover, dr.scene, 8 * px);
      ({ p: c, on } = s);
      guides = [...s.helpers, ...s.guides];
    }
    dr.delta = [r2(c[0] - c0[0]), r2(c[1] - c0[1])];
    dr.loop.request(dr.delta);
    const bad = dr.loop.status(dr.delta) === false;
    this.showOffset(dr, t, bad ? dr.loop.lastGood : dr.delta);
    drawGuides(vp.overlays, t.row.frame, guides, px);
    const what = `moves ${t.labels.join(" and ")}`;
    const where = on.length ? on.join(" and ") : `${t.row.name} at (${formatLiteral(c[0], 1)}, ${formatLiteral(c[1], 1)})`;
    vp.showHud(e.clientX, e.clientY, `${where} · ${what}${bad ? `  (${dr.loop.lastMessage})` : ""}`);
    vp.requestRender();
  }

  /** The features' faces as a ghost, and the outline, moved by `v`. */
  private showOffset(dr: Drag, t: Target, v: P2): void {
    const vp = this.d.viewport;
    if (!dr.ghost) {
      const r = this.d.rendered();
      dr.ghost = r ? vp.ghostMeshOf(onlyFaces(r.data, t.faces)) : null;
      if (dr.ghost) vp.scene.add(dr.ghost);
    }
    const f = t.row.frame;
    const w = new Vector3(...f.u).multiplyScalar(v[0]).addScaledVector(new Vector3(...f.v), v[1]);
    dr.ghost?.position.copy(w);
    this.outline.position.copy(w);
    this.place();
  }

  private async finish(e: PointerEvent, cancelled: boolean): Promise<void> {
    const dr = this.drag;
    const t = this.target;
    if (!dr || e.pointerId !== dr.pointerId) return;
    const vp = this.d.viewport;
    vp.hideHud();
    drawGuides(vp.overlays, t?.row.frame ?? { origin: [0, 0, 0], u: [1, 0, 0], v: [0, 1, 0], n: [0, 0, 1] }, [], 1);
    const moved = dr.moved && !dr.refused && !cancelled;
    const v = moved ? await dr.loop.settle() : null;
    if (dr.ghost) {
      dr.ghost.traverse((c) => (c as Mesh).geometry?.dispose());
      vp.scene.remove(dr.ghost);
    }
    this.drag = null;
    if (v && t && dr.loop.status(dr.delta) === false) this.d.status(`moving ${t.labels.join(" and ")}: ${dr.loop.lastMessage}; wrote the last position that worked`, true);
    const plan = v && t && (v[0] || v[1]) ? this.plan(t.row, v) : null;
    if (moved && v && t && (v[0] || v[1]) && !plan) this.d.status(`${t.row.name} was edited since the last render: try again`, true);
    if (plan?.length) {
      this.pending = v;
      this.d.apply(plan);
    }
    else this.rebuild();
    vp.requestRender();
  }

  /** The text plan for an offset of `row` (live document). */
  private plan(row: SketchRow, v: P2): TextChange[] | null {
    const r = this.d.rendered();
    if (!r) return null;
    return planMove(this.d.doc(), row.moves ?? [], v, (pos, assoc) => r.tracker.changes.mapPos(pos, assoc));
  }
}

function r2(x: number): number {
  return Math.round(x * 100) / 100 + 0;
}
