// Delete a feature (spec §13): "Remove its line. References to it become
// errors shown in place, which the user can fix or accept with 'delete
// dependants'". The statement at the caret (⇧⌘⌫ in the editor) or of the
// selected face or body (⌘⌫ / Delete in the viewport) is removed as one
// undoable edit. Every use of a name it bound is then marked in the text
// with a "delete dependants" button, which removes each statement that
// (transitively) uses it.

import type { EditResult, NameUse } from "./edit-services";
import type { EditorDiag, TextChange } from "./editor";

export interface DeleteDeps {
  doc(): string;
  deleteStatement(source: string, offset: number): Promise<EditResult>;
  deleteDependants(source: string, name: string): Promise<EditResult>;
  unresolvedUses(source: string, names: string[]): Promise<NameUse[]>;
  /** Apply as one undoable edit. */
  apply(changes: TextChange[]): void;
  /** Show the uses of deleted names in the text (live offsets). */
  showUses(diags: EditorDiag[]): void;
  status(text: string, error?: boolean): void;
}

/** The in-text errors for uses of deleted names. Pure, for testing. */
export function useDiagnostics(uses: NameUse[]): EditorDiag[] {
  return uses.map((u) => ({
    severity: "error",
    from: u.from,
    to: u.to,
    message: `\`${u.name}\` was deleted`,
    label: null,
    help: "change the reference, or delete the statements that use it",
    fix: { kind: "delete-dependants", name: u.name, label: "delete dependants" },
  }));
}

/** Short description of removed statements for the status bar. Pure, for testing. */
export function describeRemoved(statements: string[]): string {
  const clip = (s: string) => (s.length > 48 ? `${s.slice(0, 47)}…` : s);
  if (statements.length === 1) return clip(statements[0]);
  return `${statements.length} statements`;
}

export class DeleteFlow {
  /** Names whose binding was deleted in this session and may still be used. */
  private readonly deleted = new Set<string>();
  private seq = 0;

  constructor(private readonly d: DeleteDeps) {}

  /** Delete the statement at `offset` (live document). */
  async deleteAt(offset: number): Promise<void> {
    const src = this.d.doc();
    const r = await this.d.deleteStatement(src, offset);
    if (this.d.doc() !== src) return this.d.status("the text changed meanwhile: try again", true);
    if (!r.ok) return this.d.status(r.message ?? "nothing to delete here", true);
    this.d.apply(r.changes);
    for (const n of r.names) this.deleted.add(n);
    const uses = await this.refresh();
    this.d.status(
      `deleted ${describeRemoved(r.statements)}` +
        (uses ? ` · ${uses} use${uses === 1 ? "" : "s"} of it left: fix them or use "delete dependants"` : ""),
      uses > 0,
    );
  }

  /** Remove every statement that uses `name`, and what depends on those. */
  async deleteDependants(name: string): Promise<void> {
    const src = this.d.doc();
    const r = await this.d.deleteDependants(src, name);
    if (this.d.doc() !== src) return this.d.status("the text changed meanwhile: try again", true);
    if (!r.ok) return this.d.status(r.message ?? `nothing uses \`${name}\``, true);
    this.d.apply(r.changes);
    for (const n of r.names) this.deleted.add(n);
    await this.refresh();
    this.d.status(`deleted ${describeRemoved(r.statements)} (dependants of \`${name}\`)`);
  }

  /** Re-mark uses of deleted names after any edit; returns how many there are. */
  async refresh(): Promise<number> {
    const mine = ++this.seq;
    if (!this.deleted.size) {
      this.d.showUses([]);
      return 0;
    }
    const src = this.d.doc();
    const uses = await this.d.unresolvedUses(src, [...this.deleted]);
    if (mine !== this.seq || this.d.doc() !== src) return uses.length;
    // a name nothing uses any more (fixed, or re-bound) is forgotten
    for (const n of [...this.deleted]) if (!uses.some((u) => u.name === n)) this.deleted.delete(n);
    this.d.showUses(useDiagnostics(uses));
    return uses.length;
  }

  /** Whether uses of `name` are already marked (the evaluator's own error for it is redundant). */
  marks(name: string): boolean {
    return this.deleted.has(name);
  }

  /** A new document: forget the deleted names. */
  reset(): void {
    this.deleted.clear();
    this.d.showUses([]);
  }
}
