import { describe, expect, it } from "vitest";
import { decodeReferenceView } from "./reference-view";

function payload(meta: object, ghostV: number[], ghostI: number[], faces: number[], heatV: number[], heatI: number[], dev: number[]): ArrayBuffer {
  const json = new TextEncoder().encode(JSON.stringify(meta));
  const pad = (4 - (json.length % 4)) % 4;
  const bytes = 28 + json.length + pad + 4 * (ghostV.length + ghostI.length + faces.length + heatV.length + heatI.length + dev.length);
  const buf = new ArrayBuffer(bytes);
  const dv = new DataView(buf);
  "MSR1".split("").forEach((c, i) => dv.setUint8(i, c.charCodeAt(0)));
  [json.length, ghostV.length / 3, ghostI.length, heatV.length / 3, heatI.length, dev.length].forEach((n, i) => dv.setUint32(4 + 4 * i, n, true));
  new Uint8Array(buf, 28, json.length).set(json);
  let at = 28 + json.length + pad;
  for (const x of ghostV) (dv.setFloat32(at, x, true), (at += 4));
  for (const u of [...ghostI, ...faces]) (dv.setUint32(at, u, true), (at += 4));
  for (const x of heatV) (dv.setFloat32(at, x, true), (at += 4));
  for (const u of heatI) (dv.setUint32(at, u, true), (at += 4));
  for (const x of dev) (dv.setFloat32(at, x, true), (at += 4));
  return buf;
}

describe("decodeReferenceView", () => {
  const meta = { ok: true, message: null, body: "b", file: "x.step", line: 3, tol: 0.05, statements: 1, bbox: null, faces: [], notes: [] };
  it("round-trips a ghost and a heat body", () => {
    const v = decodeReferenceView(payload(meta, [0, 0, 0, 1, 0, 0, 0, 1, 0], [0, 1, 2], [0], [0, 0, 0, 2, 0, 0, 0, 2, 0], [0, 1, 2], [0.1, -0.2, 0]));
    expect(v.meta.body).toBe("b");
    expect(Array.from(v.ghost.positions)).toEqual([0, 0, 0, 1, 0, 0, 0, 1, 0]);
    expect(Array.from(v.ghost.faceIds)).toEqual([0]);
    expect(v.heat?.deviation[1]).toBeCloseTo(-0.2, 5);
    expect(Array.from(v.heat!.indices)).toEqual([0, 1, 2]);
  });
  it("has no heat part when none was asked for", () => {
    const v = decodeReferenceView(payload(meta, [0, 0, 0, 1, 0, 0, 0, 1, 0], [0, 1, 2], [0], [], [], []));
    expect(v.heat).toBeNull();
  });
  it("carries a failure message with empty meshes", () => {
    const v = decodeReferenceView(payload({ ...meta, ok: false, message: "no file" }, [], [], [], [], [], []));
    expect(v.meta.ok).toBe(false);
    expect(v.meta.message).toBe("no file");
    expect(v.ghost.positions.length).toBe(0);
  });
  it("rejects a foreign or truncated buffer", () => {
    expect(() => decodeReferenceView(new ArrayBuffer(4))).toThrow();
    const good = payload(meta, [0, 0, 0, 1, 0, 0, 0, 1, 0], [0, 1, 2], [0], [], [], []);
    expect(() => decodeReferenceView(good.slice(0, good.byteLength - 4))).toThrow(/truncated/);
    const bad = good.slice(0);
    new DataView(bad).setUint8(0, 65);
    expect(() => decodeReferenceView(bad)).toThrow(/magic/);
  });
});
