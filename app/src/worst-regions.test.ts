import { describe, expect, it } from "vitest";
import { regionLabel, withinShare, worstRegions } from "./worst-regions";

const pos = [0, 0, 0, 0.1, 0, 0, 10, 0, 0, 20, 0, 0, 30, 0, 0];

describe("worstRegions", () => {
  it("groups by cell and ranks worst first, within tolerance left out", () => {
    const dev = [0.4, -0.5, 0.2, 0.01, 0.0];
    const r = worstRegions(pos, dev, 0.05, 5);
    expect(r.map((x) => x.deviation)).toEqual([-0.5, 0.2]);
    expect(r[0].count).toBe(2);
    expect(r[0].point).toEqual([expect.closeTo(0.1, 5), 0, 0]);
  });
  it("honours the limit and skips non-finite values", () => {
    const dev = [NaN, 1, 2, 3, 4];
    expect(worstRegions(pos, dev, 0.05, 5, 2).length).toBe(2);
    expect(worstRegions(pos, dev, 0.05, 5, 9).length).toBe(4);
  });
  it("is empty when everything is within tolerance", () => {
    expect(worstRegions(pos, [0, 0, 0, 0, 0], 0.05, 5)).toEqual([]);
  });
  it("words a region", () => {
    expect(regionLabel({ point: [0, 0, 0], deviation: 0.31, count: 12 })).toBe("+0.31mm outside, 12 vertices");
    expect(regionLabel({ point: [0, 0, 0], deviation: -0.2, count: 1 })).toBe("-0.2mm inside, 1 vertices");
  });
  it("shares within tolerance", () => {
    expect(withinShare([0, 0.1, 0, 0], 0.05)).toBe(0.75);
    expect(withinShare([], 0.05)).toBe(1);
  });
});
