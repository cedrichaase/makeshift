import { describe, expect, it } from "vitest";
import type { MeshData, MeshMeta } from "./mesh";
import { BodyVisibility, bodyList, onlyBody, onlyVisible } from "./visibility";

const row = (name: string, exported: boolean) => ({
  name,
  span: { from: 0, to: 1 },
  append_at: 1,
  indent: "  ",
  exported,
});
const face = (id: number, body: string) => ({ id, normal: [0, 0, 1] as [number, number, number], name: `${body}.f${id}`, body, feature: null, edit: null, note: null });

// Two bodies, one triangle each, sharing no vertices; one edge segment each.
// `part` is exported, `cutter` is not.
function twoBodies(): MeshData {
  const meta = {
    source_kind: "eval",
    ok: true,
    stale: false,
    faces: [face(0, "part"), face(1, "cutter")],
    edges: [
      { id: 0, body: "part", faces: [0, 0], curve: "line", seam: false, reference: null },
      { id: 1, body: "cutter", faces: [1, 1], curve: "line", seam: false, reference: null },
    ],
    bodies: [row("part", true), row("cutter", false)],
    diagnostics: [],
    eval_us: 0,
    render_us: 0,
  } as MeshMeta;
  return {
    positions: new Float32Array([0, 0, 0, 1, 0, 0, 0, 1, 0, 5, 5, 5, 6, 5, 5, 5, 6, 5]),
    normals: new Float32Array(18).fill(1),
    indices: new Uint32Array([3, 4, 5, 0, 1, 2]),
    faceIds: new Uint32Array([1, 0]),
    edgePoints: new Float32Array([0, 0, 0, 1, 0, 0, 5, 5, 5, 6, 5, 5]),
    edgeIds: new Uint32Array([0, 1]),
    meta,
    byteLength: 0,
  };
}

describe("BodyVisibility", () => {
  it("shows exported bodies by default and hides the rest", () => {
    const { meta } = twoBodies();
    const v = new BodyVisibility();
    expect([...v.hidden(meta)]).toEqual(["cutter"]);
    expect(v.isDefault).toBe(true);
  });

  it("toggles, and a toggle back to the default leaves no override", () => {
    const { meta } = twoBodies();
    const v = new BodyVisibility();
    v.toggle("cutter", meta);
    expect(v.hidden(meta).size).toBe(0);
    expect(v.isDefault).toBe(false);
    v.toggle("cutter", meta);
    expect(v.isDefault).toBe(true);
  });

  it("has presets: all, solo, exported", () => {
    const { meta } = twoBodies();
    const v = new BodyVisibility();
    v.preset("all", meta);
    expect(v.hidden(meta).size).toBe(0);
    v.preset({ solo: "cutter" }, meta);
    expect([...v.hidden(meta)]).toEqual(["part"]);
    v.preset("exported", meta);
    expect([...v.hidden(meta)]).toEqual(["cutter"]);
    expect(v.isDefault).toBe(true);
  });

  it("shows bodies that appear after the first render, exported or not", () => {
    const { meta } = twoBodies();
    const v = new BodyVisibility();
    v.rendered({ ...meta, bodies: [meta.bodies![0]], faces: [meta.faces[0]] });
    v.rendered(meta);
    expect(v.hidden(meta).size).toBe(0);
    // A new document starts from the default again.
    v.reset();
    v.rendered(meta);
    expect([...v.hidden(meta)]).toEqual(["cutter"]);
  });

  it("treats bodies from older payloads (no `exported`) as exported", () => {
    const { meta } = twoBodies();
    const old = { ...meta, bodies: undefined };
    expect(bodyList(old).map((b) => b.exported)).toEqual([true, true]);
  });
});

describe("onlyVisible", () => {
  it("returns the data itself when nothing is hidden", () => {
    const d = twoBodies();
    expect(onlyVisible(d, new Set())).toBe(d);
  });

  it("drops a hidden body's triangles, vertices and edges, keeping ids", () => {
    const d = onlyVisible(twoBodies(), new Set(["cutter"]));
    expect([...d.faceIds]).toEqual([0]);
    expect([...d.indices]).toEqual([0, 1, 2]);
    expect([...d.positions]).toEqual([0, 0, 0, 1, 0, 0, 0, 1, 0]);
    expect([...d.edgeIds]).toEqual([0]);
    expect([...d.edgePoints]).toEqual([0, 0, 0, 1, 0, 0]);
    expect(d.meta.faces).toHaveLength(2);
  });

  it("can isolate one body", () => {
    const d = onlyBody(twoBodies(), "cutter");
    expect([...d.faceIds]).toEqual([1]);
    expect([...d.positions]).toEqual([5, 5, 5, 6, 5, 5, 5, 6, 5]);
    expect([...d.edgeIds]).toEqual([1]);
  });
});
