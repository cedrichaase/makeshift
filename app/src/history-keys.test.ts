import { describe, expect, it } from "vitest";
import { historyKey } from "./editor";

const key = (key: string, mods: { meta?: boolean; ctrl?: boolean; alt?: boolean; shift?: boolean } = {}) => ({
  key,
  metaKey: !!mods.meta,
  ctrlKey: !!mods.ctrl,
  altKey: !!mods.alt,
  shiftKey: !!mods.shift,
});

describe("historyKey", () => {
  it("uses Cmd on the Mac", () => {
    expect(historyKey(key("z", { meta: true }), true)).toBe("undo");
    expect(historyKey(key("Z", { meta: true, shift: true }), true)).toBe("redo");
    expect(historyKey(key("z", { ctrl: true }), true)).toBeNull();
    expect(historyKey(key("y", { meta: true }), true)).toBeNull();
  });

  it("uses Ctrl elsewhere, with Ctrl-Y as redo", () => {
    expect(historyKey(key("z", { ctrl: true }), false)).toBe("undo");
    expect(historyKey(key("Z", { ctrl: true, shift: true }), false)).toBe("redo");
    expect(historyKey(key("y", { ctrl: true }), false)).toBe("redo");
    expect(historyKey(key("z", { meta: true }), false)).toBeNull();
  });

  it("ignores plain keys and Alt combinations", () => {
    expect(historyKey(key("z"), true)).toBeNull();
    expect(historyKey(key("z", { meta: true, alt: true }), true)).toBeNull();
    expect(historyKey(key("x", { meta: true }), true)).toBeNull();
  });
});
