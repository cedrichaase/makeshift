// CodeMirror 6 editor for `.shift` source, plus the plumbing that lets the
// viewport rewrite the text (spec §13: every gesture is a text edit).

import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { bracketMatching, indentUnit } from "@codemirror/language";
import { ChangeSet, EditorState, StateEffect, StateField, type Extension } from "@codemirror/state";
import {
  Decoration,
  EditorView,
  drawSelection,
  highlightActiveLine,
  highlightActiveLineGutter,
  keymap,
  lineNumbers,
  type DecorationSet,
} from "@codemirror/view";
import type { FaceEdit } from "./mesh";
import { formatLiteral, parseLiteral } from "./numbers";
import { shiftHighlight, shiftLanguage } from "./shift-lang";

/**
 * Accumulates every change made to the document after a point in time, so a
 * source span reported for an older revision (the one that was rendered) can
 * be mapped onto the current document.
 */
export class ChangeTracker {
  changes: ChangeSet;
  constructor(docLength: number) {
    this.changes = ChangeSet.empty(docLength);
  }
}

/**
 * Work out the text change for a push/pull: map the literal's span from the
 * rendered revision onto `state` and format the new value. Returns `null`
 * when nothing changes, or an error message when the span is stale (the user
 * edited inside the literal since the render). Pure, for testing.
 */
export function planFaceEdit(
  state: EditorState,
  edit: FaceEdit,
  valueMm: number,
  sinceRender: ChangeSet,
): { from: number; to: number; insert: string } | string | null {
  if (sinceRender.touchesRange(edit.from, edit.to)) {
    return "the source changed under this face; try again after it re-renders";
  }
  const from = sinceRender.mapPos(edit.from, 1);
  const to = sinceRender.mapPos(edit.to, -1);
  const current = state.sliceDoc(from, to);
  if (to <= from || parseLiteral(current) === null) {
    return "the source changed under this face; try again after it re-renders";
  }
  const insert = formatLiteral(valueMm, edit.unit_mm);
  return insert === current ? null : { from, to, insert };
}

const flashEffect =StateEffect.define<{ from: number; to: number } | null>();
const flashField = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(deco, tr) {
    deco = deco.map(tr.changes);
    for (const e of tr.effects) {
      if (e.is(flashEffect)) {
        deco = e.value ? Decoration.set([Decoration.mark({ class: "cm-viewport-edit" }).range(e.value.from, e.value.to)]) : Decoration.none;
      }
    }
    return deco;
  },
  provide: (f) => EditorView.decorations.from(f),
});

export interface ShiftEditor {
  view: EditorView;
  /** Start tracking changes from now (call when a render request is sent). */
  track(): ChangeTracker;
  untrack(t: ChangeTracker): void;
  /**
   * Rewrite the literal a face edit points at. `tracker` maps the span from
   * the rendered revision to the current document. Returns an error message
   * if the span is stale.
   */
  applyFaceEdit(edit: FaceEdit, valueMm: number, tracker: ChangeTracker): string | null;
  setText(text: string): void;
}

export function createEditor(parent: HTMLElement, doc: string, onDocChanged: (text: string, fromViewport: boolean) => void): ShiftEditor {
  const trackers = new Set<ChangeTracker>();

  const extensions: Extension[] = [
    lineNumbers(),
    highlightActiveLineGutter(),
    history(),
    drawSelection(),
    highlightActiveLine(),
    bracketMatching(),
    indentUnit.of("  "),
    EditorState.tabSize.of(2),
    shiftLanguage,
    shiftHighlight,
    flashField,
    // Code, not prose: no iOS autocorrect, auto-capitalisation or smart quotes.
    EditorView.contentAttributes.of({
      autocorrect: "off",
      autocapitalize: "off",
      spellcheck: "false",
      inputmode: "text",
    }),
    keymap.of([...defaultKeymap, ...historyKeymap, indentWithTab]),
    EditorView.updateListener.of((u) => {
      if (!u.docChanged) return;
      for (const t of trackers) t.changes = t.changes.compose(u.changes);
      onDocChanged(u.state.doc.toString(), u.transactions.some((tr) => tr.isUserEvent("input.viewport")));
    }),
    EditorView.theme(
      {
        "&": { height: "100%", fontSize: "13px", backgroundColor: "#16181d", color: "#d7dae0" },
        ".cm-content": { fontFamily: "ui-monospace, SFMono-Regular, Menlo, monospace", caretColor: "#ffcc66" },
        ".cm-gutters": { backgroundColor: "#16181d", color: "#4b5263", border: "none" },
        ".cm-activeLine": { backgroundColor: "#1f232b" },
        ".cm-activeLineGutter": { backgroundColor: "#1f232b" },
        "&.cm-focused .cm-selectionBackground, .cm-selectionBackground": { backgroundColor: "#2f3a4f !important" },
      },
      { dark: true },
    ),
  ];

  const view = new EditorView({ parent, state: EditorState.create({ doc, extensions }) });

  return {
    view,
    track() {
      const t = new ChangeTracker(view.state.doc.length);
      trackers.add(t);
      return t;
    },
    untrack(t) {
      trackers.delete(t);
    },
    applyFaceEdit(edit, valueMm, tracker) {
      const plan = planFaceEdit(view.state, edit, valueMm, tracker.changes);
      if (typeof plan === "string") return plan;
      if (!plan) return null;
      const { from, to, insert } = plan;
      view.dispatch({
        changes: { from, to, insert },
        // `input.viewport` keeps it a normal, undoable text edit while still
        // letting listeners tell GUI edits from typing.
        userEvent: "input.viewport",
        effects: [flashEffect.of({ from, to: from + insert.length }), EditorView.scrollIntoView(from, { y: "nearest" })],
      });
      setTimeout(() => view.dispatch({ effects: flashEffect.of(null) }), 900);
      return null;
    },
    setText(text) {
      view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: text } });
    },
  };
}
