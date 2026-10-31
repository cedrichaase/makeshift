import { describe, expect, it } from "vitest";
import { axisPlane, planeSection, sectionRange } from "./section-outline";

// a unit cube 0..1, 12 triangles, 8 shared vertices
const P = [0, 0, 0, 1, 0, 0, 1, 1, 0, 0, 1, 0, 0, 0, 1, 1, 0, 1, 1, 1, 1, 0, 1, 1];
const I = [0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 1, 2, 6, 1, 6, 5, 2, 3, 7, 2, 7, 6, 3, 0, 4, 3, 4, 7];

function length(seg: Float32Array): number {
  let l = 0;
  for (let i = 0; i < seg.length; i += 6) l += Math.hypot(seg[i + 3] - seg[i], seg[i + 4] - seg[i + 1], seg[i + 5] - seg[i + 2]);
  return l;
}

describe("planeSection", () => {
  it("cuts a cube through the middle: a square outline of perimeter 4", () => {
    const s = planeSection(P, I, axisPlane("z", 0.5));
    expect(length(s)).toBeCloseTo(4, 5);
    for (let i = 2; i < s.length; i += 3) expect(s[i]).toBeCloseTo(0.5, 6);
  });
  it("is empty when the plane misses the mesh", () => {
    expect(planeSection(P, I, axisPlane("z", 3)).length).toBe(0);
    expect(planeSection(P, I, axisPlane("x", -1)).length).toBe(0);
  });
  it("gives the same outline from either side (flip)", () => {
    const a = planeSection(P, I, axisPlane("x", 0.25));
    const b = planeSection(P, I, axisPlane("x", 0.25, true));
    expect(length(a)).toBeCloseTo(length(b), 6);
  });
  it("does not draw a face that lies in the plane, its neighbours do", () => {
    const s = planeSection(P, I, axisPlane("z", 0));
    // bottom lies in the plane: nothing from it; the sides only touch it with an edge each
    // (vertices on the plane, other vertex above), which counts once per side triangle
    expect(length(s)).toBeCloseTo(4, 5);
  });
  it("ignores a truncated index list", () => {
    expect(planeSection(P, [0, 1], axisPlane("z", 0.5)).length).toBe(0);
  });
  it("ranges over the box along the axis", () => {
    expect(sectionRange([0, 1, 2], [3, 4, 5], "y")).toEqual([1, 4]);
  });
});
