// Text-only editor services on the Rust side (`src-tauri/src/edit.rs`):
// rename, delete a statement and its dependants, formatting GUI-written
// statements, the customizer's params (spec §13). Offsets are UTF-16, like
// CodeMirror's. Outside Tauri (plain browser) they report that they can't run.

import { invoke } from "@tauri-apps/api/core";
import { inTauri } from "./bridge";
import type { TextChange } from "./editor";

export interface EditResult {
  ok: boolean;
  changes: TextChange[];
  message: string | null;
  /** Rename: the old name. Delete: the names the removed statements bound. */
  names: string[];
  /** First lines of the removed statements. */
  statements: string[];
}

const NO_TAURI: EditResult = { ok: false, changes: [], message: "not running inside Tauri", names: [], statements: [] };

/** The name a rename at `offset` would change (in `names[0]`), or why there is none. */
export async function renameTarget(source: string, offset: number): Promise<EditResult> {
  return inTauri ? invoke<EditResult>("rename_target", { source, offset }) : NO_TAURI;
}

/** Rename the symbol at `offset` everywhere (scope-correct), or refuse with a message. */
export async function renameSymbol(source: string, offset: number, newName: string): Promise<EditResult> {
  return inTauri ? invoke<EditResult>("rename_symbol", { source, offset, newName }) : NO_TAURI;
}

/** Remove the statement at `offset`: its lines, block and `##` doc comment. */
export async function deleteStatement(source: string, offset: number): Promise<EditResult> {
  return inTauri ? invoke<EditResult>("delete_statement", { source, offset }) : NO_TAURI;
}

/** Remove every statement that (transitively) uses `name`, which is bound nowhere any more. */
export async function deleteDependants(source: string, name: string): Promise<EditResult> {
  return inTauri ? invoke<EditResult>("delete_dependants", { source, name }) : NO_TAURI;
}

export interface NameUse {
  name: string;
  from: number;
  to: number;
}

/** Uses of `names` that are bound nowhere (references to deleted bindings). */
export async function unresolvedUses(source: string, names: string[]): Promise<NameUse[]> {
  return inTauri && names.length ? invoke<NameUse[]>("unresolved_uses", { source, names }) : [];
}

/** Changes that format the statements touching `ranges`; null when it can't run. */
export async function formatTouched(source: string, ranges: [number, number][]): Promise<TextChange[] | null> {
  if (!inTauri) return null;
  try {
    return await invoke<TextChange[]>("format_touched", { source, ranges });
  } catch {
    return null;
  }
}

export interface NumLit {
  /** The number without its unit: what an edit replaces, so the unit stays as written. */
  from: number;
  to: number;
  value: number;
  unit: string;
  /** One unit in mm (length) or degrees (angle); 1 for plain numbers. */
  base: number;
  dim: "length" | "angle" | "number" | "force" | "torque" | "mass" | "temperature";
}

export interface ParamValue {
  from: number;
  to: number;
  text: string;
  num: NumLit | null;
}

export interface ParamRow {
  name: string;
  doc: string | null;
  from: number;
  to: number;
  value: ParamValue;
  min: ParamValue | null;
  max: ParamValue | null;
  step: ParamValue | null;
  options: ParamValue[] | null;
}

/** Top-level params with doc comments and labels (spec §2, §5). */
export async function paramList(source: string): Promise<ParamRow[]> {
  return inTauri ? invoke<ParamRow[]>("param_list", { source }) : [];
}
