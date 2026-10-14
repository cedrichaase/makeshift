import { describe, expect, it } from "vitest";
import { applyChanges } from "./edge-ops";
import type { PlaneFrame, SketchRow } from "./mesh";
import {
  classify,
  coplanar,
  faceGeom,
  loops,
  planMove,
  planTransform,
  sameShape,
  sceneFrom,
  shapeSig,
  sketchCenter,
  sketchTargets,
  snapCenter,
  snapSketch,
  straightRun,
  type FaceLoops,
  type Mover,
  type P2,
  type SnapScene,
  type SnapTarget,
} from "./sketch-snap";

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
    expect(snapCenter([10.4, 4.8], [face, hole], 1)).toEqual({ p: [10, 5], guides: [{ kind: "radius", c: [10, 5], r: 3 }], on: ["centred on hole in b.top"], helpers: [] });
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
    expect(s.on).toEqual(["centred on b.top"]);
  });

  it("combines centre lines of different rectangles", () => {
    const other = rect("sketch2", 2, 7, 10, 4);
    const s = snapCenter([0.4, 7.5], [face, other], 1);
    expect(s.p[0]).toBeCloseTo(0);
    expect(s.p[1]).toBeCloseTo(7);
    expect(s.on).toEqual(["centred on b.top", "centred on sketch2"]);
  });

  it("only snaps to a rectangle's centre line inside it, and not beyond the tolerance", () => {
    const small = rect("sketch2", 0, 0, 6, 4);
    expect(snapCenter([0.3, 10], [small], 1).guides).toEqual([]);
    expect(snapCenter([1.5, 1.5], [small], 1)).toEqual({ p: [1.5, 1.5], guides: [], on: [], helpers: [] });
  });

  it("handles rotated rectangles", () => {
    const k = Math.SQRT1_2;
    const diamond: SnapTarget = { kind: "rect", label: "r", c: [0, 0], corners: [[0, -10 * k * 2], [10 * k * 2, 0], [0, 10 * k * 2], [-10 * k * 2, 0]] };
    const s = snapCenter([3.3, 2.7], [diamond], 1);
    expect(s.p[0]).toBeCloseTo(3);
    expect(s.p[1]).toBeCloseTo(3);
  });
});

describe("face snaps", () => {
  const box = (x0: number, y0: number, x1: number, y1: number): P2[] => [
    [x0, y0],
    [x1, y0],
    [x1, y1],
    [x0, y1],
  ];
  const sides = (p: P2[]) => p.map((a, i) => [a, p[(i + 1) % p.length]] as [P2, P2]);
  const top: FaceLoops = { label: "b.top", outer: box(0, 0, 100, 60), holes: [], straight: sides(box(0, 0, 100, 60)) };
  /** A w × h rectangle sketch centred at `c`. */
  const mover = (c: P2, w: number, h: number): Mover => {
    const outline = box(c[0] - w / 2, c[1] - h / 2, c[0] + w / 2, c[1] + h / 2);
    return { c0: c, outline, shape: shapeSig([{ outer: outline, holes: [] }], c) };
  };
  const scene = (partners: SnapScene["partners"] = []): SnapScene => ({ targets: [], faces: [faceGeom(top)], partners });

  it("finds a face's box, axes and which side of each edge its material is on", () => {
    const g = faceGeom(top);
    expect(g.c).toEqual([50, 30]);
    expect(g.axes).toEqual([
      [1, 0],
      [-0, 1],
    ]);
    expect(g.half).toEqual([50, 30]);
    const bottom = g.edges.find((e) => e.a[1] === 0 && e.b[1] === 0)!;
    expect(bottom.out[1]).toBe(-1);
    // a hole's edges face into the hole
    const holed = faceGeom({ ...top, holes: [box(40, 20, 60, 40)], straight: [...top.straight, ...sides(box(40, 20, 60, 40))] });
    const rim = holed.edges.find((e) => e.a[0] === 40 && e.b[0] === 40)!;
    expect(rim.out[0]).toBe(1);
  });

  it("puts a sketch flush with the face's edge, its own side touching it", () => {
    const s = snapSketch([10.6, 38], mover([30, 30], 20, 10), scene(), 1);
    expect(s.p).toEqual([10, 38]);
    expect(s.on).toEqual(["flush with an edge of b.top"]);
    expect(s.guides).toEqual([{ kind: "edge", a: [0, 60], b: [0, 0] }]);
  });

  it("combines an edge with a quarter line, and shows the face's lines while dragging", () => {
    const s = snapSketch([89.5, 44.6], mover([30, 30], 20, 10), scene(), 1);
    expect(s.p[0]).toBeCloseTo(90);
    expect(s.p[1]).toBeCloseTo(45);
    expect(s.on).toEqual(["on a quarter line of b.top", "flush with an edge of b.top"]);
    // two centre lines, and quarter lines both ways: 20 × 10 fits twice in 100 × 60
    expect(s.helpers.length).toBe(6);
  });

  it("only offers quarter lines across which the sketch fits twice", () => {
    const wide = mover([50, 30], 60, 10);
    expect(snapSketch([25.5, 37], wide, scene(), 1).on).toEqual([]);
    expect(snapSketch([37, 15.4], wide, scene(), 1)).toMatchObject({ p: [37, 15], on: ["on a quarter line of b.top"] });
    expect(snapSketch([37, 37], wide, scene(), 1).helpers.length).toBe(4);
  });

  it("mirrors an identical sketch across the face's centre lines", () => {
    const other = mover([20, 15], 20, 10);
    const partner = { label: "s1", c: other.c0, shape: other.shape! };
    const m = mover([60, 50], 20, 10);
    const s = snapSketch([79.4, 15.5], m, scene([partner]), 1);
    expect(s.p).toEqual([80, 15]);
    expect(s.on).toEqual(["mirroring s1 across b.top"]);
    expect(s.guides).toEqual([{ kind: "mirror", a: [50, 0], b: [50, 60], from: [20, 15], to: [80, 15] }]);
    expect(snapSketch([20.3, 44.6], m, scene([partner]), 1).p).toEqual([20, 45]);
    // a different size doesn't mirror
    const small = mover([60, 50], 10, 10);
    expect(snapSketch([79.4, 15.5], small, scene([partner]), 1).on).not.toContain("mirroring s1 across b.top");
  });

  it("knows a copy and a mirror image from a different shape", () => {
    const L: P2[] = [[0, 0], [10, 0], [10, 3], [3, 3], [3, 8], [0, 8]];
    const sig = (pts: P2[]) => shapeSig([{ outer: pts, holes: [] }], [5, 4])!;
    const moved = L.map(([x, y]) => [x + 30, y - 7] as P2);
    const mirrored = L.map(([x, y]) => [10 - x, y] as P2).reverse();
    const turned = L.map(([x, y]) => [8 - y, x] as P2);
    expect(sameShape(sig(L), shapeSig([{ outer: moved, holes: [] }], [35, -3])!, [0, 1])).toBe(true);
    expect(sameShape(sig(L), sig(mirrored), [0, 1])).toBe(true);
    expect(sameShape(sig(L), sig(turned), [0, 1])).toBe(false);
  });

  it("ignores the hole a cut sketch leaves in the face when that sketch moves", () => {
    const XYf: PlaneFrame = { origin: [0, 0, 0], u: [1, 0, 0], v: [0, 1, 0], n: [0, 0, 1] };
    const sk = (name: string, outer: P2[]): SketchRow => ({ name, body: "b", span: { from: 0, to: 0 }, append_at: 0, indent: "", frame: XYf, regions: [{ outer, holes: [] }], repeated: false });
    const own = sk("pocket", box(10, 10, 30, 20));
    const other = sk("slot", box(60, 10, 80, 20));
    const face: FaceLoops = { ...top, holes: [box(10, 10, 30, 20), box(60, 10, 80, 20)], straight: [...top.straight, ...sides(box(10, 10, 30, 20)), ...sides(box(60, 10, 80, 20))] };
    const s = sceneFrom([face], [own, other], own, XYf);
    expect(s.faces[0].holes).toEqual([box(60, 10, 80, 20)]);
    expect(s.faces[0].edges.length).toBe(8);
    expect(s.targets.map((t) => t.label)).toEqual(["hole in b.top"]);
    // the other pocket, the same shape, is there to mirror
    expect(s.partners.map((p) => p.label)).toEqual(["slot"]);
  });

  it("keeps straight B-rep edges and drops curved ones", () => {
    expect(straightRun([[[0, 0], [5, 0]], [[5, 0], [12, 0]]])).toEqual([[[0, 0], [12, 0]]]);
    const arc = circle([0, 0], 5).slice(0, 6);
    expect(straightRun(arc.slice(1).map((p, i) => [arc[i], p] as [P2, P2]))).toEqual([]);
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
