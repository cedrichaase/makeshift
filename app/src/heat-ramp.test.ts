import { describe, expect, it } from "vitest";
import { heatColor, heatColors, heatLegend, mm } from "./heat-ramp";

describe("heat ramp", () => {
  it("is blue at -tol, white at 0, red at +tol (the CLI's ramp)", () => {
    expect(heatColor(-0.05, 0.05)).toEqual([0, 0, 255]);
    expect(heatColor(0, 0.05)).toEqual([255, 255, 255]);
    expect(heatColor(0.05, 0.05)).toEqual([255, 0, 0]);
    expect(heatColor(0.025, 0.05)).toEqual([255, 128, 128]);
    expect(heatColor(-0.025, 0.05)).toEqual([128, 128, 255]);
  });
  it("clamps beyond the tolerance and survives bad input", () => {
    expect(heatColor(9, 0.05)).toEqual([255, 0, 0]);
    expect(heatColor(-9, 0.05)).toEqual([0, 0, 255]);
    expect(heatColor(NaN, 0.05)).toEqual([255, 255, 255]);
    expect(heatColor(1, 0)).toEqual([255, 255, 255]);
  });
  it("colours a vertex array as 0-1 triples", () => {
    const c = heatColors(new Float32Array([0, 1]), 0.5);
    expect(Array.from(c)).toEqual([1, 1, 1, 1, 0, 0]);
  });
  it("words lengths without trailing zeros or -0", () => {
    expect(mm(0.05)).toBe("0.05mm");
    expect(mm(-0.0001)).toBe("0mm");
    expect(mm(2)).toBe("2mm");
    expect(mm(-0.125)).toBe("-0.125mm");
  });
  it("has a legend naming the tolerance", () => {
    const l = heatLegend(0.05);
    expect(l.stops.map((s) => s.label)).toEqual(["-0.05", "-0.025", "0", "+0.025", "+0.05"]);
    expect(l.caption).toContain("±0.05mm");
    expect(l.gradient).toContain("rgb(0, 0, 255) 0%");
    expect(l.gradient).toContain("rgb(255, 0, 0) 100%");
  });
});
