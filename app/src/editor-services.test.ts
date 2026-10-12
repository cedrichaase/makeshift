// Rename / delete / customizer / error location / range formatting: the
// frontend logic (the Rust side has its own tests in makeshift-syntax,
// makeshift-fmt and src-tauri/src/edit.rs).

import { describe, expect, it } from "vitest";
import { history, undo } from "@codemirror/commands";
import { EditorState, type Transaction } from "@codemirror/state";
import { quickFixFor, touchedRanges, withFormatting } from "./editor";
import { controlFor, formatValue, niceStep, planNumber, planText, resolution } from "./customizer";
import { locateDiagnostic, mergeLocated } from "./error-locate";
import { DeleteFlow, describeRemoved, useDiagnostics } from "./delete-feature";
import { checkName } from "./rename";
import type { EditResult, NameUse, ParamRow, ParamValue } from "./edit-services";
import type { FaceInfo, RefSpan } from "./mesh";
import { applyChanges } from "./edge-ops";
import type { EditorDiag, TextChange } from "./editor";

describe("GUI edits are formatted in the same transaction", () => {
  it("composes the edit and the formatter's changes into one undo step", () => {
    const doc = "body b\n  box size: (1, 2, 3)\n";
    let state = EditorState.create({ doc, extensions: [history()] });
    const t = doc.indexOf("(1, 2, 3)");
    const edit = state.changes({ from: t, to: t + 9, insert: "(4,5,6)" });
    const after = edit.apply(state.doc).toString();
    expect(after).toBe("body b\n  box size: (4,5,6)\n");
    // what the formatter would answer for the touched statement
    const at = after.indexOf("(4,5,6)");
    const fmt: TextChange[] = [{ from: at, to: at + 7, insert: "(4, 5, 6)" }];
    expect(touchedRanges(edit)).toEqual([[at, at + 7]]);
    const all = withFormatting(edit, fmt);
    state = state.update({ changes: all, userEvent: "input.viewport" }).state;
    expect(state.doc.toString()).toBe("body b\n  box size: (4, 5, 6)\n");
    undo({ state, dispatch: (tr: Transaction) => (state = tr.state) });
    expect(state.doc.toString()).toBe("body b\n  box size: (1, 2, 3)\n");
  });

  it("leaves the edit alone without formatter changes", () => {
    const state = EditorState.create({ doc: "x = 1\n" });
    const edit = state.changes({ from: 4, to: 5, insert: "2" });
    expect(withFormatting(edit, null)).toBe(edit);
    expect(withFormatting(edit, [])).toBe(edit);
  });
});

describe("quick fixes", () => {
  const diag = (message: string) => ({ severity: "error" as const, from: 0, to: 1, message, label: null, help: null });
  it("offers delete dependants on an undefined name", () => {
    expect(quickFixFor(diag("undefined name `cut1`"))).toEqual({ kind: "delete-dependants", name: "cut1", label: "delete dependants" });
    expect(quickFixFor(diag("expected length, found angle"))).toBeUndefined();
  });
  it("marks uses of deleted names", () => {
    const d = useDiagnostics([{ name: "l", from: 3, to: 4 }]);
    expect(d[0].message).toBe("`l` was deleted");
    expect(d[0].fix?.name).toBe("l");
    expect(describeRemoved(["cut1 = cut c depth: 2"])).toBe("cut1 = cut c depth: 2");
    expect(describeRemoved(["a", "b"])).toBe("2 statements");
  });
});

describe("delete flow", () => {
  it("deletes, marks the uses, and deletes the dependants", async () => {
    let doc = "body b\n  l = box size: (1, 1, 1)\n  fillet l.top.edges r: 0.2\n";
    let shown: EditorDiag[] = [];
    const statuses: string[] = [];
    const ok = (changes: TextChange[], names: string[], statements: string[]): EditResult => ({
      ok: true,
      changes,
      message: null,
      names,
      statements,
    });
    const flow = new DeleteFlow({
      doc: () => doc,
      deleteStatement: async (s) => {
        const from = s.indexOf("  l = box");
        return ok([{ from, to: s.indexOf("  fillet"), insert: "" }], ["l"], ["l = box size: (1, 1, 1)"]);
      },
      deleteDependants: async (_s, name) => ok([{ from: 7, to: doc.length, insert: "" }], [], [`fillet ${name}.top.edges r: 0.2`]),
      unresolvedUses: async (s, names): Promise<NameUse[]> => {
        const at = s.indexOf("l.top");
        return at >= 0 && names.includes("l") ? [{ name: "l", from: at, to: at + 1 }] : [];
      },
      apply: (changes) => (doc = applyChanges(doc, changes)),
      showUses: (d) => (shown = d),
      status: (t) => statuses.push(t),
    });
    await flow.deleteAt(10);
    expect(doc).toBe("body b\n  fillet l.top.edges r: 0.2\n");
    expect(shown.map((d) => d.message)).toEqual(["`l` was deleted"]);
    expect(flow.marks("l")).toBe(true);
    expect(statuses.at(-1)).toContain("1 use of it left");
    await flow.deleteDependants("l");
    expect(doc).toBe("body b\n");
    expect(shown).toEqual([]);
    expect(flow.marks("l")).toBe(false);
  });
});

describe("rename name check", () => {
  it("accepts identifiers only", () => {
    expect(checkName("wall_2")).toBeNull();
    expect(checkName("2wall")).toContain("not a name");
    expect(checkName("")).toBe("type a name");
  });
});

const val = (text: string, num?: Partial<ParamValue["num"]>): ParamValue => ({
  from: 0,
  to: text.length,
  text,
  num: num ? { from: 0, to: 1, value: 0, unit: "", base: 1, dim: "number", ...num } : null,
});

function row(over: Partial<ParamRow>): ParamRow {
  return { name: "p", doc: null, from: 0, to: 0, value: val("0"), min: null, max: null, step: null, options: null, ...over };
}

describe("customizer", () => {
  // param wall = 4mm min: 2mm max: 0.5in
  const src = "param wall = 4mm min: 2mm max: 0.5in\n";
  const wall = row({
    name: "wall",
    value: { from: 13, to: 16, text: "4mm", num: { from: 13, to: 14, value: 4, unit: "mm", base: 1, dim: "length" } },
    min: val("2mm", { value: 2, unit: "mm", base: 1, dim: "length" }),
    max: val("0.5in", { value: 0.5, unit: "in", base: 25.4, dim: "length" }),
  });

  it("makes a slider from min and max, in the default's unit", () => {
    const c = controlFor(wall);
    expect(c).toMatchObject({ kind: "slider", min: 2, max: 12.7, value: 4, unit: "mm" });
    if (c.kind === "slider") expect(c.step).toBe(0.2);
  });

  it("rewrites only the number, keeping the unit, rounded to 0.01 mm, clamped", () => {
    expect(applyChanges(src, planNumber(wall, 5.4567))).toBe("param wall = 5.46mm min: 2mm max: 0.5in\n");
    expect(applyChanges(src, planNumber(wall, 99))).toBe("param wall = 12.7mm min: 2mm max: 0.5in\n");
    expect(planNumber(wall, 4.001)).toEqual([]);
  });

  it("other units and angles", () => {
    const cm = row({ value: { from: 0, to: 3, text: "2cm", num: { from: 0, to: 1, value: 2, unit: "cm", base: 10, dim: "length" } } });
    expect(resolution(cm)).toBeCloseTo(0.001);
    expect(formatValue(2.34567, resolution(cm))).toBe("2.346");
    const deg = row({ value: { from: 0, to: 5, text: "-15deg", num: { from: 0, to: 3, value: -15, unit: "deg", base: 1, dim: "angle" } } });
    expect(planNumber(deg, -12.345)).toEqual([{ from: 0, to: 3, insert: "-12.3" }]);
    expect(controlFor(deg)).toMatchObject({ kind: "number", value: -15 });
  });

  it("step: label, bare in the default's unit", () => {
    const r = row({ ...wall, step: val("0.5", { value: 0.5 }) });
    const c = controlFor(r);
    expect(c.kind === "slider" && c.step).toBe(0.5);
  });

  it("pickers for options and fasteners, a switch for booleans, nothing for expressions", () => {
    const screw = row({ value: val("m4"), options: [val("m3"), val("m4")] });
    expect(controlFor(screw)).toEqual({ kind: "choice", options: ["m3", "m4"], value: "m4" });
    expect(controlFor(row({ value: val("m3") }))).toMatchObject({ kind: "choice", value: "m3" });
    expect(controlFor(row({ value: val("true") }))).toEqual({ kind: "toggle", value: true });
    expect(controlFor(row({ value: val("2 * 3") }))).toEqual({ kind: "fixed", text: "2 * 3" });
    expect(planText(screw, "m3")).toEqual([{ from: 0, to: 2, insert: "m3" }]);
    expect(planText(screw, "m4")).toEqual([]);
  });

  it("nice steps", () => {
    expect(niceStep(10.7, 0.01)).toBe(0.2);
    expect(niceStep(100, 0.01)).toBe(1);
    expect(niceStep(0.1, 0.01)).toBe(0.01);
    expect(niceStep(0, 0.01)).toBe(0.01);
  });
});

describe("errors located in the model", () => {
  const face = (id: number, from: number, to: number): FaceInfo => ({
    id,
    normal: [0, 0, 1],
    name: `f${id}`,
    body: "b",
    feature: { from, to },
    edit: null,
    note: null,
  });
  const faces = [face(0, 10, 40), face(1, 10, 40), face(2, 50, 80)];
  const refs: RefSpan[] = [
    { from: 60, to: 69, faces: [0], edges: [] },
    { from: 60, to: 75, faces: [0, 1], edges: [7] },
  ];

  it("prefers the innermost reference the error overlaps", () => {
    expect(locateDiagnostic({ from: 62, to: 66 }, refs, faces)).toEqual({ faces: [0], edges: [], via: "reference" });
    expect(locateDiagnostic({ from: 70, to: 72 }, refs, faces)).toEqual({ faces: [0, 1], edges: [7], via: "reference" });
  });

  it("falls back to the faces of the feature it is in", () => {
    expect(locateDiagnostic({ from: 20, to: 22 }, refs, faces)).toEqual({ faces: [0, 1], edges: [], via: "feature" });
    expect(locateDiagnostic({ from: 45, to: 46 }, refs, faces).via).toBeNull();
  });

  it("maps the last good render's spans onto the live text", () => {
    // 5 characters were inserted at the start since that render
    const map = (s: { from: number; to: number }) => ({ from: s.from + 5, to: s.to + 5 });
    expect(locateDiagnostic({ from: 66, to: 70 }, refs, faces, map).faces).toEqual([0]);
    expect(locateDiagnostic({ from: 62, to: 64 }, refs, faces, map).via).toBe("feature");
  });

  it("merges several errors", () => {
    const m = mergeLocated([
      { faces: [1], edges: [], via: "feature" },
      { faces: [1, 2], edges: [3], via: "reference" },
    ]);
    expect(m).toEqual({ faces: [1, 2], edges: [3], via: "feature" });
  });
});
