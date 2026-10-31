// The worst regions of a deviation heatmap, for the list next to the Fix
// panel's findings (concept §3.13): vertices over the tolerance, grouped by
// a coarse grid cell, ranked by how far they are out. Each has the point to
// fly to ("show").

import { mm } from "./heat-ramp";

export interface WorstRegion {
  /** Where the worst vertex of the region is (mm). */
  point: [number, number, number];
  /** Its signed deviation (mm). */
  deviation: number;
  /** Vertices over the tolerance in the region. */
  count: number;
}

/**
 * Group the vertices with |deviation| > `tol` into cells of `cell` mm and
 * return the `limit` worst cells, worst first. Ties keep vertex order, so
 * the list is stable.
 */
export function worstRegions(
  positions: ArrayLike<number>,
  deviation: ArrayLike<number>,
  tol: number,
  cell: number,
  limit = 5,
): WorstRegion[] {
  const cells = new Map<string, WorstRegion>();
  const size = cell > 0 ? cell : 1;
  for (let i = 0; i < deviation.length; i++) {
    const d = deviation[i];
    if (!Number.isFinite(d) || Math.abs(d) <= tol) continue;
    const p: [number, number, number] = [positions[3 * i], positions[3 * i + 1], positions[3 * i + 2]];
    const key = p.map((c) => Math.floor(c / size)).join(",");
    const r = cells.get(key);
    if (!r) cells.set(key, { point: p, deviation: d, count: 1 });
    else {
      r.count++;
      if (Math.abs(d) > Math.abs(r.deviation)) {
        r.deviation = d;
        r.point = p;
      }
    }
  }
  return [...cells.values()].sort((a, b) => Math.abs(b.deviation) - Math.abs(a.deviation)).slice(0, limit);
}

/** One list row: `+0.31mm outside, 12 vertices`. */
export function regionLabel(r: WorstRegion): string {
  const side = r.deviation > 0 ? "outside" : "inside";
  return `${r.deviation > 0 ? "+" : ""}${mm(r.deviation)} ${side}, ${r.count} vertices`;
}

/** The share of vertices within the tolerance (0-1); 1 for none. */
export function withinShare(deviation: ArrayLike<number>, tol: number): number {
  if (!deviation.length) return 1;
  let ok = 0;
  for (let i = 0; i < deviation.length; i++) if (Math.abs(deviation[i]) <= tol) ok++;
  return ok / deviation.length;
}
