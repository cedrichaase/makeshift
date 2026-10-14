import { describe, expect, it } from "vitest";
import type { FreehandRow } from "./bridge";
import { applyChanges } from "./edge-ops";
import { choices, outlinePath, strokeJson } from "./freehand";
import { planAddShape, planNewSketch } from "./sketch-text";

const row = (kind: string, title = kind): FreehandRow => ({
  kind,
  title,
  score: 0.5,
  statements: [],
  outline: [
    [0, 0],
    [1, 0],
    [0, 1],
  ],
  closed: true,
});

describe("freehand", () => {
  it("offers the best four shapes, and keep freehand last", () => {
    const rows = ["rect", "square", "freehand", "polygon", "circle", "triangle"].map((k) => row(k));
    expect(choices(rows).map((r) => r.kind)).toEqual(["rect", "square", "polygon", "circle", "freehand"]);
    expect(choices([row("line")]).map((r) => r.kind)).toEqual(["line"]);
  });

  it("closes a closed outline for drawing", () => {
    expect(outlinePath(row("triangle"))).toEqual([
      [0, 0],
      [1, 0],
      [0, 1],
      [0, 0],
    ]);
    expect(outlinePath({ ...row("line"), closed: false })).toHaveLength(3);
  });

  it("copies the stroke as makeshift freehand reads it", () => {
    expect(
      strokeJson(
        [
          [1.23456, -0.0001],
          [2, 3],
        ],
        0.5,
      ),
    ).toBe('{"grid":0.5,"points":[[1.235,0],[2,3]]}');
  });

  it("writes a shape's lines and lock into a sketch, each line indented", () => {
    const text = ["l1 = line from: (0, 0) to: ~(40, 0)", "l2 = line from: l1.end to: ~(0, 25)", "l3 = line from: l2.end to: l1.start", "constrain perpendicular(l3, l1)"].join("\n");
    const d = "body b\n  box size: (40, 30, 10)\n";
    const face = planNewSketch(d, { kind: "face", reference: "box1.top", bindings: [{ at: 9, text: "box1 = " }], appendAt: d.length, indent: "  " }, "sketch1", text);
    expect(applyChanges(d, face)).toBe(
      "body b\n  box1 = box size: (40, 30, 10)\n  sketch sketch1 on: box1.top\n" +
        "    l1 = line from: (0, 0) to: ~(40, 0)\n    l2 = line from: l1.end to: ~(0, 25)\n    l3 = line from: l2.end to: l1.start\n    constrain perpendicular(l3, l1)\n",
    );
    const s = "sketch s on: xy\n  circle at: (0, 0) d: 5\n";
    expect(applyChanges(s, planAddShape(s, s.length, "  ", "a\nb"))).toBe(`${s}  a\n  b\n`);
    expect(applyChanges("", planNewSketch("", { kind: "bed" }, "sketch1", "a\nb"))).toBe("sketch sketch1 on: xy\n  a\n  b\n");
  });
});
