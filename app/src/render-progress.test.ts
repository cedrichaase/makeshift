import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { HIDE_AFTER_MS, RenderProgress, SHOW_AFTER_MS, type ProgressView } from "./render-progress";

function fakeView() {
  const v = { shown: false, fraction: 0, shows: 0 };
  const view: ProgressView = {
    show() {
      v.shown = true;
      v.shows++;
    },
    set(f) {
      v.fraction = f;
    },
    hide() {
      v.shown = false;
    },
  };
  return { v, p: new RenderProgress(view) };
}

describe("RenderProgress", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("does not show for a quick render", () => {
    const { v, p } = fakeView();
    const t = p.start();
    p.update(t, 0.5);
    vi.advanceTimersByTime(SHOW_AFTER_MS - 1);
    p.done(t);
    vi.runAllTimers();
    expect(v.shows).toBe(0);
  });

  it("shows a slow render, fills it, then hides", () => {
    const { v, p } = fakeView();
    const t = p.start();
    vi.advanceTimersByTime(SHOW_AFTER_MS);
    expect(v.shown).toBe(true);
    p.update(t, 0.4);
    p.update(t, 0.3); // never goes back
    expect(v.fraction).toBe(0.4);
    p.done(t);
    expect(v.fraction).toBe(1);
    expect(v.shown).toBe(true);
    vi.advanceTimersByTime(HIDE_AFTER_MS);
    expect(v.shown).toBe(false);
  });

  it("follows only the newest render, and stays up across them", () => {
    const { v, p } = fakeView();
    const a = p.start();
    vi.advanceTimersByTime(SHOW_AFTER_MS);
    p.update(a, 0.6);
    const b = p.start();
    expect(v.fraction).toBe(0);
    p.update(a, 0.9);
    p.done(a);
    expect(v.fraction).toBe(0);
    expect(v.shown).toBe(true);
    p.update(b, 0.2);
    expect(v.fraction).toBe(0.2);
    p.done(b);
    vi.runAllTimers();
    expect(v.shown).toBe(false);
    expect(v.shows).toBe(1);
  });

  it("counts the delay from the first of back-to-back renders", () => {
    const { v, p } = fakeView();
    p.start();
    vi.advanceTimersByTime(SHOW_AFTER_MS - 50);
    p.start();
    vi.advanceTimersByTime(50);
    expect(v.shown).toBe(true);
  });

  it("track() ends the render when it throws", async () => {
    const { v, p } = fakeView();
    const run = p.track(async (on) => {
      vi.advanceTimersByTime(SHOW_AFTER_MS);
      on(0.5);
      throw new Error("boom");
    });
    await expect(run).rejects.toThrow("boom");
    expect(v.fraction).toBe(1);
    vi.runAllTimers();
    expect(v.shown).toBe(false);
  });
});
