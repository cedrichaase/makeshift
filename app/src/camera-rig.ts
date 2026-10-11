// Z-up orbit camera: spherical coordinates around a target. Input mapping
// lives in `viewport.ts`; this file is only the math, so it is testable and
// reusable for pen/touch/mouse/trackpad alike.
//
// Two projections share one zoom: `distance` sets how much is visible at the
// target (the perspective view's height there), and the orthographic camera
// shows exactly that height, so switching keeps the target's scale. The
// switch is animated as a dolly zoom: the field of view narrows while the
// camera backs away, and at the end the orthographic camera takes over.

import { Box3, Object3D, OrthographicCamera, PerspectiveCamera, Raycaster, Sphere, Vector2, Vector3 } from "three/webgpu";

/** Vertical field of view of the perspective camera, degrees. */
const FOV = 40;
/** Field of view the dolly zoom narrows to before the orthographic camera takes over. */
const MIN_FOV = 0.5;
const LIM = Math.PI / 2 - 1e-3;

/** Where the camera looks from. */
export interface Pose {
  target: Vector3;
  distance: number;
  azimuth: number;
  elevation: number;
}

interface Tween {
  start: number;
  ms: number;
  from: Pose & { blend: number };
  to: Pose & { blend: number };
}

export class CameraRig {
  readonly perspective: PerspectiveCamera;
  readonly orthographic: OrthographicCamera;
  /** Follows the active camera (carries the headlight). */
  readonly head = new Object3D();
  target = new Vector3(0, 0, 0);
  distance = 200;
  /** Rotation around +Z, radians (0 = looking from -Y towards +Y). */
  azimuth = -Math.PI / 4;
  /** Angle above the XY plane, radians. */
  elevation = Math.PI / 6;
  minDistance = 1;
  maxDistance = 5000;
  /** 0 = perspective, 1 = orthographic, in between = part way through the dolly zoom. */
  private blend = 0;
  private aspect: number;
  private tween: Tween | null = null;

  constructor(aspect: number) {
    this.aspect = aspect;
    this.perspective = new PerspectiveCamera(FOV, aspect, 0.1, 20000);
    this.orthographic = new OrthographicCamera(-1, 1, 1, -1, 1, 10000);
    this.perspective.up.set(0, 0, 1);
    this.orthographic.up.set(0, 0, 1);
    this.update();
  }

  /** The camera to render and pick with. */
  get camera(): PerspectiveCamera | OrthographicCamera {
    return this.blend >= 1 ? this.orthographic : this.perspective;
  }

  /** Orthographic, or animating towards it. */
  get ortho(): boolean {
    return (this.tween?.to.blend ?? this.blend) >= 1;
  }

  get animating(): boolean {
    return this.tween !== null;
  }

  /** Half the visible height at the target (mm). */
  private halfHeight(): number {
    return this.distance * Math.tan((FOV * Math.PI) / 360);
  }

  /** The zoom (`distance`) that shows `halfHeightMm` above and below the target. */
  distanceShowing(halfHeightMm: number): number {
    const d = halfHeightMm / Math.tan((FOV * Math.PI) / 360);
    return Math.min(this.maxDistance, Math.max(this.minDistance, d));
  }

  /** Millimetres per pixel at the target, for a viewport `heightPx` tall. */
  worldPerPx(heightPx: number): number {
    return (2 * this.halfHeight()) / Math.max(heightPx, 1);
  }

  /** Unit vector from the target towards the camera. */
  private offsetDir(): Vector3 {
    return dirOf(this.azimuth, this.elevation);
  }

  update(): void {
    const dir = this.offsetDir();
    const h = this.halfHeight();
    if (this.blend >= 1) {
      // Far enough back that nothing in front of the target is clipped.
      const back = this.distance + 2000;
      const c = this.orthographic;
      c.left = -h * this.aspect;
      c.right = h * this.aspect;
      c.top = h;
      c.bottom = -h;
      c.near = 1;
      c.far = back + 2000 + this.distance;
      c.position.copy(dir).multiplyScalar(back).add(this.target);
      c.lookAt(this.target);
      c.updateProjectionMatrix();
      c.updateMatrixWorld();
    } else {
      // Dolly zoom: tan(fov/2) goes linearly to the narrow end, which reads
      // as an even flattening; the camera backs off to keep `h` at the target.
      const t0 = Math.tan((FOV * Math.PI) / 360);
      const t = t0 + (Math.tan((MIN_FOV * Math.PI) / 360) - t0) * this.blend;
      const d = h / t;
      const c = this.perspective;
      c.fov = (2 * Math.atan(t) * 180) / Math.PI;
      c.position.copy(dir).multiplyScalar(d).add(this.target);
      c.lookAt(this.target);
      // keep near/far sensible across zoom levels (depth precision)
      c.near = Math.max(0.05, d / 1000);
      c.far = d * 100 + 1000;
      c.updateProjectionMatrix();
      c.updateMatrixWorld();
    }
    this.head.position.copy(this.camera.position);
    this.head.quaternion.copy(this.camera.quaternion);
    this.head.updateMatrixWorld();
  }

  // -------------------------------------------------------------------------
  // Animation

  /**
   * Animate to `to` (missing fields stay) and to the given projection. Any
   * direct input (orbit, pan, zoom) stops the animation where it is.
   */
  animateTo(to: Partial<Pose> & { ortho?: boolean }, ms = 380, now = performance.now()): void {
    const from = { ...this.pose(), blend: this.blend };
    const end = {
      target: to.target?.clone() ?? from.target.clone(),
      distance: to.distance ?? from.distance,
      azimuth: to.azimuth ?? from.azimuth,
      elevation: Math.min(LIM, Math.max(-LIM, to.elevation ?? from.elevation)),
      blend: to.ortho === undefined ? (this.tween?.to.blend ?? this.blend) : to.ortho ? 1 : 0,
    };
    // the short way round
    end.azimuth = from.azimuth + wrapAngle(end.azimuth - from.azimuth);
    this.tween = { start: now, ms: Math.max(ms, 1), from, to: end };
  }

  /** Advance the animation to `now`; true while it is still running. */
  step(now = performance.now()): boolean {
    const tw = this.tween;
    if (!tw) return false;
    const k = Math.min(1, Math.max(0, (now - tw.start) / tw.ms));
    const e = k < 0.5 ? 4 * k * k * k : 1 - (-2 * k + 2) ** 3 / 2; // ease in-out cubic
    this.target.lerpVectors(tw.from.target, tw.to.target, e);
    // zoom geometrically, so it feels even
    this.distance = tw.from.distance * (tw.to.distance / tw.from.distance) ** e;
    this.azimuth = tw.from.azimuth + (tw.to.azimuth - tw.from.azimuth) * e;
    this.elevation = tw.from.elevation + (tw.to.elevation - tw.from.elevation) * e;
    this.blend = tw.from.blend + (tw.to.blend - tw.from.blend) * e;
    if (k >= 1) {
      this.blend = tw.to.blend;
      this.tween = null;
    }
    this.update();
    return this.tween !== null;
  }

  /** Stop animating: the pose stays where it is, the projection jumps to where it was going. */
  stop(): void {
    const tw = this.tween;
    if (!tw) return;
    this.tween = null;
    this.blend = tw.to.blend;
    this.update();
  }

  pose(): Pose {
    return { target: this.target.clone(), distance: this.distance, azimuth: this.azimuth, elevation: this.elevation };
  }

  /**
   * The pose looking straight at a plane with normal `n` through `center`:
   * `u` points right on screen (as near as the Z-up orbit allows). Keeps the
   * zoom unless `distance` is given.
   */
  facing(center: Vector3, n: Vector3, u: Vector3, distance = this.distance): Pose {
    const elevation = Math.asin(Math.min(1, Math.max(-1, n.z)));
    let azimuth: number;
    if (Math.abs(n.z) < 0.999) {
      azimuth = Math.atan2(-n.x, -n.y);
    } else {
      // Looking straight up or down: turn so `u` points right on screen.
      // Screen right at azimuth a is (cos a, -sin a, 0), from above and below.
      azimuth = Math.atan2(-u.y, u.x);
    }
    return { target: center.clone(), distance, azimuth, elevation };
  }

  // -------------------------------------------------------------------------
  // Direct input

  /** Orbit by a screen-space delta in pixels. */
  orbit(dxPx: number, dyPx: number, heightPx: number): void {
    this.stop();
    const k = (2 * Math.PI) / Math.max(heightPx, 1);
    this.azimuth -= dxPx * k * 0.5;
    this.elevation += dyPx * k * 0.5;
    this.elevation = Math.min(LIM, Math.max(-LIM, this.elevation));
    this.update();
  }

  /** Pan so the point under the cursor follows it (pixels). */
  pan(dxPx: number, dyPx: number, heightPx: number): void {
    this.stop();
    const worldPerPx = this.worldPerPx(heightPx);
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
    this.stop();
    const newDist = Math.min(this.maxDistance, Math.max(this.minDistance, this.distance * factor));
    const f = newDist / this.distance;
    if (ndc) {
      // point under the cursor on the plane through the target, facing the camera
      const ray = new Raycaster();
      ray.setFromCamera(ndc, this.camera);
      const { origin, direction } = ray.ray;
      const n = this.offsetDir();
      const denom = direction.dot(n);
      if (Math.abs(denom) > 1e-6) {
        const t = this.target.clone().sub(origin).dot(n) / denom;
        const hit = origin.clone().addScaledVector(direction, t);
        this.target.lerp(hit, 1 - f);
      }
    }
    this.distance = newDist;
    this.update();
  }

  fit(box: Box3): void {
    if (box.isEmpty()) return;
    this.stop();
    const sphere = box.getBoundingSphere(new Sphere());
    this.target.copy(sphere.center);
    const fov = (FOV * Math.PI) / 180;
    const fovX = 2 * Math.atan(Math.tan(fov / 2) * this.aspect);
    this.distance = (sphere.radius * 1.25) / Math.sin(Math.min(fov, fovX) / 2);
    this.update();
  }

  setAspect(aspect: number): void {
    this.aspect = aspect;
    this.perspective.aspect = aspect;
    this.update();
  }
}

/** Unit vector from the target towards a camera at `azimuth`, `elevation`. */
export function dirOf(azimuth: number, elevation: number): Vector3 {
  const ce = Math.cos(elevation);
  return new Vector3(-Math.sin(azimuth) * ce, -Math.cos(azimuth) * ce, Math.sin(elevation));
}

/** `a` wrapped into (-π, π]. */
export function wrapAngle(a: number): number {
  const t = 2 * Math.PI;
  return a - t * Math.ceil((a - Math.PI) / t);
}
