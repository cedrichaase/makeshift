import { describe, expect, it } from "vitest";
import { applyChanges } from "./edge-ops";
import {
  circleFrom,
  freshName,
  insidePolygon,
  planAddShape,
  planNewSketch,
  planSolid,
  rectFrom,
  shapeLine,
  snap,
  solidFor,
  svgStatement,
} from "./sketch-text";

describe("sketch text", () => {
  const body = "body b\n  p = box size: (40, 30, 10)\n";
  it("writes shapes as entity lines", () => {
    expect(shapeLine({ kind: "rect", center: [0, 2.5], size: [10, 6] })).toBe("rect at: (0, 2.5) size: (10, 6)");
    expect(shapeLine({ kind: "circle", center: [-3, 4], d: 5.5 })).toBe("circle at: (-3, 4) d: 5.5");
    expect(freshName("sketch1 x sketch2", "sketch")).toBe("sketch3");
    expect(freshName("mysketch1", "sketch")).toBe("sketch1");
  });
  it("puts a face sketch at the end of the face's body, with a lazy binding", () => {
    const d = "body b\n  box size: (40, 30, 10)\n";
    const plan = planNewSketch(
      d,
      { kind: "face", reference: "box1.top", bindings: [{ at: 9, text: "box1 = " }], appendAt: d.length, indent: "  " },
      "sketch1",
      { kind: "circle", center: [0, 0], d: 6 },
    );
    expect(applyChanges(d, plan)).toBe("body b\n  box1 = box size: (40, 30, 10)\n  sketch sketch1 on: box1.top\n    circle at: (0, 0) d: 6\n");
  });
  it("puts a bed sketch at the end of the file, and its extrude in a new body", () => {
    const s1 = applyChanges(body, planNewSketch(body, { kind: "bed" }, "sketch1", { kind: "rect", center: [50, 0], size: [20, 10] }));
    expect(s1).toBe(`${body}\nsketch sketch1 on: xy\n  rect at: (50, 0) size: (20, 10)\n`);
    const s2 = applyChanges(s1, planSolid(s1, "sketch1", { kind: "extrude", by: 5 }, { kind: "new-body", name: "body1" }));
    expect(s2.endsWith("rect at: (50, 0) size: (20, 10)\n\nbody body1\n  extrude sketch1 by: 5\n")).toBe(true);
  });
  it("adds shapes to an open sketch and cuts it in its body", () => {
    const d = `${body}  sketch s on: p.top\n    rect at: (0, 0) size: (4, 4)\n`;
    const d2 = applyChanges(d, planAddShape(d, d.length, "    ", { kind: "circle", center: [10, 0], d: 3 }));
    expect(d2.endsWith("    rect at: (0, 0) size: (4, 4)\n    circle at: (10, 0) d: 3\n")).toBe(true);
    const d3 = applyChanges(d2, planSolid(d2, "s", { kind: "cut", depth: "through" }, { kind: "body", appendAt: d2.length, indent: "  " }));
    expect(d3.endsWith("  cut s depth: through\n")).toBe(true);
  });
  it("maps a drag to extrude, cut or through", () => {
    expect(solidFor(4.2, 0.5, true, 10)).toEqual({ kind: "extrude", by: 4 });
    expect(solidFor(-3.1, 0.5, true, 10)).toEqual({ kind: "cut", depth: 3 });
    expect(solidFor(-10.2, 0.5, true, 10)).toEqual({ kind: "cut", depth: "through" });
    expect(solidFor(-3, 0.5, false, 10)).toBeNull(); // nothing to cut on the bed
    expect(solidFor(0.2, 0.5, true, 10)).toBeNull();
  });
  it("builds shapes from drags and picks regions", () => {
    expect(rectFrom([10, 0], [0, 6], 0.5)).toEqual({ kind: "rect", center: [5, 3], size: [10, 6] });
    expect(rectFrom([0, 0], [10, 0.2], 0.5)).toBeNull();
    expect(circleFrom([0, 0], [3, 4], 1, 0.5)).toEqual({ kind: "circle", center: [0, 0], d: 10 });
    expect(snap(2.26, 0.5)).toBe(2.5);
    expect(snap(-0.2, 0.5)).toBe(0);
    const sq: [number, number][] = [[0, 0], [10, 0], [10, 10], [0, 10]];
    expect(insidePolygon([5, 5], sq)).toBe(true);
    expect(insidePolygon([15, 5], sq)).toBe(false);
  });
  it("imports an SVG at its own size unless that is implausible", () => {
    expect(svgStatement('"logo.svg"', [30, 20])).toBe('svg "logo.svg"');
    // a 24 px icon: 6.35 mm is kept; a 1000 px poster is scaled down by its longer side
    expect(svgStatement('"icon.svg"', [6.35, 6.35])).toBe('svg "icon.svg"');
    expect(svgStatement('"poster.svg"', [264.6, 400])).toBe('svg "poster.svg" h: 50');
    expect(svgStatement('"dot.svg"', [1, 0.5])).toBe('svg "dot.svg" w: 50');
  });
});
