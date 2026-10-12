import { ChangeSet, EditorState } from "@codemirror/state";
import { describe, expect, it } from "vitest";
import { applyChanges } from "./edge-ops";
import { PUSH_EDIT, dragEdit, planFaceDrag } from "./face-push";
import type { BodyRow, FaceInfo } from "./mesh";
import { pushPullValue } from "./numbers";

const SRC = "body t\n  b = box size: (40, 30, 20)\n  chamfer edge(b.top, b.front) d: 2\n";
const body: BodyRow = { name: "t", span: { from: 0, to: SRC.length - 1 }, append_at: SRC.length, indent: "  " };
const face = (over: Partial<FaceInfo>): FaceInfo => ({
  id: 0,
  normal: [0, 0, 1],
  name: "chamfer@3.faces",
  body: "t",
  feature: null,
  edit: null,
  note: null,
  ...over,
});
const plan = (src: string, f: FaceInfo, v: number, since = ChangeSet.empty(src.length)) =>
  planFaceDrag(EditorState.create({ doc: src }), f, v, since, { ...body, append_at: src.length });

describe("face drags (spec §13)", () => {
  it("appends a push for a face no literal drives, with its lazy binding", () => {
    const at = SRC.indexOf("chamfer");
    const f = face({ push: { reference: "chamfer1.faces", bindings: [{ at, text: "chamfer1 = " }] } });
    expect(dragEdit(f)).toBe(PUSH_EDIT);
    const p = plan(SRC, f, 1.5);
    expect(Array.isArray(p) && applyChanges(SRC, p)).toBe(
      "body t\n  b = box size: (40, 30, 20)\n  chamfer1 = chamfer edge(b.top, b.front) d: 2\n  push chamfer1.faces by: 1.5\n",
    );
    expect(plan(SRC, f, 0)).toBeNull();
    // pushing in is a negative push
    const q = plan(SRC, f, -2);
    expect(Array.isArray(q) && applyChanges(SRC, q).endsWith("  push chamfer1.faces by: -2\n")).toBe(true);
  });

  it("edits a push, which may cross zero, and removes it at zero", () => {
    const src = "body t\n  b = box size: (40, 30, 20)\n  push b.top by: 3\n";
    const from = src.indexOf("3\n");
    const stmt = src.indexOf("push");
    const f = face({
      name: "b.top",
      edit: { from, to: from + 1, value_mm: 3, unit_mm: 1, scale: 1, linked: [], signed: true, remove: { from: stmt, to: src.length - 1 } },
    });
    expect(pushPullValue(f.edit!, -5, 0.5)).toBe(-2);
    expect(pushPullValue(f.edit!, -3, 0.5)).toBe(0);
    const p = plan(src, f, -2);
    expect(Array.isArray(p) && applyChanges(src, p)).toBe(src.replace("by: 3", "by: -2"));
    const r = plan(src, f, 0);
    expect(Array.isArray(r) && applyChanges(src, r)).toBe("body t\n  b = box size: (40, 30, 20)\n");
  });

  it("a face with neither is not draggable", () => {
    expect(dragEdit(face({}))).toBeNull();
    expect(plan(SRC, face({}), 2)).toBeNull();
  });
});
