// Logs pen and touch Pointer Events (and WebKit gesture events) to the
// backend log, so their real-device behaviour can be read from the device
// log: pressure, tilt, altitude/azimuth, hover (pen moves with buttons = 0),
// coalesced/predicted event counts. Mouse events are not logged, except the
// first wheel event of each stream (mouse wheel vs trackpad, see wheel.ts).
// Moves are throttled to one line per 250 ms per pointer type and state.

type Log = (msg: string) => void;

const fmt = (n: number | undefined, d = 2) => (n === undefined || Number.isNaN(n) ? "-" : n.toFixed(d));

export function attachPointerLog(el: HTMLElement, log: Log): void {
  const last = new Map<string, number>();
  const seen = new Set<string>();

  const onPointer = (e: PointerEvent) => {
    if (e.pointerType === "mouse") return;
    const hover = e.buttons === 0 && (e.type === "pointermove" || e.type === "pointerover" || e.type === "pointerenter");
    const key = `${e.pointerType}:${e.type}:${hover}`;
    const now = performance.now();
    if (e.type === "pointermove" && now - (last.get(key) ?? -1e9) < 250) return;
    last.set(key, now);
    const x = e as PointerEvent & { altitudeAngle?: number; azimuthAngle?: number };
    const coalesced = typeof e.getCoalescedEvents === "function" ? e.getCoalescedEvents().length : -1;
    const predicted = typeof e.getPredictedEvents === "function" ? e.getPredictedEvents().length : -1;
    const first = !seen.has(e.pointerType);
    seen.add(e.pointerType);
    log(
      `POINTER ${e.type} type=${e.pointerType} id=${e.pointerId} primary=${e.isPrimary} buttons=${e.buttons}` +
        `${hover ? " HOVER" : ""} p=${fmt(e.pressure)} tp=${fmt(e.tangentialPressure)}` +
        ` tilt=${e.tiltX},${e.tiltY} alt=${fmt(x.altitudeAngle)} az=${fmt(x.azimuthAngle)} twist=${e.twist}` +
        ` size=${fmt(e.width, 1)}x${fmt(e.height, 1)} coalesced=${coalesced} predicted=${predicted}` +
        (first ? " (first event of this pointer type)" : ""),
    );
  };
  for (const t of ["pointerover", "pointerenter", "pointerdown", "pointermove", "pointerup", "pointercancel", "pointerleave"]) {
    el.addEventListener(t, onPointer as EventListener, { passive: true });
  }
  for (const t of ["gesturestart", "gestureend"]) {
    el.addEventListener(t, ((e: Event & { scale?: number; rotation?: number }) =>
      log(`GESTURE ${e.type} scale=${fmt(e.scale)} rotation=${fmt(e.rotation, 1)}`)) as EventListener);
  }
  let lastWheel = -1e9;
  el.addEventListener(
    "wheel",
    (e) => {
      if (e.timeStamp - lastWheel > 250) {
        const legacy = (e as WheelEvent & { wheelDeltaY?: number }).wheelDeltaY;
        log(`WHEEL dx=${e.deltaX} dy=${e.deltaY} mode=${e.deltaMode} wheelDeltaY=${legacy} ctrl=${e.ctrlKey} shift=${e.shiftKey}`);
      }
      lastWheel = e.timeStamp;
    },
    { passive: true },
  );
}
