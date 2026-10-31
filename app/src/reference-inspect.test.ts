import { describe, expect, it } from "vitest";
import { axisName, inspectRow, rowSummary, type FaceRow } from "./reference-inspect";

const base: FaceRow = { kind: "other", radius: null, angle: null, normal: null, axis: null, offset: null, minor: null, concave: false, area: 12.5 };

describe("inspectRow", () => {
  it("names an axis-aligned plane and copies its coordinate", () => {
    const r = inspectRow({ ...base, kind: "plane", normal: [0, 0, 1], offset: 12.25 });
    expect(r.title).toBe("plane z");
    expect(r.lines).toContainEqual(["at z", "12.25mm"]);
    expect(r.literal).toBe("12.25mm");
  });
  it("puts a -x plane at the negative of its offset", () => {
    const r = inspectRow({ ...base, kind: "plane", normal: [-1, 0, 0], offset: 3 });
    expect(r.title).toBe("plane -x");
    expect(r.literal).toBe("-3mm");
  });
  it("describes a tilted plane by its normal", () => {
    const r = inspectRow({ ...base, kind: "plane", normal: [0.7071, 0, 0.7071], offset: 0 });
    expect(r.title).toBe("plane");
    expect(r.lines[0]).toEqual(["normal", "(0.707, 0, 0.707)"]);
  });
  it("calls a concave cylinder a bore, with radius, diameter and axis", () => {
    const r = inspectRow({ ...base, kind: "cylinder", radius: 3.2, axis: [0, 0, 1], concave: true, angle: 360 });
    expect(r.title).toBe("bore");
    expect(r.lines).toContainEqual(["radius", "3.2mm"]);
    expect(r.lines).toContainEqual(["diameter", "6.4mm"]);
    expect(r.lines).toContainEqual(["axis", "z"]);
    expect(r.lines.some(([k]) => k === "sweep")).toBe(false);
    expect(r.literal).toBe("3.2mm");
  });
  it("shows the sweep of a partial cylinder (a round)", () => {
    const r = inspectRow({ ...base, kind: "cylinder", radius: 2, axis: [1, 0, 0], angle: 90 });
    expect(r.title).toBe("cylinder");
    expect(r.lines).toContainEqual(["sweep", "90deg"]);
  });
  it("cone, sphere, torus and free-form", () => {
    expect(inspectRow({ ...base, kind: "cone", angle: 45, axis: [0, 0, 1] }).literal).toBe("45deg");
    expect(inspectRow({ ...base, kind: "sphere", radius: 5 }).literal).toBe("5mm");
    expect(inspectRow({ ...base, kind: "torus", radius: 10, minor: 1.5, axis: [0, 0, 1] }).literal).toBe("1.5mm");
    const o = inspectRow(base);
    expect(o.title).toBe("free-form face");
    expect(o.literal).toBeNull();
  });
  it("always ends with the area", () => {
    expect(inspectRow(base).lines.at(-1)).toEqual(["area", "12.5mm²"]);
  });
  it("finds axes and summarises", () => {
    expect(axisName([0, -1, 0])).toBe("-y");
    expect(axisName([0.5, 0.5, 0.7])).toBeNull();
    expect(rowSummary(inspectRow({ ...base, kind: "sphere", radius: 5 }))).toBe("sphere, radius 5mm, form convex");
  });
});
