// Tells a mouse wheel from a trackpad scroll. Both arrive as `wheel` events
// with pointerType-free data. Both zoom (design doc §8), but a mouse wheel
// zooms by a fixed step per notch, a trackpad scroll by its pixel delta.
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

/** Zoom exponent per mouse-wheel notch (was 0.15, ×1.16; then 0.08, ×1.08; now ×1.04). */
export const ZOOM_PER_NOTCH = 0.04;
/** Zoom exponent per pixel of a ctrl+wheel pinch (was 0.01, then 0.005). */
export const ZOOM_PER_PINCH_PX = 0.003;
/**
 * Zoom exponent per pixel of a plain scroll that is not a recognised mouse
 * wheel (trackpad, or a wheel WebKitGTK/Chromium reports as ~50-100 px per
 * notch): 75 px lands near one notch. Was ZOOM_PER_PINCH_PX (0.005), which
 * made one such notch ×1.3 or more.
 */
export const ZOOM_PER_SCROLL_PX = 0.0005;
/** One event never zooms by more than this many notches. */
export const MAX_NOTCHES_PER_EVENT = 2;
const MAX_EXPONENT = MAX_NOTCHES_PER_EVENT * ZOOM_PER_NOTCH;

const clampExp = (x: number): number => Math.max(-MAX_EXPONENT, Math.min(MAX_EXPONENT, x));

/** Camera zoom factor (< 1 zooms in) for a wheel notch count or pixel delta. */
export const notchZoomFactor = (notches: number): number => Math.exp(clampExp(notches * ZOOM_PER_NOTCH));
export const pinchZoomFactor = (dy: number): number => Math.exp(clampExp(dy * ZOOM_PER_PINCH_PX));
export const scrollZoomFactor = (dy: number): number => Math.exp(clampExp(dy * ZOOM_PER_SCROLL_PX));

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
