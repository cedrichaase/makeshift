import { describe, expect, it } from "vitest";
import { Vector2, Vector3 } from "three/webgpu";
import { CameraRig, dirOf, wrapAngle } from "./camera-rig";

/** Screen height (in world mm) a camera shows at the rig's target. */
function visibleHeight(rig: CameraRig): number {
  const top = rig.target.clone().add(new Vector3().setFromMatrixColumn(rig.camera.matrixWorld, 1).multiplyScalar(10));
  const a = rig.target.clone().project(rig.camera);
  const b = top.project(rig.camera);
  // NDC spans 2 for the full height
  return (10 / (b.y - a.y)) * 2;
}

describe("CameraRig", () => {
  it("shows the same height at the target in both projections", () => {
    const rig = new CameraRig(1.5);
    const persp = visibleHeight(rig);
    rig.animateTo({ ortho: true }, 100, 0);
    expect(rig.ortho).toBe(true);
    rig.step(50);
    expect(rig.camera).toBe(rig.perspective); // half way: still the narrowing perspective
    expect(visibleHeight(rig)).toBeCloseTo(persp, 3);
    expect(rig.step(100)).toBe(false);
    expect(rig.camera).toBe(rig.orthographic);
    expect(visibleHeight(rig)).toBeCloseTo(persp, 3);
    expect(rig.worldPerPx(600)).toBeCloseTo(persp / 600, 6);
  });

  it("animates the pose and stops where it is on input", () => {
    const rig = new CameraRig(1);
    rig.animateTo({ target: new Vector3(10, 0, 0), elevation: 0, ortho: true }, 100, 0);
    rig.step(50);
    expect(rig.target.x).toBeCloseTo(5, 6);
    rig.orbit(10, 0, 600);
    expect(rig.animating).toBe(false);
    expect(rig.camera).toBe(rig.orthographic); // the projection completes
    expect(rig.target.x).toBeCloseTo(5, 6);
  });

  it("turns the short way round", () => {
    const rig = new CameraRig(1);
    rig.azimuth = Math.PI - 0.1;
    rig.animateTo({ azimuth: -Math.PI + 0.1 }, 100, 0);
    rig.step(50);
    expect(Math.abs(wrapAngle(rig.azimuth - Math.PI))).toBeLessThan(0.11);
  });

  it("faces a plane along its normal, u to the right", () => {
    const rig = new CameraRig(1);
    for (const [n, u] of [
      [new Vector3(1, 0, 0), new Vector3(0, 1, 0)],
      [new Vector3(0, -1, 0), new Vector3(1, 0, 0)],
      [new Vector3(0, 0, 1), new Vector3(1, 0, 0)],
      [new Vector3(0, 0, 1), new Vector3(0, 1, 0)],
      [new Vector3(0, 0, -1), new Vector3(-1, 0, 0)],
    ]) {
      const p = rig.facing(new Vector3(1, 2, 3), n, u);
      expect(dirOf(p.azimuth, p.elevation).dot(n)).toBeGreaterThan(0.999);
      rig.animateTo({ ...p, ortho: true }, 1, 0);
      rig.step(1);
      const right = new Vector3().setFromMatrixColumn(rig.camera.matrixWorld, 0);
      if (Math.abs(n.z) > 0.9 || Math.abs(u.z) < 0.1) expect(right.dot(u)).toBeGreaterThan(0.99);
    }
  });

  it("zooms towards the point under the cursor in ortho", () => {
    const rig = new CameraRig(1);
    rig.animateTo({ ortho: true, elevation: Math.PI / 2 }, 1, 0);
    rig.step(1);
    const ndc = new Vector2(0.5, 0);
    const under = () => new Vector3(ndc.x, ndc.y, 0).unproject(rig.camera);
    const before = under();
    rig.zoom(0.5, ndc);
    const after = under();
    // same point on the target plane (ignore depth along the view)
    expect(after.x).toBeCloseTo(before.x, 3);
    expect(after.y).toBeCloseTo(before.y, 3);
  });
});
