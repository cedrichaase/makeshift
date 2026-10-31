// Inspect reference (concept §3.13): with Alt held over the ghost, hovering a
// face shows its row (type, radius, angles, a literal to paste). The numbers
// come from the kernel's `surfaces` of the placed reference (`FaceRow` in
// src-tauri `reference_view.rs`); they are in the document's frame, since the
// ghost is placed as the `reference` statement says.

import { mm } from "./heat-ramp";

export interface FaceRow {
  kind: "plane" | "cylinder" | "cone" | "sphere" | "torus" | "other";
  radius: number | null;
  /** Cone half angle or cylinder sweep, degrees. */
  angle: number | null;
  normal: [number, number, number] | null;
  axis: [number, number, number] | null;
  /** A plane's signed distance from the origin along its normal. */
  offset: number | null;
  minor: number | null;
  concave: boolean;
  area: number;
}

export interface InspectRow {
  title: string;
  /** Label and value pairs. */
  lines: [string, string][];
  /** The value "Copy value" puts on the clipboard (a literal); null: nothing to copy. */
  literal: string | null;
}

const n3 = (v: number) => (Math.abs(v) < 0.0005 ? 0 : v).toFixed(3).replace(/\.?0+$/, "");
const vec = (v: [number, number, number]) => `(${v.map(n3).join(", ")})`;
const deg = (v: number) => `${n3(v)}deg`;

/** The axis a vector lies along (`x`, `-y`, …), or null if it is not axis-aligned (1e-3). */
export function axisName(v: [number, number, number]): string | null {
  for (let i = 0; i < 3; i++) {
    if (Math.abs(Math.abs(v[i]) - 1) < 1e-3 && v.every((c, j) => j === i || Math.abs(c) < 1e-3)) return `${v[i] < 0 ? "-" : ""}${"xyz"[i]}`;
  }
  return null;
}

/** The hover row of a face. Pure, for testing. */
export function inspectRow(f: FaceRow): InspectRow {
  const lines: [string, string][] = [];
  const side = f.concave ? "concave" : "convex";
  let title: string = f.kind;
  let literal: string | null = null;
  switch (f.kind) {
    case "plane": {
      const a = f.normal ? axisName(f.normal) : null;
      title = a ? `plane ${a}` : "plane";
      if (f.normal) lines.push(["normal", vec(f.normal)]);
      if (f.offset !== null) {
        // on an axis-aligned plane the offset is the coordinate; `-x` faces sit at -offset
        const at = a && a.startsWith("-") ? -f.offset : f.offset;
        lines.push([a ? `at ${a.replace("-", "")}` : "offset", mm(at)]);
        literal = mm(at);
      }
      break;
    }
    case "cylinder":
      title = f.concave ? "bore" : "cylinder";
      if (f.radius !== null) {
        lines.push(["radius", mm(f.radius)], ["diameter", mm(2 * f.radius)]);
        literal = mm(f.radius);
      }
      if (f.axis) lines.push(["axis", axisName(f.axis) ?? vec(f.axis)]);
      if (f.angle !== null && f.angle < 359.9) lines.push(["sweep", deg(f.angle)]);
      break;
    case "cone":
      if (f.angle !== null) {
        lines.push(["half angle", deg(f.angle)]);
        literal = deg(f.angle);
      }
      if (f.axis) lines.push(["axis", axisName(f.axis) ?? vec(f.axis)]);
      break;
    case "sphere":
      if (f.radius !== null) {
        lines.push(["radius", mm(f.radius)]);
        literal = mm(f.radius);
      }
      break;
    case "torus":
      if (f.radius !== null) lines.push(["major radius", mm(f.radius)]);
      if (f.minor !== null) {
        lines.push(["minor radius", mm(f.minor)]);
        literal = mm(f.minor);
      }
      if (f.axis) lines.push(["axis", axisName(f.axis) ?? vec(f.axis)]);
      break;
    default:
      title = "free-form face";
  }
  if (f.kind !== "plane" && f.kind !== "other") lines.push(["form", side]);
  lines.push(["area", `${n3(f.area)}mm²`]);
  return { title, lines, literal };
}

/** The text of a row for the status line: `bore, radius 3.2mm, …`. */
export function rowSummary(r: InspectRow): string {
  return [r.title, ...r.lines.slice(0, 2).map(([k, v]) => `${k} ${v}`)].join(", ");
}
