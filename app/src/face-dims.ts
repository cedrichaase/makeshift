// What a selected face shows (design doc §3.1): its size, as labels beside
// its edges in the viewport.

import { Vector3 } from "three/webgpu";
import type { Rendered } from "./edge-tool";
import { faceExtent, type FaceExtent } from "./measure";
import { formatLiteral } from "./numbers";
import type { Item } from "./selection";
import type { Viewport } from "./viewport";

export interface FaceDimsDeps {
  viewport: Viewport;
  container: HTMLElement;
  rendered(): Rendered | null;
}

export class FaceDims {
  private readonly d: FaceDimsDeps;
  private readonly labels: HTMLElement[];
  private ext: FaceExtent | null = null;

  constructor(d: FaceDimsDeps) {
    this.d = d;
    this.labels = [0, 1].map(() => {
      const l = document.createElement("div");
      l.className = "dim-label";
      l.hidden = true;
      return l;
    });
    d.container.append(...this.labels);
    d.viewport.frameHooks.push(() => this.place());
  }

  /** `busy`: another bar (fillet faces) owns this selection. */
  onSelection(items: Item[], busy: boolean): void {
    const r = this.d.rendered();
    const one = items.length === 1 && items[0].kind === "face" ? items[0] : null;
    const face = one && r ? r.data.meta.faces[one.id] : null;
    if (!face || busy) {
      this.hide();
      return;
    }
    this.ext = face.plane ? faceExtent(r!.data, face.id, face.plane) : null;
    this.render();
    this.place();
  }

  hide(): void {
    this.ext = null;
    for (const l of this.labels) l.hidden = true;
  }

  private render(): void {
    const ext = this.ext;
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
    const ext = this.ext;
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
