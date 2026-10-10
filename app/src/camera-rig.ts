// Z-up orbit camera: spherical coordinates around a target. Input mapping
// lives in `viewport.ts`; this file is only the math, so it is testable and
// reusable for pen/touch/mouse/trackpad alike.

import { Box3, PerspectiveCamera, Sphere, Vector2, Vector3 } from "three/webgpu";

export class CameraRig {
  readonly camera: PerspectiveCamera;
  target = new Vector3(0, 0, 0);
  distance = 200;
  /** Rotation around +Z, radians (0 = looking from -Y towards +Y). */
  azimuth = -Math.PI / 4;
  /** Angle above the XY plane, radians. */
  elevation = Math.PI / 6;
  minDistance = 1;
  maxDistance = 5000;

  constructor(aspect: number) {
    this.camera = new PerspectiveCamera(40, aspect, 0.1, 20000);
    this.camera.up.set(0, 0, 1);
    this.update();
  }

  /** Unit vector from the target towards the camera. */
  private offsetDir(): Vector3 {
    const ce = Math.cos(this.elevation);
    return new Vector3(Math.sin(this.azimuth) * ce * -1, -Math.cos(this.azimuth) * ce, Math.sin(this.elevation));
  }

  update(): void {
    const eye = this.offsetDir().multiplyScalar(this.distance).add(this.target);
    this.camera.position.copy(eye);
    this.camera.lookAt(this.target);
    // keep near/far sensible across zoom levels (depth precision)
    this.camera.near = Math.max(0.05, this.distance / 1000);
    this.camera.far = this.distance * 100 + 1000;
    this.camera.updateProjectionMatrix();
  }

  /** Orbit by a screen-space delta in pixels. */
  orbit(dxPx: number, dyPx: number, heightPx: number): void {
    const k = (2 * Math.PI) / Math.max(heightPx, 1);
    this.azimuth -= dxPx * k * 0.5;
    this.elevation += dyPx * k * 0.5;
    const lim = Math.PI / 2 - 1e-3;
    this.elevation = Math.min(lim, Math.max(-lim, this.elevation));
    this.update();
  }

  /** Pan so the point under the cursor follows it (pixels). */
  pan(dxPx: number, dyPx: number, heightPx: number): void {
    const worldPerPx = (2 * this.distance * Math.tan((this.camera.fov * Math.PI) / 360)) / Math.max(heightPx, 1);
    const right = new Vector3().setFromMatrixColumn(this.camera.matrix, 0);
    const up = new Vector3().setFromMatrixColumn(this.camera.matrix, 1);
    this.target.addScaledVector(right, -dxPx * worldPerPx).addScaledVector(up, dyPx * worldPerPx);
    this.update();
  }

  /**
   * Zoom by `factor` (< 1 zooms in) towards the point under `ndc`
   * (normalised device coordinates), so the point under the cursor or the
   * pinch centre stays put.
   */
  zoom(factor: number, ndc?: Vector2): void {
    const newDist = Math.min(this.maxDistance, Math.max(this.minDistance, this.distance * factor));
    const f = newDist / this.distance;
    if (ndc) {
      // point under the cursor on the plane through the target, facing the camera
      const p = new Vector3(ndc.x, ndc.y, 0.5).unproject(this.camera);
      const dir = p.sub(this.camera.position).normalize();
      const n = this.offsetDir();
      const denom = dir.dot(n);
      if (Math.abs(denom) > 1e-6) {
        const t = this.target.clone().sub(this.camera.position).dot(n) / denom;
        const hit = this.camera.position.clone().addScaledVector(dir, t);
        this.target.lerp(hit, 1 - f);
      }
    }
    this.distance = newDist;
    this.update();
  }

  fit(box: Box3): void {
    if (box.isEmpty()) return;
    const sphere = box.getBoundingSphere(new Sphere());
    this.target.copy(sphere.center);
    const fov = (this.camera.fov * Math.PI) / 180;
    const fovX = 2 * Math.atan(Math.tan(fov / 2) * this.camera.aspect);
    this.distance = (sphere.radius * 1.25) / Math.sin(Math.min(fov, fovX) / 2);
    this.update();
  }

  setAspect(aspect: number): void {
    this.camera.aspect = aspect;
    this.camera.updateProjectionMatrix();
  }
}
