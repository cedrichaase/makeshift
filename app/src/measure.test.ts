import { describe, expect, it } from "vitest";
import { edgeLength, faceExtent } from "./measure";
import type { MeshData, MeshMeta } from "./mesh";

const meta = (edges: MeshMeta["edges"] = []): MeshMeta =>
  ({ source_kind: "", ok: true, stale: false, faces: [], edges, diagnostics: [], eval_us: 0, render_us: 0 }) as MeshMeta;

/** A 40 × 20 rectangle at z = 5 as face 0, plus a stray triangle of face 1. */
function rectMesh(edges: MeshMeta["edges"] = []): MeshData {
  const positions = new Float32Array([-20, -10, 5, 20, -10, 5, 20, 10, 5, -20, 10, 5, 0, 0, 0, 1, 0, 0, 0, 1, 0]);
  return {
    positions,
    normals: new Float32Array(positions.length),
    indices: new Uint32Array([0, 1, 2, 0, 2, 3, 4, 5, 6]),
    faceIds: new Uint32Array([0, 0, 1]),
    edgePoints: new Float32Array([0, 0, 0, 3, 4, 0, 3, 4, 0, 3, 4, 12]),
    edgeIds: new Uint32Array([0, 0]),
    meta: meta(edges),
    byteLength: 0,
  };
}

describe("faceExtent", () => {
  it("measures a face in its own plane", () => {
    const top = { origin: [0, 0, 5], u: [1, 0, 0], v: [0, 1, 0], n: [0, 0, 1] } as const;
    const e = faceExtent(rectMesh(), 0, { ...top, origin: [...top.origin], u: [...top.u], v: [...top.v], n: [...top.n] })!;
    expect(e.w).toBeCloseTo(40);
    expect(e.h).toBeCloseTo(20);
    expect(e.center).toEqual([0, 0, 5]);
    expect(e.corners[0]).toEqual([-20, -10, 5]);
    expect(e.round).toBe(false);
    // a rotated frame swaps the sides
    const e2 = faceExtent(rectMesh(), 0, { origin: [0, 0, 5], u: [0, 1, 0], v: [-1, 0, 0], n: [0, 0, 1] })!;
    expect(e2.w).toBeCloseTo(20);
    expect(e2.h).toBeCloseTo(40);
    expect(faceExtent(rectMesh(), 7, { origin: [0, 0, 0], u: [1, 0, 0], v: [0, 1, 0], n: [0, 0, 1] })).toBeNull();
  });
});

describe("edgeLength", () => {
  it("sums segments and tells open from closed", () => {
    const m = rectMesh();
    expect(edgeLength(m, [0, 1])).toEqual({ length: 17, closed: false });
    const ring = { ...m, edgePoints: new Float32Array([0, 0, 0, 1, 0, 0, 1, 0, 0, 0, 1, 0, 0, 1, 0, 0, 0, 0]) };
    const r = edgeLength(ring, [0, 1, 2]);
    expect(r.closed).toBe(true);
    expect(r.length).toBeCloseTo(2 + Math.SQRT2);
  });
});
