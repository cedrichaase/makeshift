// Frontend side of the Tauri IPC bridge.

import { Channel, invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { decodeMesh, encodeMesh, type MeshData } from "./mesh";

export const inTauri = isTauri();

/**
 * `render(source)` → decoded mesh: the source evaluated by makeshift-eval on
 * the OCCT kernel. Binary payload (see `src-tauri/src/mesh.rs`). Check
 * `meta.stale` (superseded, drop it) and `meta.ok` (evaluation failed).
 *
 * `session`: this is a render of the document itself, not a drag candidate,
 * so the backend compares it with the previous one and warns about
 * references whose face or edge count changed (spec §8.1). `reset`: another
 * document was loaded, so start that comparison afresh. `onProgress`: how
 * far the render has got (0–1), while it runs.
 */
export async function renderMesh(
  source: string,
  opts: { session?: boolean; reset?: boolean; onProgress?: (fraction: number) => void } = {},
): Promise<MeshData> {
  if (!inTauri) return decodeMesh(browserFallback());
  const onProgress = new Channel<number>();
  if (opts.onProgress) onProgress.onmessage = opts.onProgress;
  const buf = await invoke<ArrayBuffer>("render", {
    source,
    session: opts.session ?? false,
    reset: opts.reset ?? false,
    onProgress,
  });
  return decodeMesh(buf);
}

/**
 * Cancel the render that is running, if any: the source changed, so its
 * result would be stale (it comes back with `meta.stale`). Fire and forget.
 */
export function cancelRender(): void {
  if (inTauri) void invoke("cancel_render");
}

/** A synthetic torus of about `triangles` triangles (IPC / viewport benchmark). */
export async function benchMesh(triangles: number): Promise<MeshData> {
  return decodeMesh(await invoke<ArrayBuffer>("bench_mesh", { triangles }));
}

/** The JSON variant of `benchMesh`, only for the IPC benchmark. */
export async function benchMeshJson(triangles: number): Promise<MeshData> {
  const r = await invoke<{
    positions: number[];
    normals: number[];
    indices: number[];
    face_ids: number[];
    meta: MeshData["meta"];
  }>("bench_mesh_json", { triangles });
  return {
    positions: new Float32Array(r.positions),
    normals: new Float32Array(r.normals),
    indices: new Uint32Array(r.indices),
    faceIds: new Uint32Array(r.face_ids),
    edgePoints: new Float32Array(),
    edgeIds: new Uint32Array(),
    meta: r.meta,
    byteLength: 0,
  };
}

/** Text to insert so a reference can name an unbound feature (spec §13 lazy naming). */
export interface BindingInsert {
  /** UTF-16 offset in the source the reference was computed for. */
  at: number;
  /** e.g. `cut1 = ` */
  text: string;
}

export interface RefResult {
  ok: boolean;
  /** The reference to write, e.g. `b.edges.parallel(z)` (spec §8). */
  reference: string;
  /** Global edge ids the reference resolves to (the selection after an expansion). */
  edges: number[];
  /** Global face ids, for a face expansion (Whole feature). Absent from older backends. */
  faces?: number[];
  stability: "generator" | "selector" | "pick";
  /** Lazy bindings to insert first, in source order (spec §13). */
  bindings: BindingInsert[];
  message: string | null;
}

/** How to widen an edge selection (design doc §3.3). */
export type Expansion = "loop" | "parallel" | "feature";

/**
 * The most stable reference for a set of edges of one body, or for the set an
 * expansion of one edge gives (spec §8, design doc §3.4). Ids are those of a
 * render of exactly `source`. The Rust side re-evaluates and verifies.
 */
export async function selectReference(
  source: string,
  body: string,
  edges: number[],
  expand: Expansion | null = null,
  face: number | null = null,
): Promise<RefResult> {
  if (!inTauri) return { ok: false, reference: "", edges, stability: "pick", bindings: [], message: "not running inside Tauri" };
  return invoke<RefResult>("select_reference", { source, body, edges, expand, face });
}

/** How to widen a face selection (design doc §3.3); `"exact"` names just the selected faces. */
export type FaceExpansion = "exact" | "feature" | "shared" | "edges";

/**
 * Widen selected faces of one body (design doc §3.3): `"feature"` (Same
 * feature: one face → the faces of its feature, `boss.sides`), `"shared"`
 * (two faces, or the faces of two features → the edges between them,
 * `edge(a, b)`) or `"edges"` (any faces → every edge around them,
 * `b.top.edges`), or name exactly them (`"exact"`, for ⌘C). Verified by
 * re-evaluation on the Rust side.
 */
export async function selectFaces(source: string, body: string, faces: number[], expand: FaceExpansion): Promise<RefResult> {
  if (!inTauri) return { ok: false, reference: "", edges: [], stability: "pick", bindings: [], message: "not running inside Tauri" };
  return invoke<RefResult>("select_faces", { source, body, faces, expand });
}

export interface OpenedFile {
  path: string;
  name: string;
  text: string;
}

/**
 * File → New: the text of a new document, only the version header (the
 * Rust side takes the version from the parser). It is not a file yet, so
 * Save asks where.
 */
export async function newFile(): Promise<string> {
  if (!inTauri) return "makeshift 0.1\n"; // browser fallback
  return invoke<string>("new_file");
}

/** File → Open…: native picker for `.shift` files. Null if cancelled. Throws a message on failure. */
export async function openFile(): Promise<OpenedFile | null> {
  if (!inTauri) return null;
  return invoke<OpenedFile | null>("open_file");
}

export interface PickedSvg {
  /** The file name as a string literal for `svg` (relative to the document when it is beside it). */
  literal: string;
  name: string;
  /** Width and height (mm) of its filled shapes at the file's own size. */
  size: [number, number];
}

/** File → Import SVG…: native picker for `.svg` files. Null if cancelled. Throws a message when the file can't be imported. */
export async function pickSvg(): Promise<PickedSvg | null> {
  if (!inTauri) throw new Error("not running inside Tauri: cannot import files");
  return invoke<PickedSvg | null>("pick_svg");
}

export interface SavedFile {
  path: string;
  name: string;
}

/**
 * File → Save (`saveAs` false) or Save As… (true). Save writes to the file
 * last opened or saved (the Rust side keeps that path); with none yet, or
 * for Save As, a native dialog asks, suggesting `suggestedName`. Null if
 * cancelled. Throws a message on failure.
 */
export async function saveFile(text: string, saveAs: boolean, suggestedName: string): Promise<SavedFile | null> {
  if (!inTauri) throw new Error("not running inside Tauri: cannot save");
  return invoke<SavedFile | null>("save_file", { text, saveAs, suggestedName });
}

/** The editor now holds text that is not a file (an example): Save must ask where. */
export async function forgetFile(): Promise<void> {
  if (inTauri) await invoke("forget_file");
}

/** List the examples under File → Open Example (desktop; a no-op on iPadOS). */
export async function setExamples(names: string[]): Promise<void> {
  if (inTauri) await invoke("set_examples", { names });
}

export interface ExportedFile {
  path: string;
  name: string;
  bodies: string[];
  /** Null for STEP, which is written from the B-rep. */
  triangles: number | null;
  watertight: boolean;
}

/**
 * File → Export…: a native dialog picks a `.3mf`, `.stl` or `.step` path (suggesting
 * `suggestedName`, without extension), then the Rust side evaluates `source`
 * and writes every exported body there, like `makeshift render -o`. Null if
 * cancelled. Throws a message on failure.
 */
export async function exportFile(source: string, suggestedName: string): Promise<ExportedFile | null> {
  if (!inTauri) throw new Error("not running inside Tauri: cannot export");
  return invoke<ExportedFile | null>("export_file", { source, suggestedName });
}

/** Calls `f` with `new`, `open`, `save`, `save-as` or `export` when that File menu item is chosen. */
export async function onMenuFile(f: (id: string) => void): Promise<void> {
  if (inTauri) await listen<string>("menu-file", (e) => f(e.payload));
}

export function log(msg: string): void {
  console.log(msg);
  if (inTauri) void invoke("log", { msg });
}

export async function benchConfig(): Promise<string | null> {
  if (inTauri) return invoke<string | null>("bench_config");
  return new URLSearchParams(location.search).get("bench");
}

/** Easter eggs switched on in `makeshift.ini` (`easter_eggs.rs`); in a browser, by `?clippy`. */
/** One way to write a freehand stroke (`makeshift-freehand`, ADR 0005). */
export interface FreehandRow {
  kind: string;
  title: string;
  score: number;
  /** One statement per line, line names fresh in the source. */
  statements: string[];
  /** The shape to preview, in sketch coordinates. */
  outline: [number, number][];
  closed: boolean;
}

/** What a stroke (sketch coordinates, mm) could be written as, best first; nothing outside Tauri. */
export async function recognizeStroke(points: [number, number][], grid: number, source: string): Promise<FreehandRow[]> {
  if (!inTauri) return [];
  return invoke<FreehandRow[]>("freehand", { points, grid, source });
}

/** The bundled fonts a `text` can use (spec §6.3), in the evaluator's order; just Inter outside Tauri. */
export async function bundledFonts(): Promise<string[]> {
  if (!inTauri) return ["Inter", "Inter Bold"];
  return invoke<string[]>("fonts");
}

/** A bundled font's file, to show its name in its own face; null if there is none. */
export async function fontFile(name: string): Promise<ArrayBuffer | null> {
  if (!inTauri) return null;
  const buf = await invoke<ArrayBuffer>("font_file", { name });
  return buf.byteLength ? buf : null;
}

export async function easterEggs(): Promise<{ clippy: boolean }> {
  if (inTauri) return invoke<{ clippy: boolean }>("easter_eggs");
  return { clippy: new URLSearchParams(location.search).has("clippy") };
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
      ok: true,
      stale: false,
      faces: quads.map(([n], id) => ({
        id,
        normal: n as [number, number, number],
        name: `cube.face${id}`,
        body: "cube",
        feature: null,
        edit: null,
        note: "not running inside Tauri: no evaluator",
      })),
      diagnostics: [],
      eval_us: 0,
      render_us: 0,
    },
  });
}
