import { describe, expect, it } from "vitest";
import { ChangeSet, EditorState } from "@codemirror/state";
import { StringStream } from "@codemirror/language";
import { decodeMesh, encodeMesh, type Diag, type FaceEdit } from "./mesh";
import { formatLiteral, pushPullValue } from "./numbers";
import { diagnosticDecorations, mapSpan, planFaceEdit, type TextChange } from "./editor";
import { shiftParser } from "./shift-lang";

describe("mesh payload", () => {
  it("round-trips through the binary layout", () => {
    const buf = encodeMesh({
      positions: new Float32Array([0, 0, 0, 1, 0, 0, 0, 1, 0]),
      normals: new Float32Array([0, 0, 1, 0, 0, 1, 0, 0, 1]),
      indices: new Uint32Array([0, 1, 2]),
      faceIds: new Uint32Array([0]),
      meta: {
        source_kind: "t",
        ok: true,
        stale: false,
        faces: [{ id: 0, normal: [0, 0, 1], name: "f", body: "b", feature: { from: 0, to: 3 }, edit: null, note: null }],
        diagnostics: [],
        eval_us: 4,
        render_us: 5,
      },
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
  const edit: FaceEdit = { from: 0, to: 2, value_mm: 20, unit_mm: 1, scale: 1, linked: [] };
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
  const zEdit: FaceEdit = { from: doc.indexOf("20"), to: doc.indexOf("20") + 2, value_mm: 20, unit_mm: 1, scale: 1, linked: [] };
  const apply = (state: EditorState, plan: ReturnType<typeof planFaceEdit>) => {
    expect(Array.isArray(plan)).toBe(true);
    return state.update({ changes: plan as TextChange[] }).state.doc.toString();
  };

  it("rewrites only the literal", () => {
    const state = EditorState.create({ doc });
    const plan = planFaceEdit(state, zEdit, 23.5, ChangeSet.empty(doc.length));
    expect(plan).toEqual([{ from: zEdit.from, to: zEdit.to, insert: "23.5" }]);
    expect(apply(state, plan)).toBe("b = box size: (40, 30, 23.5)\n");
  });

  it("maps a stale span across edits made after the render", () => {
    let state = EditorState.create({ doc });
    const tr = state.update({ changes: { from: 0, insert: "# a comment\n" } });
    state = tr.state;
    expect(apply(state, planFaceEdit(state, zEdit, 25, tr.changes))).toBe("# a comment\nb = box size: (40, 30, 25)\n");
  });

  it("refuses when the literal itself was edited", () => {
    let state = EditorState.create({ doc });
    const tr = state.update({ changes: { from: zEdit.from + 1, to: zEdit.to, insert: "5" } });
    state = tr.state;
    expect(typeof planFaceEdit(state, zEdit, 25, tr.changes)).toBe("string");
  });

  it("moves a linked at: literal so the opposite face stays", () => {
    const d = "b = box size: (10, 20, 30) at: (1, -2, 3) anchor: bottom_left_front\n";
    // dragging b.left: size x grows by the travel, at.x moves against it
    const edit: FaceEdit = {
      from: d.indexOf("10"),
      to: d.indexOf("10") + 2,
      value_mm: 10,
      unit_mm: 1,
      scale: 1,
      linked: [{ from: d.indexOf("1,"), to: d.indexOf("1,") + 1, value_mm: 1, unit_mm: 1, scale: -1, insert: null }],
    };
    const state = EditorState.create({ doc: d });
    expect(apply(state, planFaceEdit(state, edit, 14, ChangeSet.empty(d.length)))).toBe(
      "b = box size: (14, 20, 30) at: (-3, -2, 3) anchor: bottom_left_front\n",
    );
  });

  it("inserts a missing at: label", () => {
    // dragging b.right of a centred box: at.x moves by half the growth
    const at = doc.indexOf(")") + 1;
    const edit: FaceEdit = {
      from: doc.indexOf("40"),
      to: doc.indexOf("40") + 2,
      value_mm: 40,
      unit_mm: 1,
      scale: 1,
      linked: [{ from: at, to: at, value_mm: 0, unit_mm: 1, scale: 0.5, insert: { prefix: " at: (", suffix: ", 0, 0)" } }],
    };
    const state = EditorState.create({ doc });
    expect(apply(state, planFaceEdit(state, edit, 45, ChangeSet.empty(doc.length)))).toBe(
      "b = box size: (45, 30, 20) at: (2.5, 0, 0)\n",
    );
  });

  it("keeps a negative extrude negative", () => {
    const d = "e = extrude p by: -5\n";
    const edit: FaceEdit = { from: d.indexOf("-5"), to: d.indexOf("-5") + 2, value_mm: -5, unit_mm: 1, scale: -1, linked: [] };
    // pulling the cap 2 mm outward deepens the extrude
    expect(pushPullValue(edit, 2, 0.5)).toBe(-7);
    // pushing it past zero stops at -0.01
    expect(pushPullValue(edit, -9, 0.5)).toBe(-0.01);
    const state = EditorState.create({ doc: d });
    expect(apply(state, planFaceEdit(state, edit, -7, ChangeSet.empty(d.length)))).toBe("e = extrude p by: -7\n");
  });
});

describe("diagnostics in the editor", () => {
  it("marks the span and puts the message at the end of its line", () => {
    const doc = "body t\n  b = box size: (1, 2, 3)\n  fillet b.top.edges r: 30\n";
    const state = EditorState.create({ doc });
    const from = doc.indexOf("fillet");
    const diags: Diag[] = [
      { severity: "error", from, to: doc.length - 1, message: "fillet r: 30 is too large", label: null, help: "try r: 0.4" },
    ];
    const deco = diagnosticDecorations(state, diags);
    const found: { from: number; to: number; cls: string }[] = [];
    deco.between(0, doc.length, (f, t, v) => {
      found.push({ from: f, to: t, cls: String(v.spec.class ?? (v.spec.widget ? "widget" : "")) });
    });
    expect(found).toContainEqual({ from, to: doc.length - 1, cls: "cm-diag cm-diag-error" });
    expect(found).toContainEqual({ from: doc.lastIndexOf("\n", from) + 1, to: doc.lastIndexOf("\n", from) + 1, cls: "cm-diag-line-error" });
    expect(found).toContainEqual({ from: doc.length - 1, to: doc.length - 1, cls: "widget" });
  });

  it("maps rendered spans onto the live text", () => {
    const doc = "a = 1\nb = 2\n";
    const tr = EditorState.create({ doc }).update({ changes: { from: 0, insert: "# c\n" } });
    expect(mapSpan({ from: 6, to: 11 }, tr.changes)).toEqual({ from: 10, to: 15 });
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
