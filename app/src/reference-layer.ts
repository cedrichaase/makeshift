// The reference layer (concept §3.13, T15): the reference ghost, the
// deviation heatmap, the section view and Alt-inspect, drawn into the
// viewport and driven by a small panel. All view state (`ReferenceState`),
// never text. Loaded through the `reference_view` command, which reads the
// STEP file once per content on the engine thread.

import {
  BufferAttribute,
  BufferGeometry,
  DoubleSide,
  LineBasicMaterial,
  LineSegments,
  Mesh,
  MeshBasicMaterial,
  MeshStandardMaterial,
  Plane,
  Raycaster,
  SphereGeometry,
  Vector3,
  Group,
  Box3,
} from "three/webgpu";
import type { MeshMeta } from "./mesh";
import type { Viewport } from "./viewport";
import { heatColors, heatLegend, mm } from "./heat-ramp";
import { inspectRow, rowSummary, type InspectRow } from "./reference-inspect";
import { REFERENCE_COLOR, ReferenceState, bodiesWithReference, ghostLook } from "./reference-state";
import { fetchReferenceView, type ReferenceView } from "./reference-view";
import { axisPlane, planeSection, sectionRange, type Axis, type SectionPlane } from "./section-outline";
import { regionLabel, withinShare, worstRegions, type WorstRegion } from "./worst-regions";

const SECTION_MODEL = 0x2d6cdf;

export interface ReferenceLayerDeps {
  viewport: Viewport;
  container: HTMLElement;
  state: ReferenceState;
  status(text: string, error?: boolean): void;
}

interface Loaded {
  view: ReferenceView;
  ghost: Mesh;
  ghostEdges: LineSegments;
  heat: Mesh | null;
  regions: WorstRegion[];
  share: number;
}

export class ReferenceLayer {
  private readonly d: ReferenceLayerDeps;
  private readonly root = new Group();
  private readonly loaded = new Map<string, Loaded>();
  private source = "";
  private bodies: string[] = [];
  /** Bumped per refresh, so an answer for older text is dropped. */
  private generation = 0;
  private altHeld = false;
  private lastPointer: { x: number; y: number } | null = null;
  private readonly raycaster = new Raycaster();
  private readonly hit = new Mesh(
    new BufferGeometry(),
    new MeshBasicMaterial({ color: 0xffd34d, transparent: true, opacity: 0.8, side: DoubleSide, depthTest: false, depthWrite: false }),
  );
  private readonly marker = new Mesh(
    new SphereGeometry(1, 16, 12),
    new MeshBasicMaterial({ color: 0x111111, transparent: true, opacity: 0.7, depthTest: false }),
  );
  private readonly sectionLines = new Group();
  private inspected: InspectRow | null = null;
  private readonly ghostMat = new MeshStandardMaterial({
    color: REFERENCE_COLOR,
    roughness: 0.7,
    transparent: true,
    opacity: 0.3,
    side: DoubleSide,
    depthWrite: false,
    flatShading: true,
  });
  private readonly ghostLineMat = new LineBasicMaterial({ color: REFERENCE_COLOR, transparent: true, opacity: 0.6 });
  private readonly heatMat = new MeshStandardMaterial({
    vertexColors: true,
    roughness: 0.8,
    side: DoubleSide,
    flatShading: true,
    // drawn over the part it colours
    polygonOffset: true,
    polygonOffsetFactor: -2,
    polygonOffsetUnits: -2,
  });
  private panel!: HTMLElement;

  constructor(deps: ReferenceLayerDeps) {
    this.d = deps;
    this.hit.renderOrder = 20;
    this.hit.visible = false;
    this.marker.renderOrder = 21;
    this.marker.visible = false;
    this.root.add(this.hit, this.marker, this.sectionLines);
    deps.viewport.addLayer(this.root);
    this.buildPanel();
    const c = deps.viewport.canvas;
    c.addEventListener("pointermove", (e) => {
      this.lastPointer = { x: e.clientX, y: e.clientY };
      this.altHeld = e.altKey;
      this.inspect();
    });
    window.addEventListener("keydown", (e) => {
      if (e.key === "Alt") {
        this.altHeld = true;
        this.inspect();
      }
    });
    window.addEventListener("keyup", (e) => {
      if (e.key === "Alt") {
        this.altHeld = false;
        this.hit.visible = false;
        this.applyLook();
        deps.viewport.redraw();
      }
    });
  }

  /** The bodies that have a `reference` statement in the last render. */
  get referenceBodies(): string[] {
    return this.bodies;
  }

  /** A new render of the document: learn which bodies have references, reload what is shown. */
  update(source: string, meta: MeshMeta): void {
    this.source = source;
    this.bodies = bodiesWithReference(source, meta);
    this.d.state.retain(this.bodies);
    void this.refresh();
  }

  /** The state changed (menu, panel): load what is newly wanted and redraw. */
  async refresh(): Promise<void> {
    const gen = ++this.generation;
    const st = this.d.state;
    const wanted = st.wanted();
    // forget what is no longer shown
    for (const [body, l] of [...this.loaded]) {
      if (!wanted.some((w) => w.body === body)) this.drop(body, l);
    }
    for (const w of wanted) {
      const have = this.loaded.get(w.body);
      // a stale entry (the source changed) is reloaded, as is one that lacks heat data
      if (have && gen === this.generation && (!w.heat || have.heat) && this.fresh.get(w.body) === this.source) continue;
      try {
        const view = await fetchReferenceView(this.source, w.body, w.heat);
        if (gen !== this.generation) return;
        if (!view.meta.ok) {
          this.d.status(`reference of \`${w.body}\`: ${view.meta.message ?? "not available"}`, true);
          st.setGhost(w.body, false);
          if (st.heatBody === w.body) st.setHeat(null);
          continue;
        }
        const old = this.loaded.get(w.body);
        if (old) this.drop(w.body, old);
        this.loaded.set(w.body, this.build(view));
        this.fresh.set(w.body, this.source);
        for (const n of view.meta.notes) this.d.status(`reference of \`${w.body}\`: ${n}`);
      } catch (e) {
        this.d.status(`reference of \`${w.body}\`: ${String(e)}`, true);
        st.setGhost(w.body, false);
        if (st.heatBody === w.body) st.setHeat(null);
      }
    }
    if (gen !== this.generation) return;
    this.applyLook();
    this.rebuildSection();
    this.renderPanel();
    this.d.viewport.redraw();
  }

  private readonly fresh = new Map<string, string>();

  private drop(body: string, l: Loaded): void {
    this.root.remove(l.ghost, l.ghostEdges);
    l.ghost.geometry.dispose();
    l.ghostEdges.geometry.dispose();
    if (l.heat) {
      this.root.remove(l.heat);
      l.heat.geometry.dispose();
    }
    this.loaded.delete(body);
    this.fresh.delete(body);
  }

  private build(view: ReferenceView): Loaded {
    const g = new BufferGeometry();
    g.setAttribute("position", new BufferAttribute(view.ghost.positions, 3));
    g.setIndex(new BufferAttribute(view.ghost.indices, 1));
    g.computeBoundingBox();
    const ghost = new Mesh(g, this.ghostMat);
    ghost.renderOrder = 5;
    const edges = new LineSegments(new BufferGeometry(), this.ghostLineMat);
    edges.geometry.setAttribute("position", new BufferAttribute(featureLines(view), 3));
    this.root.add(ghost, edges);
    let heat: Mesh | null = null;
    let regions: WorstRegion[] = [];
    let share = 1;
    if (view.heat) {
      const hg = new BufferGeometry();
      hg.setAttribute("position", new BufferAttribute(view.heat.positions, 3));
      hg.setAttribute("color", new BufferAttribute(heatColors(view.heat.deviation, view.meta.tol), 3));
      hg.setIndex(new BufferAttribute(view.heat.indices, 1));
      heat = new Mesh(hg, this.heatMat);
      heat.renderOrder = 4;
      this.root.add(heat);
      const bb = view.meta.bbox;
      const diag = bb ? Math.hypot(bb[1][0] - bb[0][0], bb[1][1] - bb[0][1], bb[1][2] - bb[0][2]) : 100;
      regions = worstRegions(view.heat.positions, view.heat.deviation, view.meta.tol, Math.max(diag / 20, 0.5));
      share = withinShare(view.heat.deviation, view.meta.tol);
    }
    return { view, ghost, ghostEdges: edges, heat, regions, share };
  }

  /** Ghost visibility per body, and the Alt look. */
  private applyLook(): void {
    const st = this.d.state;
    const look = ghostLook(this.altHeld, st.heatBody !== null);
    this.ghostMat.opacity = look.opacity;
    for (const [body, l] of this.loaded) {
      const on = st.ghostOn(body);
      l.ghost.visible = on;
      l.ghostEdges.visible = on && look.outline;
      if (l.heat) l.heat.visible = st.heatBody === body;
    }
  }

  // --- section view ---------------------------------------------------------

  private sectionPlane(): SectionPlane {
    const s = this.d.state.section;
    return axisPlane(s.axis, s.offset, s.flip);
  }

  private rebuildSection(): void {
    const vp = this.d.viewport;
    for (const o of [...this.sectionLines.children]) {
      (o as LineSegments).geometry.dispose();
      this.sectionLines.remove(o);
    }
    const s = this.d.state.section;
    if (!s.on) {
      vp.setClipPlane(null, [this.ghostMat, this.ghostLineMat, this.heatMat]);
      return;
    }
    const p = this.sectionPlane();
    // keep normal·p <= offset: three keeps normal'·p + constant >= 0
    vp.setClipPlane(new Plane(new Vector3(-p.normal[0], -p.normal[1], -p.normal[2]), p.offset), [this.ghostMat, this.ghostLineMat, this.heatMat]);
    const add = (positions: ArrayLike<number>, indices: ArrayLike<number>, color: number) => {
      const seg = planeSection(positions, indices, p);
      if (!seg.length) return;
      const g = new BufferGeometry();
      g.setAttribute("position", new BufferAttribute(seg, 3));
      const m = new LineSegments(g, new LineBasicMaterial({ color, depthTest: false, linewidth: 2 }));
      m.renderOrder = 15;
      this.sectionLines.add(m);
    };
    const pg = vp.partGeometry();
    const idx = pg?.getIndex();
    if (pg && idx) add(pg.getAttribute("position").array, idx.array, SECTION_MODEL);
    for (const [body, l] of this.loaded) {
      if (!this.d.state.ghostOn(body)) continue;
      add(l.view.ghost.positions, l.view.ghost.indices, REFERENCE_COLOR);
    }
  }

  /** The model's bounding box, to range the section slider; null before a render. */
  private modelBox(): Box3 | null {
    const g = this.d.viewport.partGeometry();
    if (!g) return null;
    if (!g.boundingBox) g.computeBoundingBox();
    return g.boundingBox && !g.boundingBox.isEmpty() ? g.boundingBox : null;
  }

  // --- inspect ----------------------------------------------------------------

  private inspect(): void {
    const vp = this.d.viewport;
    this.applyLook();
    if (!this.altHeld || !this.lastPointer) {
      this.hit.visible = false;
      vp.redraw();
      return;
    }
    this.raycaster.setFromCamera(vp.pointerNdc(this.lastPointer.x, this.lastPointer.y), vp.camera);
    const meshes = [...this.loaded.values()].filter((l) => l.ghost.visible).map((l) => l.ghost);
    const h = this.raycaster.intersectObjects(meshes, false)[0];
    if (!h || h.faceIndex == null) {
      this.hit.visible = false;
      vp.redraw();
      return;
    }
    const l = [...this.loaded.values()].find((x) => x.ghost === h.object);
    const face = l?.view.ghost.faceIds[h.faceIndex];
    const row = l && face !== undefined ? l.view.meta.faces[face] : undefined;
    if (!l || face === undefined || !row) return;
    // highlight the face's triangles
    const ids = l.view.ghost.faceIds;
    const tris: number[] = [];
    for (let t = 0; t < ids.length; t++) if (ids[t] === face) tris.push(l.view.ghost.indices[3 * t], l.view.ghost.indices[3 * t + 1], l.view.ghost.indices[3 * t + 2]);
    const g = new BufferGeometry();
    g.setAttribute("position", new BufferAttribute(l.view.ghost.positions, 3));
    g.setIndex(tris);
    this.hit.geometry.dispose();
    this.hit.geometry = g;
    this.hit.visible = true;
    this.inspected = inspectRow(row);
    this.d.status(`reference: ${rowSummary(this.inspected)}`);
    this.renderPanel();
    vp.redraw();
  }

  // --- show a worst region ----------------------------------------------------

  private show(r: WorstRegion): void {
    const vp = this.d.viewport;
    const pose = vp.pose();
    const box = this.modelBox();
    const size = box ? box.getSize(new Vector3()).length() : 100;
    const [x, y, z] = r.point;
    this.marker.position.set(x, y, z);
    this.marker.scale.setScalar(Math.max(size / 150, 0.3));
    this.marker.visible = true;
    vp.animateCamera({ target: new Vector3(x, y, z), distance: Math.max(Math.min(pose.distance, size * 0.6), 5) });
    vp.redraw();
  }

  // --- the panel ----------------------------------------------------------------

  private buildPanel(): void {
    this.panel = document.createElement("div");
    this.panel.className = "ref-panel";
    this.panel.hidden = true;
    this.panel.addEventListener("pointerdown", (e) => e.stopPropagation());
    this.d.container.append(this.panel);
  }

  /** Redraw the panel from the state: hidden until some body has a reference. */
  renderPanel(): void {
    const st = this.d.state;
    const p = this.panel;
    p.hidden = this.bodies.length === 0;
    if (p.hidden) return;
    p.replaceChildren();
    const h = el("div", "ref-title", "Reference");
    p.append(h);
    for (const body of this.bodies) {
      const row = el("div", "ref-row");
      row.append(el("span", "ref-body", body));
      row.append(toggle("ghost", st.ghostOn(body), () => this.change(() => st.toggleGhost(body)), "Show the reference as a translucent ghost (view state, not text)"));
      row.append(toggle("heatmap", st.heatBody === body, () => this.change(() => st.toggleHeat(body)), "Colour the body by deviation from the reference"));
      p.append(row);
    }
    // heatmap: legend, tolerance, worst regions
    const hb = st.heatBody;
    const l = hb ? this.loaded.get(hb) : undefined;
    if (hb && l?.heat) {
      const leg = heatLegend(l.view.meta.tol);
      const bar = el("div", "ref-legend");
      bar.style.background = leg.gradient;
      const labels = el("div", "ref-legend-labels");
      for (const s of leg.stops) labels.append(el("span", "", s.label));
      p.append(bar, labels, el("div", "ref-note", leg.caption));
      p.append(el("div", "ref-note", `${Math.round(l.share * 100)}% of the surface within ${mm(l.view.meta.tol)}`));
      if (l.regions.length) {
        p.append(el("div", "ref-title", "Worst regions"));
        for (const r of l.regions) {
          const row = el("div", "ref-row");
          row.append(el("span", "ref-body", regionLabel(r)));
          const b = el("button", "", "show");
          b.type = "button";
          b.addEventListener("click", () => this.show(r));
          row.append(b);
          p.append(row);
        }
      } else {
        p.append(el("div", "ref-note", "no region beyond the tolerance"));
      }
    }
    // section
    const sec = el("div", "ref-row");
    sec.append(toggle("section", st.section.on, () => this.change(() => this.toggleSection()), "Cut model and reference with a plane and draw both outlines"));
    if (st.section.on) {
      const axis = document.createElement("select");
      for (const a of ["x", "y", "z"] as const) axis.append(new Option(a, a, false, a === st.section.axis));
      axis.addEventListener("change", () => this.change(() => this.setAxis(axis.value as Axis)));
      const flip = toggle("flip", st.section.flip, () => this.change(() => (st.section.flip = !st.section.flip)), "Keep the other side");
      sec.append(axis, flip);
      p.append(sec);
      const box = this.modelBox();
      if (box) {
        const [lo, hi] = sectionRange(box.min.toArray() as [number, number, number], box.max.toArray() as [number, number, number], st.section.axis);
        const slider = document.createElement("input");
        slider.type = "range";
        slider.min = String(lo);
        slider.max = String(hi);
        slider.step = String(Math.max((hi - lo) / 200, 0.01));
        slider.value = String(st.section.offset);
        slider.addEventListener("input", () => {
          st.section.offset = Number(slider.value);
          this.rebuildSection();
          this.d.viewport.redraw();
          readout.textContent = mm(st.section.offset);
        });
        const readout = el("span", "ref-note", mm(st.section.offset));
        p.append(slider, readout);
      }
    } else {
      p.append(sec);
    }
    // inspect
    if (this.inspected) {
      const ins = this.inspected;
      p.append(el("div", "ref-title", `Reference face: ${ins.title}`));
      for (const [k, v] of ins.lines) p.append(el("div", "ref-note", `${k}: ${v}`));
      if (ins.literal) {
        const b = el("button", "", "Copy value");
        b.type = "button";
        b.addEventListener("click", () => void copy(ins.literal!, this.d.status));
        p.append(b);
      }
    } else {
      p.append(el("div", "ref-note", "Hold Alt over the ghost to inspect its faces"));
    }
  }

  private change(f: () => void): void {
    f();
    void this.refresh();
  }

  private toggleSection(): void {
    const s = this.d.state.section;
    s.on = !s.on;
    if (s.on) this.setAxis(s.axis);
  }

  private setAxis(axis: Axis): void {
    const s = this.d.state.section;
    s.axis = axis;
    const box = this.modelBox();
    if (box) {
      const [lo, hi] = sectionRange(box.min.toArray() as [number, number, number], box.max.toArray() as [number, number, number], axis);
      s.offset = (lo + hi) / 2;
    }
  }

  /** Back to nothing shown (another document was loaded). */
  reset(): void {
    this.d.state.reset();
    void this.refresh();
  }
}

async function copy(text: string, status: (t: string, e?: boolean) => void): Promise<void> {
  try {
    await navigator.clipboard.writeText(text);
    status(`copied ${text}`);
  } catch (e) {
    status(`could not copy: ${String(e)}`, true);
  }
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls = "", text = ""): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text) e.textContent = text;
  return e;
}

function toggle(label: string, on: boolean, click: () => void, title: string): HTMLButtonElement {
  const b = el("button", on ? "ref-toggle on" : "ref-toggle", label);
  b.type = "button";
  b.title = title;
  b.addEventListener("click", click);
  return b;
}

/** The ghost's outline: triangle edges between different faces (crease and boundary lines). */
function featureLines(view: ReferenceView): Float32Array {
  const { positions, indices, faceIds } = view.ghost;
  // an edge (a, b) with the faces on its sides; keep those whose two faces differ
  const seen = new Map<string, number>();
  const out: number[] = [];
  const at = (i: number) => `${positions[3 * i].toFixed(4)} ${positions[3 * i + 1].toFixed(4)} ${positions[3 * i + 2].toFixed(4)}`;
  const key = (a: number, b: number) => {
    const [p, q] = [at(a), at(b)];
    return p < q ? `${p}|${q}` : `${q}|${p}`;
  };
  const put = (a: number, b: number) => out.push(positions[3 * a], positions[3 * a + 1], positions[3 * a + 2], positions[3 * b], positions[3 * b + 1], positions[3 * b + 2]);
  for (let t = 0; t < faceIds.length; t++) {
    for (let e = 0; e < 3; e++) {
      const a = indices[3 * t + e];
      const b = indices[3 * t + ((e + 1) % 3)];
      const k = key(a, b);
      const other = seen.get(k);
      if (other === undefined) seen.set(k, faceIds[t]);
      else if (other !== faceIds[t]) put(a, b);
    }
  }
  return new Float32Array(out);
}

