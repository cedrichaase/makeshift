import { describe, expect, it } from "vitest";
import type { RefResult } from "./bridge";
import { boundNames, copyKey, copyReference, type Resolvers } from "./copy-ref";
import type { FaceInfo, MeshMeta } from "./mesh";
import type { Item } from "./selection";

const face = (id: number, name: string, body = "t"): FaceInfo => ({
  id,
  name,
  body,
  normal: [0, 0, 1],
  feature: null,
  edit: null,
  note: null,
});

const meta: MeshMeta = {
  source_kind: "test",
  ok: true,
  stale: false,
  faces: [face(0, "b.top"), face(1, "b.front"), face(2, "lid.top", "lid")],
  edges: [{ id: 0, body: "t", faces: [0, 1], curve: "line", seam: false, reference: "edge(b.top, b.front)" }],
  diagnostics: [],
  eval_us: 0,
  render_us: 0,
};

const ok = (reference: string, bindings: RefResult["bindings"] = []): RefResult => ({
  ok: true,
  reference,
  edges: [],
  stability: "generator",
  bindings,
  message: null,
});
const failed: RefResult = { ok: false, reference: "", edges: [], stability: "pick", bindings: [], message: "not running inside Tauri" };

describe("copy reference", () => {
  const key = (k: string, mods: Partial<{ metaKey: boolean; ctrlKey: boolean; altKey: boolean; shiftKey: boolean }>) => ({
    key: k,
    metaKey: false,
    ctrlKey: false,
    altKey: false,
    shiftKey: false,
    ...mods,
  });
  it("is Cmd+C on the Mac and Ctrl+C elsewhere", () => {
    expect(copyKey(key("c", { metaKey: true }), true)).toBe(true);
    expect(copyKey(key("C", { metaKey: true }), true)).toBe(true);
    expect(copyKey(key("c", { ctrlKey: true }), true)).toBe(false);
    expect(copyKey(key("c", { ctrlKey: true }), false)).toBe(true);
    expect(copyKey(key("c", { metaKey: true }), false)).toBe(false);
    expect(copyKey(key("c", { metaKey: true, shiftKey: true }), true)).toBe(false);
    expect(copyKey(key("v", { metaKey: true }), true)).toBe(false);
  });

  it("asks for exactly the selected faces, or the selected edges", async () => {
    const calls: string[] = [];
    const r: Resolvers = {
      faces: async (_s, body, ids, expand) => (calls.push(`faces ${body} ${ids} ${expand}`), ok("b.sides")),
      edges: async (_s, body, ids) => (calls.push(`edges ${body} ${ids}`), ok("edge(b.top, b.front)")),
    };
    const faces: Item[] = [{ kind: "face", id: 0 }, { kind: "face", id: 1 }];
    expect(await copyReference(faces, meta, "src", r)).toEqual({ reference: "b.sides", bindings: [] });
    expect(await copyReference([{ kind: "edge", id: 0 }], meta, "src", r)).toEqual({ reference: "edge(b.top, b.front)", bindings: [] });
    expect(calls).toEqual(["faces t 0,1 exact", "edges t 0"]);
  });

  it("copies a body's name, and refuses mixed or multi-body selections", async () => {
    const r: Resolvers = { faces: async () => failed, edges: async () => failed };
    expect(await copyReference([{ kind: "body", name: "lid" }], meta, "src", r)).toEqual({ reference: "lid", bindings: [] });
    expect(await copyReference([{ kind: "face", id: 0 }, { kind: "edge", id: 0 }], meta, "src", r)).toMatch(/only faces or only edges/);
    expect(await copyReference([{ kind: "face", id: 0 }, { kind: "face", id: 2 }], meta, "src", r)).toMatch(/one body/);
    expect(await copyReference([], meta, "src", r)).toBe("nothing selected");
  });

  it("passes on the bindings an unnamed feature needs", async () => {
    const bindings = [{ at: 7, text: "cut1 = " }];
    const r: Resolvers = { faces: async () => ok("cut1.top", bindings), edges: async () => failed };
    expect(await copyReference([{ kind: "face", id: 0 }], meta, "src", r)).toEqual({ reference: "cut1.top", bindings });
    expect(boundNames(bindings)).toEqual(["cut1"]);
  });

  it("falls back to the render's own reference for one face or edge", async () => {
    const r: Resolvers = { faces: async () => failed, edges: async () => Promise.reject(new Error("boom")) };
    const m: MeshMeta = { ...meta, faces: [{ ...meta.faces[0], sketch_on: { reference: "b.top", bindings: [] } }, ...meta.faces.slice(1)] };
    expect(await copyReference([{ kind: "face", id: 0 }], m, "src", r)).toEqual({ reference: "b.top", bindings: [] });
    expect(await copyReference([{ kind: "edge", id: 0 }], m, "src", r)).toEqual({ reference: "edge(b.top, b.front)", bindings: [] });
    expect(await copyReference([{ kind: "face", id: 1 }], m, "src", r)).toMatch(/no reference for this selection: not running inside Tauri/);
  });
});
