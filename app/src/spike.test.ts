import { describe, expect, it } from "vitest";
import { ChangeSet, EditorState } from "@codemirror/state";
import { StringStream } from "@codemirror/language";
import { decodeMesh, encodeMesh, type FaceEdit } from "./mesh";
import { formatLiteral, pushPullValue } from "./numbers";
import { planFaceEdit } from "./editor";
import { shiftParser } from "./shift-lang";

describe("mesh payload", () => {
  it("round-trips through the binary layout", () => {
    const buf = encodeMesh({
      positions: new Float32Array([0, 0, 0, 1, 0, 0, 0, 1, 0]),
      normals: new Float32Array([0, 0, 1, 0, 0, 1, 0, 0, 1]),
      indices: new Uint32Array([0, 1, 2]),
      faceIds: new Uint32Array([0]),
      meta: { source_kind: "t", faces: [{ id: 0, normal: [0, 0, 1], name: "f", edit: null }], diagnostics: [], render_us: 5 },
    });
    expect(buf.byteLength % 4).toBe(0);
    const m = decodeMesh(buf);
    expect(Array.from(m.positions)).toEqual([0, 0, 0, 1, 0, 0, 0, 1, 0]);
    expect(Array.from(m.indices)).toEqual([0, 1, 2]);
    expect(m.meta.faces[0].name).toBe("f");
    // zero-copy: views share the IPC buffer
    expect(m.positions.buffer).toBe(buf);
  });

  it("rejects garbage", () => {
    expect(() => decodeMesh(new ArrayBuffer(32))).toThrow();
  });
});

describe("GUI number writing (spec §13 rounding)", () => {
  const edit: FaceEdit = { from: 0, to: 2, value_mm: 20, unit_mm: 1, scale: 1 };
  it("snaps to the grid", () => {
    expect(pushPullValue(edit, 3.26, 0.5)).toBe(23.5);
    expect(pushPullValue(edit, 3.26, 0)).toBe(23.26);
    expect(pushPullValue(edit, 1.234567, 0)).toBe(21.23);
  });
  it("respects scale and never goes non-positive", () => {
    expect(pushPullValue({ ...edit, scale: 2 }, 1, 0.5)).toBe(22);
    expect(pushPullValue(edit, -50, 0.5)).toBe(0.01);
  });
  it("formats in the literal's own unit without noise", () => {
    expect(formatLiteral(23.5, 1)).toBe("23.5");
    expect(formatLiteral(23, 1)).toBe("23");
    expect(formatLiteral(12.48291, 1)).toBe("12.48");
    expect(formatLiteral(25, 10)).toBe("2.5"); // cm
    expect(formatLiteral(25.4, 25.4)).toBe("1"); // in
  });
});

describe("viewport → text edit", () => {
  const doc = "b = box size: (40, 30, 20)\n";
  const zEdit: FaceEdit = { from: doc.indexOf("20"), to: doc.indexOf("20") + 2, value_mm: 20, unit_mm: 1, scale: 1 };

  it("rewrites only the literal", () => {
    const state = EditorState.create({ doc });
    const plan = planFaceEdit(state, zEdit, 23.5, ChangeSet.empty(doc.length));
    expect(plan).toEqual({ from: zEdit.from, to: zEdit.to, insert: "23.5" });
    const next = state.update({ changes: plan as { from: number; to: number; insert: string } }).state;
    expect(next.doc.toString()).toBe("b = box size: (40, 30, 23.5)\n");
  });

  it("maps a stale span across edits made after the render", () => {
    let state = EditorState.create({ doc });
    const tr = state.update({ changes: { from: 0, insert: "# a comment\n" } });
    state = tr.state;
    const plan = planFaceEdit(state, zEdit, 25, tr.changes);
    expect(typeof plan).toBe("object");
    const next = state.update({ changes: plan as { from: number; to: number; insert: string } }).state;
    expect(next.doc.toString()).toBe("# a comment\nb = box size: (40, 30, 25)\n");
  });

  it("refuses when the literal itself was edited", () => {
    let state = EditorState.create({ doc });
    const tr = state.update({ changes: { from: zEdit.from + 1, to: zEdit.to, insert: "5" } });
    state = tr.state;
    expect(typeof planFaceEdit(state, zEdit, 25, tr.changes)).toBe("string");
  });
});

describe(".shift highlighter", () => {
  const tokens = (line: string) => {
    const s = new StringStream(line, 2, 2);
    const st = shiftParser.startState!(2);
    const out: [string, string | null][] = [];
    while (!s.eol()) {
      s.start = s.pos;
      const style = shiftParser.token(s, st);
      const text = s.current();
      if (text.trim()) out.push([text, style]);
    }
    return out;
  };

  it("tokenises a feature line", () => {
    expect(tokens('  l = extrude profile by: 20mm symmetric: true # c')).toEqual([
      ["l", "definition"],
      ["=", "operator"],
      ["extrude", "command"],
      ["profile", "variableName"],
      ["by", "labelName"],
      [":", "punctuation"],
      ["20", "number"],
      ["mm", "unit"],
      ["symmetric", "labelName"],
      [":", "punctuation"],
      ["true", "atom"],
      ["# c", "comment"],
    ]);
  });

  it("knows keywords, strings, doc comments and references", () => {
    expect(tokens('param s = "a \\" {w}"')).toEqual([
      ["param", "keyword"],
      ["s", "definition"],
      ["=", "operator"],
      ['"a \\" {w}"', "string"],
    ]);
    expect(tokens("## doc")).toEqual([["## doc", "docComment"]]);
    expect(tokens("fillet b.top r: 3")).toEqual([
      ["fillet", "command"],
      ["b", "variableName"],
      [".", "punctuation"],
      ["top", "propertyName"],
      ["r", "labelName"],
      [":", "punctuation"],
      ["3", "number"],
    ]);
  });
});
