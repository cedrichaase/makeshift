import { describe, expect, it } from "vitest";
import { featureLabel, featureSketch, featuresOf, onDatum, onlyFaces } from "./feature-move";
import type { FaceInfo, MeshData, MeshMeta, PlaneFrame, SketchRow } from "./mesh";

const XY: PlaneFrame = { origin: [0, 0, 0], u: [1, 0, 0], v: [0, 1, 0], n: [0, 0, 1] };
const row = (name: string, entities: string[] = [], span = { from: 0, to: 0 }): SketchRow => ({
  name,
  body: "b",
  span,
  append_at: 0,
  indent: "  ",
  frame: XY,
  regions: [],
  repeated: false,
  entities: entities.map((n) => ({ kind: "rect", name: n, construction: false, ends: [], path: [], closed: true, points: [], rot: null, rot_note: null })),
});

describe("feature → sketch", () => {
  const rows = [row("pocket", ["r1"]), row("vents", ["c1", "c2"]), row("other", ["c1"])];

  it("finds the sketch of an extrude or cut, bound or not", () => {
    expect(featureSketch("cut pocket depth: 3", rows)?.name).toBe("pocket");
    expect(featureSketch("  inside = cut pocket depth: 3", rows)?.name).toBe("pocket");
    expect(featureSketch("extrude vents.c2 by: 1", rows)?.name).toBe("vents");
    expect(featureSketch("extrude r1 by: 1", rows)?.name).toBe("pocket");
  });

  it("refuses what isn't made from one sketch", () => {
    expect(featureSketch("extrude a.end by: 1.8", rows)).toBeNull();
    expect(featureSketch("cut c1 depth: 1", rows)).toBeNull(); // in two sketches
    expect(featureSketch("push top by: 2", rows)).toBeNull();
    expect(featureSketch("fillet edges r: 1", rows)).toBeNull();
  });

  it("labels a feature by its binding, else its command", () => {
    expect(featureLabel("inside = cut pocket depth: 3")).toBe("inside");
    expect(featureLabel("cut vents.c1 depth: 3")).toBe("cut vents.c1");
  });

  it("knows sketches on datum planes", () => {
    const src = "body b\n  sketch s on: xy\n    rect size: (4, 4)\n  sketch t on: top\n    circle d: 3\n";
    const s = row("s", [], { from: src.indexOf("sketch s"), to: src.indexOf("  sketch t") });
    const t = row("t", [], { from: src.indexOf("sketch t"), to: src.length });
    expect(onDatum(s, src)).toBe(true);
    expect(onDatum(t, src)).toBe(false);
  });
});

describe("faces of a feature", () => {
  const src = "a = cut pocket depth: 3\ncut pocket.r1 depth: 1\nextrude boss by: 2\n";
  const span = (s: string) => ({ from: src.indexOf(s), to: src.indexOf(s) + s.length });
  const face = (id: number, feature: string | null): FaceInfo => ({ id, name: `f${id}`, body: "b", normal: [0, 0, 1], feature: feature ? span(feature) : null, edit: null, note: null }) as FaceInfo;
  const meta = {
    faces: [face(0, null), face(1, "a = cut pocket depth: 3"), face(2, "a = cut pocket depth: 3"), face(3, "cut pocket.r1 depth: 1"), face(4, "extrude boss by: 2")],
    edges: [
      { id: 0, faces: [0, 1] },
      { id: 1, faces: [0, 4] },
    ],
    sketches: [row("pocket", ["r1"]), row("boss")],
  } as unknown as MeshMeta;

  it("collects every feature made from the sketch, and their faces", () => {
    const { features, faces } = featuresOf(meta, src, "pocket");
    expect(features.map((f) => f.label)).toEqual(["a", "cut pocket.r1"]);
    expect([...faces].sort()).toEqual([1, 2, 3]);
  });

  it("keeps only those faces' triangles and edges", () => {
    const data = {
      positions: new Float32Array([0, 0, 0, 1, 0, 0, 0, 1, 0, 1, 1, 0]),
      normals: new Float32Array(12),
      indices: new Uint32Array([0, 1, 2, 1, 3, 2]),
      faceIds: new Uint32Array([0, 1]),
      edgePoints: new Float32Array(12),
      edgeIds: new Uint32Array([0, 1]),
      meta,
      byteLength: 0,
    } as MeshData;
    const d = onlyFaces(data, new Set([1]));
    expect([...d.indices]).toEqual([0, 1, 2]);
    expect([...d.positions]).toEqual([1, 0, 0, 1, 1, 0, 0, 1, 0]);
    expect([...d.edgeIds]).toEqual([0]);
  });
});
