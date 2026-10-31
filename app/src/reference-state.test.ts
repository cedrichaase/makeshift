import { describe, expect, it } from "vitest";
import type { MeshMeta } from "./mesh";
import { ReferenceState, bodiesWithReference, ghostLook } from "./reference-state";

describe("ReferenceState", () => {
  it("toggles a ghost per body", () => {
    const s = new ReferenceState();
    expect(s.isDefault).toBe(true);
    expect(s.toggleGhost("tube")).toBe(true);
    expect(s.ghostOn("tube")).toBe(true);
    expect(s.ghostOn("cap")).toBe(false);
    expect(s.toggleGhost("tube")).toBe(false);
    expect(s.isDefault).toBe(true);
  });
  it("keeps one heat body, and lists what to ask the backend for", () => {
    const s = new ReferenceState();
    s.setGhost("b", true);
    s.toggleHeat("a");
    expect(s.wanted()).toEqual([
      { body: "a", heat: true },
      { body: "b", heat: false },
    ]);
    s.toggleHeat("b");
    expect(s.heatBody).toBe("b");
    expect(s.wanted()).toEqual([{ body: "b", heat: true }]);
    expect(s.toggleHeat("b")).toBe(false);
    expect(s.heatBody).toBeNull();
  });
  it("retains only bodies that still have a reference, and resets", () => {
    const s = new ReferenceState();
    s.setGhost("a", true);
    s.setGhost("b", true);
    s.setHeat("b");
    s.retain(["a"]);
    expect(s.ghostOn("b")).toBe(false);
    expect(s.heatBody).toBeNull();
    s.section.on = true;
    s.reset();
    expect(s.isDefault).toBe(true);
    expect(s.ghostOn("a")).toBe(false);
  });
});

describe("bodiesWithReference", () => {
  const src = 'body a\n  box(1mm)\n  reference "a.step" tol: 0.05mm\nbody b\n  # no reference "x" here\n  box(2mm)\n';
  const meta = {
    bodies: [
      { name: "a", span: { from: 0, to: src.indexOf("body b") }, append_at: 0, indent: "  " },
      { name: "b", span: { from: src.indexOf("body b"), to: src.length }, append_at: 0, indent: "  " },
    ],
  } as unknown as MeshMeta;
  it("finds the statement and ignores comments", () => {
    expect(bodiesWithReference(src, meta)).toEqual(["a"]);
  });
  it("is empty without body rows", () => {
    expect(bodiesWithReference(src, {} as MeshMeta)).toEqual([]);
  });
});

describe("ghostLook", () => {
  it("is unpickable and translucent without Alt", () => {
    expect(ghostLook(false, false)).toEqual({ opacity: 0.3, pickable: false, outline: true });
  });
  it("is pickable and firmer with Alt, lighter behind a heatmap", () => {
    expect(ghostLook(true, false).pickable).toBe(true);
    expect(ghostLook(true, false).opacity).toBeGreaterThan(ghostLook(false, false).opacity);
    expect(ghostLook(false, true).opacity).toBeLessThan(ghostLook(false, false).opacity);
  });
});
