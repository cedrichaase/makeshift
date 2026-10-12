// Rename in the editor (spec §13 "Rename in the GUI: rename the binding and
// every reference (a language-server rename)"). F2 on a name opens a small
// field at the caret; Enter renames every binding and use of that symbol,
// scope-correct, as one undoable edit. The Rust side refuses conflicts
// (the name is taken in that scope, or another name would change meaning),
// keywords and built-ins; the message shows in the field.

import type { EditorView } from "@codemirror/view";
import type { EditResult } from "./edit-services";
import type { TextChange } from "./editor";

export interface RenameDeps {
  view: EditorView;
  target(source: string, offset: number): Promise<EditResult>;
  rename(source: string, offset: number, newName: string): Promise<EditResult>;
  /** Apply the rename's changes as one undoable edit. */
  apply(changes: TextChange[]): void;
  status(text: string, error?: boolean): void;
}

/** A valid new name, or why not (checked again on the Rust side). Pure, for testing. */
export function checkName(name: string): string | null {
  if (!name) return "type a name";
  if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(name)) return `\`${name}\` is not a name: letters, digits and _, not starting with a digit`;
  return null;
}

let open: HTMLElement | null = null;

/** Start renaming the name at the caret. */
export async function startRename(d: RenameDeps): Promise<void> {
  open?.remove();
  open = null;
  const { view } = d;
  const source = view.state.doc.toString();
  const at = view.state.selection.main.head;
  const t = await d.target(source, at);
  if (view.state.doc.toString() !== source) return;
  if (!t.ok) {
    d.status(t.message ?? "nothing to rename here", true);
    return;
  }
  const old = t.names[0];
  const coords = view.coordsAtPos(at);
  const box = document.createElement("div");
  box.className = "rename-box";
  const input = document.createElement("input");
  input.value = old;
  input.spellcheck = false;
  input.setAttribute("autocapitalize", "off");
  input.setAttribute("autocorrect", "off");
  input.title = `rename \`${old}\` and every use of it (Enter), Esc cancels`;
  const msg = document.createElement("div");
  msg.className = "rename-message";
  msg.textContent = `rename \`${old}\``;
  box.append(input, msg);
  box.style.left = `${Math.round(coords?.left ?? 100)}px`;
  box.style.top = `${Math.round((coords?.bottom ?? 100) + 4)}px`;
  document.body.append(box);
  open = box;
  input.focus();
  input.select();

  const close = (refocus: boolean) => {
    if (open === box) open = null;
    box.remove();
    if (refocus) view.focus();
  };
  let busy = false;
  const commit = async () => {
    if (busy) return;
    const name = input.value.trim();
    if (name === old) return close(true);
    const bad = checkName(name);
    if (bad) {
      msg.textContent = bad;
      box.classList.add("error");
      return;
    }
    busy = true;
    const src = view.state.doc.toString();
    const r = await d.rename(src, at, name);
    busy = false;
    if (view.state.doc.toString() !== src) {
      msg.textContent = "the text changed meanwhile: try again";
      box.classList.add("error");
      return;
    }
    if (!r.ok) {
      msg.textContent = r.message ?? "cannot rename";
      box.classList.add("error");
      return;
    }
    close(true);
    d.apply(r.changes);
    d.status(`renamed \`${old}\` to \`${name}\` (${r.changes.length} place${r.changes.length === 1 ? "" : "s"})`);
  };
  input.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Enter") {
      e.preventDefault();
      void commit();
    } else if (e.key === "Escape") {
      e.preventDefault();
      close(true);
    }
  });
  input.addEventListener("input", () => {
    box.classList.remove("error");
    msg.textContent = `rename \`${old}\``;
  });
  input.addEventListener("blur", () => setTimeout(() => !busy && close(false), 150));
}
