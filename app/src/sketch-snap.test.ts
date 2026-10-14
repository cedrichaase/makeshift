import { describe, expect, it } from "vitest";
import { applyChanges } from "./edge-ops";
import type { PlaneFrame, SketchRow } from "./mesh";
import { classify, coplanar, loops, planMove, planTransform, sketchCenter, sketchTargets, snapCenter, type P2, type SnapTarget } from "./sketch-snap";

const XY: PlaneFrame = { origin: [0, 0, 0], u: [1, 0, 0], v: [0, 1, 0], n: [0, 0, 1] };
const rect = (label: string, cx: number, cy: number, w: number, h: number): SnapTarget => ({
  kind: "rect",
  label,
  c: [cx, cy],
  corners: [
    [cx - w / 2, cy - h / 2],
    [cx + w / 2, cy - h / 2],
    [cx + w / 2, cy + h / 2],
    [cx - w / 2, cy + h / 2],
  ],
});
const circle = (c: P2, r: number): P2[] => Array.from({ length: 24 }, (_, i) => [c[0] + r * Math.cos((i / 24) * 2 * Math.PI), c[1] + r * Math.sin((i / 24) * 2 * Math.PI)]);

describe("centring snap", () => {
  const face = rect("b.top", 0, 0, 40, 30);
  const hole: SnapTarget = { kind: "circle", label: "hole in b.top", c: [10, 5], r: 3 };

  it("snaps onto a centre and shows a radius for a circle, both centre lines for a rectangle", () => {
    expect(snapCenter([10.4, 4.8], [face, hole], 1)).toEqual({ p: [10, 5], guides: [{ kind: "radius", c: [10, 5], r: 3 }], on: ["hole in b.top"] });
    const s = snapCenter([0.5, -0.5], [face, hole], 1);
    expect(s.p).toEqual([0, 0]);
    expect(s.guides).toEqual([
      { kind: "axis", a: [0, -15], b: [0, 15] },
      { kind: "axis", a: [20, 0], b: [-20, 0] },
    ]);
  });

  it("snaps onto one centre line, keeping the other coordinate", () => {
    const s = snapCenter([0.6, 9], [face], 1);
    expect(s.p).toEqual([0, 9]);
    expect(s.guides).toEqual([{ kind: "axis", a: [0, -15], b: [0, 15] }]);
    expect(s.on).toEqual(["b.top"]);
  });

  it("combines centre lines of different rectangles", () => {
    const other = rect("sketch2", 2, 7, 10, 4);
    const s = snapCenter([0.4, 7.5], [face, other], 1);
    expect(s.p[0]).toBeCloseTo(0);
    expect(s.p[1]).toBeCloseTo(7);
    expect(s.on).toEqual(["b.top", "sketch2"]);
  });

  it("only snaps to a rectangle's centre line inside it, and not beyond the tolerance", () => {
    const small = rect("sketch2", 0, 0, 6, 4);
    expect(snapCenter([0.3, 10], [small], 1).guides).toEqual([]);
    expect(snapCenter([1.5, 1.5], [small], 1)).toEqual({ p: [1.5, 1.5], guides: [], on: [] });
  });

  it("handles rotated rectangles", () => {
    const k = Math.SQRT1_2;
    const diamond: SnapTarget = { kind: "rect", label: "r", c: [0, 0], corners: [[0, -10 * k * 2], [10 * k * 2, 0], [0, 10 * k * 2], [-10 * k * 2, 0]] };
    const s = snapCenter([3.3, 2.7], [diamond], 1);
    expect(s.p[0]).toBeCloseTo(3);
    expect(s.p[1]).toBeCloseTo(3);
  });
});

describe("face outlines", () => {
  it("chains segments into loops and classifies rectangles and circles", () => {
    const sq: P2[] = [[0, 0], [10, 0], [20, 0], [20, 10], [0, 10]]; // a split edge
    const segs = (p: P2[]) => p.map((a, i) => [a, p[(i + 1) % p.length]] as [P2, P2]);
    const ring = circle([5, 5], 2);
    const ls = loops([...segs(sq), ...segs(ring).reverse()]);
    expect(ls.length).toBe(2);
    expect(classify(ls[0], "f")).toMatchObject({ kind: "rect", c: [10, 5] });
    const c = classify(ls[1], "f");
    expect(c?.kind).toBe("circle");
    expect(c?.c[0]).toBeCloseTo(5);
    expect(c && c.kind === "circle" && c.r).toBeCloseTo(2, 1);
  });

  it("rejects shapes that can't be centred on", () => {
    const l: P2[] = [[0, 0], [10, 0], [10, 5], [5, 5], [5, 10], [0, 10]];
    expect(classify(l, "f")).toBeNull();
    const kite: P2[] = [[0, 0], [10, 2], [12, 12], [2, 10]];
    expect(classify(kite, "f")).toBeNull();
  });

  it("knows coplanar frames and maps other sketches' shapes into this one", () => {
    const up: PlaneFrame = { origin: [5, 5, 0], u: [0, 1, 0], v: [-1, 0, 0], n: [0, 0, 1] };
    expect(coplanar(XY, up)).toBe(true);
    expect(coplanar(XY, { ...up, n: [0, 0, -1] })).toBe(false);
    expect(coplanar(XY, { ...up, origin: [0, 0, 1] })).toBe(false);
    const row = (name: string, frame: PlaneFrame, shapes: SketchRow["shapes"]): SketchRow => ({
      name,
      body: null,
      span: { from: 0, to: 0 },
      append_at: 0,
      indent: "  ",
      frame,
      regions: [],
      repeated: false,
      shapes,
    });
    const self = row("a", XY, []);
    const t = sketchTargets([self, row("b", up, [{ kind: "circle", center: [1, 2], r: 3 }])], self, XY);
    expect(t).toEqual([{ kind: "circle", label: "b", c: [3, 6], r: 3 }]);
  });

  it("centres a sketch on its only shape, or the middle of its regions", () => {
    const base = { name: "s", body: null, span: { from: 0, to: 0 }, append_at: 0, indent: "", frame: XY, repeated: false };
    expect(sketchCenter({ ...base, regions: [], shapes: [{ kind: "circle", center: [1, 2], r: 1 }] })).toEqual([1, 2]);
    const regions = [{ outer: [[0, 0], [10, 0], [10, 4], [0, 4]] as P2[], holes: [] }];
    expect(sketchCenter({ ...base, regions, shapes: [] })).toEqual([5, 2]);
  });
});

describe("move plan", () => {
  const id = (p: number) => p;
  it("shifts literals in their own unit and writes a missing at:", () => {
    const doc = "sketch s on: xy\n  rect at: (-2, 1cm) size: (4, 4)\n  circle d: 10\n";
    const x = doc.indexOf("-2");
    const y = doc.indexOf("1cm");
    const ins = doc.indexOf(" d: 10");
    const plan = planMove(
      doc,
      [
        { x: { from: x, to: x + 2, value_mm: -2, unit_mm: 1 }, y: { from: y, to: y + 1, value_mm: 10, unit_mm: 10 }, insert: false },
        { x: { from: ins, to: ins, value_mm: 0, unit_mm: 1 }, y: { from: ins, to: ins, value_mm: 0, unit_mm: 1 }, insert: true },
      ],
      [2, 5.5],
      id,
    );
    expect(applyChanges(doc, plan!)).toBe("sketch s on: xy\n  rect at: (0, 1.55cm) size: (4, 4)\n  circle at: (2, 5.5) d: 10\n");
  });

  it("leaves an unchanged axis alone and refuses a literal edited since the render", () => {
    const doc = "sketch s on: xy\n  circle at: (3, 4) d: 2\n";
    const at = doc.indexOf("3");
    const edit = { x: { from: at, to: at + 1, value_mm: 3, unit_mm: 1 }, y: { from: at + 3, to: at + 4, value_mm: 4, unit_mm: 1 }, insert: false };
    expect(planMove(doc, [edit], [0, 1], id)).toEqual([{ from: at + 3, to: at + 4, insert: "5" }]);
    expect(planMove(doc.replace("(3, 4)", "(w, 4)"), [edit], [1, 0], id)).toBeNull();
  });
});

describe("turn and scale plan", () => {
  const id = (p: number) => p;
  const span = (doc: string, text: string, value_mm: number, unit_mm = 1, nth = 0) => {
    let from = -1;
    for (let i = 0; i <= nth; i++) from = doc.indexOf(text, from + 1);
    return { from, to: from + text.length, value_mm, unit_mm };
  };
  const base = { name: "s", body: null, span: { from: 0, to: 0 }, append_at: 0, indent: "", frame: XY, repeated: false, regions: [] };
  const doc = "sketch s on: xy\n  rect at: (10, 0) size: (20, 10) angle: 15deg\n  circle d: 4\n";
  const at = doc.indexOf(" d: 4");
  const row: SketchRow = {
    ...base,
    moves: [
      { x: span(doc, "10", 10), y: span(doc, "0", 0, 1, 1), insert: false },
      { x: { from: at, to: at, value_mm: 0, unit_mm: 1 }, y: { from: at, to: at, value_mm: 0, unit_mm: 1 }, insert: true },
    ],
    turns: [{ lit: span(doc, "15", 15), insert: null }],
    scales: [
      { lit: span(doc, "20", 20), insert: null },
      { lit: span(doc, "10", 10, 1, 1), insert: null },
      { lit: span(doc, "4", 4), insert: null },
    ],
  };

  it("turns points and angles about the pivot", () => {
    const plan = planTransform(doc, row, { c: [0, 0], deg: 90, s: 1 }, id);
    expect(applyChanges(doc, plan as never)).toBe("sketch s on: xy\n  rect at: (0, 10) size: (20, 10) angle: 105deg\n  circle d: 4\n");
  });

  it("scales points and lengths, and writes a missing at: when the origin moves", () => {
    const plan = planTransform(doc, row, { c: [10, 0], deg: 0, s: 1.5 }, id);
    expect(applyChanges(doc, plan as never)).toBe("sketch s on: xy\n  rect at: (10, 0) size: (30, 15) angle: 15deg\n  circle at: (-5, 0) d: 6\n");
  });

  it("inserts a missing angle or width", () => {
    const d2 = 'sketch s on: xy\n  svg "a.svg" at: (0, 0)\n';
    const end = d2.indexOf(")\n") + 1;
    const r2: SketchRow = {
      ...base,
      moves: [{ x: span(d2, "0", 0), y: span(d2, "0", 0, 1, 1), insert: false }],
      turns: [{ lit: { from: end, to: end, value_mm: 0, unit_mm: 1 }, insert: "angle" }],
      scales: [{ lit: { from: end, to: end, value_mm: 12.5, unit_mm: 1 }, insert: "w" }],
    };
    const plan = planTransform(d2, r2, { c: [0, 0], deg: -30, s: 2 }, id);
    expect(applyChanges(d2, plan as never)).toBe('sketch s on: xy\n  svg "a.svg" at: (0, 0) w: 25 angle: -30deg\n');
  });

  it("refuses with the sketch's note, or null when the text changed", () => {
    expect(planTransform(doc, { ...row, turn_note: "no turning" }, { c: [0, 0], deg: 15, s: 1 }, id)).toEqual({ note: "no turning" });
    expect(planTransform(doc, { ...row, turn_note: "no turning" }, { c: [0, 0], deg: 0, s: 2 }, id)).not.toHaveProperty("note");
    expect(planTransform(doc.replace("(10, 0)", "(w, 0)"), row, { c: [0, 0], deg: 15, s: 1 }, id)).toBeNull();
  });
});
