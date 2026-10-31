// Text plans for dragging a face (spec §13): the face's own literal (an
// extrude's `by:`, a box's `size:`, a sketch dimension, a `push`'s `by:`),
// or, for a face no literal drives, a new `push <ref> by: <d>` appended at
// the end of its body. Pure, so the same plan builds the preview source
// during a drag and the final edit.

import type { ChangeSet, EditorState } from "@codemirror/state";
import { planFaceEdit, type TextChange } from "./editor";
import type { BodyRow, FaceEdit, FaceInfo } from "./mesh";
import { MIN_MM, formatLiteral } from "./numbers";

/** The drag of a face with a `push` reference: the new `by:` is the travel itself. */
export const PUSH_EDIT: FaceEdit = { from: 0, to: 0, value_mm: 0, unit_mm: 1, scale: 1, linked: [], signed: true };

/** What dragging the face edits, or null if it is not draggable. */
export function dragEdit(face: FaceInfo): FaceEdit | null {
  return face.edit ?? (face.push ? PUSH_EDIT : null);
}

const STALE = "the source changed under this face; try again after it re-renders";

/** Append `push <reference> by: <v>` as the body's last statement, plus its lazy bindings. */
export function planPushAppend(
  doc: string,
  at: number,
  indent: string,
  reference: string,
  valueMm: number,
  bindings: { at: number; text: string }[] = [],
): TextChange[] {
  const lead = at > 0 && doc[at - 1] !== "\n" ? "\n" : "";
  const out: TextChange[] = [{ from: at, to: at, insert: `${lead}${indent}push ${reference} by: ${formatLiteral(valueMm, 1)}\n` }];
  for (const b of bindings) out.push({ from: b.at, to: b.at, insert: b.text });
  return out;
}

/** Remove the whole lines `from..to` touches, newline included. */
export function planRemoveLines(doc: string, from: number, to: number): TextChange[] {
  const start = doc.lastIndexOf("\n", from - 1) + 1;
  const nl = doc.indexOf("\n", to);
  return [{ from: start, to: nl < 0 ? doc.length : nl + 1, insert: "" }];
}

/**
 * The changes (live document) for dragging `face` to `valueMm`; null when
 * nothing changes, a message when the rendered spans are stale. `body` is
 * the face's body row (for appending a `push`).
 */
export function planFaceDrag(
  state: EditorState,
  face: FaceInfo,
  valueMm: number,
  sinceRender: ChangeSet,
  body: BodyRow | undefined,
): TextChange[] | string | null {
  const edit = face.edit;
  if (edit) {
    if (edit.remove && valueMm === 0) {
      // a push dragged back to nothing: remove it (like a fillet dragged to 0)
      if (sinceRender.touchesRange(edit.remove.from, edit.remove.to)) return STALE;
      const from = sinceRender.mapPos(edit.remove.from, 1);
      const to = sinceRender.mapPos(edit.remove.to, -1);
      return planRemoveLines(state.doc.toString(), from, to);
    }
    return planFaceEdit(state, edit, valueMm, sinceRender);
  }
  if (!face.push || !body) return null;
  if (valueMm === 0) return null;
  return planPushAppend(
    state.doc.toString(),
    sinceRender.mapPos(body.append_at, -1),
    body.indent,
    face.push.reference,
    valueMm,
    face.push.bindings.map((b) => ({ at: sinceRender.mapPos(b.at, 1), text: b.text })),
  );
}

// ---------------------------------------------------------------------------
// Dragging several selected faces together (design doc §4.1): the pointer's
// travel along the grabbed face's normal moves every face by the same
// distance along its own outward normal.

/** A selected face that moves in a group drag, with its (sign-corrected) edit. */
export interface GroupFace {
  face: FaceInfo;
  edit: FaceEdit;
}

/** How a selection splits up for a group drag. */
export interface GroupPlan {
  /** The faces whose text the drag rewrites, the grabbed face first if it is draggable. */
  moved: GroupFace[];
  /** Draggable, but driven by the same number as an earlier face: they move with it. */
  shared: FaceInfo[];
  /** Not draggable (no literal, no `push`): left where they are. */
  fixed: FaceInfo[];
}

/**
 * Split selected faces for a group drag. `edits` gives each draggable face
 * its edit (the viewport flips `scale` for a hole's wall). A number can only
 * take one value, so of the faces one literal (or one `param`) drives, only
 * the first is planned; the others follow it. Null when nothing is draggable.
 */
export function planGroup(faces: FaceInfo[], grabbed: number, edits: (face: FaceInfo) => FaceEdit | null): GroupPlan | null {
  const ordered = [...faces.filter((f) => f.id === grabbed), ...faces.filter((f) => f.id !== grabbed)];
  const out: GroupPlan = { moved: [], shared: [], fixed: [] };
  const literals = new Set<string>();
  for (const face of ordered) {
    const edit = edits(face);
    if (!edit) {
      out.fixed.push(face);
      continue;
    }
    if (face.edit) {
      const key = `${face.edit.from}:${face.edit.to}`;
      if (literals.has(key)) {
        out.shared.push(face);
        continue;
      }
      literals.add(key);
    }
    out.moved.push({ face, edit });
  }
  return out.moved.length ? out : null;
}

/**
 * The group's travel (mm) for a pointer travel: snapped to the grid (0 =
 * 0.01 mm), then held where the first face would reach the smallest size
 * it may have (sizes and depths never reach 0, see `pushPullValue`).
 */
export function groupTravel(edits: FaceEdit[], travelMm: number, gridMm: number): number {
  const step = gridMm > 0 ? gridMm : 0.01;
  let t = round2(Math.round(travelMm / step) * step);
  let lo = -Infinity;
  let hi = Infinity;
  for (const e of edits) {
    if (e.signed || e.scale === 0) continue;
    // keep the value on its side of zero, at least MIN_MM away
    const limit = ((e.value_mm < 0 ? -MIN_MM : MIN_MM) - e.value_mm) / e.scale;
    if (e.value_mm < 0 === e.scale > 0) hi = Math.min(hi, limit);
    else lo = Math.max(lo, limit);
  }
  if (t < lo) t = lo;
  if (t > hi) t = hi;
  return t === 0 ? 0 : t;
}

/** A group face's new value for the group's travel, rounded to 0.01 mm. */
export function groupValue(edit: FaceEdit, travelMm: number): number {
  const v = round2(edit.value_mm + travelMm * edit.scale);
  return v === 0 ? 0 : v;
}

/**
 * The changes (live document) for a group drag: each face's own plan
 * (`planFaceDrag`), merged into one sorted, non-overlapping list for a
 * single transaction. Identical changes (a lazy binding two faces need, a
 * number both set to the same value) are written once; the `push` statements appended to one body go in one
 * insert, in the group's order. A face whose plan overlaps an earlier
 * face's (a linked number they share) is left to the earlier one. Null when
 * nothing changes, a message when the rendered spans are stale.
 */
export function planGroupDrag(
  state: EditorState,
  members: { face: FaceInfo; valueMm: number }[],
  sinceRender: ChangeSet,
  bodyOf: (name: string) => BodyRow | undefined,
): TextChange[] | string | null {
  const claimed: TextChange[] = [];
  const appends = new Map<number, string[]>();
  const doc = state.doc.toString();
  const overlaps = (a: TextChange, b: TextChange) =>
    a.from === a.to && b.from === b.to ? a.from === b.from : a.from < b.to && b.from < a.to;
  const same = (a: TextChange, b: TextChange) => a.from === b.from && a.to === b.to && a.insert === b.insert;
  for (const { face, valueMm } of members) {
    const body = bodyOf(face.body);
    const plan = planFaceDrag(state, face, valueMm, sinceRender, body);
    if (typeof plan === "string") return plan;
    if (!plan) continue;
    let mine = plan;
    let append: { at: number; line: string } | null = null;
    if (!face.edit && body) {
      // a new `push` (the first change): gathered per body, written as one insert
      const at = sinceRender.mapPos(body.append_at, -1);
      append = { at, line: plan[0].insert.replace(/^\n/, "") };
      mine = plan.slice(1);
    }
    const fresh = mine.filter((c) => !claimed.some((k) => same(c, k)));
    if (fresh.some((c) => claimed.some((k) => overlaps(c, k)))) continue;
    claimed.push(...fresh);
    if (append) {
      const lines = appends.get(append.at) ?? [];
      if (!lines.includes(append.line)) lines.push(append.line);
      appends.set(append.at, lines);
    }
  }
  for (const [at, lines] of appends) {
    const lead = at > 0 && doc[at - 1] !== "\n" ? "\n" : "";
    claimed.push({ from: at, to: at, insert: lead + lines.join("") });
  }
  if (!claimed.length) return null;
  // Sorted by position; an insert at the end of a removed line goes after the removal.
  return claimed.sort((a, b) => a.from - b.from || a.to - b.to);
}

function round2(x: number): number {
  return Math.round(x * 100) / 100;
}
