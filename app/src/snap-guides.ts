// Snap guides on a plane (design doc §5.3), drawn over the model and sized
// in screen pixels: a circle's centre (a ring around a dot) and a radius, a
// centre or quarter line with a mark on each end, a face edge something is
// flush with, a mirror line with the two centres it swaps, and the faint
// helper lines of the face under a dragged sketch. Rebuilt on every move.

import { BufferGeometry, DoubleSide, Float32BufferAttribute, LineBasicMaterial, LineSegments, Mesh, MeshBasicMaterial, Vector3, type Group } from "three/webgpu";
import type { PlaneFrame } from "./mesh";
import type { Guide, P2 } from "./sketch-snap";

const COLOR = 0xffd27f;

/** Replace the guides in `g` (objects tagged `userData.guide`) with `guides` on plane `f`. */
export function drawGuides(g: Group, f: PlaneFrame, guides: Guide[], px: number): void {
  for (const o of [...g.children].filter((o) => o.userData.guide)) {
    g.remove(o);
    (o as Mesh).geometry.dispose();
  }
  if (!guides.length) return;
  const world = (p: P2) =>
    new Vector3(...f.origin)
      .addScaledVector(new Vector3(...f.u), p[0])
      .addScaledVector(new Vector3(...f.v), p[1])
      .addScaledVector(new Vector3(...f.n), 0.1);
  /** Bright lines and dots, and faint ones (helpers). */
  const segs: number[][] = [[], []];
  const tris: number[][] = [[], []];
  const line = (a: P2, b: P2, faint = 0) => {
    for (const w of [world(a), world(b)]) segs[faint].push(w.x, w.y, w.z);
  };
  const dot = (c: P2, r: number, faint = 0) => {
    const n = 12;
    for (let i = 0; i < n; i++) {
      const t0 = (i / n) * 2 * Math.PI;
      const t1 = ((i + 1) / n) * 2 * Math.PI;
      for (const p of [c, [c[0] + r * Math.cos(t0), c[1] + r * Math.sin(t0)], [c[0] + r * Math.cos(t1), c[1] + r * Math.sin(t1)]] as P2[]) {
        const w = world(p);
        tris[faint].push(w.x, w.y, w.z);
      }
    }
  };
  /** Evenly spaced dots about `gap` px apart, one on each end. */
  const dotted = (a: P2, b: P2, gap = 6, faint = 0) => {
    const n = Math.max(1, Math.round(Math.hypot(b[0] - a[0], b[1] - a[1]) / (gap * px)));
    for (let i = 0; i <= n; i++) dot(lerp(a, b, i / n), 1.25 * px, faint);
  };
  const tick = 6 * px;
  /** A short mark across the line a–b at `m`, and a bigger dot on it. */
  const mark = (a: P2, b: P2, m: P2) => {
    const len = Math.hypot(b[0] - a[0], b[1] - a[1]) || 1;
    const across: P2 = [(-(b[1] - a[1]) / len) * tick, ((b[0] - a[0]) / len) * tick];
    line([m[0] - across[0], m[1] - across[1]], [m[0] + across[0], m[1] + across[1]]);
    dot(m, 2.5 * px);
  };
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
    } else if (gd.kind === "axis") {
      dotted(gd.a, gd.b);
      for (const m of [gd.a, gd.b]) mark(gd.a, gd.b, m);
    } else if (gd.kind === "edge") {
      // the edge itself, solid, with a dot on each end
      line(gd.a, gd.b);
      dotted(gd.a, gd.b, 3);
      dot(gd.a, 2.5 * px);
      dot(gd.b, 2.5 * px);
    } else if (gd.kind === "mirror") {
      dotted(gd.a, gd.b);
      // from the other sketch's centre to this one's, crossing the mirror line square
      line(gd.from, gd.to);
      for (const m of [gd.from, gd.to]) mark(gd.from, gd.to, m);
      dot(lerp(gd.from, gd.to, 0.5), 2.5 * px);
    } else {
      dotted(gd.a, gd.b, 10, 1);
    }
  }
  for (const faint of [0, 1]) {
    if (!tris[faint].length && !segs[faint].length) continue;
    const style = { color: COLOR, depthTest: false, transparent: true, opacity: faint ? 0.35 : 1 };
    const dg = new BufferGeometry();
    dg.setAttribute("position", new Float32BufferAttribute(tris[faint], 3));
    const dots = new Mesh(dg, new MeshBasicMaterial({ ...style, side: DoubleSide }));
    const lg = new BufferGeometry();
    lg.setAttribute("position", new Float32BufferAttribute(segs[faint], 3));
    const marks = new LineSegments(lg, new LineBasicMaterial(style));
    for (const o of [dots, marks]) {
      o.renderOrder = faint ? 9 : 10;
      o.userData.guide = true;
      // the self-test counts the guides that show a snap
      if (faint) o.userData.helper = true;
      g.add(o);
    }
  }
}

function lerp(a: P2, b: P2, t: number): P2 {
  return [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
}
