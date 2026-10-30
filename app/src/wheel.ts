// Tells a mouse wheel from a trackpad scroll. Both arrive as `wheel` events
// with pointerType-free data, and they mean different things (design doc §8):
// a mouse wheel zooms, a two-finger trackpad scroll orbits (Shift: pans).
//
// Fingerprints, checked on the first event of a stream:
// - macOS WebKit (WKWebView): a wheel notch is 0.1 line in 16.16 fixed point
//   (6554 / 65536), and WebKit scales lines by 40 px, so a mouse reports
//   deltaY in exact multiples of 4.000244140625 (wheelDeltaY 12 per notch).
//   Trackpads report free-form pixel deltas.
// - WebKitGTK / Chromium: wheelDeltaY in multiples of 120 per notch.
// - Firefox: deltaMode 1 (lines) or 2 (pages).
// A trackpad scroll that moves on both axes at once is never a mouse.
//
// The verdict is kept for the rest of the stream (events less than
// STREAM_GAP_MS apart), so an accelerated mouse spin or a trackpad's momentum
// tail can't flip between zooming and orbiting half way.

/** Pixels per notch of a mouse wheel in macOS WebKit: 40 × 6554 / 65536. */
export const MAC_NOTCH_PX = 4.000244140625;
const STREAM_GAP_MS = 250;

/** Zoom exponent per mouse-wheel notch (was 0.15, ×1.16; now ×1.08). */
export const ZOOM_PER_NOTCH = 0.08;
/** Zoom exponent per pixel of a ctrl+wheel trackpad pinch (was 0.01). */
export const ZOOM_PER_PINCH_PX = 0.005;

/** Camera zoom factor (< 1 zooms in) for a wheel notch count or pinch delta. */
export const notchZoomFactor = (notches: number): number => Math.exp(notches * ZOOM_PER_NOTCH);
export const pinchZoomFactor = (dy: number): number => Math.exp(dy * ZOOM_PER_PINCH_PX);

export interface WheelSample {
  deltaX: number;
  deltaY: number;
  deltaMode: number;
  /** Legacy `wheelDeltaY` (0 when the engine has none). */
  wheelDeltaY: number;
  timeStamp: number;
}

export type WheelKind =
  /** `notches` > 0 scrolls down (zooms out), one per wheel click. */
  | { kind: "mouse"; notches: number }
  | { kind: "trackpad" };

type Unit = "mac" | "legacy120" | "lines" | "pages";

function isMultiple(x: number, unit: number): boolean {
  const q = Math.abs(x) / unit;
  return q >= 1 && Math.abs(q - Math.round(q)) < 1e-9;
}

export class WheelClassifier {
  private unit: Unit | null = null;
  private lastAt = -Infinity;

  classify(e: WheelSample): WheelKind {
    const fresh = e.timeStamp - this.lastAt > STREAM_GAP_MS;
    this.lastAt = e.timeStamp;
    if (fresh) this.unit = WheelClassifier.mouseUnit(e);
    if (this.unit === null) return { kind: "trackpad" };
    return { kind: "mouse", notches: this.notches(e) };
  }

  private static mouseUnit(e: WheelSample): Unit | null {
    if (e.deltaMode === 1) return "lines";
    if (e.deltaMode === 2) return "pages";
    if (e.deltaX !== 0) return null; // two axes, or a sideways swipe: trackpad
    if (isMultiple(e.deltaY, MAC_NOTCH_PX)) return "mac";
    if (e.wheelDeltaY !== 0 && e.wheelDeltaY % 120 === 0) return "legacy120";
    return null;
  }

  private notches(e: WheelSample): number {
    switch (this.unit) {
      case "lines":
        return e.deltaY / 3;
      case "pages":
        return e.deltaY;
      case "mac":
        return e.deltaY / MAC_NOTCH_PX;
      default:
        return e.wheelDeltaY !== 0 ? -e.wheelDeltaY / 120 : e.deltaY / 100;
    }
  }
}
