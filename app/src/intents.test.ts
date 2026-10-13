import { describe, expect, it } from "vitest";
import { cards, clippyLine, effect, type IntentRow } from "./intents";

const row = (id: string, over: Partial<IntentRow> = {}): IntentRow => ({
  id,
  kind: id.split("@")[0],
  class: "exact",
  score: 0.5,
  title: id,
  detail: "",
  code: "",
  changes: [],
  covers: [[0, 1]],
  group: null,
  moved: null,
  volume_change: null,
  ...over,
});

describe("Simplify cards", () => {
  it("fold alternatives under the best of their group and keep the ranking", () => {
    const list = [
      row("flush-rect@19", { group: "rect@19", score: 0.9 }),
      row("regular-polygon@9", { group: "chain@9", class: "near-miss", score: 0.54 }),
      row("closed-polyline@9", { group: "chain@9", score: 0.4 }),
      row("other@30", { score: 0.3 }),
    ];
    const c = cards(list);
    expect(c.map((x) => x.main.id)).toEqual(["flush-rect@19", "regular-polygon@9", "other@30"]);
    expect(c[1].alternatives.map((x) => x.id)).toEqual(["closed-polyline@9"]);
    expect(c[0].alternatives).toEqual([]);
  });

  it("say what accepting changes", () => {
    expect(effect(row("a"))).toBe("same shape");
    expect(effect(row("b", { class: "near-miss", moved: 0.993, volume_change: 503.2 }))).toBe(
      "changes shape · moves ≤ 0.99 mm · +503 mm³",
    );
    expect(effect(row("c", { class: "near-miss", moved: 0.4, volume_change: -1346.4 }))).toBe(
      "changes shape · moves ≤ 0.40 mm · −1,346 mm³",
    );
  });
});

describe("Clippy", () => {
  it("says a title as what you are trying to do", () => {
    expect(clippyLine("Make `l1`–`l8` a regular octagon")).toBe(
      "It looks like you're trying to make `l1`–`l8` a regular octagon.",
    );
    expect(clippyLine("Anchor this rect to the bottom of `rect1`.")).toBe(
      "It looks like you're trying to anchor this rect to the bottom of `rect1`.",
    );
  });
});
