import { ChangeSet, EditorState } from "@codemirror/state";
import { describe, expect, it } from "vitest";
import { applyChanges } from "./edge-ops";
import { PUSH_EDIT, dragEdit, groupTravel, groupValue, planFaceDrag, planGroup, planGroupDrag } from "./face-push";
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

describe("group drags (design doc §4.1)", () => {
  const BOX = "body t\n  b = box size: (40, 30, 20)\n  push b.top by: 3\n  push b.bottom by: 2\n";
  const lit = (src: string, text: string, from = 0) => {
    const at = src.indexOf(text, from);
    return { from: at, to: at + text.length };
  };
  const pushFace = (src: string, name: string, id: number, value: number) => {
    const stmt = src.indexOf(`push ${name}`);
    const span = lit(src, String(value), stmt + `push ${name} by: `.length - 1);
    return face({
      id,
      name,
      edit: { ...span, value_mm: value, unit_mm: 1, scale: 1, linked: [], signed: true, remove: { from: stmt, to: src.indexOf("\n", stmt) } },
    });
  };
  const group = (src: string, members: { face: FaceInfo; valueMm: number }[], since = ChangeSet.empty(src.length)) =>
    planGroupDrag(EditorState.create({ doc: src }), members, since, () => ({ ...body, append_at: src.length }));

  it("splits a selection: the grabbed face first, shared numbers once, the undraggable left", () => {
    const top = pushFace(BOX, "b.top", 1, 3);
    const twin = face({ id: 2, name: "b.top2", edit: top.edit });
    const fixed = face({ id: 3 });
    const g = planGroup([twin, fixed, top], 1, dragEdit)!;
    expect(g.moved.map((m) => m.face.id)).toEqual([1]);
    expect(g.shared.map((f) => f.id)).toEqual([2]);
    expect(g.fixed.map((f) => f.id)).toEqual([3]);
    expect(planGroup([fixed, face({ id: 4 })], 3, dragEdit)).toBeNull();
  });

  it("snaps the travel, not each value, and stops where the first size would reach zero", () => {
    const size = { from: 0, to: 0, value_mm: 4, unit_mm: 1, scale: 2, linked: [] };
    const wall = { ...size, value_mm: 10, scale: -1 }; // a hole's wall: pulling out shrinks it
    expect(groupTravel([PUSH_EDIT, size], 1.3, 0.5)).toBe(1.5);
    expect(groupTravel([PUSH_EDIT, size], 1.3, 0)).toBe(1.3);
    expect(groupTravel([size], -5, 0.5)).toBeCloseTo(-1.995);
    expect(groupValue(size, groupTravel([size], -5, 0.5))).toBe(0.01);
    expect(groupTravel([size, wall], 20, 0.5)).toBeCloseTo(9.99);
    expect(groupValue(PUSH_EDIT, -0.001)).toBe(0);
  });

  it("edits every face's number in one sorted plan", () => {
    const top = pushFace(BOX, "b.top", 1, 3);
    const bottom = pushFace(BOX, "b.bottom", 2, 2);
    const p = group(BOX, [
      { face: bottom, valueMm: 4 },
      { face: top, valueMm: 5 },
    ]);
    expect(Array.isArray(p) && p.map((c) => c.from)).toEqual([top.edit!.from, bottom.edit!.from]);
    expect(Array.isArray(p) && applyChanges(BOX, p)).toBe(BOX.replace("by: 3", "by: 5").replace("by: 2", "by: 4"));
    // nothing changes: null; a stale span: the message
    expect(group(BOX, [{ face: top, valueMm: 3 }])).toBeNull();
    const since = ChangeSet.of([{ from: top.edit!.from, to: top.edit!.to, insert: "7" }], BOX.length);
    expect(typeof group(BOX, [{ face: top, valueMm: 5 }], since)).toBe("string");
  });

  it("maps the rendered spans through edits made since", () => {
    const top = pushFace(BOX, "b.top", 1, 3);
    const since = ChangeSet.of([{ from: 0, insert: "# note\n" }], BOX.length);
    const live = "# note\n" + BOX;
    const p = group(live, [{ face: top, valueMm: 6 }], since);
    expect(Array.isArray(p) && applyChanges(live, p)).toBe(live.replace("by: 3", "by: 6"));
  });

  it("appends the pushes for one body in one insert, a shared binding once", () => {
    const at = SRC.indexOf("chamfer");
    const binding = [{ at, text: "chamfer1 = " }];
    const a = face({ id: 1, push: { reference: "chamfer1.faces[0]", bindings: binding } });
    const b = face({ id: 2, push: { reference: "chamfer1.faces[1]", bindings: binding } });
    const p = group(SRC, [
      { face: b, valueMm: 1.5 },
      { face: a, valueMm: 1.5 },
    ]);
    expect(Array.isArray(p) && p.length).toBe(2);
    expect(Array.isArray(p) && applyChanges(SRC, p)).toBe(
      "body t\n  b = box size: (40, 30, 20)\n  chamfer1 = chamfer edge(b.top, b.front) d: 2\n" +
        "  push chamfer1.faces[1] by: 1.5\n  push chamfer1.faces[0] by: 1.5\n",
    );
    // at zero travel nothing is appended
    expect(group(SRC, [{ face: a, valueMm: 0 }])).toBeNull();
  });

  it("removes a push dragged to zero next to a new push at the body's end", () => {
    const bottom = pushFace(BOX, "b.bottom", 2, 2);
    const side = face({ id: 3, push: { reference: "b.left", bindings: [] } });
    const p = group(BOX, [
      { face: bottom, valueMm: 0 },
      { face: side, valueMm: 2 },
    ]);
    expect(Array.isArray(p) && applyChanges(BOX, p)).toBe("body t\n  b = box size: (40, 30, 20)\n  push b.top by: 3\n  push b.left by: 2\n");
  });

  it("leaves a face whose plan overlaps an earlier one's to that one", () => {
    const top = pushFace(BOX, "b.top", 1, 3);
    const span = lit(BOX, "40");
    // a face whose linked number is the other face's literal
    const other = face({
      id: 2,
      edit: { ...span, value_mm: 40, unit_mm: 1, scale: 1, linked: [{ ...top.edit!, scale: 1, insert: null }] },
    });
    const p = group(BOX, [
      { face: top, valueMm: 5 },
      { face: other, valueMm: 43 },
    ]);
    expect(Array.isArray(p) && applyChanges(BOX, p)).toBe(BOX.replace("by: 3", "by: 5"));
    // where the two plans agree on the shared number, both apply
    const q = group(BOX, [
      { face: top, valueMm: 5 },
      { face: other, valueMm: 42 },
    ]);
    expect(Array.isArray(q) && applyChanges(BOX, q)).toBe(BOX.replace("by: 3", "by: 5").replace("40", "42"));
  });
});
