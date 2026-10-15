// CodeMirror 6 editor for `.shift` source, plus the plumbing that lets the
// viewport rewrite the text (spec §13: every gesture is a text edit).

import { defaultKeymap, history, historyKeymap, indentWithTab, isolateHistory, redo, undo } from "@codemirror/commands";
import { bracketMatching, indentUnit } from "@codemirror/language";
import { ChangeSet, EditorState, RangeSet, StateEffect, StateField, type Extension } from "@codemirror/state";
import {
  Decoration,
  EditorView,
  GutterMarker,
  type KeyBinding,
  WidgetType,
  drawSelection,
  gutter,
  highlightActiveLine,
  highlightActiveLineGutter,
  keymap,
  lineNumbers,
  type DecorationSet,
} from "@codemirror/view";
import type { Diag, FaceEdit, Span } from "./mesh";
import { formatLiteral, linkedValue, parseLiteral } from "./numbers";
import { shiftHighlight, shiftLanguage } from "./shift-lang";

/**
 * Which history command a key press asks for, matching CodeMirror's
 * `historyKeymap`: Mod-Z undoes, Mod-Shift-Z redoes, and so does Ctrl-Y off
 * the Mac. Mod is Cmd on Apple platforms and Ctrl elsewhere. Pure, for testing.
 */
export function historyKey(
  e: { key: string; metaKey: boolean; ctrlKey: boolean; altKey: boolean; shiftKey: boolean },
  mac: boolean,
): "undo" | "redo" | null {
  const mod = mac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey;
  if (!mod || e.altKey) return null;
  const k = e.key.toLowerCase();
  if (k === "z") return e.shiftKey ? "redo" : "undo";
  if (k === "y" && !mac && !e.shiftKey) return "redo";
  return null;
}

/**
 * Make undo/redo work wherever focus is (the viewport, a toolbar button), not
 * only inside the editor: every viewport gesture is a text edit, so the
 * editor's history is the app's history. The editor itself and other text
 * fields (e.g. the fillet radius input) keep their own handling.
 */
export function installGlobalHistoryKeys(view: EditorView): void {
  const mac = /Mac|iPhone|iPad/.test(navigator.platform);
  window.addEventListener("keydown", (e) => {
    if (e.defaultPrevented) return;
    const cmd = historyKey(e, mac);
    if (!cmd) return;
    const t = e.target;
    if (t instanceof Node && view.dom.contains(t)) return;
    if (t instanceof HTMLElement && (t.isContentEditable || t instanceof HTMLTextAreaElement || isTextInput(t))) return;
    // Also keeps the native Edit > Undo menu item from firing a second time.
    e.preventDefault();
    (cmd === "undo" ? undo : redo)(view);
  });
}

export function isTextInput(el: HTMLElement): boolean {
  if (!(el instanceof HTMLInputElement)) return false;
  return !["button", "checkbox", "color", "file", "image", "radio", "range", "reset", "submit"].includes(el.type);
}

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

export interface TextChange {
  from: number;
  to: number;
  insert: string;
}

const STALE = "the source changed under this face; try again after it re-renders";

/**
 * Work out the text changes for a push/pull: map the driving literal's span
 * (and those of any linked numbers, such as a box's `at:`) from the rendered
 * revision onto `state` and format the new values. Returns `null` when
 * nothing changes, or an error message when a span is stale (the user edited
 * inside a literal since the render). Pure, for testing.
 */
export function planFaceEdit(
  state: EditorState,
  edit: FaceEdit,
  valueMm: number,
  sinceRender: ChangeSet,
): TextChange[] | string | null {
  const literal = (from0: number, to0: number, unitMm: number, v: number): TextChange | string | null => {
    if (sinceRender.touchesRange(from0, to0)) return STALE;
    const from = sinceRender.mapPos(from0, 1);
    const to = sinceRender.mapPos(to0, -1);
    const current = state.sliceDoc(from, to);
    if (to <= from || parseLiteral(current) === null) return STALE;
    const insert = formatLiteral(v, unitMm);
    return insert === current ? null : { from, to, insert };
  };
  const changes: TextChange[] = [];
  const main = literal(edit.from, edit.to, edit.unit_mm, valueMm);
  if (typeof main === "string") return main;
  if (!main) return null;
  changes.push(main);
  for (const link of edit.linked) {
    const v = linkedValue(edit, link, valueMm);
    if (link.insert) {
      // The label is not written yet: insert it (all-zero vector but for the moved part).
      if (v === link.value_mm) continue;
      const at = sinceRender.mapPos(link.from, -1);
      changes.push({ from: at, to: at, insert: link.insert.prefix + formatLiteral(v, link.unit_mm) + link.insert.suffix });
      continue;
    }
    const c = literal(link.from, link.to, link.unit_mm, v);
    if (typeof c === "string") return c;
    if (c) changes.push(c);
  }
  return changes;
}

/** A source span from the rendered revision, mapped onto the live document (null if deleted). */
export function mapSpan(span: { from: number; to: number }, sinceRender: ChangeSet): { from: number; to: number } | null {
  const from = sinceRender.mapPos(span.from, 1);
  const to = Math.max(from, sinceRender.mapPos(span.to, -1));
  return to < from ? null : { from, to };
}

/** A decoration field whose content is replaced by one effect and mapped through edits. */
function decoField() {
  const set = StateEffect.define<DecorationSet>();
  const field = StateField.define<DecorationSet>({
    create: () => Decoration.none,
    update(deco, tr) {
      deco = deco.map(tr.changes);
      for (const e of tr.effects) if (e.is(set)) deco = e.value;
      return deco;
    },
    provide: (f) => EditorView.decorations.from(f),
  });
  return { set, field };
}

/** A body's visibility on its `body` header line (design doc §4.5): click to toggle. */
export interface BodyMark {
  name: string;
  /** UTF-16 offset of the `body` header in the rendered revision. */
  at: number;
  visible: boolean;
  exported: boolean;
}

class EyeMarker extends GutterMarker {
  constructor(
    readonly mark: BodyMark,
    readonly onToggle: (name: string) => void,
  ) {
    super();
  }
  eq(o: EyeMarker): boolean {
    return o.mark.name === this.mark.name && o.mark.visible === this.mark.visible && o.mark.exported === this.mark.exported;
  }
  toDOM(): Node {
    const { name, visible, exported } = this.mark;
    const el = document.createElement("span");
    el.className = `cm-body-eye${visible ? "" : " cm-body-hidden"}`;
    el.textContent = visible ? "◉" : "○";
    el.title =
      `${visible ? "Hide" : "Show"} ${name} in the viewport` +
      (exported ? " (exported)" : " (not exported: hidden by default)");
    el.setAttribute("role", "button");
    el.setAttribute("aria-pressed", String(visible));
    el.addEventListener("mousedown", (e) => {
      // Keep the caret (and focus) where it is.
      e.preventDefault();
      this.onToggle(name);
    });
    return el;
  }
}

const setEyes = StateEffect.define<RangeSet<GutterMarker>>();
const eyes = StateField.define<RangeSet<GutterMarker>>({
  create: () => RangeSet.empty,
  update(set, tr) {
    set = set.map(tr.changes);
    for (const e of tr.effects) if (e.is(setEyes)) set = e.value;
    return set;
  },
});

const flash = decoField();
const featureMark = decoField();
const diagMarks = decoField();
/** Uses of deleted names (spec §13 "Delete a feature"), in live-document offsets. */
const nameMarks = decoField();

/** A one-click fix offered on a diagnostic. */
export interface DiagFix {
  kind: "delete-dependants";
  /** The name whose binding is gone. */
  name: string;
  label: string;
}

/** A diagnostic as the editor shows it: optionally with a quick fix. */
export type EditorDiag = Diag & { fix?: DiagFix };

/** What clicking a diagnostic's message or its fix does. */
interface DiagHandlers {
  click(d: EditorDiag): void;
  fix(f: DiagFix): void;
}

/**
 * The quick fix for an evaluator diagnostic, if any: an undefined name gets
 * "delete dependants" (spec §13). Pure, for testing.
 */
export function quickFixFor(d: Diag): DiagFix | undefined {
  const m = /^undefined name `([A-Za-z_][A-Za-z0-9_]*)`/.exec(d.message);
  return m ? { kind: "delete-dependants", name: m[1], label: "delete dependants" } : undefined;
}

/** The diagnostic's message after the end of its line (spec §13: errors located in the text). */
class DiagWidget extends WidgetType {
  constructor(
    readonly d: EditorDiag,
    readonly on: DiagHandlers | null,
  ) {
    super();
  }
  eq(o: DiagWidget): boolean {
    return (
      o.d.message === this.d.message &&
      o.d.severity === this.d.severity &&
      o.d.from === this.d.from &&
      o.d.fix?.name === this.d.fix?.name
    );
  }
  toDOM(): HTMLElement {
    const el = document.createElement("span");
    el.className = `cm-diag-message cm-diag-${this.d.severity}`;
    const msg = document.createElement("span");
    msg.className = "cm-diag-text";
    msg.textContent = this.d.label ? `${this.d.message} (${this.d.label})` : this.d.message;
    msg.title = (this.d.help ? `help: ${this.d.help}\n` : "") + "click to show it in the model";
    el.append(msg);
    const on = this.on;
    if (on) {
      msg.addEventListener("mousedown", (e) => {
        e.preventDefault();
        on.click(this.d);
      });
    }
    const fix = this.d.fix;
    if (fix && on) {
      const b = document.createElement("button");
      b.className = "cm-diag-fix";
      b.textContent = fix.label;
      b.title = `remove every statement that uses \`${fix.name}\`, and what depends on those`;
      b.addEventListener("mousedown", (e) => {
        e.preventDefault();
        e.stopPropagation();
        on.fix(fix);
      });
      el.append(b);
    }
    return el;
  }
}

/** The ranges of the new document a change set wrote, for range formatting. Pure, for testing. */
export function touchedRanges(changes: ChangeSet): [number, number][] {
  const out: [number, number][] = [];
  changes.iterChangedRanges((_fa, _ta, fromB, toB) => out.push([fromB, toB]));
  return out;
}

/**
 * A GUI edit followed by the formatter's changes to the statements it
 * touched (`extra`, in offsets of the edited document), as one change set:
 * one transaction, one undo step. Pure, for testing.
 */
export function withFormatting(changes: ChangeSet, extra: TextChange[] | null): ChangeSet {
  return extra?.length ? changes.compose(ChangeSet.of(extra, changes.newLength)) : changes;
}

/** Options of {@link createEditor}. */
export interface EditorOptions {
  /** Extra key bindings, ahead of the defaults (F2 rename, delete statement). */
  keys?: KeyBinding[];
  /**
   * Format the statements of `doc` touching `ranges` (spec §13 "Minimal
   * edits"): the changes, in `doc` offsets, or null to leave it as it is.
   */
  formatTouched?: (doc: string, ranges: [number, number][]) => Promise<TextChange[] | null>;
  /** A diagnostic's message was clicked. */
  onDiagnosticClick?: (d: EditorDiag) => void;
  /** A diagnostic's quick fix was clicked. */
  onFix?: (f: DiagFix) => void;
}

/** Decorations for diagnostics already mapped onto `state`'s document. Pure, for testing. */
export function diagnosticDecorations(state: EditorState, diags: EditorDiag[], on: DiagHandlers | null = null): DecorationSet {
  const ranges = [];
  const len = state.doc.length;
  for (const d of diags) {
    const from = Math.min(d.from, len);
    const to = Math.min(Math.max(d.to, from), len);
    const title = d.help ? `${d.message}\nhelp: ${d.help}` : d.message;
    if (to > from) {
      ranges.push(Decoration.mark({ class: `cm-diag cm-diag-${d.severity}`, attributes: { title } }).range(from, to));
    }
    const line = state.doc.lineAt(from);
    ranges.push(Decoration.line({ class: `cm-diag-line-${d.severity}` }).range(line.from));
    ranges.push(Decoration.widget({ widget: new DiagWidget(d, on), side: 1 }).range(line.to));
  }
  return Decoration.set(ranges, true);
}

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
  /** The document as `applyFaceEdit` would leave it, without changing it; null if the span is stale. */
  faceEditSource(edit: FaceEdit, valueMm: number, tracker: ChangeTracker): string | null;
  /**
   * Apply changes (live document offsets) as one undoable viewport edit,
   * flashed. The statements they touch are formatted in the same
   * transaction (spec §13), so the edit lands once the formatter has
   * answered; the promise resolves then.
   */
  applyChanges(changes: TextChange[]): Promise<void>;
  /** Apply changes as one undoable edit, unformatted (rename, delete). */
  applyRaw(changes: TextChange[], userEvent: string): void;
  /** Show diagnostics from the rendered revision (`tracker`) in the text. */
  setDiagnostics(diags: EditorDiag[], tracker: ChangeTracker): void;
  /** Show diagnostics already in live-document offsets (uses of deleted names). */
  setNameDiagnostics(diags: EditorDiag[]): void;
  /**
   * Highlight a feature's statement (a selected face's source), or clear it.
   * Without a tracker the span is already in live-document offsets.
   */
  highlightFeature(span: Span | null, tracker: ChangeTracker | null): void;
  /** Highlight several spans (live-document offsets) like a feature; none clears it. */
  highlightSpans(spans: Span[]): void;
  /** Show an eye per body in the gutter; positions are from the rendered revision (`tracker`). */
  setBodyMarks(marks: BodyMark[], tracker: ChangeTracker): void;
  setText(text: string): void;
}

export function createEditor(
  parent: HTMLElement,
  doc: string,
  onDocChanged: (text: string, fromViewport: boolean) => void,
  onCaret: (pos: number | null) => void = () => {},
  onToggleBody: (name: string) => void = () => {},
  opts: EditorOptions = {},
): ShiftEditor {
  const trackers = new Set<ChangeTracker>();
  const handlers: DiagHandlers = {
    click: (d) => opts.onDiagnosticClick?.(d),
    fix: (f) => opts.onFix?.(f),
  };

  const extensions: Extension[] = [
    eyes,
    gutter({ class: "cm-body-gutter", markers: (v) => v.state.field(eyes) }),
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
    flash.field,
    featureMark.field,
    diagMarks.field,
    nameMarks.field,
    // Code, not prose: no iOS autocorrect, auto-capitalisation or smart quotes.
    EditorView.contentAttributes.of({
      autocorrect: "off",
      autocapitalize: "off",
      spellcheck: "false",
      inputmode: "text",
    }),
    keymap.of([...(opts.keys ?? []), ...defaultKeymap, ...historyKeymap, indentWithTab]),
    EditorView.updateListener.of((u) => {
      if (u.selectionSet || u.focusChanged) onCaret(u.view.hasFocus ? u.state.selection.main.head : null);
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
        ".cm-body-gutter .cm-gutterElement": { cursor: "pointer", padding: "0 2px 0 4px" },
        ".cm-body-eye": { color: "#8a93a6" },
        ".cm-body-eye:hover": { color: "#d7dae0" },
        ".cm-body-eye.cm-body-hidden": { color: "#4b5263" },
        ".cm-feature": { backgroundColor: "rgba(77, 163, 255, 0.18)", borderRadius: "2px" },
        ".cm-diag-error": { textDecoration: "underline wavy #ff6b6b", textUnderlineOffset: "3px" },
        ".cm-diag-warning": { textDecoration: "underline wavy #e5c07b", textUnderlineOffset: "3px" },
        ".cm-diag-line-error": { backgroundColor: "rgba(255, 107, 107, 0.08)" },
        ".cm-diag-line-warning": { backgroundColor: "rgba(229, 192, 123, 0.06)" },
        ".cm-diag-message": { marginLeft: "1.5em", fontStyle: "italic", textDecoration: "none" },
        ".cm-diag-message.cm-diag-error": { color: "#ff8080", textDecoration: "none" },
        ".cm-diag-message.cm-diag-warning": { color: "#e5c07b", textDecoration: "none" },
        ".cm-diag-text": { cursor: "pointer" },
        ".cm-diag-text:hover": { textDecoration: "underline" },
        ".cm-diag-fix": {
          marginLeft: "0.8em",
          font: "inherit",
          fontStyle: "normal",
          fontSize: "11px",
          padding: "0 6px",
          color: "#d7dae0",
          background: "#3a2326",
          border: "1px solid #ff6b6b",
          borderRadius: "3px",
          cursor: "pointer",
        },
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
      this.applyChanges(plan);
      return null;
    },
    faceEditSource(edit, valueMm, tracker) {
      const plan = planFaceEdit(view.state, edit, valueMm, tracker.changes);
      if (typeof plan === "string") return null;
      return view.state.update({ changes: plan ?? [] }).state.doc.toString();
    },
    async applyChanges(plan) {
      if (!plan.length) return;
      const changes = view.state.changes(plan);
      const dispatch = (all: ChangeSet) => {
        const marks = plan
          .map((c) => ({ from: all.mapPos(c.from, -1), to: all.mapPos(c.to, 1) }))
          .filter((r) => r.to > r.from)
          .map((r) => Decoration.mark({ class: "cm-viewport-edit" }).range(r.from, r.to));
        view.dispatch({
          // One transaction: one undo step, however many numbers it rewrites
          // and however the formatter re-lays out the touched statements.
          changes: all,
          // `input.viewport` keeps it a normal, undoable text edit while still
          // letting listeners tell GUI edits from typing.
          userEvent: "input.viewport",
          effects: [
            flash.set.of(Decoration.set(marks, true)),
            EditorView.scrollIntoView(Math.min(all.mapPos(plan[0].from), all.newLength), { y: "nearest" }),
          ],
        });
        setTimeout(() => view.dispatch({ effects: flash.set.of(Decoration.none) }), 900);
      };
      const fmt = opts.formatTouched;
      if (!fmt) return dispatch(changes);
      // Format the touched statements (spec §13 "Minimal edits") before
      // dispatching, so edit and formatting are one transaction.
      const after = changes.apply(view.state.doc).toString();
      const meanwhile = this.track();
      let extra: TextChange[] | null = null;
      try {
        extra = await fmt(after, touchedRanges(changes));
      } catch {
        extra = null;
      }
      this.untrack(meanwhile);
      if (!meanwhile.changes.empty) {
        // Typed into meanwhile: apply the edit itself on top, unformatted.
        return dispatch(changes.map(meanwhile.changes));
      }
      dispatch(withFormatting(changes, extra));
    },
    applyRaw(plan, userEvent) {
      if (!plan.length) return;
      const changes = view.state.changes(plan);
      view.dispatch({
        changes,
        userEvent,
        // a command of its own: never joined with an adjacent edit made just before or after
        annotations: isolateHistory.of("full"),
        effects: EditorView.scrollIntoView(Math.min(changes.mapPos(plan[0].from), changes.newLength), { y: "nearest" }),
      });
    },
    setDiagnostics(diags, tracker) {
      const mapped = diags.flatMap((d) => {
        const s = mapSpan(d, tracker.changes);
        return s ? [{ ...d, ...s }] : [];
      });
      view.dispatch({ effects: diagMarks.set.of(diagnosticDecorations(view.state, mapped, handlers)) });
    },
    setNameDiagnostics(diags) {
      view.dispatch({ effects: nameMarks.set.of(diagnosticDecorations(view.state, diags, handlers)) });
    },
    highlightFeature(span, tracker) {
      const s = span ? (tracker ? mapSpan(span, tracker.changes) : span) : null;
      if (!s || s.to <= s.from) {
        view.dispatch({ effects: featureMark.set.of(Decoration.none) });
        return;
      }
      view.dispatch({
        effects: [
          featureMark.set.of(Decoration.set([Decoration.mark({ class: "cm-feature" }).range(s.from, s.to)])),
          EditorView.scrollIntoView(s.from, { y: "nearest" }),
        ],
      });
    },
    highlightSpans(spans) {
      const len = view.state.doc.length;
      const marks = spans
        .map((s) => ({ from: Math.min(s.from, len), to: Math.min(s.to, len) }))
        .filter((s) => s.to > s.from)
        .sort((a, b) => a.from - b.from)
        .map((s) => Decoration.mark({ class: "cm-feature" }).range(s.from, s.to));
      if (!marks.length) {
        view.dispatch({ effects: featureMark.set.of(Decoration.none) });
        return;
      }
      view.dispatch({
        effects: [
          featureMark.set.of(Decoration.set(marks, true)),
          EditorView.scrollIntoView(marks[0].from, { y: "nearest" }),
        ],
      });
    },
    setBodyMarks(marks, tracker) {
      const len = view.state.doc.length;
      const ranges = marks.map((m) => {
        const at = Math.min(tracker.changes.mapPos(m.at, 1), len);
        return new EyeMarker(m, onToggleBody).range(view.state.doc.lineAt(at).from);
      });
      view.dispatch({ effects: setEyes.of(RangeSet.of(ranges, true)) });
    },
    setText(text) {
      view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: text } });
    },
  };
}
