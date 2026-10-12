// Text plans for dragging a face (spec §13): the face's own literal (an
// extrude's `by:`, a box's `size:`, a sketch dimension, a `push`'s `by:`),
// or, for a face no literal drives, a new `push <ref> by: <d>` appended at
// the end of its body. Pure, so the same plan builds the preview source
// during a drag and the final edit.

import type { ChangeSet, EditorState } from "@codemirror/state";
import { planFaceEdit, type TextChange } from "./editor";
import type { BodyRow, FaceEdit, FaceInfo } from "./mesh";
import { formatLiteral } from "./numbers";

/** The drag of a face with a `push` reference: the new `by:` is the travel itself. */
export const PUSH_EDIT: FaceEdit = { from: 0, to: 0, value_mm: 0, unit_mm: 1, scale: 1, linked: [], signed: true };

/** What dragging the face edits, or null if it is not draggable. */
export function dragEdit(face: FaceInfo): FaceEdit | null {
  return face.edit ?? (face.push ? PUSH_EDIT : null);
}

const STALE = "the source changed under this face; try again after it re-renders";

/** Append `push <reference> by: <v>` as the body's last statement, plus a lazy binding. */
export function planPushAppend(
  doc: string,
  at: number,
  indent: string,
  reference: string,
  valueMm: number,
  binding: { at: number; text: string } | null = null,
): TextChange[] {
  const lead = at > 0 && doc[at - 1] !== "\n" ? "\n" : "";
  const out: TextChange[] = [{ from: at, to: at, insert: `${lead}${indent}push ${reference} by: ${formatLiteral(valueMm, 1)}\n` }];
  if (binding) out.push({ from: binding.at, to: binding.at, insert: binding.text });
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
  const b = face.push.binding;
  return planPushAppend(
    state.doc.toString(),
    sinceRender.mapPos(body.append_at, -1),
    body.indent,
    face.push.reference,
    valueMm,
    b ? { at: sinceRender.mapPos(b.at, 1), text: b.text } : null,
  );
}
