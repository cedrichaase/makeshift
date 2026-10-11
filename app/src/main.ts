import "./style.css";
import {
  appReady,
  benchConfig,
  benchMesh,
  exportFile,
  forgetFile,
  inTauri,
  log,
  onMenuFile,
  openFile,
  quit,
  renderMesh,
  saveFile,
} from "./bridge";
import { gpuInfo, runBench } from "./bench";
import { createEditor, type ChangeTracker } from "./editor";
import { attachPointerLog } from "./pointer-log";
import { DEFAULT_EXAMPLE, EXAMPLES, EXTRUDE_DEMO } from "./examples";
import type { MeshData } from "./mesh";
import { Viewport } from "./viewport";
import { Vector3 } from "three/webgpu";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

const DEBOUNCE_MS = 150;

async function main(): Promise<void> {
  const tMain = performance.now(); // ms since navigation start
  const bench = await benchConfig();
  const forceWebGL = new URLSearchParams(location.search).has("webgl") || bench === "webgl";

  const statusRender = $("status-render");
  const setStatus = (text: string, error = false) => {
    statusRender.textContent = text;
    statusRender.classList.toggle("error", error);
  };

  // --- viewport ------------------------------------------------------------
  const viewport = await Viewport.create($("viewport"), $("hud"), {
    commitFaceEdit(face, valueMm) {
      if (!current || !face.edit) return false;
      const err = editor.applyFaceEdit(face.edit, valueMm, current.tracker);
      if (err) setStatus(err, true);
      return err === null;
    },
    hoverChanged(face) {
      $("status-face").textContent = face
        ? `${face.name}${face.edit ? " · drag to edit" : face.note ? ` · ${face.note}` : ""}`
        : "";
    },
    selectionChanged(face) {
      // Clicking a face shows the feature that made it (spec §13).
      editor.highlightFeature(face?.feature ?? null, current?.tracker ?? null);
    },
    pointerInfo(text) {
      $("status-pointer").textContent = text;
    },
  }, { forceWebGL });
  const tViewport = performance.now();
  viewport.onFps = (fps) => ($("status-fps").textContent = `${fps.toFixed(0)} fps`);
  attachPointerLog(viewport.renderer.domElement, log);
  $("status-renderer").textContent = `three.js ${viewport.backendName()}${forceWebGL ? " (forced)" : ""}`;

  // --- render pipeline: edit → debounce → render → viewport ----------------
  // `current` is the mesh on screen plus the change tracker that maps its
  // source spans onto the live document.
  // (cast so TS does not narrow it to `null`: it is assigned in callbacks)
  let current = null as { data: MeshData; tracker: ChangeTracker } | null;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let seq = 0;
  let applied = 0;
  let firstMesh = true;
  // Frame the next good mesh (a new example was picked).
  let exampleSwitched = false;

  const doRender = async () => {
    const mine = ++seq;
    const source = editor.view.state.doc.toString();
    const tracker = editor.track();
    const t0 = performance.now();
    try {
      const data = await renderMesh(source);
      const ms = performance.now() - t0;
      if (mine < applied || data.meta.stale) {
        // A newer render already landed, or the backend skipped this one
        // because a newer request was queued behind it.
        editor.untrack(tracker);
        return;
      }
      applied = mine;
      const meta = data.meta;
      // Diagnostics refer to the source as rendered; map them onto the live text.
      editor.setDiagnostics(meta.diagnostics, tracker);
      const errors = meta.diagnostics.filter((d) => d.severity === "error");
      if (!meta.ok) {
        // Errors do not blank the viewport (spec §13): keep the last good
        // mesh, dimmed. Its spans stay mapped through its own tracker.
        editor.untrack(tracker);
        viewport.setDimmed(true);
        const first = errors[0];
        const line = first ? editor.view.state.doc.lineAt(Math.min(first.from, editor.view.state.doc.length)).number : 0;
        setStatus(first ? `line ${line}: ${first.message}` : "evaluation failed", true);
        return;
      }
      const fit = firstMesh || exampleSwitched;
      exampleSwitched = false;
      if (current) editor.untrack(current.tracker);
      current = { data, tracker };
      viewport.setMesh(data, { fit });
      viewport.setDimmed(false);
      const tris = data.indices.length / 3;
      const warnings = meta.diagnostics.length;
      setStatus(
        `${tris.toLocaleString()} tris · eval ${(meta.eval_us / 1000).toFixed(0)} ms · ` +
          `total ${ms.toFixed(0)} ms` +
          (warnings ? ` · ${warnings} warning${warnings > 1 ? "s" : ""}: ${meta.diagnostics[0].message}` : ""),
        false,
      );
      $("status-mesh").textContent = `${meta.faces.length} faces`;
      if (firstMesh) {
        firstMesh = false;
        // two frames: the one that draws the mesh, then measure
        requestAnimationFrame(() => requestAnimationFrame(async () => {
          const ms = await appReady();
          log(
            `startup: first frame with mesh after ${ms.toFixed(0)} ms since process start; ` +
              `webview timeline: main() at ${tMain.toFixed(0)} ms, renderer.init done at ${tViewport.toFixed(0)} ms, ` +
              `now ${performance.now().toFixed(0)} ms (backend ${viewport.backendName()})`,
          );
        }));
      }
    } catch (e) {
      editor.untrack(tracker);
      // Errors do not blank the viewport (spec §13): keep the last good mesh, dimmed.
      viewport.setDimmed(true);
      setStatus(`render failed: ${String(e)}`, true);
    }
  };

  const schedule = (immediate: boolean) => {
    clearTimeout(timer);
    timer = setTimeout(doRender, immediate ? 0 : DEBOUNCE_MS);
  };

  // --- editor ----------------------------------------------------------------
  const editor = createEditor($("editor"), EXAMPLES[DEFAULT_EXAMPLE], (text, fromViewport) => {
    // Typing is debounced; a viewport gesture already finished, so render now.
    schedule(fromViewport);
    updateTitle(text);
  });

  // --- document: which file the text belongs to, and unsaved changes ------
  const fileName = $("file-name");
  // `savedText`: the text as last opened or saved; any other text is unsaved
  // (so undoing back to it clears the mark).
  const docState = { name: DEFAULT_EXAMPLE, path: "", savedText: EXAMPLES[DEFAULT_EXAMPLE] };
  const updateTitle = (text = editor.view.state.doc.toString()) => {
    const dirty = text !== docState.savedText;
    fileName.textContent = `${docState.name}${dirty ? " •" : ""}`;
    fileName.title = docState.path || "not saved to a file";
    document.title = `${dirty ? "• " : ""}${docState.name} — makeshift`;
  };
  const loadDocument = (name: string, path: string, text: string) => {
    Object.assign(docState, { name, path, savedText: text });
    exampleSwitched = true;
    editor.setText(text);
    updateTitle(text);
  };

  // --- toolbar -----------------------------------------------------------
  const select = $<HTMLSelectElement>("example");
  for (const name of Object.keys(EXAMPLES)) select.add(new Option(name, name));
  select.value = DEFAULT_EXAMPLE;
  updateTitle();
  select.addEventListener("change", () => {
    void forgetFile();
    loadDocument(select.value, "", EXAMPLES[select.value]);
  });
  // File → Open… / Save / Save As… / Export… (toolbar or the native File menu).
  // Loading a file replaces the text like picking an example: one undoable edit.
  let busy = false;
  const fileAction = async (what: string) => {
    if (busy) return;
    busy = true;
    try {
      const suggested = docState.name.replace(/\.shift$/, "").replace(/[^\w.-]+/g, "_");
      if (what === "open") {
        const f = await openFile();
        if (!f) return;
        select.selectedIndex = -1;
        loadDocument(f.name, f.path, f.text);
        setStatus(`opened ${f.path}`);
      } else if (what === "save" || what === "save-as") {
        const text = editor.view.state.doc.toString();
        const f = await saveFile(text, what === "save-as", suggested);
        if (!f) return;
        Object.assign(docState, { name: f.name, path: f.path, savedText: text });
        select.selectedIndex = -1;
        updateTitle();
        setStatus(`saved ${f.path}`);
      } else if (what === "export") {
        setStatus("exporting…");
        const f = await exportFile(editor.view.state.doc.toString(), suggested);
        if (!f) {
          setStatus("export cancelled");
          return;
        }
        setStatus(
          `exported ${f.path} (${f.bodies.join(", ")}; ${f.triangles.toLocaleString()} tris` +
            `${f.watertight ? "" : ", NOT watertight"})`,
          !f.watertight,
        );
      }
    } catch (e) {
      setStatus(`${what} failed: ${String(e)}`, true);
    } finally {
      busy = false;
    }
  };
  $("open").addEventListener("click", () => fileAction("open"));
  $("save").addEventListener("click", (e) => fileAction(e.shiftKey ? "save-as" : "save"));
  $("export").addEventListener("click", () => fileAction("export"));
  await onMenuFile(fileAction);
  $("fit").addEventListener("click", () => viewport.fit());
  $("bench").addEventListener("click", async () => {
    setStatus("benchmark running… (see console / terminal)");
    await runBench(viewport);
    setStatus("benchmark done (see console / terminal)");
    schedule(true);
  });
  attachDivider($("divider"), $("editor"));
  lockPageGestures();

  log(`webview: ${navigator.userAgent}`);
  log(`renderer: three.js WebGPURenderer, backend ${viewport.backendName()}; gpu ${JSON.stringify(await gpuInfo())}`);
  if (!inTauri) log("not inside Tauri: using the browser fallback mesh");

  await doRender();

  if (bench === "layout") {
    // Headless checks of the touch/scroll setup and input capabilities, then
    // focus the editor to see whether a soft keyboard shrinks the viewport.
    const canvas = viewport.renderer.domElement;
    const vv = () =>
      window.visualViewport
        ? { w: visualViewport!.width, h: visualViewport!.height, scale: visualViewport!.scale, top: visualViewport!.offsetTop }
        : null;
    const bodyCss = getComputedStyle(document.body);
    const proto = PointerEvent.prototype as unknown as Record<string, unknown>;
    log(
      "LAYOUT " +
        JSON.stringify({
          inner: [innerWidth, innerHeight],
          visualViewport: vv(),
          docScroll: [document.documentElement.scrollWidth, document.documentElement.scrollHeight],
          bodyPosition: bodyCss.position,
          safeArea: bodyCss.padding,
          canvasTouchAction: getComputedStyle(canvas).touchAction,
          bodyTouchAction: getComputedStyle(document.body).touchAction,
          maxTouchPoints: navigator.maxTouchPoints,
          pointerCoarse: matchMedia("(pointer: coarse)").matches,
          anyPointerFine: matchMedia("(any-pointer: fine)").matches,
          hover: matchMedia("(hover: hover)").matches,
          anyHover: matchMedia("(any-hover: hover)").matches,
          getCoalescedEvents: "getCoalescedEvents" in proto,
          getPredictedEvents: "getPredictedEvents" in proto,
          altitudeAngle: "altitudeAngle" in proto,
          azimuthAngle: "azimuthAngle" in proto,
          gestureEvent: "GestureEvent" in window,
          touchEvent: "TouchEvent" in window,
        }),
    );
    editor.view.focus();
    editor.view.dispatch({ selection: { anchor: editor.view.state.doc.line(12).to } });
    await new Promise((r) => setTimeout(r, 2500));
    log(`LAYOUT after editor.focus(): hasFocus=${editor.view.hasFocus} visualViewport=${JSON.stringify(vv())}`);
    await new Promise((r) => setTimeout(r, 4000));
    await quit();
  } else if (bench === "selftest") {
    // End-to-end check of the bidirectional plumbing without a human:
    // synthetic pointer drag on the extrude cap -> `by:` rewritten ->
    // re-evaluated; then Cmd+Z restores the text and the geometry.
    const settle = async (pred: () => boolean) => {
      for (let i = 0; i < 100 && !pred(); i++) await new Promise((r) => setTimeout(r, 50));
    };
    const zmax = (m: MeshData) => m.positions.reduce((a, v, i) => (i % 3 === 2 ? Math.max(a, v) : a), -Infinity);
    exampleSwitched = true;
    editor.setText(EXAMPLES[EXTRUDE_DEMO]);
    await settle(() => !!current?.data.meta.faces.some((f) => f.name === "l.end"));
    const before = editor.view.state.doc.toString();
    const top = current?.data.meta.faces.find((f) => f.name === "l.end");
    const height = current ? zmax(current.data) : NaN;
    const start = viewport.toClient(new Vector3(0, 0, height));
    const end = viewport.toClient(new Vector3(0, 0, height + 7));
    const canvas = viewport.renderer.domElement;
    const ev = (type: string, x: number, y: number) =>
      canvas.dispatchEvent(
        new PointerEvent(type, {
          pointerId: 7,
          pointerType: "mouse",
          button: 0,
          buttons: type === "pointerup" ? 0 : 1,
          clientX: x,
          clientY: y,
          bubbles: true,
        }),
      );
    ev("pointerdown", start.x, start.y);
    for (let i = 1; i <= 10; i++) ev("pointermove", start.x + ((end.x - start.x) * i) / 10, start.y + ((end.y - start.y) * i) / 10);
    ev("pointerup", end.x, end.y);
    await settle(() => !!current && zmax(current.data) !== height);
    const after = editor.view.state.doc.toString();
    const bl = before.split("\n");
    const changed = after.split("\n").find((l, i) => l !== bl[i]) ?? "(no change)";
    const heightAfter = current ? zmax(current.data) : NaN;
    // Cmd+Z (Ctrl+Z elsewhere) through CodeMirror's own keymap.
    const mac = /Mac|iPhone|iPad/.test(navigator.platform);
    editor.view.focus();
    editor.view.contentDOM.dispatchEvent(
      new KeyboardEvent("keydown", { key: "z", code: "KeyZ", keyCode: 90, metaKey: mac, ctrlKey: !mac, bubbles: true, cancelable: true }),
    );
    await settle(() => !!current && zmax(current.data) === height);
    const undone = editor.view.state.doc.toString() === before;
    log(
      `SELFTEST face=${top?.name} draggable=${!!top?.edit} height_before=${height} edited_line="${changed.trim()}" ` +
        `height_after=${heightAfter} undo_restored_text=${undone} height_after_undo=${current ? zmax(current.data) : NaN}`,
    );
    await quit();
  } else if (bench === "idle" || bench === "100k") {
    // Memory sampling modes (sampled from outside with ps): sit idle with the
    // default example, or keep orbiting a 100k-triangle mesh.
    if (bench === "100k") {
      viewport.setMesh(await benchMesh(100_000), { fit: true });
      await new Promise((r) => setTimeout(r, 500));
      const iv = await viewport.runContinuous(8000, () => {
        viewport.rig.azimuth += 0.01;
        viewport.rig.update();
      });
      log(`BENCH orbit100k_fps ${(iv.length / (iv.reduce((a, b) => a + b, 0) / 1000)).toFixed(1)}`);
    } else {
      await new Promise((r) => setTimeout(r, 8000));
    }
    await quit();
  } else if (bench) {
    await runBench(viewport, bench === "lite" ? [100_000] : undefined);
    await quit();
  }
}

/**
 * WKWebView (iPadOS) still pinch-zooms and rubber-bands the page despite the
 * viewport meta tag. Swallow page-level gestures everywhere except the
 * editor's own scroller, which needs native touch scrolling.
 */
function lockPageGestures(): void {
  for (const t of ["gesturestart", "gesturechange", "gestureend"]) {
    document.addEventListener(t, (e) => e.preventDefault(), { passive: false });
  }
  document.addEventListener(
    "touchmove",
    (e) => {
      const target = e.target as Element | null;
      if (!target?.closest(".cm-scroller")) e.preventDefault();
    },
    { passive: false },
  );
}

function attachDivider(divider: HTMLElement, left: HTMLElement): void {
  divider.addEventListener("pointerdown", (e) => {
    divider.setPointerCapture(e.pointerId);
    const startX = e.clientX;
    const startW = left.getBoundingClientRect().width;
    const move = (ev: PointerEvent) => (left.style.width = `${Math.max(200, startW + ev.clientX - startX)}px`);
    const up = () => {
      divider.removeEventListener("pointermove", move);
      divider.removeEventListener("pointerup", up);
    };
    divider.addEventListener("pointermove", move);
    divider.addEventListener("pointerup", up);
  });
}

main().catch((e) => {
  log(`fatal: ${String(e)}`);
  document.body.textContent = `makeshift failed to start: ${String(e)}`;
});
