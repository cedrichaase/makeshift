// The volume a planar face sweeps when pushed or pulled: the quick stand-in
// for the push/pull ghost until the candidate render arrives.

import type { MeshData } from "./mesh";

/**
 * Triangle soup (xyz per vertex) of the solid a planar face sweeps when
 * moved by `offset`: the face's triangles at both ends, joined by walls
 * along its boundary.
 */
export function facePrism(
  data: Pick<MeshData, "positions" | "indices" | "faceIds">,
  face: number,
  offset: { x: number; y: number; z: number },
): Float32Array {
  const pos: number[] = [];
  const at = (i: number) => [data.positions[i * 3], data.positions[i * 3 + 1], data.positions[i * 3 + 2]];
  const moved = (p: number[]) => [p[0] + offset.x, p[1] + offset.y, p[2] + offset.z];
  // Boundary edges belong to one triangle of the face. Vertices may be
  // duplicated, so they are matched by position.
  const key = (p: number[]) => p.map((c) => Math.round(c * 1e4)).join(",");
  const boundary = new Map<string, [number[], number[]] | null>();
  for (let t = 0; t < data.faceIds.length; t++) {
    if (data.faceIds[t] !== face) continue;
    const tri = [0, 1, 2].map((k) => at(data.indices[t * 3 + k]));
    pos.push(...tri.flat(), ...tri.map(moved).flat());
    for (let k = 0; k < 3; k++) {
      const [a, b] = [tri[k], tri[(k + 1) % 3]];
      const [ka, kb] = [key(a), key(b)];
      const edge = ka < kb ? `${ka}|${kb}` : `${kb}|${ka}`;
      boundary.set(edge, boundary.has(edge) ? null : [a, b]);
    }
  }
  for (const seg of boundary.values()) {
    if (!seg) continue;
    const [a, b] = seg;
    const [a2, b2] = [moved(a), moved(b)];
    pos.push(...a, ...b, ...b2, ...a, ...b2, ...a2);
  }
  return new Float32Array(pos);
}
