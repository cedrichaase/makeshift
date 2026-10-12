import { describe, expect, it } from "vitest";
import {
  applyChanges,
  edgeOpAt,
  findEdgeOp,
  handleFactor,
  parseEdgeOp,
  planAppend,
  planRemove,
  planToggle,
  planValue,
} from "./edge-ops";
import type { FaceInfo, MeshMeta } from "./mesh";
import { clickSelect, remapSelection, segmentsNear, selectionBody, selectionKind, type Item } from "./selection";

const face = (id: number, name: string, body = "t"): FaceInfo => ({
  id,
  name,
  body,
  normal: [0, 0, 1],
  feature: null,
  edit: null,
  note: null,
});

const meta = (faces: FaceInfo[], edges: [number, number][]): MeshMeta => ({
  source_kind: "test",
  ok: true,
  stale: false,
  faces,
  edges: edges.map((f, id) => ({ id, body: faces[f[0]].body, faces: f, curve: "line", seam: false, reference: null })),
  diagnostics: [],
  eval_us: 0,
  render_us: 0,
});

describe("selection", () => {
  const e = (id: number): Item => ({ kind: "edge", id });
  it("replaces on click, toggles with a modifier or on touch, clears on a miss", () => {
    expect(clickSelect([e(1)], e(2), false)).toEqual([e(2)]);
    expect(clickSelect([e(1)], e(2), true)).toEqual([e(1), e(2)]);
    expect(clickSelect([e(1), e(2)], e(1), true)).toEqual([e(2)]);
    expect(clickSelect([e(1)], null, true)).toEqual([]);
  });
  it("keeps bodies apart from faces and edges", () => {
    const b: Item = { kind: "body", name: "lid" };
    expect(clickSelect([e(1)], b, true)).toEqual([b]);
    expect(clickSelect([b], e(1), true)).toEqual([e(1)]);
    expect(selectionKind([e(1), { kind: "face", id: 0 }])).toBe("mixed");
    expect(selectionKind([e(1), e(2)])).toBe("edges");
  });
  it("carries edges over to a new render by their two face names", () => {
    const before = meta([face(0, "b.top"), face(1, "b.front"), face(2, "b.right")], [[0, 1], [0, 2]]);
    // the next render numbers things differently
    const after = meta([face(0, "b.right"), face(1, "b.top"), face(2, "b.front")], [[1, 0], [2, 1]]);
    expect(remapSelection([e(0)], before, after)).toEqual([e(1)]);
    expect(remapSelection([{ kind: "face", id: 1 }], before, after)).toEqual([{ kind: "face", id: 2 }]);
    expect(remapSelection([e(0)], before, meta([face(0, "b.top")], []))).toEqual([]);
    expect(selectionBody([e(0), e(1)], before)).toBe("t");
  });
  it("finds edges near the pointer in screen space, nearest first", () => {
    // two horizontal segments at y = 0 and y = 10, one behind the camera
    const screen = new Float32Array([0, 0, 100, 0, 0, 10, 100, 10, NaN, NaN, NaN, NaN]);
    expect(segmentsNear(screen, 50, 4, 6).map((h) => h.seg)).toEqual([0, 1]);
    expect(segmentsNear(screen, 50, 8, 6)[0]).toMatchObject({ seg: 1, t: 0.5 });
    expect(segmentsNear(screen, 50, 30, 6)).toEqual([]);
  });
});

describe("fillet / chamfer text", () => {
  const doc = "body t\n  b = box size: (40, 30, 20)\n  fillet b.edges.parallel(z) r: 2.5\n  f2 = chamfer edge(b.top, b.front) d: 1cm  # nice\n";
  const span = { from: 0, to: doc.length };
  it("parses statements, with bindings, units and comments", () => {
    const f = findEdgeOp(doc, span, "b.edges.parallel(z)")!;
    expect(f.kind).toBe("fillet");
    expect(f.value).toMatchObject({ mm: 2.5, unitMm: 1 });
    expect(doc.slice(f.value!.from, f.value!.to)).toBe("2.5");
    const c = findEdgeOp(doc, span, "edge(b.top, b.front)")!;
    expect(c.kind).toBe("chamfer");
    expect(c.value).toMatchObject({ mm: 10, unitMm: 10 });
    expect(doc.slice(c.kindFrom, c.kindFrom + 7)).toBe("chamfer");
    expect(edgeOpAt(doc, c.from + 3)?.reference).toBe("edge(b.top, b.front)");
    expect(findEdgeOp(doc, span, "b.top.edges")).toBeNull();
    expect(parseEdgeOp("  fillet b.top.edges r: wall / 2", 0)?.value).toBeNull();
  });
  it("appends at the end of the body, with a lazy binding", () => {
    const d = "body t\n  extrude s by: 5\n";
    const plan = planAppend(d, d.length, "  ", "fillet", "edge(e1.end, e1.side(r.left))", 2, [{ at: 9, text: "e1 = " }]);
    expect(applyChanges(d, plan)).toBe("body t\n  e1 = extrude s by: 5\n  fillet edge(e1.end, e1.side(r.left)) r: 2\n");
    // no trailing newline
    const nt = "body t\n  x = box";
    expect(applyChanges(nt, planAppend(nt, nt.length, "  ", "chamfer", "x.top.edges", 0.5))).toBe(
      "body t\n  x = box\n  chamfer x.top.edges d: 0.5\n",
    );
  });
  it("edits the value, toggles kind and removes the line", () => {
    const f = findEdgeOp(doc, span, "b.edges.parallel(z)")!;
    expect(applyChanges(doc, planValue(f, 4))).toContain("fillet b.edges.parallel(z) r: 4\n");
    expect(applyChanges(doc, planToggle(f))).toContain("  chamfer b.edges.parallel(z) d: 2.5\n");
    const c = findEdgeOp(doc, span, "edge(b.top, b.front)")!;
    expect(applyChanges(doc, planToggle(c))).toContain("f2 = fillet edge(b.top, b.front) r: 1cm  # nice");
    expect(applyChanges(doc, planValue(c, 15))).toContain("d: 1.5cm");
    expect(applyChanges(doc, planRemove(doc, f))).toBe(
      "body t\n  b = box size: (40, 30, 20)\n  f2 = chamfer edge(b.top, b.front) d: 1cm  # nice\n",
    );
  });
  it("puts the handle on the new surface of a square edge", () => {
    expect(handleFactor("fillet", Math.PI / 2)).toBeCloseTo(Math.SQRT2 - 1);
    expect(handleFactor("chamfer", Math.PI / 2)).toBeCloseTo(Math.SQRT1_2);
    expect(handleFactor("fillet", 0)).toBe(0.5); // tangent faces: no corner to round
  });
});
