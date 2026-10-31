import { describe, expect, it } from "vitest";
import { MAC_NOTCH_PX, WheelClassifier, notchZoomFactor, pinchZoomFactor, scrollZoomFactor, type WheelSample } from "./wheel";

const ev = (t: number, deltaY: number, more: Partial<WheelSample> = {}): WheelSample => ({
  deltaX: 0,
  deltaY,
  deltaMode: 0,
  wheelDeltaY: -3 * deltaY,
  timeStamp: t,
  ...more,
});

describe("WheelClassifier", () => {
  it("reads a macOS WebKit mouse notch as one notch, signed like deltaY", () => {
    const w = new WheelClassifier();
    expect(w.classify(ev(0, MAC_NOTCH_PX))).toEqual({ kind: "mouse", notches: 1 });
    expect(w.classify(ev(1000, -3 * MAC_NOTCH_PX))).toEqual({ kind: "mouse", notches: -3 });
  });

  it("keeps an accelerated mouse spin a mouse for the rest of its stream", () => {
    const w = new WheelClassifier();
    w.classify(ev(0, MAC_NOTCH_PX));
    expect(w.classify(ev(30, 17.3)).kind).toBe("mouse");
  });

  it("reads trackpad pixel deltas as a trackpad, momentum tail included", () => {
    const w = new WheelClassifier();
    expect(w.classify(ev(0, 4)).kind).toBe("trackpad"); // whole pixels are not mac notches
    expect(w.classify(ev(16, MAC_NOTCH_PX)).kind).toBe("trackpad"); // same stream
    expect(w.classify(ev(1000, 1.5, { deltaX: -0.5 })).kind).toBe("trackpad");
    expect(w.classify(ev(2000, 2.5)).kind).toBe("trackpad");
  });

  it("recognises 120-per-notch wheels and line deltas", () => {
    const w = new WheelClassifier();
    expect(w.classify(ev(0, 53, { wheelDeltaY: -120 }))).toEqual({ kind: "mouse", notches: 1 });
    expect(w.classify(ev(1000, -3, { deltaMode: 1, wheelDeltaY: 0 }))).toEqual({ kind: "mouse", notches: -1 });
  });

  it("treats a sideways scroll as a trackpad", () => {
    const w = new WheelClassifier();
    expect(w.classify(ev(0, 0, { deltaX: MAC_NOTCH_PX })).kind).toBe("trackpad");
  });
});

describe("zoom steps", () => {
  it("a notch zooms about 8%, a pinch pixel about 0.5%, and they invert", () => {
    expect(notchZoomFactor(1)).toBeCloseTo(1.0408, 3);
    expect(notchZoomFactor(-1) * notchZoomFactor(1)).toBeCloseTo(1, 10);
    expect(pinchZoomFactor(10)).toBeCloseTo(Math.exp(0.03), 10);
    // A typical 53-100 px wheel notch that is not recognised lands near one notch.
    expect(scrollZoomFactor(53)).toBeCloseTo(1.027, 3);
    expect(scrollZoomFactor(100)).toBeCloseTo(1.051, 3);
    // One event never jumps more than two notches.
    expect(scrollZoomFactor(5000)).toBeCloseTo(notchZoomFactor(2), 10);
    expect(scrollZoomFactor(-5000)).toBeCloseTo(1 / notchZoomFactor(2), 10);
    expect(notchZoomFactor(50)).toBeCloseTo(notchZoomFactor(2), 10);
    expect(pinchZoomFactor(1000)).toBeCloseTo(notchZoomFactor(2), 10);
  });
});
