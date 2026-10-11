import { describe, expect, it } from "vitest";
import { applyChanges } from "./edge-ops";
import type { NumSpan, SketchShape } from "./mesh";
import { pickShape, planResize, shapeDims } from "./sketch-dims";

/** The span of the `nth` occurrence of `text` in `doc`. */
const span = (doc: string, text: string, value_mm: number, unit_mm = 1, nth = 0): NumSpan => {
  let from = -1;
  for (let i = 0; i <= nth; i++) from = doc.indexOf(text, from + 1);
  return { from, to: from + text.length, value_mm, unit_mm };
};
const id = (p: number) => p;

describe("sizing a sketch shape", () => {
  const doc = "sketch s on: xy\n  rect at: (0, 0) size: (40, 30)\n  circle at: (30, 0) r: 0.5cm\n";
  const rect: SketchShape = {
    kind: "rect",
    center: [0, 0],
    corners: [
      [-20, -15],
      [20, -15],
      [20, 15],
      [-20, 15],
    ],
    size: [span(doc, "40", 40), span(doc, "30", 30)],
  };
  const circle: SketchShape = { kind: "circle", center: [30, 0], r: 5, size: [span(doc, "0.5", 5, 10)], radius: true };

  it("reads the current dimensions", () => {
    expect(shapeDims(rect)).toEqual([40, 30]);
    expect(shapeDims(circle)).toEqual([10]);
  });

  it("rewrites only the literals that change, in their own unit", () => {
    expect(applyChanges(doc, planResize(doc, rect, [25, 30], id)!)).toContain("size: (25, 30)");
    expect(applyChanges(doc, planResize(doc, rect, [12.5, 8], id)!)).toContain("size: (12.5, 8)");
    // a diameter typed for a circle written with `r:` in cm
    expect(applyChanges(doc, planResize(doc, circle, [16], id)!)).toContain("r: 0.8cm");
    expect(planResize(doc, rect, [40, 30], id)).toEqual([]);
  });

  it("refuses when the source changed under the literals", () => {
    const edited = doc.replace("(40, 30)", "(w, 30)");
    expect(planResize(edited, rect, [25, 30], id)).toBeNull();
  });

  it("picks the only shape, or the smallest one under the point", () => {
    expect(pickShape([rect], null)).toBe(0);
    const inner: SketchShape = { kind: "circle", center: [0, 0], r: 3 };
    expect(pickShape([rect, inner], [1, 1])).toBe(1);
    expect(pickShape([rect, inner], [10, 10])).toBe(0);
    expect(pickShape([rect, inner], [50, 50])).toBeNull();
    expect(pickShape([rect, inner], null)).toBeNull();
  });
});
