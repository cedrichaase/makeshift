// Text plans for `text` entities from the viewport (design doc §5.8, spec
// §13): the statement a new text writes, and rewriting a text's string,
// font, size and position. Pure, so the same plan builds the preview
// source while typing or dragging and the final edit.

import type { TextChange } from "./editor";
import type { NumSpan, TextRow } from "./mesh";
import { formatLiteral, parseLiteral } from "./numbers";
import type { P2 } from "./sketch-snap";

/** The font a `text` uses without `font:` (spec §6.3). */
export const DEFAULT_FONT = "Inter";
/** What a new text says until it is typed over. */
export const DEFAULT_STRING = "Text";

/** Cap heights a click picks from, by zoom (mm). */
const NICE_SIZES = [0.5, 1, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10, 12, 15, 20, 25, 30, 40, 50, 60, 80, 100, 150, 200];

const n = (v: number) => formatLiteral(v, 1);

/**
 * A string literal for `s` (spec §2): `"` and `\` escaped, braces doubled
 * so they don't interpolate, a tab as `\t`. A line break is not allowed in
 * a `text`, so it becomes a space.
 */
export function quoteString(s: string): string {
  const body = s
    .replace(/\r?\n/g, " ")
    .replace(/\\/g, "\\\\")
    .replace(/"/g, '\\"')
    .replace(/\t/g, "\\t")
    .replace(/\{/g, "{{")
    .replace(/\}/g, "}}");
  return `"${body}"`;
}

/** Same bundled font (names ignore case and repeated spaces; "Inter Regular" is "Inter"). */
export function sameFont(a: string, b: string): boolean {
  const norm = (s: string) => s.trim().split(/\s+/).join(" ").toLowerCase().replace(/ regular$/, "");
  return norm(a) === norm(b);
}

/** The statement a new text writes: `font:` only when it isn't the default. */
export function textStatement(string: string, at: P2, size: number, font: string): string {
  const f = sameFont(font, DEFAULT_FONT) ? "" : ` font: ${quoteString(font)}`;
  return `text ${quoteString(string)} at: (${n(at[0])}, ${n(at[1])}) size: ${n(size)}${f}`;
}

/** The cap height a click writes: about `px` screen pixels tall, rounded to a plain value. */
export function clickSize(mmPerPx: number, px = 36): number {
  const want = mmPerPx * px;
  let best = NICE_SIZES[0];
  for (const s of NICE_SIZES) if (Math.abs(Math.log(s / want)) < Math.abs(Math.log(best / want))) best = s;
  return best;
}

/**
 * A text drawn as a box from `a` to `b`: its height is the cap height
 * (snapped by `snapSize`), its lower left the anchor (`at:` with the
 * default left / baseline alignment). Null when it is too flat to mean a
 * size: then the press is a click.
 */
export function textFromDrag(a: P2, b: P2, min: number, snapSize: (v: number) => number): { at: P2; size: number } | null {
  const size = snapSize(Math.abs(b[1] - a[1]));
  if (size < min) return null;
  return { at: [Math.min(a[0], b[0]), Math.min(a[1], b[1])], size };
}

/** What a text edit sets; what is left out stays. */
export interface TextWant {
  string?: string;
  font?: string;
  /** Cap height, mm. */
  size?: number;
  at?: P2;
}

/**
 * Rewrite a text's literals to `want`. A note says why it can't (a value
 * is computed); null when the source changed under the literals since the
 * render. Labels that are not written yet (`font:`, `at:`) are inserted
 * after the last one; the formatter puts them in signature order.
 */
export function planTextEdit(
  doc: string,
  t: TextRow,
  want: TextWant,
  mapPos: (pos: number, assoc: number) => number,
): TextChange[] | { note: string } | null {
  const out: TextChange[] = [];
  const inserts: string[] = [];
  const literal = (span: { from: number; to: number }) => {
    const from = mapPos(span.from, 1);
    const to = mapPos(span.to, -1);
    return { from, to, text: doc.slice(from, to) };
  };
  const number = (lit: NumSpan, mm: number): boolean => {
    if (Math.abs(r2(mm) - lit.value_mm) < 0.005) return true;
    const l = literal(lit);
    if (parseLiteral(l.text) === null) return false;
    out.push({ from: l.from, to: l.to, insert: formatLiteral(r2(mm), lit.unit_mm) });
    return true;
  };
  if (want.string !== undefined && want.string !== t.string) {
    if (!t.string_span) return { note: t.string_note ?? "the string is computed: change it in code" };
    const l = literal(t.string_span);
    if (!/^".*"$/s.test(l.text)) return null;
    out.push({ from: l.from, to: l.to, insert: quoteString(want.string) });
  }
  if (want.font !== undefined && !sameFont(want.font, t.font)) {
    if (t.font_span) {
      const l = literal(t.font_span);
      if (!/^".*"$/s.test(l.text)) return null;
      out.push({ from: l.from, to: l.to, insert: quoteString(want.font) });
    } else if (t.font_note) return { note: t.font_note };
    else inserts.push(`font: ${quoteString(want.font)}`);
  }
  if (want.size !== undefined && Math.abs(want.size - t.size) >= 0.005) {
    if (!t.size_lit) return { note: t.size_note ?? "`size:` is computed: change it in code" };
    if (!number(t.size_lit, want.size)) return null;
  }
  if (want.at !== undefined && (Math.abs(want.at[0] - t.at[0]) >= 0.005 || Math.abs(want.at[1] - t.at[1]) >= 0.005)) {
    if (t.at_lit) {
      if (!number(t.at_lit[0], want.at[0]) || !number(t.at_lit[1], want.at[1])) return null;
    } else if (t.at_note) return { note: t.at_note };
    else inserts.push(`at: (${n(r2(want.at[0]))}, ${n(r2(want.at[1]))})`);
  }
  if (inserts.length) {
    const at = mapPos(t.insert_at, -1);
    out.push({ from: at, to: at, insert: inserts.map((s) => ` ${s}`).join("") });
  }
  return out;
}

/**
 * Scale a text by `s` about `pivot` (a corner of its ink box): its cap
 * height and anchor scale together, so the whole layout scales about the
 * pivot. A text whose `at:` can't be written scales about its anchor.
 * The size is rounded to 0.01 mm and the scale follows it exactly.
 */
export function scaleText(t: TextRow, pivot: P2, s: number): { size: number; at: P2 } {
  const size = Math.max(r2(t.size * s), 0.01);
  const k = size / t.size;
  const p = t.at_note ? t.at : pivot;
  return { size, at: [r2(p[0] + k * (t.at[0] - p[0])), r2(p[1] + k * (t.at[1] - p[1]))] };
}

function r2(x: number): number {
  return Math.round(x * 100) / 100 + 0;
}
