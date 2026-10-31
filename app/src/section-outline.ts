// Section view (concept §3.13): the outline where a clipping plane cuts a
// triangle mesh, as line segments, computed here from the mesh the viewport
// already has (simpler and more robust than asking the kernel for section
// loops, and it follows the plane while it is dragged). The clipping itself
// is three.js's `clippingPlanes`; this draws the cut's outline on top.

export type Vec3 = [number, number, number];

/** The plane `normal · p = offset`. The side with `normal · p > offset` is cut away. */
export interface SectionPlane {
  normal: Vec3;
  offset: number;
}

export type Axis = "x" | "y" | "z";

/** The plane perpendicular to `axis` at `offset` mm; `flip` keeps the other side. */
export function axisPlane(axis: Axis, offset: number, flip = false): SectionPlane {
  const n: Vec3 = [0, 0, 0];
  n["xyz".indexOf(axis)] = flip ? -1 : 1;
  return { normal: n, offset: flip ? -offset : offset };
}

/**
 * The segments where `plane` cuts the triangles (`positions` xyz triples,
 * `indices` triples), six floats each: x0 y0 z0 x1 y1 z1. Triangles that only
 * touch the plane at a vertex or lie in it give nothing, so a face lying
 * exactly in the plane draws no outline of its own (its neighbours do).
 */
export function planeSection(positions: ArrayLike<number>, indices: ArrayLike<number>, plane: SectionPlane): Float32Array {
  const out: number[] = [];
  const [nx, ny, nz] = plane.normal;
  const dist = (i: number) => nx * positions[3 * i] + ny * positions[3 * i + 1] + nz * positions[3 * i + 2] - plane.offset;
  const eps = 1e-9;
  const cross = (a: number, b: number, da: number, db: number): Vec3 => {
    const t = da / (da - db);
    return [0, 1, 2].map((k) => positions[3 * a + k] + t * (positions[3 * b + k] - positions[3 * a + k])) as Vec3;
  };
  for (let t = 0; t + 2 < indices.length; t += 3) {
    const v = [indices[t], indices[t + 1], indices[t + 2]];
    const d = v.map(dist);
    const pts: Vec3[] = [];
    for (let e = 0; e < 3; e++) {
      const [a, b] = [e, (e + 1) % 3];
      const [da, db] = [d[a], d[b]];
      // a vertex on the plane counts once (from the edge that starts there)
      if (Math.abs(da) <= eps) {
        pts.push([positions[3 * v[a]], positions[3 * v[a] + 1], positions[3 * v[a] + 2]]);
      } else if (Math.abs(db) > eps && da < 0 !== db < 0) {
        pts.push(cross(v[a], v[b], da, db));
      }
    }
    if (d.every((x) => Math.abs(x) <= eps)) continue; // lies in the plane
    if (pts.length === 2 && (pts[0][0] !== pts[1][0] || pts[0][1] !== pts[1][1] || pts[0][2] !== pts[1][2])) {
      out.push(...pts[0], ...pts[1]);
    }
  }
  return new Float32Array(out);
}

/** The range of `offset` that cuts a box along `axis`: [min, max] of its extent. */
export function sectionRange(min: Vec3, max: Vec3, axis: Axis): [number, number] {
  const i = "xyz".indexOf(axis);
  return [min[i], max[i]];
}
