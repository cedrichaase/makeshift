import { describe, expect, it } from "vitest";
import { applyChanges } from "./edge-ops";
import {
  circleFrom,
  defaultTip,
  freshName,
  insidePolygon,
  planAddShape,
  planNewSketch,
  planSolid,
  quarterTip,
  rectFrom,
  shapeLine,
  snap,
  solidFor,
  svgStatement,
  teardropFrom,
  teardropOutline,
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
  it("writes teardrops, with `tip:` only when it isn't +v", () => {
    expect(shapeLine({ kind: "teardrop", center: [0, 12.5], d: 8, tip: 90 })).toBe("teardrop at: (0, 12.5) d: 8");
    expect(shapeLine({ kind: "teardrop", center: [-3, 4], d: 5, tip: 0 })).toBe("teardrop at: (-3, 4) d: 5 tip: 0deg");
    expect(shapeLine({ kind: "teardrop", center: [0, 0], d: 3, tip: -90 })).toBe("teardrop at: (0, 0) d: 3 tip: -90deg");
    expect(teardropFrom([0, 0], [3, 4], 1, 0.5, 180)).toEqual({ kind: "teardrop", center: [0, 0], d: 10, tip: 180 });
    expect(teardropFrom([0, 0], [0.1, 0], 1, 0.5, 90)).toBeNull();
  });
  it("points a teardrop by quarter turns: along a drag, or up in the world", () => {
    expect([quarterTip([5, 1]), quarterTip([-1, 5]), quarterTip([-5, -1]), quarterTip([1, -5]), quarterTip([0, 0])]).toEqual([0, 90, 180, -90, 90]);
    // the bed and other planes facing up: +v
    expect(defaultTip([1, 0, 0], [0, 1, 0])).toBe(90);
    // xz (v is +z), yz, and a side face whose u is up or v down
    expect(defaultTip([1, 0, 0], [0, 0, 1])).toBe(90);
    expect(defaultTip([0, 0, 1], [1, 0, 0])).toBe(0);
    expect(defaultTip([1, 0, 0], [0, 0, -1])).toBe(-90);
    // a face tilted 30deg from the bed still leans up along v
    expect(defaultTip([1, 0, 0], [0, Math.cos(Math.PI / 6), Math.sin(Math.PI / 6)])).toBe(90);
  });
  it("outlines a teardrop: a circle drawn out to a point r / sin(45deg) away", () => {
    const pts = teardropOutline([1, 2], 8, 90, 45, 48);
    expect(pts[pts.length - 1]).toEqual(pts[0]);
    const tip = pts[pts.length - 2];
    expect(tip[0]).toBeCloseTo(1);
    expect(tip[1]).toBeCloseTo(2 + 4 * Math.SQRT2);
    // the arc's points are on the circle, its ends where the sides touch it (45deg off the tip)
    for (const p of pts.slice(0, -2)) expect(Math.hypot(p[0] - 1, p[1] - 2)).toBeCloseTo(4);
    expect(pts[0][0]).toBeCloseTo(1 - 4 * Math.SQRT1_2);
    expect(pts[48][0]).toBeCloseTo(1 + 4 * Math.SQRT1_2);
    // the sides are tangent: perpendicular to the radius where they touch
    const [a, c] = [pts[0], [1, 2]];
    expect((tip[0] - a[0]) * (a[0] - c[0]) + (tip[1] - a[1]) * (a[1] - c[1])).toBeCloseTo(0);
    // nothing reaches below the circle
    expect(Math.min(...pts.map((p) => p[1]))).toBeCloseTo(-2);
  });
});
