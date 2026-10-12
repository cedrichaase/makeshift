// Value rounding for GUI-written numbers (spec §13 "Rounding": values are
// snapped to the active grid, or rounded to 0.01 mm; never `12.48291`).

import type { FaceEdit, LinkedEdit } from "./mesh";

/** Smallest magnitude a push/pull writes: sizes, depths and `by:` never reach 0. */
export const MIN_MM = 0.01;

/**
 * New value (mm) for a face dragged `travelMm` along its normal.
 * `gridMm` = 0 means "no grid": round to 0.01 mm. The value keeps its sign
 * (an extrude with a negative `by:` stays negative).
 */
export function pushPullValue(edit: FaceEdit, travelMm: number, gridMm: number): number {
  const raw = edit.value_mm + travelMm * edit.scale;
  const step = gridMm > 0 ? gridMm : 0.01;
  const snapped = round2(Math.round(raw / step) * step);
  // A coordinate or a push's `by:` may cross zero (zero removes a push).
  if (edit.signed) return snapped === 0 ? 0 : snapped;
  return edit.value_mm < 0 ? Math.min(-MIN_MM, snapped) : Math.max(MIN_MM, snapped);
}

/** The face travel that produces exactly `valueMm` (for previewing a snapped value). */
export function travelFor(edit: FaceEdit, valueMm: number): number {
  return (valueMm - edit.value_mm) / edit.scale;
}

/** A linked number's value once the main literal is `valueMm`, rounded to 0.01 mm. */
export function linkedValue(edit: FaceEdit, link: LinkedEdit, valueMm: number): number {
  return round2(link.value_mm + travelFor(edit, valueMm) * link.scale);
}

/**
 * Format a value in mm as the literal to write in the literal's own unit
 * (the unit suffix in the source is left untouched).
 */
export function formatLiteral(valueMm: number, unitMm: number): string {
  const v = valueMm / unitMm;
  // 0.01 mm resolution, expressed in the literal's unit.
  const decimals = Math.max(0, Math.ceil(Math.log10(unitMm / 0.01) - 1e-9));
  let s = v.toFixed(decimals);
  if (s.includes(".")) s = s.replace(/0+$/, "").replace(/\.$/, "");
  if (s === "-0") s = "0";
  return s;
}

function round2(x: number): number {
  return Math.round(x * 100) / 100;
}

/** Parse the literal currently at the span; null if it no longer looks like one. */
export function parseLiteral(text: string): number | null {
  return /^-?\d+(\.\d+)?([eE][+-]?\d+)?$/.test(text) ? Number(text) : null;
}
