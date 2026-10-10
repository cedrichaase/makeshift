// Frontend side of the Tauri IPC bridge.

import { invoke, isTauri } from "@tauri-apps/api/core";
import { decodeMesh, encodeMesh, type MeshData } from "./mesh";

export const inTauri = isTauri();

/** `render(source)` → decoded mesh. Binary payload (see `src-tauri/src/mesh.rs`). */
export async function renderMesh(source: string): Promise<MeshData> {
  if (!inTauri) return decodeMesh(browserFallback());
  const buf = await invoke<ArrayBuffer>("render", { source });
  return decodeMesh(buf);
}

/** The JSON variant, only for the IPC benchmark. */
export async function renderMeshJson(source: string): Promise<MeshData> {
  const r = await invoke<{
    positions: number[];
    normals: number[];
    indices: number[];
    face_ids: number[];
    meta: MeshData["meta"];
  }>("render_json", { source });
  return {
    positions: new Float32Array(r.positions),
    normals: new Float32Array(r.normals),
    indices: new Uint32Array(r.indices),
    faceIds: new Uint32Array(r.face_ids),
    meta: r.meta,
    byteLength: 0,
  };
}

export function log(msg: string): void {
  console.log(msg);
  if (inTauri) void invoke("log", { msg });
}

export async function benchConfig(): Promise<string | null> {
  if (inTauri) return invoke<string | null>("bench_config");
  return new URLSearchParams(location.search).get("bench");
}

export async function appReady(): Promise<number> {
  return inTauri ? invoke<number>("app_ready") : performance.now();
}

export async function quit(): Promise<void> {
  if (inTauri) await invoke("quit");
}

/** Plain-browser `npm run dev`: a 20 mm cube so the UI still works without Tauri. */
function browserFallback(): ArrayBuffer {
  const s = 20;
  const h = s / 2;
  const quads: [number[], number[][]][] = [
    [[0, 0, 1], [[-h, -h, s], [h, -h, s], [h, h, s], [-h, h, s]]],
    [[0, 0, -1], [[-h, -h, 0], [-h, h, 0], [h, h, 0], [h, -h, 0]]],
    [[1, 0, 0], [[h, -h, 0], [h, h, 0], [h, h, s], [h, -h, s]]],
    [[-1, 0, 0], [[-h, -h, 0], [-h, -h, s], [-h, h, s], [-h, h, 0]]],
    [[0, 1, 0], [[-h, h, 0], [-h, h, s], [h, h, s], [h, h, 0]]],
    [[0, -1, 0], [[-h, -h, 0], [h, -h, 0], [h, -h, s], [-h, -h, s]]],
  ];
  const pos: number[] = [];
  const nor: number[] = [];
  const idx: number[] = [];
  const fid: number[] = [];
  quads.forEach(([n, c], f) => {
    const b = pos.length / 3;
    for (const p of c) pos.push(...p), nor.push(...n);
    idx.push(b, b + 1, b + 2, b, b + 2, b + 3);
    fid.push(f, f);
  });
  return encodeMesh({
    positions: new Float32Array(pos),
    normals: new Float32Array(nor),
    indices: new Uint32Array(idx),
    faceIds: new Uint32Array(fid),
    meta: {
      source_kind: "browser-fallback",
      faces: quads.map(([n], id) => ({ id, normal: n as [number, number, number], name: `cube.face${id}`, edit: null })),
      diagnostics: ["not running inside Tauri: showing a fixed cube"],
      render_us: 0,
    },
  });
}
