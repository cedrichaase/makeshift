import { describe, expect, it } from "vitest";
import { applyChanges } from "./edge-ops";
import type { NumSpan, TextRow } from "./mesh";
import { clickSize, planTextEdit, quoteString, sameFont, scaleText, textFromDrag, textStatement } from "./text-edit";

/** A TextRow for the first `text` statement of `doc`, as the evaluator would report it. */
function row(doc: string, over: Partial<TextRow> = {}): TextRow {
  const stmt = doc.indexOf("text ");
  const end = doc.indexOf("\n", stmt);
  const line = doc.slice(stmt, end);
  const span = (re: RegExp) => {
    const m = re.exec(line);
    return m ? { from: stmt + m.index, to: stmt + m.index + m[0].length } : null;
  };
  const num = (re: RegExp): NumSpan | null => {
    const m = re.exec(line);
    if (!m) return null;
    const from = stmt + m.index + m[0].indexOf(m[1]);
    return { from, to: from + m[1].length, value_mm: Number(m[1]), unit_mm: 1 };
  };
  const at = /at: \((-?[\d.]+), (-?[\d.]+)\)/.exec(line);
  const ax = at && num(/at: \((-?[\d.]+)/);
  const ayFrom = at ? stmt + at.index + at[0].lastIndexOf(at[2]) : 0;
  const ay: NumSpan | null = at ? { from: ayFrom, to: ayFrom + at[2].length, value_mm: Number(at[2]), unit_mm: 1 } : null;
  const font = /font: "([^"]*)"/.exec(line);
  return {
    string: /"([^"]*)"/.exec(line)?.[1] ?? "",
    font: font ? font[1] : "Inter",
    size: Number(/size: ([\d.]+)/.exec(line)![1]),
    at: at ? [Number(at[1]), Number(at[2])] : [0, 0],
    bounds: [
      [0, 0],
      [10, 5],
    ],
    string_span: span(/"[^"]*"/),
    string_note: null,
    font_span: font ? span(/(?<=font: )"[^"]*"/) : null,
    font_note: null,
    size_lit: num(/size: ([\d.]+)/),
    size_note: null,
    at_lit: ax && ay ? [ax, ay] : null,
    at_note: null,
    insert_at: end,
    ...over,
  };
}

const id = (p: number) => p;

describe("text edits", () => {
  it("quotes strings so they read back as typed", () => {
    expect(quoteString("hi")).toBe('"hi"');
    expect(quoteString('say "hi"')).toBe('"say \\"hi\\""');
    expect(quoteString("a\\b")).toBe('"a\\\\b"');
    expect(quoteString("{w}")).toBe('"{{w}}"');
    expect(quoteString("a\tb\nc")).toBe('"a\\tb c"');
  });

  it("matches font names like the evaluator", () => {
    expect(sameFont("inter regular", "Inter")).toBe(true);
    expect(sameFont("IBM  Plex Mono", "ibm plex mono")).toBe(true);
    expect(sameFont("Inter Bold", "Inter")).toBe(false);
  });

  it("writes a new text with the default font left out", () => {
    expect(textStatement("Text", [4, -2.5], 8, "Inter")).toBe('text "Text" at: (4, -2.5) size: 8');
    expect(textStatement("Hi", [0, 0], 5, "Bebas Neue")).toBe('text "Hi" at: (0, 0) size: 5 font: "Bebas Neue"');
  });

  it("sizes a click by the zoom and a drag by its height", () => {
    expect(clickSize(0.25)).toBe(10);
    expect(clickSize(0.01)).toBe(0.5);
    const snap1 = (v: number) => Math.round(v);
    expect(textFromDrag([10, 20], [0, 12.2], 0.5, snap1)).toEqual({ at: [0, 12.2], size: 8 });
    expect(textFromDrag([0, 0], [30, 0.2], 0.5, snap1)).toBeNull();
  });

  it("rewrites the string, size and position in place", () => {
    const doc = 'sketch s1 on: xy\n  text "Text" at: (4, 2) size: 8\n';
    const t = row(doc);
    const plan = planTextEdit(doc, t, { string: 'Tag "1"', size: 5.5, at: [1, 2] }, id);
    expect(Array.isArray(plan)).toBe(true);
    expect(applyChanges(doc, plan as never)).toBe('sketch s1 on: xy\n  text "Tag \\"1\\"" at: (1, 2) size: 5.5\n');
  });

  it("inserts font: and at: when they are not written", () => {
    const doc = 'sketch s1 on: xy\n  text "Hi" size: 8\n';
    const plan = planTextEdit(doc, row(doc), { font: "Pacifico", at: [3, 0] }, id);
    expect(applyChanges(doc, plan as never)).toBe('sketch s1 on: xy\n  text "Hi" size: 8 font: "Pacifico" at: (3, 0)\n');
  });

  it("replaces a written font, and leaves an equal one alone", () => {
    const doc = 'sketch s1 on: xy\n  text "Hi" at: (0, 0) size: 8 font: "Inter Bold"\n';
    const t = row(doc);
    expect(applyChanges(doc, planTextEdit(doc, t, { font: "Zilla Slab" }, id) as never)).toContain('font: "Zilla Slab"');
    expect(planTextEdit(doc, t, { font: "inter bold" }, id)).toEqual([]);
  });

  it("says why a computed value can't change", () => {
    const doc = 'sketch s1 on: xy\n  text name at: (0, 0) size: 8\n';
    const t = row(doc, { string: "MAKESHIFT", string_span: null, string_note: "the string is computed: change it in code" });
    expect(planTextEdit(doc, t, { string: "X" }, id)).toEqual({ note: "the string is computed: change it in code" });
    expect(planTextEdit(doc, row(doc, { font_note: "`font:` is computed: change it in code" }), { font: "Pacifico" }, id)).toEqual({
      note: "`font:` is computed: change it in code",
    });
  });

  it("refuses literals that changed since the render", () => {
    const doc = 'sketch s1 on: xy\n  text "Text" at: (4, 2) size: 8\n';
    const t = row(doc);
    const edited = doc.replace("size: 8", "size: q");
    expect(planTextEdit(edited, t, { size: 6 }, id)).toBeNull();
  });

  it("scales about a corner of the ink box", () => {
    const t = row('sketch s1 on: xy\n  text "Text" at: (10, 10) size: 8\n');
    // the pivot stays put: the anchor moves away from it by the same factor
    expect(scaleText(t, [10, 8], 1.5)).toEqual({ size: 12, at: [10, 11] });
    expect(scaleText(t, [30, 20], 0.5)).toEqual({ size: 4, at: [20, 15] });
    // an `at:` that can't be written: about the anchor
    expect(scaleText({ ...t, at_note: "computed" }, [30, 20], 0.5)).toEqual({ size: 4, at: [10, 10] });
  });
});
