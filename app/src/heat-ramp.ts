// The deviation heatmap's colour ramp and legend (concept §3.13). The same
// ramp as `makeshift compare --heatmap` (`heat_color` in makeshift-cli):
// blue at -tol, white at 0, red at +tol; beyond the tolerance it stays at
// the end colour. Signed deviation is positive where the body is outside
// the reference (too much material), negative inside it.

export type Rgb = [number, number, number];

/** Blue at -tol, white at 0, red at +tol (0-255), as the CLI's `heat_color`. */
export function heatColor(d: number, tol: number): Rgb {
  const t = tol > 0 && Number.isFinite(d) ? Math.max(-1, Math.min(1, d / tol)) : 0;
  const c = (x: number) => Math.max(0, Math.min(255, Math.round(255 * x)));
  return t < 0 ? [c(1 + t), c(1 + t), 255] : [255, c(1 - t), c(1 - t)];
}

/** Per-vertex colours as floats 0-1 (three.js `color` attribute), RGB triples. */
export function heatColors(deviation: Float32Array, tol: number): Float32Array {
  const out = new Float32Array(deviation.length * 3);
  for (let i = 0; i < deviation.length; i++) {
    const [r, g, b] = heatColor(deviation[i], tol);
    out[3 * i] = r / 255;
    out[3 * i + 1] = g / 255;
    out[3 * i + 2] = b / 255;
  }
  return out;
}

/** mm with at most 3 decimals and no trailing zeros, never `-0`. */
export function mm(v: number): string {
  const s = (Math.abs(v) < 0.0005 ? 0 : v).toFixed(3).replace(/\.?0+$/, "");
  return `${s}mm`;
}

export interface LegendStop {
  /** Position along the bar, 0 (left, -tol) to 1 (right, +tol). */
  at: number;
  label: string;
  color: Rgb;
}

/** The legend: five labelled stops from -tol to +tol, and a caption naming the tolerance. */
export function heatLegend(tol: number): { stops: LegendStop[]; caption: string; gradient: string } {
  const at = [0, 0.25, 0.5, 0.75, 1];
  const stops = at.map((a) => {
    const d = (a * 2 - 1) * tol;
    return { at: a, label: a === 0.5 ? "0" : `${d > 0 ? "+" : ""}${mm(d).replace("mm", "")}`, color: heatColor(d, tol) };
  });
  const css = (c: Rgb) => `rgb(${c[0]}, ${c[1]}, ${c[2]})`;
  return {
    stops,
    caption: `deviation, tolerance ±${mm(tol)} (red: material outside the reference, blue: inside)`,
    gradient: `linear-gradient(to right, ${stops.map((s) => `${css(s.color)} ${s.at * 100}%`).join(", ")})`,
  };
}
