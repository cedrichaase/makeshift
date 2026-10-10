// Value rounding for GUI-written numbers (spec §13 "Rounding": values are
// snapped to the active grid, or rounded to 0.01 mm; never `12.48291`).

import type { FaceEdit } from "./mesh";

/** Smallest value the push/pull spike writes; all stub edits are sizes. */
export const MIN_MM = 0.01;

/**
 * New value (mm) for a face dragged `travelMm` along its normal.
 * `gridMm` = 0 means "no grid": round to 0.01 mm.
 */
export function pushPullValue(edit: FaceEdit, travelMm: number, gridMm: number): number {
  const raw = edit.value_mm + travelMm * edit.scale;
  const step = gridMm > 0 ? gridMm : 0.01;
  const snapped = Math.round(raw / step) * step;
  return Math.max(MIN_MM, round2(snapped));
}

/** The face travel that produces exactly `valueMm` (for previewing a snapped value). */
export function travelFor(edit: FaceEdit, valueMm: number): number {
  return (valueMm - edit.value_mm) / edit.scale;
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
