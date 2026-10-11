// What a selected face shows (design doc §3.1): its size, as labels beside
// its edges in the viewport and in a context bar, plus Sketch (same as a
// double-click, §5.1) and Body (select the whole body).

import { Vector3 } from "three/webgpu";
import type { Rendered } from "./edge-tool";
import type { FaceInfo } from "./mesh";
import { faceExtent, type FaceExtent } from "./measure";
import { formatLiteral } from "./numbers";
import type { Item } from "./selection";
import type { Viewport } from "./viewport";

export interface FaceBarDeps {
  viewport: Viewport;
  container: HTMLElement;
  rendered(): Rendered | null;
  sketchOn(face: FaceInfo): void;
}

export class FaceBar {
  private readonly d: FaceBarDeps;
  private readonly bar: HTMLElement;
  private readonly labels: HTMLElement[];
  private shown: { face: FaceInfo; ext: FaceExtent | null } | null = null;

  constructor(d: FaceBarDeps) {
    this.d = d;
    this.bar = document.createElement("div");
    this.bar.className = "context-bar face-bar";
    this.bar.hidden = true;
    this.labels = [0, 1].map(() => {
      const l = document.createElement("div");
      l.className = "dim-label";
      l.hidden = true;
      return l;
    });
    d.container.append(this.bar, ...this.labels);
    d.viewport.frameHooks.push(() => this.place());
  }

  /** `busy`: another bar (fillet faces) owns this selection. */
  onSelection(items: Item[], at: { x: number; y: number } | null, busy: boolean): void {
    const r = this.d.rendered();
    const one = items.length === 1 && items[0].kind === "face" ? items[0] : null;
    const face = one && r ? r.data.meta.faces[one.id] : null;
    if (!face || busy) {
      this.hide();
      return;
    }
    const ext = face.plane ? faceExtent(r!.data, face.id, face.plane) : null;
    this.shown = { face, ext };
    this.render();
    if (at) {
      const c = this.d.container.getBoundingClientRect();
      this.bar.style.left = `${Math.max(8, Math.min(at.x - c.left - 40, c.width - 300))}px`;
      this.bar.style.top = `${Math.max(8, Math.min(at.y - c.top + 28, c.height - 56))}px`;
    }
    this.place();
  }

  hide(): void {
    this.shown = null;
    this.bar.hidden = true;
    for (const l of this.labels) l.hidden = true;
  }

  private render(): void {
    const s = this.shown!;
    const { face, ext } = s;
    this.bar.replaceChildren();
    if (ext) {
      const dims = document.createElement("span");
      dims.className = "dims";
      dims.textContent = ext.round ? `⌀ ${mm(ext.w)}` : `${mm(ext.w)} × ${mm(ext.h)}`;
      this.bar.append(dims);
    }
    if (face.plane) {
      const b = button("Sketch", () => this.d.sketchOn(face));
      b.title = face.sketch_on ? "sketch on this face (or double-click it)" : "this face can't be named in code yet";
      b.disabled = !face.sketch_on;
      this.bar.append(b);
    }
    this.bar.append(button("Body", () => this.d.viewport.setSelection([{ kind: "body", name: face.body }]), "select the whole body"));
    const ref = document.createElement("span");
    ref.className = "ref";
    ref.textContent = face.name;
    ref.title = "the face's name in code (spec §8)";
    this.bar.append(ref);
    this.bar.hidden = false;

    const [a, b] = this.labels;
    a.hidden = !ext;
    b.hidden = !ext || ext.round;
    if (ext) {
      a.textContent = ext.round ? `⌀ ${mm(ext.w)}` : mm(ext.w);
      b.textContent = mm(ext.h);
    }
  }

  /** Labels beside the bottom and right edges of the face's box, pushed away from its centre. */
  private place(): void {
    const ext = this.shown?.ext;
    if (!ext) return;
    const v = this.d.viewport;
    const c = this.d.container.getBoundingClientRect();
    const centre = v.toClient(new Vector3(...ext.center));
    const k = ext.corners.map((p) => new Vector3(...p));
    const spots = ext.round ? [[k[1], k[2]]] : [[k[0], k[1]], [k[1], k[2]]];
    spots.forEach(([p, q], i) => {
      const m = v.toClient(p.clone().add(q).multiplyScalar(0.5));
      let dx = m.x - centre.x;
      let dy = m.y - centre.y;
      const len = Math.hypot(dx, dy);
      if (len < 1) [dx, dy] = i === 0 ? [0, 1] : [1, 0];
      else [dx, dy] = [dx / len, dy / len];
      const l = this.labels[i];
      l.style.left = `${m.x - c.left + dx * 18}px`;
      l.style.top = `${m.y - c.top + dy * 18}px`;
    });
  }
}

function mm(v: number): string {
  return `${formatLiteral(Math.round(v * 100) / 100, 1)} mm`;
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
