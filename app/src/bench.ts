// Spike benchmark: environment (WebGPU?), IPC latency binary vs JSON,
// mesh upload, raycast cost and frame pacing while orbiting.
// Results go to the devtools console and, via the `log` command, to the
// terminal running the app (`[frontend] BENCH …` lines).

import { benchMesh, benchMeshJson, log, renderMesh } from "./bridge";
import { decodeMesh } from "./mesh";
import type { Viewport } from "./viewport";
import { invoke } from "@tauri-apps/api/core";

const stats = (xs: number[]) => {
  const s = [...xs].sort((a, b) => a - b);
  const q = (p: number) => s[Math.min(s.length - 1, Math.floor(p * s.length))];
  const mean = xs.reduce((a, b) => a + b, 0) / Math.max(xs.length, 1);
  return { n: xs.length, mean: +mean.toFixed(2), p50: +q(0.5).toFixed(2), p95: +q(0.95).toFixed(2), max: +s[s.length - 1].toFixed(2) };
};

function emit(name: string, value: unknown): void {
  log(`BENCH ${name} ${JSON.stringify(value)}`);
}

async function time<T>(f: () => Promise<T>): Promise<[number, T]> {
  const t0 = performance.now();
  const r = await f();
  return [performance.now() - t0, r];
}

export async function gpuInfo(): Promise<Record<string, unknown>> {
  const gpu = (navigator as unknown as { gpu?: { requestAdapter(): Promise<unknown> } }).gpu;
  const out: Record<string, unknown> = { navigatorGpu: !!gpu };
  if (!gpu) return out;
  try {
    const adapter = (await gpu.requestAdapter()) as null | {
      info?: Record<string, string>;
      features: Set<string>;
      limits: Record<string, number>;
    };
    out.adapter = !!adapter;
    if (adapter) {
      const i = adapter.info ?? {};
      out.info = { vendor: i.vendor, architecture: i.architecture, device: i.device, description: i.description };
      out.features = [...adapter.features];
      out.maxBufferSize = adapter.limits.maxBufferSize;
      out.maxTextureDimension2D = adapter.limits.maxTextureDimension2D;
    }
  } catch (e) {
    out.error = String(e);
  }
  return out;
}

/** `sizes`: dense mesh sizes to test (the iOS simulator run skips 1M). */
export async function runBench(vp: Viewport, sizes: number[] = [100_000, 1_000_000]): Promise<void> {
  emit("env", {
    userAgent: navigator.userAgent,
    devicePixelRatio: devicePixelRatio,
    canvas: [vp.renderer.domElement.width, vp.renderer.domElement.height],
    backend: vp.backendName(),
    ...(await gpuInfo()),
  });

  const small = "body b\n  box size: (40, 30, 20)\n";

  // --- IPC round trips ------------------------------------------------------
  // A box through the real evaluator and OCCT: the floor for an edit → mesh.
  for (let i = 0; i < 3; i++) await renderMesh(small);
  const smallTimes: number[] = [];
  for (let i = 0; i < 30; i++) smallTimes.push((await time(() => renderMesh(small)))[0]);
  emit("ipc.box.eval_binary_ms", stats(smallTimes));

  for (const n of sizes) {
    const runs = n > 200_000 ? 5 : 10;
    for (let i = 0; i < 2; i++) await benchMesh(n);
    const total: number[] = [];
    const decode: number[] = [];
    const backend: number[] = [];
    let bytes = 0;
    let tris = 0;
    for (let i = 0; i < runs; i++) {
      const t0 = performance.now();
      const buf = await invoke<ArrayBuffer>("bench_mesh", { triangles: n });
      const t1 = performance.now();
      const m = decodeMesh(buf);
      const t2 = performance.now();
      total.push(t2 - t0);
      decode.push(t2 - t1);
      backend.push(m.meta.render_us / 1000);
      bytes = buf.byteLength;
      tris = m.indices.length / 3;
    }
    emit(`ipc.dense${n}.binary`, { tris, bytes, total_ms: stats(total), decode_ms: stats(decode), rust_render_ms: stats(backend) });

    const jsonRuns = n > 200_000 ? 2 : 5;
    const jt: number[] = [];
    for (let i = 0; i < jsonRuns; i++) jt.push((await time(() => benchMeshJson(n)))[0]);
    emit(`ipc.dense${n}.json`, { tris, total_ms: stats(jt) });
  }

  // --- Viewport: upload, pick, orbit ---------------------------------------
  for (const n of sizes) {
    const m = await benchMesh(n);
    const [setMs] = await time(async () => vp.setMesh(m, { fit: true }));
    // first frame with the new geometry (includes GPU upload)
    const [firstFrameMs] = await time(() => vp.runContinuous(0, () => {}));

    const rect = vp.renderer.domElement.getBoundingClientRect();
    const pickTimes: number[] = [];
    let hits = 0;
    for (let i = 0; i < 40; i++) {
      const x = rect.left + rect.width * (0.3 + 0.4 * Math.random());
      const y = rect.top + rect.height * (0.3 + 0.4 * Math.random());
      const t0 = performance.now();
      if (vp.pick(x, y)) hits++;
      pickTimes.push(performance.now() - t0);
    }

    const intervals = await vp.runContinuous(5000, () => {
      vp.rig.azimuth += 0.01;
      vp.rig.update();
    });
    const fps = intervals.length / (intervals.reduce((a, b) => a + b, 0) / 1000);
    emit(`viewport.dense${n}`, {
      tris: m.indices.length / 3,
      backend: vp.backendName(),
      setMesh_ms: +setMs.toFixed(1),
      firstFrame_ms: +firstFrameMs.toFixed(1),
      pick_ms: stats(pickTimes),
      pickHits: hits,
      orbit_fps: +fps.toFixed(1),
      frame_interval_ms: stats(intervals),
      at: Date.now(),
    });
  }
  emit("done", { at: Date.now() });
}
