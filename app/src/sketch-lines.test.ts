import { describe, expect, it } from "vitest";
import { applyChanges } from "./edge-ops";
import type { ConstraintRow, EntityRow, HintRow, NumSpan, PointRow, SketchRow } from "./mesh";
import {
  angleLock,
  chainOf,
  composeChanges,
  controller,
  cornerAngle,
  cornerLock,
  findLock,
  freePoints,
  lineAngle,
  lockStatement,
  nextSegment,
  planLock,
  planLockValue,
  planName,
  planPointMove,
  planRectAngle,
  planSettleHints,
  planUnlock,
  pointText,
  snapAngle,
  type Chain,
} from "./sketch-lines";

/**
 * A sketch row for `doc` the way the Rust side reports it: every `line`
 * statement with its `from:`/`to:` spans and literals, every `constrain`
 * line, and (when `solved` is given) the hint components in order.
 */
function rowOf(doc: string, solved: number[] = [], free: boolean[] = []): SketchRow {
  const entities: EntityRow[] = [];
  const constraints: ConstraintRow[] = [];
  const hints: HintRow[] = [];
  let offset = 0;
  const pos: Record<string, [number, number]> = {};
  for (const line of doc.split("\n")) {
    const m = /^\s*(?:(\w+) = )?line from: (.+?) to: (.+)$/.exec(line);
    if (m) {
      const points: PointRow[] = [];
      let at = offset + line.indexOf(" from: ") + 7;
      for (const [label, value] of [
        ["from", m[2]],
        ["to", m[3]],
      ]) {
        if (label === "to") at = offset + line.indexOf(" to: ") + 5;
        const t = /^(~?)\((-?[\d.]+), (-?[\d.]+)\)$/.exec(value);
        let x: NumSpan | null = null;
        let y: NumSpan | null = null;
        if (t) {
          const xf = at + t[1].length + 1;
          const yf = xf + t[2].length + 2;
          x = { from: xf, to: xf + t[2].length, value_mm: Number(t[2]), unit_mm: 1 };
          y = { from: yf, to: yf + t[3].length, value_mm: Number(t[3]), unit_mm: 1 };
          if (t[1]) hints.push({ lit: x, hint: x.value_mm, value: 0, free: false }, { lit: y, hint: y.value_mm, value: 0, free: false });
        }
        points.push({ label, span: { from: at, to: at + value.length }, x, y, hint: !!t?.[1] });
      }
      const p = (v: string, i: number): [number, number] => {
        const t = /\((-?[\d.]+), (-?[\d.]+)\)/.exec(v);
        if (t) return [Number(t[1]), Number(t[2])];
        return pos[v] ?? [i, i];
      };
      const a = p(m[2], 0);
      const b = p(m[3], 1);
      if (m[1]) Object.assign(pos, { [`${m[1]}.start`]: a, [`${m[1]}.end`]: b });
      entities.push({ kind: "line", name: m[1] ?? null, construction: false, ends: [a, b], path: [a, b], closed: false, points, rot: null, rot_note: null });
    }
    const c = /^\s*(constrain .+)$/.exec(line);
    if (c) {
      const from = offset + line.indexOf("constrain");
      const lm = /constrain (\w+)\.length == ([\d.]+)$/.exec(line);
      const lock = lm
        ? {
            kind: "length" as const,
            lines: [lm[1]],
            value: { from: offset + line.lastIndexOf(lm[2]), to: offset + line.lastIndexOf(lm[2]) + lm[2].length, value_mm: Number(lm[2]), unit_mm: 1 },
            driven: false,
          }
        : null;
      constraints.push({ span: { from, to: from + c[1].length }, lock });
    }
    offset += line.length + 1;
  }
  hints.forEach((h, i) => {
    h.value = solved[i] ?? h.hint;
    h.free = free[i] ?? false;
  });
  return {
    name: "s",
    body: null,
    span: { from: 0, to: doc.trimEnd().length },
    append_at: doc.length,
    indent: "  ",
    frame: { origin: [0, 0, 0], u: [1, 0, 0], v: [0, 1, 0], n: [0, 0, 1] },
    regions: [],
    repeated: false,
    entities,
    constraints,
    hints,
    dof: constraints.length ? 0 : null,
  };
}

const TRI = "sketch s on: xy\n  l1 = line from: (0, 0) to: (30, 0)\n  l2 = line from: l1.end to: (30, 20)\n  l3 = line from: l2.end to: l1.start\n";

describe("sketch lines", () => {
  it("chains line segments by reference and closes on the first point", () => {
    const chain: Chain = { first: [0, 0], last: [0, 0], firstLine: null, lastLine: null, segments: 0 };
    const s1 = nextSegment("sketch s on: xy\n", chain, [30, 0]);
    expect(s1).toEqual({ name: "l1", text: "l1 = line from: (0, 0) to: (30, 0)" });
    Object.assign(chain, { last: [30, 0], firstLine: "l1", lastLine: "l1", segments: 1 });
    const doc = `sketch s on: xy\n  ${s1.text}\n`;
    expect(nextSegment(doc, chain, [30, 20.004]).text).toBe("l2 = line from: l1.end to: (30, 20)");
    Object.assign(chain, { lastLine: "l2", segments: 2 });
    expect(nextSegment(`${doc}  l2 = …\n`, chain, "close").text).toBe("l3 = line from: l2.end to: l1.start");
    expect(pointText([1.234, -5], true)).toBe("~(1.23, -5)");
  });

  it("measures and snaps angles", () => {
    expect(lineAngle([0, 0], [0, 10])).toBe(90);
    expect(cornerAngle([0, 0], [10, 0], [0, 5])).toBeCloseTo(90);
    expect(snapAngle(4, [], false)).toBe(0);
    expect(snapAngle(37, [], false)).toBe(30);
    expect(snapAngle(37, [], true)).toBe(37);
    // a right angle to the adjacent line at 20° wins over the 15° grid
    expect(snapAngle(107, [20], false)).toBe(110);
    expect(snapAngle(-179, [], false)).toBe(180);
  });

  it("finds the literal that controls a point, following chain references", () => {
    const row = rowOf(TRI);
    const text = (s: { from: number; to: number }) => TRI.slice(s.from, s.to);
    // l2's start is l1.end → l1's `to:`
    const c = controller(row, 1, 0, text);
    expect("point" in c && c.entity === 0 && c.point.label === "to").toBe(true);
    // l3's end is l1.start → l1's `from:`
    const c3 = controller(row, 2, 1, text);
    expect("point" in c3 && c3.entity === 0 && c3.point.label === "from").toBe(true);
    const moved = planPointMove(TRI, row, 1, 0, [32.5, 1], text);
    expect(Array.isArray(moved) && applyChanges(TRI, moved)).toContain("l1 = line from: (0, 0) to: (32.5, 1)");
    const computed = TRI.replace("to: l1.start", "to: l1.mid");
    const n = planPointMove(computed, rowOf(computed), 2, 1, [1, 1], (s) => computed.slice(s.from, s.to));
    expect(n).toEqual({ note: "`to: l1.mid` is computed: change it in code" });
  });

  it("locks a length and turns the chain's free points into hints", () => {
    const row = rowOf(TRI);
    const text = (s: { from: number; to: number }) => TRI.slice(s.from, s.to);
    expect(chainOf(row, 2, text)).toEqual([0, 1, 2]);
    const plan = planLock(TRI, row, { kind: "length", lines: ["l1"], value: 30 }, [0], text);
    expect(applyChanges(TRI, plan)).toBe(
      "sketch s on: xy\n  l1 = line from: (0, 0) to: ~(30, 0)\n  l2 = line from: l1.end to: ~(30, 20)\n  l3 = line from: l2.end to: l1.start\n  constrain l1.length == 30\n",
    );
    expect(lockStatement(angleLock("l2", -90))).toBe("constrain vertical(l2)");
    expect(lockStatement(angleLock("l2", 180))).toBe("constrain horizontal(l2)");
    expect(lockStatement(angleLock("l2", 33.333))).toBe("constrain l2.angle == 33.3deg");
    expect(lockStatement(cornerLock("l1", "l2", 90.02))).toBe("constrain perpendicular(l1, l2)");
    expect(lockStatement(cornerLock("l1", "l2", 120))).toBe("constrain corner(l1, l2) == 120deg");
  });

  it("names an unnamed line lazily", () => {
    const d = "sketch s on: xy\n  line from: (0, 0) to: (5, 5)\n";
    expect(applyChanges(d, planName(d, rowOf(d).entities![0], "l1")!)).toBe("sketch s on: xy\n  l1 = line from: (0, 0) to: (5, 5)\n");
  });

  it("rewrites hints to their solved values, and unlocking the last lock makes them plain", () => {
    const locked = "sketch s on: xy\n  l1 = line from: (0, 0) to: ~(29, 1)\n  l2 = line from: l1.end to: ~(15, 20)\n  constrain l1.length == 30\n";
    const row = rowOf(locked, [30.004, 0, 15, 20], [false, false, true, true]);
    expect(applyChanges(locked, planSettleHints(locked, row))).toContain("to: ~(30, 0)");
    expect(findLock(row, "length", ["l1"])).toBe(0);
    expect(findLock(row, "angle", ["l1"])).toBe(-1);
    expect(applyChanges(locked, planUnlock(locked, row, 0))).toBe("sketch s on: xy\n  l1 = line from: (0, 0) to: (30, 0)\n  l2 = line from: l1.end to: (15, 20)\n");
    expect(applyChanges(locked, planLockValue(locked, row.constraints![0].lock!, 42.5)!)).toContain("l1.length == 42.5");
    // with another lock left, only the line goes
    const two = `${locked}  constrain horizontal(l1)\n`;
    expect(applyChanges(two, planUnlock(two, rowOf(two, [30, 0, 15, 20]), 0))).toBe(
      "sketch s on: xy\n  l1 = line from: (0, 0) to: ~(29, 1)\n  l2 = line from: l1.end to: ~(15, 20)\n  constrain horizontal(l1)\n",
    );
    // free points: l2's end (l1's end is pinned by the lock)
    expect(freePoints(row, (s) => locked.slice(s.from, s.to))).toEqual([[15, 20]]);
  });

  it("rotates a rectangle through `angle:`", () => {
    const d = "sketch s on: xy\n  rect at: (0, 0) size: (10, 4)\n";
    const rot = { angle: null, insert_at: d.indexOf(")\n", 30) + 1, pivot: [0, 0] as [number, number], deg: 0 };
    expect(applyChanges(d, planRectAngle(d, rot, 30.04)!)).toBe("sketch s on: xy\n  rect at: (0, 0) size: (10, 4) angle: 30deg\n");
    const d2 = "sketch s on: xy\n  rect at: (0, 0) size: (10, 4) angle: 30deg\n";
    const at = d2.indexOf("30deg");
    const rot2 = { angle: { from: at, to: at + 2, value_mm: 30, unit_mm: 1 }, insert_at: 0, pivot: [0, 0] as [number, number], deg: 30 };
    expect(applyChanges(d2, planRectAngle(d2, rot2, -200)!)).toContain("angle: 160deg");
  });

  it("composes a plan with a follow-up relative to its result", () => {
    const doc = "abc def ghi";
    const first = [{ from: 4, to: 7, insert: "DEFG" }];
    const second = [
      { from: 0, to: 1, insert: "A" },
      { from: 5, to: 6, insert: "x" },
      { from: 9, to: 12, insert: "I" },
    ];
    const want = applyChanges(applyChanges(doc, first), second);
    const one = composeChanges(doc, first, second);
    expect(applyChanges(doc, one)).toBe(want);
    expect(one).toEqual([
      { from: 0, to: 1, insert: "A" },
      { from: 4, to: 7, insert: "DxFG" },
      { from: 8, to: 11, insert: "I" },
    ]);
    // the follow-up of a lock: hints settled in the candidate text
    const plan = planLock(TRI, rowOf(TRI), { kind: "length", lines: ["l1"], value: 25 }, [0], (s) => TRI.slice(s.from, s.to));
    const cand = applyChanges(TRI, plan);
    const settled = planSettleHints(cand, rowOf(cand, [25, 0, 25, 20]));
    expect(applyChanges(TRI, composeChanges(TRI, plan, settled))).toBe(
      "sketch s on: xy\n  l1 = line from: (0, 0) to: ~(25, 0)\n  l2 = line from: l1.end to: ~(25, 20)\n  l3 = line from: l2.end to: l1.start\n  constrain l1.length == 25\n",
    );
  });
});
