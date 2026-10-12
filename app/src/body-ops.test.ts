import { describe, expect, it } from "vitest";
import { planMove, planRotate, snapAngle, trailingStatement } from "./body-ops";
import { applyChanges } from "./edge-ops";

const BODY = "body t\n  b = box size: (40, 30, 20)\n";
const at = (doc: string) => doc.length; // the body is the last block

describe("body move / rotate plans (spec §13)", () => {
  it("appends a move, then edits it, and removes it at zero", () => {
    const one = applyChanges(BODY, planMove(BODY, at(BODY), "  ", [10, 0, -2.5]));
    expect(one).toBe(BODY + "  move by: (10, 0, -2.5)\n");
    const two = applyChanges(one, planMove(one, at(one), "  ", [5, 1, 0]));
    expect(two).toBe(BODY + "  move by: (15, 1, -2.5)\n");
    const back = applyChanges(two, planMove(two, at(two), "  ", [-15, -1, 2.5]));
    expect(back).toBe(BODY);
    expect(planMove(BODY, at(BODY), "  ", [0, 0, 0])).toEqual([]);
  });

  it("keeps each literal's unit and rounds to 0.01 mm", () => {
    const doc = BODY + "  move by: (1cm, 0, 2mm)\n";
    const out = applyChanges(doc, planMove(doc, at(doc), "  ", [5.004, 0, 1]));
    expect(out).toBe(BODY + "  move by: (1.5cm, 0, 3mm)\n");
  });

  it("appends a rotate per axis and edits the trailing one about the same axis", () => {
    const one = applyChanges(BODY, planRotate(BODY, at(BODY), "  ", "z", 30));
    expect(one).toBe(BODY + "  rotate axis: z angle: 30deg\n");
    const two = applyChanges(one, planRotate(one, at(one), "  ", "z", 15));
    expect(two).toBe(BODY + "  rotate axis: z angle: 45deg\n");
    const other = applyChanges(two, planRotate(two, at(two), "  ", "x", 90));
    expect(other).toBe(BODY + "  rotate axis: z angle: 45deg\n  rotate axis: x angle: 90deg\n");
    const gone = applyChanges(two, planRotate(two, at(two), "  ", "z", -45));
    expect(gone).toBe(BODY);
    // a move after a rotate: rotating again appends
    const mixed = BODY + "  rotate axis: z angle: 30deg\n  move by: (1, 2, 3)\n";
    expect(applyChanges(mixed, planRotate(mixed, at(mixed), "  ", "z", 15))).toBe(mixed + "  rotate axis: z angle: 15deg\n");
  });

  it("only edits plain trailing statements", () => {
    expect(trailingStatement(BODY + "  move by: (w, 0, 0)\n", at(BODY) + 22)).toBeNull();
    expect(trailingStatement(BODY + "  rotate axis: z angle: 0.5turn\n", at(BODY) + 33)).toBeNull();
    const t = trailingStatement(BODY + "  move by: (1, -2, 3) # placed\n", at(BODY) + 31);
    expect(t?.kind).toBe("move");
    // a missing final newline
    const doc = BODY + "  rotate axis: y angle: 12.5";
    expect(trailingStatement(doc, doc.length)).toMatchObject({ kind: "rotate", axis: "y" });
  });

  it("snaps angles to 15° or 0.1°", () => {
    expect(snapAngle(37, false)).toBe(30);
    expect(snapAngle(38, false)).toBe(45);
    expect(snapAngle(37.04, true)).toBe(37);
  });
});
