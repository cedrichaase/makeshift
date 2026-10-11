// Text plans for fillet / chamfer statements written from the viewport
// (spec §13, design doc §4.2). Pure functions over the document text, so the
// same plan builds the preview source during a drag and the final edit.

import type { TextChange } from "./editor";
import { formatLiteral } from "./numbers";

export type EdgeOpKind = "fillet" | "chamfer";

/** The value label of each kind (spec §7.1). */
export const LABEL: Record<EdgeOpKind, "r" | "d"> = { fillet: "r", chamfer: "d" };

/** A `fillet <edges> r: <v>` or `chamfer <edges> d: <v>` statement found in the text. */
export interface EdgeOpLine {
  /** The whole line, without its newline. */
  from: number;
  to: number;
  kind: EdgeOpKind;
  /** The subject, as written (`b.edges.parallel(z)`). */
  reference: string;
  /** Span of the command word. */
  kindFrom: number;
  /** Span of the label name (`r` / `d`). */
  labelFrom: number;
  /** Span of the numeric part of the value literal; null when the value is not a plain literal. */
  value: { from: number; to: number; mm: number; unitMm: number } | null;
  /** The value as written, for showing why a driven value is read-only. */
  valueText: string;
}

const UNITS: Record<string, number> = { "": 1, mm: 1, cm: 10, in: 25.4 };
const LINE = /^(\s*)(?:([A-Za-z_]\w*)\s*=\s*)?(fillet|chamfer)\s+(.+?)\s+(r|d):\s*(.+?)\s*(?:#.*)?$/;
const LITERAL = /^(-?\d+(?:\.\d+)?)(mm|cm|in)?$/;

/** Parse one line (without newline) starting at `lineFrom`. */
export function parseEdgeOp(line: string, lineFrom: number): EdgeOpLine | null {
  const m = LINE.exec(line);
  if (!m) return null;
  const [, indent, binding, kind, reference, label, valueText] = m;
  let at = indent.length;
  if (binding) at = line.indexOf(kind, at + binding.length);
  const kindFrom = lineFrom + at;
  const refAt = line.indexOf(reference, at + kind.length);
  const labelAt = line.indexOf(`${label}:`, refAt + reference.length);
  const valueAt = line.indexOf(valueText, labelAt + 2);
  const lit = LITERAL.exec(valueText);
  return {
    from: lineFrom,
    to: lineFrom + line.length,
    kind: kind as EdgeOpKind,
    reference,
    kindFrom,
    labelFrom: lineFrom + labelAt,
    value: lit
      ? {
          from: lineFrom + valueAt,
          to: lineFrom + valueAt + lit[1].length,
          mm: Number(lit[1]) * UNITS[lit[2] ?? ""],
          unitMm: UNITS[lit[2] ?? ""],
        }
      : null,
    valueText,
  };
}

/** The fillet/chamfer statement in `span` (a body block) whose subject is exactly `reference`. */
export function findEdgeOp(doc: string, span: { from: number; to: number }, reference: string): EdgeOpLine | null {
  let at = span.from;
  while (at <= span.to && at <= doc.length) {
    const nl = doc.indexOf("\n", at);
    const end = nl < 0 ? doc.length : nl;
    const op = parseEdgeOp(doc.slice(at, end), at);
    if (op && op.reference === reference) return op;
    if (nl < 0) break;
    at = nl + 1;
  }
  return null;
}

/** The fillet/chamfer statement on the line containing `pos` (e.g. a selected fillet face's feature). */
export function edgeOpAt(doc: string, pos: number): EdgeOpLine | null {
  const from = doc.lastIndexOf("\n", pos - 1) + 1;
  const nl = doc.indexOf("\n", pos);
  return parseEdgeOp(doc.slice(from, nl < 0 ? doc.length : nl), from);
}

/** Append a new statement as the body's last line (spec §13), plus a lazy binding if one is needed. */
export function planAppend(
  doc: string,
  at: number,
  indent: string,
  kind: EdgeOpKind,
  reference: string,
  valueMm: number,
  binding: { at: number; text: string } | null = null,
): TextChange[] {
  const lead = at > 0 && doc[at - 1] !== "\n" ? "\n" : "";
  const line = `${lead}${indent}${kind} ${reference} ${LABEL[kind]}: ${formatLiteral(valueMm, 1)}\n`;
  const out: TextChange[] = [{ from: at, to: at, insert: line }];
  if (binding) out.push({ from: binding.at, to: binding.at, insert: binding.text });
  return out;
}

/** Rewrite the value literal (in its own unit). */
export function planValue(op: EdgeOpLine, valueMm: number): TextChange[] {
  if (!op.value) return [];
  return [{ from: op.value.from, to: op.value.to, insert: formatLiteral(valueMm, op.value.unitMm) }];
}

/** Fillet ↔ chamfer: swap the command word and its label, keeping the value (spec §13). */
export function planToggle(op: EdgeOpLine): TextChange[] {
  const other: EdgeOpKind = op.kind === "fillet" ? "chamfer" : "fillet";
  return [
    { from: op.kindFrom, to: op.kindFrom + op.kind.length, insert: other },
    { from: op.labelFrom, to: op.labelFrom + 1, insert: LABEL[other] },
  ];
}

/** Remove the statement's line, newline included. */
export function planRemove(doc: string, op: EdgeOpLine): TextChange[] {
  const to = doc[op.to] === "\n" ? op.to + 1 : op.to;
  return [{ from: op.from, to, insert: "" }];
}

/** Apply non-overlapping changes given in original-document offsets. */
export function applyChanges(doc: string, changes: TextChange[]): string {
  let out = doc;
  for (const c of [...changes].sort((a, b) => b.from - a.from || b.to - a.to)) {
    out = out.slice(0, c.from) + c.insert + out.slice(c.to);
  }
  return out;
}

/**
 * Drag distance along the inside bisector → fillet radius / chamfer distance,
 * so the handle sits on the new surface. `dihedral` is the angle between the
 * two faces' outward normals (π/2 for a box edge).
 */
export function handleFactor(kind: EdgeOpKind, dihedral: number): number {
  const half = (Math.PI - dihedral) / 2; // half the inside angle
  const k = kind === "fillet" ? 1 / Math.sin(half) - 1 : Math.cos(half);
  return Number.isFinite(k) && k > 0.05 ? k : 0.5;
}
