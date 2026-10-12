// Errors located in the 3D view (spec §13 editor rules: "the last good
// model, dimmed, with the error located in both the text and the 3D view").
// A diagnostic's span is matched against the last good render: a reference
// expression it overlaps (what `plate.end` resolved to then), else the
// feature statement it lies in (that feature's faces).

import type { FaceInfo, RefSpan, Span } from "./mesh";

export interface Located {
  faces: number[];
  edges: number[];
  /** `reference` when a reference expression matched, `feature` for a feature's faces. */
  via: "reference" | "feature" | null;
}

const NOTHING: Located = { faces: [], edges: [], via: null };

/**
 * Where a diagnostic is in the last good model. All spans must already be
 * in the same (live document) offsets; `map` maps spans of the last good
 * render onto them (null if the span was deleted). Pure, for testing.
 */
export function locateDiagnostic(
  diag: Span,
  refs: RefSpan[],
  faces: FaceInfo[],
  map: (s: Span) => Span | null = (s) => s,
): Located {
  const overlaps = (s: Span) => s.from < Math.max(diag.to, diag.from + 1) && Math.max(s.to, s.from + 1) > diag.from;
  // the innermost reference overlapping the diagnostic
  let best: { r: RefSpan; len: number } | null = null;
  for (const r of refs) {
    const s = map(r);
    if (!s || !overlaps(s)) continue;
    if (!r.faces.length && !r.edges.length) continue;
    const len = s.to - s.from;
    if (!best || len < best.len) best = { r, len };
  }
  if (best) return { faces: [...best.r.faces], edges: [...best.r.edges], via: "reference" };
  // the faces of the innermost feature statement containing it
  let feature: { span: Span; len: number } | null = null;
  for (const f of faces) {
    const s = f.feature && map(f.feature);
    if (!s || !(s.from <= diag.from && diag.from <= s.to)) continue;
    const len = s.to - s.from;
    if (!feature || len < feature.len) feature = { span: s, len };
  }
  if (!feature) return NOTHING;
  const span = feature.span;
  const ids = faces.filter((f) => {
    const s = f.feature && map(f.feature);
    return s && s.from === span.from && s.to === span.to;
  });
  return { faces: ids.map((f) => f.id), edges: [], via: "feature" };
}

/** Union of several located diagnostics. Pure, for testing. */
export function mergeLocated(all: Located[]): Located {
  const faces = new Set<number>();
  const edges = new Set<number>();
  let via: Located["via"] = null;
  for (const l of all) {
    l.faces.forEach((f) => faces.add(f));
    l.edges.forEach((e) => edges.add(e));
    via = via ?? l.via;
  }
  return { faces: [...faces], edges: [...edges], via };
}
