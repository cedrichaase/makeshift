// Sizes shown for a selection (design doc §3.1): a flat face's extent in its
// own plane, an edge's length. Measured on the tessellation, so they are
// display values, not the numbers in the code.

import type { MeshData, PlaneFrame } from "./mesh";

type V3 = [number, number, number];

export interface FaceExtent {
  /** Extent along the plane's u and v (mm). */
  w: number;
  h: number;
  /** Corners of the (u, v) bounding box in world space: bottom left, bottom right, top right, top left. */
  corners: [V3, V3, V3, V3];
  center: V3;
  /** Every boundary edge is a circle and the box is square: a disc or a ring, shown as ⌀. */
  round: boolean;
}

/** The bounding box of a flat face in its own plane; null if it has no triangles. */
export function faceExtent(d: MeshData, face: number, f: PlaneFrame): FaceExtent | null {
  let u0 = Infinity;
  let u1 = -Infinity;
  let v0 = Infinity;
  let v1 = -Infinity;
  for (let t = 0; t < d.faceIds.length; t++) {
    if (d.faceIds[t] !== face) continue;
    for (let k = 0; k < 3; k++) {
      const i = d.indices[t * 3 + k] * 3;
      const p: V3 = [d.positions[i] - f.origin[0], d.positions[i + 1] - f.origin[1], d.positions[i + 2] - f.origin[2]];
      const u = dot(p, f.u);
      const v = dot(p, f.v);
      u0 = Math.min(u0, u);
      u1 = Math.max(u1, u);
      v0 = Math.min(v0, v);
      v1 = Math.max(v1, v);
    }
  }
  if (u0 > u1) return null;
  const at = (u: number, v: number): V3 => [0, 1, 2].map((k) => f.origin[k] + f.u[k] * u + f.v[k] * v) as V3;
  const w = u1 - u0;
  const h = v1 - v0;
  const edges = (d.meta.edges ?? []).filter((e) => !e.seam && e.faces.includes(face));
  const round = edges.length > 0 && edges.every((e) => e.curve === "circle") && Math.abs(w - h) <= 0.01 * Math.max(w, h);
  return {
    w,
    h,
    corners: [at(u0, v0), at(u1, v0), at(u1, v1), at(u0, v1)],
    center: at((u0 + u1) / 2, (v0 + v1) / 2),
    round,
  };
}

/** Length of an edge from its segments (mm), and whether it closes on itself (a full circle). */
export function edgeLength(d: MeshData, segs: number[]): { length: number; closed: boolean } {
  let length = 0;
  for (const s of segs) {
    const o = s * 6;
    length += Math.hypot(d.edgePoints[o + 3] - d.edgePoints[o], d.edgePoints[o + 4] - d.edgePoints[o + 1], d.edgePoints[o + 5] - d.edgePoints[o + 2]);
  }
  if (!segs.length) return { length, closed: false };
  // Closed when every end point is shared by exactly two segment ends.
  const key = (o: number) => `${d.edgePoints[o].toFixed(4)},${d.edgePoints[o + 1].toFixed(4)},${d.edgePoints[o + 2].toFixed(4)}`;
  const ends = new Map<string, number>();
  for (const s of segs) for (const o of [s * 6, s * 6 + 3]) ends.set(key(o), (ends.get(key(o)) ?? 0) + 1);
  return { length, closed: [...ends.values()].every((n) => n % 2 === 0) };
}

function dot(a: V3, b: V3): number {
  return a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
}
