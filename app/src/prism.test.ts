import { describe, expect, it } from "vitest";
import { facePrism } from "./prism";

// A 10 × 10 square at z = 0 as two triangles (face 0), with its vertices
// duplicated as a mesher might, plus one triangle of another face (1).
const square = {
  positions: new Float32Array([0, 0, 0, 10, 0, 0, 10, 10, 0, 0, 0, 0, 10, 10, 0, 0, 10, 0, 0, 0, 0, 0, 0, 5, 0, 10, 0]),
  indices: new Uint32Array([0, 1, 2, 3, 4, 5, 6, 7, 8]),
  faceIds: new Uint32Array([0, 0, 1]),
};

describe("facePrism", () => {
  it("sweeps a face into caps and walls along its boundary only", () => {
    const pos = facePrism(square, 0, { x: 0, y: 0, z: 5 });
    // 2 triangles per cap, 2 per wall, 4 walls (the shared diagonal is not a wall)
    expect(pos.length / 9).toBe(2 + 2 + 4 * 2);
    const zs = new Set<number>();
    for (let i = 2; i < pos.length; i += 3) zs.add(pos[i]);
    expect([...zs].sort()).toEqual([0, 5]);
  });

  it("is empty for a face with no triangles", () => {
    expect(facePrism(square, 7, { x: 0, y: 0, z: 1 }).length).toBe(0);
  });
});
