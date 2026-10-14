import { describe, expect, it } from "vitest";
import { effect, findings, hasMake, type RemedyRow } from "./remedies";

const row = (id: string, over: Partial<RemedyRow> = {}): RemedyRow => ({
  id,
  rule: "fdm/min_wall",
  kind: id.split("@")[0],
  body: "plate",
  title: id,
  detail: "",
  code: "",
  changes: [],
  covers: [[0, 1]],
  geometry: true,
  ...over,
});

describe("Fix list", () => {
  it("groups the remedies of a finding and keeps the command's order", () => {
    const list = [
      row("teardrop@12", { rule: "fdm/overhang" }),
      row("orient@20", { rule: "fdm/overhang", geometry: false }),
      row("thicken@5"),
      row("thicken@9", { body: "lid" }),
    ];
    const f = findings(list);
    expect(f.map((x) => [x.rule, x.body])).toEqual([
      ["fdm/overhang", "plate"],
      ["fdm/min_wall", "plate"],
      ["fdm/min_wall", "lid"],
    ]);
    expect(f[0].remedies.map((r) => r.id)).toEqual(["teardrop@12", "orient@20"]);
    expect(findings([])).toEqual([]);
  });

  it("say whether accepting changes the shape", () => {
    expect(effect(row("thicken@5"))).toBe("changes shape");
    expect(effect(row("orient@20", { geometry: false }))).toBe("same shape");
  });

  it("asks the backend only for files with a make", () => {
    expect(hasMake("printer = fdm\n\nbody b\n  box size: (1, 1, 1)\n\nmake b with: printer\n")).toBe(true);
    expect(hasMake("body b\n  make b with: printer\n")).toBe(true);
    expect(hasMake("body b\n  box size: (1, 1, 1)\n# make b with: printer\n")).toBe(false);
    expect(hasMake("maker = 2\nmake_it = 3\n")).toBe(false);
  });
});
