import "./style.css";
import {
  appReady,
  benchConfig,
  benchMesh,
  cancelRender,
  easterEggs,
  exportFile,
  forgetFile,
  inTauri,
  log,
  newFile,
  onMenuFile,
  openFile,
  pickSvg,
  quit,
  renderMesh,
  saveFile,
  selectFaces,
  selectReference,
  setExamples,
} from "./bridge";
import { gpuInfo, runBench } from "./bench";
import { undo } from "@codemirror/commands";
import { createEditor, installGlobalHistoryKeys, isTextInput, mapSpan, quickFixFor, type EditorDiag, type TextChange } from "./editor";
import { boundNames, copyKey, copyReference, type CopyRef } from "./copy-ref";
import {
  deleteDependants,
  deleteStatement,
  formatTouched,
  paramList,
  renameSymbol,
  renameTarget,
  unresolvedUses,
} from "./edit-services";
import { startRename } from "./rename";
import { svgStatement } from "./sketch-text";
import { DeleteFlow } from "./delete-feature";
import { Customizer } from "./customizer";
import { IntentsPanel, fetchIntents } from "./intents";
import { RemediesPanel, fetchRemedies } from "./remedies";
import { locateDiagnostic, mergeLocated, type Located } from "./error-locate";
import { EdgeTool, type Rendered } from "./edge-tool";
import { FaceDims } from "./face-dims";
import { BodyGizmo } from "./body-gizmo";
import { FeatureMove } from "./feature-move";
import { planFaceDrag, planGroupDrag } from "./face-push";
import { applyChanges as applyTextChanges } from "./edge-ops";
import { SketchTool } from "./sketch-tool";
import { selftestLines } from "./selftest-lines";
import { selftestText } from "./selftest-text";
import type { PreviewResult } from "./preview-loop";
import { attachPointerLog } from "./pointer-log";
import { DEFAULT_EXAMPLE, EXAMPLES, EXTRUDE_DEMO, FILLET_DEMO } from "./examples";
import type { MeshData } from "./mesh";
import { Viewport } from "./viewport";
import { BodiesMenu } from "./bodies-menu";
import { ReferenceLayer } from "./reference-layer";
import { ReferenceState } from "./reference-state";
import { BodyVisibility } from "./visibility";
import { RenderProgress, barView } from "./render-progress";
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
  // the thin bar along the bottom of the window while a render runs
  const renderProgress = new RenderProgress(barView($("render-progress")));

  // A candidate render while dragging (design doc principle 6): its mesh if it evaluates.
  const renderCandidate = async (source: string): Promise<PreviewResult & { data?: MeshData }> => {
    try {
      const data = await renderProgress.track((onProgress) => renderMesh(source, { onProgress }));
      if (data.meta.stale) return { ok: false, stale: true };
      if (!data.meta.ok) {
        const err = data.meta.diagnostics.find((d) => d.severity === "error");
        return { ok: false, message: err?.message ?? "evaluation failed" };
      }
      return { ok: true, data };
    } catch (e) {
      return { ok: false, message: String(e) };
    }
  };

  // --- viewport ------------------------------------------------------------
  const viewport = await Viewport.create($("viewport"), $("hud"), {
    // Push/pull: the face's literal, or a `push` appended to its body (spec §13).
    commitFaceEdit(face, valueMm) {
      if (!current) return false;
      const body = current.data.meta.bodies?.find((b) => b.name === face.body);
      const plan = planFaceDrag(editor.view.state, face, valueMm, current.tracker.changes, body);
      if (typeof plan === "string") setStatus(plan, true);
      if (!Array.isArray(plan)) return false;
      editor.applyChanges(plan);
      return true;
    },
    // Push/pull preview: render the candidate text without touching the editor.
    faceEditSource(face, valueMm) {
      if (!inTauri || !current) return null;
      const body = current.data.meta.bodies?.find((b) => b.name === face.body);
      const plan = planFaceDrag(editor.view.state, face, valueMm, current.tracker.changes, body);
      if (typeof plan === "string") return null;
      return applyTextChanges(editor.view.state.doc.toString(), plan ?? []);
    },
    // Several selected faces dragged together (design doc §4.1): one edit, one undo step.
    commitFaceGroup(members) {
      if (!current) return false;
      const bodies = current.data.meta.bodies;
      const plan = planGroupDrag(editor.view.state, members, current.tracker.changes, (name) => bodies?.find((b) => b.name === name));
      if (typeof plan === "string") setStatus(plan, true);
      if (!Array.isArray(plan)) return false;
      editor.applyChanges(plan);
      return true;
    },
    faceGroupSource(members) {
      if (!inTauri || !current) return null;
      const bodies = current.data.meta.bodies;
      const plan = planGroupDrag(editor.view.state, members, current.tracker.changes, (name) => bodies?.find((b) => b.name === name));
      if (typeof plan === "string") return null;
      return applyTextChanges(editor.view.state.doc.toString(), plan ?? []);
    },
    renderCandidate,
    hoverChanged(item) {
      const meta = current?.data.meta;
      let text = "";
      if (item?.kind === "face" && meta?.faces[item.id]) {
        const face = meta.faces[item.id];
        const drag = face.edit?.param
          ? ` · drag to edit param ${face.edit.param}`
          : face.edit?.remove
            ? " · drag to edit its push"
            : face.edit
              ? " · drag to edit"
              : face.push
                ? ` · drag to push ${face.push.reference}`
                : "";
        text = `${face.name}${drag || (face.note ? ` · ${face.note}` : "")}`;
      } else if (item?.kind === "edge" && meta?.edges?.[item.id]) {
        const e = meta.edges[item.id];
        text = e.reference ?? `edge between ${e.faces.map((f) => meta.faces[f]?.name).join(" and ")}`;
      }
      $("status-face").textContent = text;
    },
    selectionChanged(items, at) {
      // A selection shows the statement that made it (spec §13): a face's or
      // edge's feature, a body's block.
      const meta = current?.data.meta;
      const first = items[0];
      let span = null;
      if (meta && first?.kind === "face") span = meta.faces[first.id]?.feature ?? null;
      else if (meta && first?.kind === "edge") span = meta.faces[meta.edges?.[first.id]?.faces[0] ?? -1]?.feature ?? null;
      else if (meta && first?.kind === "body") span = meta.bodies?.find((b) => b.name === first.name)?.span ?? null;
      editor.highlightFeature(span, current?.tracker ?? null);
      $("status-selection").textContent = items.length > 1 ? `${items.length} selected` : "";
      edgeTool.onSelection(items, at);
      faceDims.onSelection(items, edgeTool.active);
      bodyGizmo.onSelection(items);
      featureMove.onSelection(items);
    },
    pointerInfo(text) {
      $("status-pointer").textContent = text;
    },
  }, { forceWebGL });
  const tViewport = performance.now();
  viewport.onFps = (fps) => ($("status-fps").textContent = `${fps.toFixed(0)} fps`);
  attachPointerLog(viewport.renderer.domElement, log);
  $("status-renderer").textContent = `three.js ${viewport.backendName()}${forceWebGL ? " (forced)" : ""}`;

  // --- reference layer (concept §3.13): ghost, heatmap, section, Alt-inspect; view state only
  const referenceState = new ReferenceState();
  const referenceLayer = new ReferenceLayer({
    viewport,
    container: $("viewport"),
    state: referenceState,
    status: (t, e) => setStatus(t, e),
  });

  // --- render pipeline: edit → debounce → render → viewport ----------------
  // `current` is the mesh on screen plus the change tracker that maps its
  // source spans onto the live document.
  // (cast so TS does not narrow it to `null`: it is assigned in callbacks)
  let current = null as Rendered | null;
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
      // The document's own render: part of the editing session (spec §8.1).
      const data = await renderProgress.track((onProgress) =>
        renderMesh(source, { session: true, reset: exampleSwitched, onProgress }),
      );
      const ms = performance.now() - t0;
      if (mine < applied || data.meta.stale) {
        // A newer render already landed, or the backend skipped this one
        // because a newer request was queued behind it.
        editor.untrack(tracker);
        return;
      }
      applied = mine;
      const meta = data.meta;
      // Diagnostics refer to the source as rendered; map them onto the live
      // text. An undefined name gets the "delete dependants" fix (spec §13),
      // unless the uses of a deleted name are already marked.
      const diags: EditorDiag[] = meta.diagnostics.flatMap((d) => {
        const fix = quickFixFor(d);
        if (fix && deleteFlow.marks(fix.name)) return [];
        return [fix ? { ...d, fix } : d];
      });
      editor.setDiagnostics(diags, tracker);
      const errors = meta.diagnostics.filter((d) => d.severity === "error");
      if (!meta.ok) {
        // Errors do not blank the viewport (spec §13): keep the last good
        // mesh, dimmed, with the error located in it. Its spans stay mapped
        // through its own tracker.
        liveErrors = errors.flatMap((d) => {
          const s = mapSpan(d, tracker.changes);
          return s ? [{ ...d, ...s }] : [];
        });
        editor.untrack(tracker);
        viewport.setDimmed(true);
        viewport.resetDragPreview();
        const located = showErrorsInModel();
        const first = errors[0];
        const line = first ? editor.view.state.doc.lineAt(Math.min(first.from, editor.view.state.doc.length)).number : 0;
        const where = located.faces.length + located.edges.length ? " (shown in red in the model)" : "";
        setStatus(first ? `line ${line}: ${first.message}${where}` : "evaluation failed", true);
        return;
      }
      liveErrors = [];
      const fit = firstMesh || exampleSwitched;
      exampleSwitched = false;
      if (current) editor.untrack(current.tracker);
      current = { data, tracker, source };
      // likely intents in what was drawn, at the lowest priority (ADR 0003)
      void intentsPanel.refresh(source);
      // fixes for the design-rule findings of its makes (spec §16.6), likewise
      void fixPanel.refresh(source);
      visibility.rendered(data.meta);
      viewport.setMesh(data, { fit, hidden: visibility.hidden(data.meta) });
      referenceLayer.update(source, data.meta);
      applyVisibility();
      edgeTool.afterRender(current);
      sketchTool.afterRender();
      bodyGizmo.afterRender();
      featureMove.afterRender();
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
      viewport.resetDragPreview();
      setStatus(`render failed: ${String(e)}`, true);
    }
  };

  // The source changed: stop the render of the old text now instead of when
  // the debounced one starts (a render can take seconds).
  const schedule = (immediate: boolean) => {
    cancelRender();
    clearTimeout(timer);
    timer = setTimeout(doRender, immediate ? 0 : DEBOUNCE_MS);
    // text-only services: the params drawer and uses of deleted names
    intentsPanel.invalidate();
    fixPanel.invalidate();
    clearTimeout(textTimer);
    textTimer = setTimeout(() => {
      void customizer.refresh();
      void deleteFlow.refresh();
    }, DEBOUNCE_MS);
  };
  let textTimer: ReturnType<typeof setTimeout> | undefined;

  // --- errors located in the model (spec §13) ---------------------------------
  // The errors of the newest render, in live-document offsets.
  let liveErrors: EditorDiag[] = [];
  /** Where an error is in the last good model (live offsets). */
  const locate = (d: { from: number; to: number }): Located => {
    if (!current) return { faces: [], edges: [], via: null };
    const t = current.tracker.changes;
    return locateDiagnostic(d, current.data.meta.refs ?? [], current.data.meta.faces, (s) => mapSpan(s, t));
  };
  const showErrorsInModel = (): Located => {
    const all = mergeLocated(liveErrors.map(locate));
    viewport.showError(all.faces, all.edges);
    return all;
  };
  /** Clicking a diagnostic: select it in the text and show only it in the model. */
  const focusDiagnostic = (d: EditorDiag) => {
    const len = editor.view.state.doc.length;
    const from = Math.min(d.from, len);
    editor.view.dispatch({
      selection: { anchor: from, head: Math.min(Math.max(d.to, from), len) },
      scrollIntoView: true,
    });
    editor.view.focus();
    const where = locate(d);
    viewport.showError(where.faces, where.edges);
    const line = editor.view.state.doc.lineAt(from).number;
    const shown =
      where.via === "reference"
        ? " · what it referred to is shown in red"
        : where.via === "feature"
          ? " · its feature is shown in red"
          : " · not in the last good model";
    setStatus(`line ${line}: ${d.message}${shown}`, d.severity === "error");
  };

  // --- editor ----------------------------------------------------------------
  const editor = createEditor(
    $("editor"),
    EXAMPLES[DEFAULT_EXAMPLE],
    (text, fromViewport) => {
      // Typing is debounced; a viewport gesture already finished, so render now.
      schedule(fromViewport);
      updateTitle(text);
    },
    (pos) => {
      // The caret in a hidden body shows it as a ghost (design doc §4.5).
      caretBody = null;
      if (pos !== null && current) {
        for (const b of current.data.meta.bodies ?? []) {
          const s = current.tracker.changes;
          if (pos >= s.mapPos(b.span.from, 1) && pos <= s.mapPos(b.span.to, -1)) caretBody = b.name;
        }
      }
      applyVisibility();
      // The caret on a reference shows what it resolves to (design doc §3.5):
      // the innermost reference span containing it.
      const refs = current?.data.meta.refs ?? [];
      let best: { faces: number[]; edges: number[]; len: number } | null = null;
      if (pos !== null && current) {
        for (const r of refs) {
          const from = current.tracker.changes.mapPos(r.from, 1);
          const to = current.tracker.changes.mapPos(r.to, -1);
          if (pos >= from && pos <= to && (!best || to - from < best.len)) best = { ...r, len: to - from };
        }
      }
      viewport.showReference(best?.faces ?? [], best?.edges ?? []);
      if (best) $("status-face").textContent = `reference: ${best.faces.length} face(s), ${best.edges.length} edge(s)`;
    },
    (name) => {
      if (!current) return;
      visibility.toggle(name, current.data.meta);
      applyVisibility();
    },
    {
      keys: [
        // Rename the symbol under the caret (spec §13).
        { key: "F2", run: () => (void rename(), true) },
        // Delete the statement at the caret (spec §13 "Delete a feature").
        { key: "Mod-Shift-Backspace", run: (v) => (void deleteFlow.deleteAt(v.state.selection.main.head), true) },
      ],
      formatTouched,
      onDiagnosticClick: (d) => focusDiagnostic(d),
      onFix: (f) => void deleteFlow.deleteDependants(f.name),
    },
  );

  // --- rename, delete a feature (spec §13) ------------------------------------
  const rename = () =>
    startRename({
      view: editor.view,
      target: renameTarget,
      rename: renameSymbol,
      apply: (changes) => editor.applyRaw(changes, "input.rename"),
      status: (t, e) => setStatus(t, e),
    });
  const deleteFlow = new DeleteFlow({
    doc: () => editor.view.state.doc.toString(),
    deleteStatement,
    deleteDependants,
    unresolvedUses,
    apply: (changes) => editor.applyRaw(changes, "delete.statement"),
    showUses: (diags) => editor.setNameDiagnostics(diags),
    status: (t, e) => setStatus(t, e),
  });
  // ⌘⌫ / Delete in the viewport: delete the selected sketch, the selected
  // face's feature, or the selected body (design doc §4.4). A sketch is the
  // latest pick (clicking it leaves the face selection alone), so it goes
  // first, in the capture phase, ahead of the fillet/chamfer bar's Delete.
  const installDeleteKeys = () => {
    window.addEventListener(
      "keydown",
      (e) => {
        if (e.defaultPrevented || document.activeElement !== document.body) return;
        if (e.key !== "Backspace" && e.key !== "Delete") return;
        const row = sketchTool.selectedSketch;
        const live = row && current ? mapSpan(row.span, current.tracker.changes) : null;
        if (!live) return;
        e.preventDefault();
        e.stopImmediatePropagation();
        sketchTool.deselect();
        void deleteFlow.deleteAt(live.from);
      },
      { capture: true },
    );
    installFeatureDeleteKeys();
  };
  // Installed after the edge tool, whose fillet/chamfer bar handles its own Delete first.
  const installFeatureDeleteKeys = () => window.addEventListener("keydown", (e) => {
    if (e.defaultPrevented || document.activeElement !== document.body) return;
    if (e.key !== "Backspace" && e.key !== "Delete") return;
    const meta = current?.data.meta;
    const first = viewport.selected[0];
    if (!meta || !first || !current) return;
    let span = null;
    if (first.kind === "face") span = meta.faces[first.id]?.feature ?? null;
    else if (first.kind === "body") span = meta.bodies?.find((b) => b.name === first.name)?.span ?? null;
    if (!span) return setStatus("select a face or a body to delete its statement", true);
    const live = mapSpan(span, current.tracker.changes);
    if (!live) return;
    e.preventDefault();
    void deleteFlow.deleteAt(live.from);
  });

  // --- body visibility (design doc §4.5): view state, never written to the text
  const visibility = new BodyVisibility();
  let caretBody: string | null = null;
  let menuBody: string | null = null;
  const applyVisibility = () => {
    if (!current) return;
    const meta = current.data.meta;
    viewport.setVisibility(visibility.hidden(meta), menuBody ?? caretBody);
    editor.setBodyMarks(
      (meta.bodies ?? []).map((b) => ({
        name: b.name,
        at: b.span.from,
        visible: visibility.visible(b.name, meta),
        exported: b.exported ?? true,
      })),
      current.tracker,
    );
    bodiesMenu.refresh();
  };
  // Keep viewport gestures from starting on the viewport's buttons.
  $("view-actions").addEventListener("pointerdown", (e) => e.stopPropagation());
  const bodiesMenu = new BodiesMenu({
    container: $("view-actions"),
    visibility,
    meta: () => current?.data.meta ?? null,
    changed: applyVisibility,
    references: {
      bodies: () => referenceLayer.referenceBodies,
      ghostOn: (b) => referenceState.ghostOn(b),
      toggle: (b) => {
        referenceState.toggleGhost(b);
        void referenceLayer.refresh();
        bodiesMenu.refresh();
      },
    },
    hover(name) {
      menuBody = name;
      applyVisibility();
    },
  });

  // --- fillet / chamfer and sketching from the viewport (design doc §4.2, §5)
  const preview = async (source: string): Promise<PreviewResult> => {
    const { data, ...res } = await renderCandidate(source);
    if (data) viewport.setMesh(data, { fit: false, preview: true });
    return { ...res, sketches: data?.meta.sketches };
  };
  const toolDeps = {
    viewport,
    container: $("viewport"),
    doc: () => editor.view.state.doc.toString(),
    rendered: () => current,
    apply: (changes: TextChange[]) => editor.applyChanges(changes),
    preview,
    restore: () => {
      if (current) viewport.setMesh(current.data, { fit: false });
    },
    status: (text: string, error?: boolean) => setStatus(text, error),
  };
  const edgeTool = new EdgeTool({
    ...toolDeps,
    showInCode: (span) => editor.highlightFeature(span, null),
    sketchOn: (face) => {
      const on = sketchTool.sketchOn(face) && sketchTool.sketching;
      featureMove.refresh(); // the knob hides while sketching
      return on;
    },
    sketching: () => sketchTool.sketching,
  });
  const sketchTool = new SketchTool({ ...toolDeps, strip: $("tool-strip") });
  const faceDims = new FaceDims({ viewport, container: $("viewport"), rendered: () => current });
  // Moving and rotating a selected body (design doc §4.3, spec §13).
  const bodyGizmo = new BodyGizmo({
    viewport,
    doc: toolDeps.doc,
    rendered: () => current,
    apply: toolDeps.apply,
    check: async (source) => {
      const { data: _data, ...res } = await renderCandidate(source);
      return res;
    },
    status: toolDeps.status,
  });
  // Moving an extrude or cut on its face by its sketch (design doc §5.4).
  const featureMove = new FeatureMove({
    viewport,
    container: $("viewport"),
    doc: toolDeps.doc,
    rendered: () => current,
    apply: toolDeps.apply,
    check: async (source) => {
      const { data: _data, ...res } = await renderCandidate(source);
      return res;
    },
    status: toolDeps.status,
    sketching: () => sketchTool.sketching,
  });
  installDeleteKeys();

  // ⌘C / Ctrl+C in the viewport: copy the selection's reference (spec §8)
  // to paste into the code. A feature without a name gets one first, so the
  // pasted reference resolves (spec §13). The clipboard is written with a
  // pending item, so the write stays inside the key press while the
  // reference is verified.
  const copyMac = /Mac|iPhone|iPad/.test(navigator.platform);
  window.addEventListener("keydown", (e) => {
    if (e.defaultPrevented || !copyKey(e, copyMac)) return;
    const t = e.target;
    if (t instanceof Node && editor.view.dom.contains(t)) return;
    if (t instanceof HTMLElement && (t.isContentEditable || t instanceof HTMLTextAreaElement || isTextInput(t))) return;
    // Text selected elsewhere on the page (the status line) copies as usual.
    if (window.getSelection()?.isCollapsed === false) return;
    const r = current;
    const sel = viewport.selected;
    if (!r || !sel.length) return;
    e.preventDefault();
    const got = copyReference(sel, r.data.meta, r.source, { faces: selectFaces, edges: (s, b, ids) => selectReference(s, b, ids) });
    const text = got.then((g) => {
      if (typeof g === "string") throw new Error(g);
      return g.reference;
    });
    const write = !navigator.clipboard
      ? Promise.reject(new Error("no clipboard"))
      : typeof ClipboardItem !== "undefined"
        ? navigator.clipboard.write([new ClipboardItem({ "text/plain": text.then((s) => new Blob([s], { type: "text/plain" })) })])
        : text.then((s) => navigator.clipboard.writeText(s));
    void Promise.allSettled([got, write]).then(([g, w]) => {
      const ref = g.status === "fulfilled" ? g.value : String(g.reason);
      if (typeof ref === "string") return setStatus(ref, true);
      if (w.status === "rejected") return setStatus(`couldn't copy ${ref.reference}: ${String(w.reason)}`, true);
      setStatus(`copied ${ref.reference}${nameForCopy(r, ref)}`);
    });
  });
  // Insert the bindings a copied reference needs; what the status says about it.
  const nameForCopy = (r: Rendered, ref: CopyRef): string => {
    if (!ref.bindings.length) return "";
    const c = r.tracker.changes;
    void editor.applyChanges(ref.bindings.map((b) => ({ from: c.mapPos(b.at, 1), to: c.mapPos(b.at, 1), insert: b.text })));
    return ` (named ${boundNames(ref.bindings).join(", ")} so it resolves)`;
  };

  // --- the Parameters drawer (design doc §7.4) -----------------------------
  const customizer = new Customizer({
    container: $("viewport"),
    toggle: $("params"),
    doc: () => editor.view.state.doc.toString(),
    params: paramList,
    apply: (changes) => editor.applyChanges(changes),
    preview,
    restore: () => {
      if (current) viewport.setMesh(current.data, { fit: false });
    },
    status: (t, e) => setStatus(t, e),
  });

  // --- the Simplify panel (ADR 0003) ------------------------------------------
  const intentsPanel = new IntentsPanel({
    container: $("viewport"),
    toggle: $("simplify"),
    doc: () => editor.view.state.doc.toString(),
    fetch: fetchIntents,
    apply: (changes) => editor.applyChanges(changes),
    highlight: (span) => editor.highlightFeature(span ? { from: span[0], to: span[1] } : null, null),
    preview,
    restore: () => {
      if (current) viewport.setMesh(current.data, { fit: false });
    },
    status: (t, e) => setStatus(t, e),
    opened: () => {
      customizer.setOpen(false);
      fixPanel.setOpen(false);
    },
  });
  // --- the Fix panel (spec §16.6): remedies for a make's findings -----------
  const fixPanel = new RemediesPanel({
    container: $("viewport"),
    toggle: $("fix"),
    doc: () => editor.view.state.doc.toString(),
    fetch: fetchRemedies,
    apply: (changes) => editor.applyChanges(changes),
    highlight: (spans) => editor.highlightSpans(spans.map(([from, to]) => ({ from, to }))),
    status: (t, e) => setStatus(t, e),
    opened: () => {
      customizer.setOpen(false);
      intentsPanel.setOpen(false);
    },
  });
  // easter egg: `Clippy=1` in makeshift.ini tells the same panel as a paperclip
  const eggs = easterEggs();
  void eggs.then((e) => {
    if (e.clippy) intentsPanel.setLook("clippy");
  });
  // the two drawers share the corner: opening Parameters closes Simplify
  $("params").addEventListener("click", () => {
    if (customizer.isOpen) {
      intentsPanel.setOpen(false);
      fixPanel.setOpen(false);
    }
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
    visibility.reset();
    referenceLayer.reset();
    deleteFlow.reset();
    editor.setText(text);
    updateTitle(text);
  };

  // --- File menu -----------------------------------------------------------
  updateTitle();
  setExamples(Object.keys(EXAMPLES)).catch((e) => log(`File → Open Example: ${String(e)}`));
  // File → New / Open… / Open Example / Save / Save As… / Import SVG… / Export…
  // (the native File menu). New, Open and an example replace the text: one
  // undoable edit.
  let busy = false;
  const fileAction = async (what: string) => {
    if (busy) return;
    busy = true;
    try {
      const suggested = docState.name.replace(/\.shift$/, "").replace(/[^\w.-]+/g, "_");
      if (what.startsWith("example:")) {
        const name = what.slice("example:".length);
        if (!(name in EXAMPLES)) return;
        await forgetFile();
        loadDocument(name, "", EXAMPLES[name]);
      } else if (what === "new") {
        const text = await newFile();
        loadDocument("untitled", "", text);
      } else if (what === "open") {
        const f = await openFile();
        if (!f) return;
        loadDocument(f.name, f.path, f.text);
        setStatus(`opened ${f.path}`);
      } else if (what === "save" || what === "save-as") {
        const text = editor.view.state.doc.toString();
        const f = await saveFile(text, what === "save-as", suggested);
        if (!f) return;
        Object.assign(docState, { name: f.name, path: f.path, savedText: text });
        updateTitle();
        setStatus(`saved ${f.path}`);
      } else if (what === "import-svg") {
        const f = await pickSvg();
        if (!f) return;
        setStatus(sketchTool.importEntity(svgStatement(f.literal, f.size), f.name));
      } else if (what === "export") {
        setStatus("exporting…");
        const f = await exportFile(editor.view.state.doc.toString(), suggested);
        if (!f) {
          setStatus("export cancelled");
          return;
        }
        setStatus(
          `exported ${f.path} (${f.bodies.join(", ")}; ` +
            (f.triangles === null ? "B-rep)" : `${f.triangles.toLocaleString()} tris${f.watertight ? "" : ", NOT watertight"})`),
          !f.watertight,
        );
      }
    } catch (e) {
      setStatus(`${what} failed: ${String(e)}`, true);
    } finally {
      busy = false;
    }
  };
  await onMenuFile(fileAction);
  $("fit").addEventListener("click", () => viewport.fit());
  attachDivider($("divider"), $("editor"));
  installGlobalHistoryKeys(editor.view);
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
    // synthetic pointer drag on the extrude cap, held pushed in and pulled
    // out until the ghost shows the candidate -> `by:` rewritten ->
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
    const pushed = viewport.toClient(new Vector3(0, 0, height - 6));
    const hold = async (to: { x: number; y: number }) => {
      ev("pointermove", to.x, to.y);
      await settle(() => viewport.ghostShown === "candidate");
      const shown = viewport.ghostShown;
      await new Promise((r) => setTimeout(r, 1500)); // time for a screenshot
      return shown;
    };
    ev("pointerdown", start.x, start.y);
    const ghostPush = await hold(pushed);
    for (let i = 1; i <= 10; i++) ev("pointermove", start.x + ((end.x - start.x) * i) / 10, start.y + ((end.y - start.y) * i) / 10);
    const ghostPull = await hold(end);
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
      `SELFTEST face=${top?.name} draggable=${!!top?.edit} height_before=${height} ghost_push=${ghostPush} ` +
        `ghost_pull=${ghostPull} edited_line="${changed.trim()}" ghost_after=${viewport.ghostShown || "none"} ` +
        `height_after=${heightAfter} undo_restored_text=${undone} height_after_undo=${current ? zmax(current.data) : NaN}`,
    );
    await quit();
  } else if (bench === "selftest-fillet") {
    // Edge selection → reference → handle drag → `fillet … r:` appended →
    // fillet faces selected → Chamfer toggle → undo, all through the real UI.
    // By the clock: WebKit throttles timers in a window that isn't visible.
    const settle = async (pred: () => boolean, ms = 8000) => {
      const end = Date.now() + ms;
      while (Date.now() < end && !pred()) await new Promise((r) => setTimeout(r, 50));
      return pred();
    };
    const canvas = viewport.renderer.domElement;
    const fire = (target: Element, type: string, x: number, y: number) =>
      target.dispatchEvent(
        new PointerEvent(type, {
          pointerId: 9,
          pointerType: "mouse",
          button: 0,
          buttons: type === "pointerup" ? 0 : 1,
          clientX: x,
          clientY: y,
          bubbles: true,
        }),
      );
    const out: Record<string, unknown> = {};
    const step = (what: string) => log(`SELFTEST-FILLET step ${what}`);
    window.addEventListener("error", (e) => step(`error ${e.message}`));
    window.addEventListener("unhandledrejection", (e) => step(`rejection ${String(e.reason)}`));
    step("start");
    exampleSwitched = true;
    editor.setText(EXAMPLES[FILLET_DEMO]);
    await settle(() => !!current?.data.meta.edges?.length && current.source.includes("body block"));
    step("rendered");
    const meta = current!.data.meta;
    // the top front edge: between b.top and b.front
    const name = (f: number) => meta.faces[f]?.name;
    const edge = meta.edges!.find((e) => e.faces.map(name).sort().join() === "b.front,b.top");
    out.edge_reference = edge?.reference;
    const frame = edge ? viewport.edgeFrame(edge.id) : null;
    if (frame) {
      const p = viewport.toClient(frame.mid);
      fire(canvas, "pointerdown", p.x, p.y);
      fire(canvas, "pointerup", p.x, p.y);
    }
    out.selected = JSON.stringify(viewport.selected);
    const handle = document.querySelector<HTMLElement>(".edge-handle")!;
    out.handle_shown = await settle(() => !handle.hidden);
    out.bar_ref = document.querySelector(".context-bar .ref")?.textContent;
    step(`handle ${out.handle_shown} ref ${out.bar_ref}`);
    const before = editor.view.state.doc.toString();
    if (frame && !handle.hidden) {
      const r = handle.getBoundingClientRect();
      const x0 = r.left + r.width / 2;
      const y0 = r.top + r.height / 2;
      // 3 mm into the material along the bisector, in screen space
      const to = viewport.toClient(frame.mid.clone().addScaledVector(frame.inward, 3 * (Math.SQRT2 - 1)));
      step(`drag from ${x0.toFixed(0)},${y0.toFixed(0)} to ${to.x.toFixed(0)},${to.y.toFixed(0)}`);
      fire(handle, "pointerdown", x0, y0);
      step("down");
      for (let i = 1; i <= 8; i++) {
        fire(handle, "pointermove", x0 + ((to.x - x0) * i) / 8, y0 + ((to.y - y0) * i) / 8);
        await new Promise((r) => setTimeout(r, 100));
      }
      step(`moved; hud ${document.getElementById("hud")?.textContent}`);
      fire(handle, "pointerup", to.x, to.y);
      step("up");
    }
    await settle(() => editor.view.state.doc.toString() !== before);
    step("dragged");
    const after = editor.view.state.doc.toString();
    out.added_line = after.split("\n").find((l) => l.includes("fillet"))?.trim();
    out.faces_selected = await settle(() => viewport.selected.some((s) => s.kind === "face"));
    const chamfer = [...document.querySelectorAll<HTMLButtonElement>(".context-bar button")].find((b) => b.textContent === "Chamfer");
    chamfer?.click();
    await settle(() => editor.view.state.doc.toString().includes("chamfer"));
    out.toggled_line = editor.view.state.doc.toString().split("\n").find((l) => l.includes("chamfer"))?.trim();
    // undo twice: chamfer → fillet → nothing
    const mac = /Mac|iPhone|iPad/.test(navigator.platform);
    for (let i = 0; i < 2; i++) {
      editor.view.focus();
      editor.view.contentDOM.dispatchEvent(
        new KeyboardEvent("keydown", { key: "z", code: "KeyZ", keyCode: 90, metaKey: mac, ctrlKey: !mac, bubbles: true, cancelable: true }),
      );
    }
    out.undo_restored = editor.view.state.doc.toString() === before;
    log(`SELFTEST-FILLET ${JSON.stringify(out)}`);
    await quit();
  } else if (bench === "selftest-sketch") {
    // Rectangle on a face → cut 5 mm into it; circle on the bed → extruded
    // 10 mm as a new body. All through the real UI and evaluator.
    const settle = async (pred: () => boolean, ms = 8000) => {
      const end = Date.now() + ms;
      while (Date.now() < end && !pred()) await new Promise((r) => setTimeout(r, 50));
      return pred();
    };
    const step = (what: string) => log(`SELFTEST-SKETCH step ${what}`);
    window.addEventListener("error", (e) => step(`error ${e.message}`));
    window.addEventListener("unhandledrejection", (e) => step(`rejection ${String(e.reason)}`));
    const canvas = viewport.renderer.domElement;
    const fire = (target: Element, type: string, x: number, y: number) =>
      target.dispatchEvent(
        new PointerEvent(type, { pointerId: 11, pointerType: "mouse", button: 0, buttons: type === "pointerup" ? 0 : 1, clientX: x, clientY: y, bubbles: true }),
      );
    const drag = async (target: Element, from: { x: number; y: number }, to: { x: number; y: number }) => {
      fire(target, "pointerdown", from.x, from.y);
      for (let i = 1; i <= 8; i++) {
        fire(target, "pointermove", from.x + ((to.x - from.x) * i) / 8, from.y + ((to.y - from.y) * i) / 8);
        await new Promise((r) => setTimeout(r, 60));
      }
      fire(target, "pointerup", to.x, to.y);
    };
    const doc = () => editor.view.state.doc.toString();
    const line = (re: RegExp) => doc().split("\n").find((l) => re.test(l))?.trim();
    const handle = document.querySelector<HTMLElement>(".extrude-handle")!;
    const center = (el: HTMLElement) => {
      const r = el.getBoundingClientRect();
      return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
    };
    const out: Record<string, unknown> = {};
    exampleSwitched = true;
    editor.setText(EXAMPLES[FILLET_DEMO]);
    await settle(() => !!current?.source.includes("body block"));
    const original = doc();
    const P = (x: number, y: number, z: number) => viewport.toClient(new Vector3(x, y, z));

    // 1. a rectangle on the top face, cut 5 mm into the block
    sketchTool.setTool("rect");
    await drag(canvas, P(-8, -5, 20), P(8, 5, 20));
    out.face_sketch = (await settle(() => /sketch sketch1 on:/.test(doc()))) ? line(/sketch sketch1/) : doc();
    out.rect = line(/rect at:/);
    out.handle1 = await settle(() => !handle.hidden && !!current?.data.meta.sketches?.some((s) => s.name === "sketch1"));
    step(`face sketch ${out.face_sketch}; handle ${out.handle1}`);
    if (out.handle1) {
      step(`handle at ${JSON.stringify(center(handle))} → ${JSON.stringify(P(0, 0, 15))}`);
      await drag(handle, center(handle), P(0, 0, 15));
      step(`dragged; hud ${document.getElementById("hud")?.textContent}`);
      await settle(() => /cut sketch1/.test(doc()));
      out.cut = line(/cut sketch1/);
      step(`cut ${out.cut}`);
    }
    await settle(() => !!current?.source.includes("cut sketch1"));

    // 2. a circle on the bed beside the block, extruded 10 mm up as a new body
    sketchTool.setTool("circle");
    await drag(canvas, P(30, 0, 0), P(34, 0, 0));
    out.bed_sketch = (await settle(() => /sketch sketch2 on: xy/.test(doc()))) ? line(/circle at:/) : doc();
    out.handle2 = await settle(() => !handle.hidden && !!current?.data.meta.sketches?.some((s) => s.name === "sketch2"));
    if (out.handle2) {
      await drag(handle, center(handle), P(30, 0, 10));
      await settle(() => /extrude sketch2/.test(doc()));
      out.extrude = line(/extrude sketch2/);
      out.new_body = line(/^body body1/);
    }
    await settle(() => !!current?.source.includes("extrude sketch2"));
    out.bodies = current?.data.meta.bodies?.map((b) => b.name);
    out.changed_lines = doc().split("\n").length - original.split("\n").length;
    log(`SELFTEST-SKETCH ${JSON.stringify(out)}`);
    await quit();
  } else if (bench === "selftest-freehand") {
    // The Freehand tool (design doc §5.2, ADR 0005) through the real UI:
    // a rough right triangle on a face, accepted from the chip; a rough
    // circle on the bed, held at the end; a rough rect dropped with Esc.
    const settle = async (pred: () => boolean, ms = 8000) => {
      const end = Date.now() + ms;
      while (Date.now() < end && !pred()) await new Promise((r) => setTimeout(r, 50));
      return pred();
    };
    const step = (what: string) => log(`SELFTEST-FREEHAND step ${what}`);
    window.addEventListener("error", (e) => step(`error ${e.message}`));
    window.addEventListener("unhandledrejection", (e) => step(`rejection ${String(e.reason)}`));
    const canvas = viewport.renderer.domElement;
    const fire = (type: string, p: { x: number; y: number }) =>
      canvas.dispatchEvent(
        new PointerEvent(type, { pointerId: 17, pointerType: "mouse", button: 0, buttons: type === "pointerup" ? 0 : 1, clientX: p.x, clientY: p.y, bubbles: true }),
      );
    const P = (x: number, y: number, z: number) => viewport.toClient(new Vector3(x, y, z));
    /** A stroke through `pts` (world, wobbling a little), resting `hold` ms at the end before lifting. */
    const stroke = async (pts: [number, number, number][], hold = 0) => {
      const path: { x: number; y: number }[] = [];
      for (let i = 0; i < pts.length; i++) {
        const [a, b] = [pts[i], pts[(i + 1) % pts.length]];
        for (let k = 0; k < 12; k++) {
          const t = k / 12;
          const w = 0.4 * Math.sin((i * 12 + k) * 0.9);
          path.push(P(a[0] + (b[0] - a[0]) * t + w, a[1] + (b[1] - a[1]) * t - w, a[2]));
        }
      }
      path.push(P(...pts[0]));
      // the moves in one go, as a pointer streams them: a hidden window's
      // throttled timers would otherwise make every pause a hold
      fire("pointerdown", path[0]);
      for (const p of path.slice(1)) fire("pointermove", p);
      if (hold) await new Promise((r) => setTimeout(r, hold));
      fire("pointerup", path[path.length - 1]);
    };
    const doc = () => editor.view.state.doc.toString();
    const chip = () => document.querySelector<HTMLElement>(".freehand-chip");
    const chipOpen = () => !!chip() && !chip()!.hidden;
    const out: Record<string, unknown> = {};
    exampleSwitched = true;
    step("start");
    editor.setText(EXAMPLES[FILLET_DEMO]);
    await settle(() => !!current?.source.includes("body block"));
    step(`loaded ${current?.source.length}`);
    const original = doc();
    sketchTool.setTool("freehand");

    // 1. a right triangle on the top face, picked from the chip
    await stroke([
      [-10, -8, 20],
      [10, -8, 20],
      [-10, 6, 20],
    ]);
    step("triangle drawn");
    out.chip = (await settle(chipOpen)) ? [...chip()!.querySelectorAll("button")].map((b) => b.textContent) : null;
    step(`chip ${JSON.stringify(out.chip)}`);
    chip()?.querySelector<HTMLButtonElement>("button")?.click();
    out.triangle = (await settle(() => /constrain perpendicular/.test(doc())))
      ? doc()
          .split("\n")
          .filter((l) => /^\s*(l\d+ = line|constrain|sketch)/.test(l))
          .map((l) => l.trim())
      : doc();
    out.chip_closed = !chipOpen();
    await settle(() => current?.source === doc());
    out.triangle_ok = current?.data.meta.ok;

    // 2. a circle on the bed beside the block, held still at the end
    const before = doc();
    const ring: [number, number, number][] = [];
    for (let i = 0; i < 24; i++) ring.push([40 + 9 * Math.cos((i / 24) * 2 * Math.PI), 9.5 * Math.sin((i / 24) * 2 * Math.PI), 0]);
    await stroke(ring, 800);
    out.circle = (await settle(() => doc() !== before && /circle at:/.test(doc()))) ? doc().split("\n").find((l) => /circle at:/.test(l))?.trim() : null;
    out.chip_after_hold = chipOpen();

    // 3. a rect, dropped with Esc: nothing is written
    await settle(() => current?.source === doc());
    const kept = doc();
    await stroke([
      [30, -30, 0],
      [50, -30, 0],
      [50, -20, 0],
      [30, -20, 0],
    ]);
    out.rect_offered = (await settle(chipOpen)) ? chip()!.querySelector("button")?.textContent : null;
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    await new Promise((r) => setTimeout(r, 300));
    out.dropped = !chipOpen() && doc() === kept;
    out.changed_lines = doc().split("\n").length - original.split("\n").length;
    log(`SELFTEST-FREEHAND ${JSON.stringify(out)}`);
    await quit();
  } else if (bench === "selftest-svg") {
    // SVG import (spec §6.3) through the real UI and evaluator: example 14
    // finds its emblem.svg; Import SVG's entity on the bed is moved and
    // extruded into a new body; on a face in sketch mode it is cut in.
    // The file picker is skipped: examples resolve next to the corpus.
    const settle = async (pred: () => boolean, ms = 15000) => {
      const end = Date.now() + ms;
      while (Date.now() < end && !pred()) await new Promise((r) => setTimeout(r, 50));
      return pred();
    };
    const canvas = viewport.renderer.domElement;
    const fire = (target: Element, type: string, p: { x: number; y: number }) =>
      target.dispatchEvent(
        new PointerEvent(type, { pointerId: 14, pointerType: "mouse", button: 0, buttons: type === "pointerup" ? 0 : 1, clientX: p.x, clientY: p.y, bubbles: true }),
      );
    const drag = async (target: Element, from: { x: number; y: number }, to: { x: number; y: number }) => {
      fire(target, "pointerdown", from);
      for (let i = 1; i <= 8; i++) {
        fire(target, "pointermove", { x: from.x + ((to.x - from.x) * i) / 8, y: from.y + ((to.y - from.y) * i) / 8 });
        await new Promise((r) => setTimeout(r, 60));
      }
      fire(target, "pointerup", to);
    };
    const doc = () => editor.view.state.doc.toString();
    const line = (re: RegExp) => doc().split("\n").find((l) => re.test(l))?.trim();
    const rendered = () => current?.source === doc();
    const errors = () => current?.data.meta.diagnostics.filter((d) => d.severity === "error").map((d) => d.message) ?? ["no render"];
    const handle = document.querySelector<HTMLElement>(".extrude-handle")!;
    const center = (el: HTMLElement) => {
      const r = el.getBoundingClientRect();
      return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
    };
    const P = (x: number, y: number, z: number) => viewport.toClient(new Vector3(x, y, z));
    const out: Record<string, unknown> = {};
    exampleSwitched = true;

    // 1. the corpus example renders, its emblem found beside it
    editor.setText(EXAMPLES["14_coaster"]);
    out.example_rendered = await settle(rendered, 60_000);
    out.example_errors = errors();
    out.example_bodies = current?.data.meta.bodies?.map((b) => b.name);

    // 2. imported on the bed, moved by dragging, extruded by its arrow
    editor.setText("makeshift 0.1\n");
    await settle(rendered);
    out.status_bed = sketchTool.importEntity(svgStatement('"emblem.svg"', [30, 30]), "emblem.svg");
    out.bed_sketch = (await settle(() => /sketch sketch1 on: xy/.test(doc()) && rendered())) ? line(/svg "emblem/) : doc();
    out.bed_regions = current?.data.meta.sketches?.find((s) => s.name === "sketch1")?.regions.length;
    viewport.fit();
    await new Promise((r) => setTimeout(r, 300));
    sketchTool.setTool("select");
    const before = doc();
    await drag(canvas, P(0, 0, 0), P(40, 0, 0));
    await settle(() => doc() !== before && rendered());
    out.moved = line(/svg "emblem/);
    out.handle = await settle(() => !handle.hidden);
    if (out.handle) {
      await drag(handle, center(handle), P(40, 0, 3));
      await settle(() => /extrude sketch1/.test(doc()) && rendered());
      out.extrude = line(/extrude sketch1/);
    }
    out.bed_errors = errors();
    out.bed_bodies = current?.data.meta.bodies?.map((b) => b.name);

    // 3. imported onto a face in sketch mode, then cut in by its arrow
    editor.setText(EXAMPLES[FILLET_DEMO]);
    await settle(() => !!current?.source.includes("body block") && rendered());
    const top = current?.data.meta.faces.find((f) => f.plane && f.plane.n[2] > 0.99 && Math.abs(f.plane.origin[2] - 20) < 1e-6);
    if (top) sketchTool.sketchOn(top);
    out.status_face = sketchTool.importEntity(svgStatement('"emblem.svg"', [30, 30]), "emblem.svg");
    out.face_sketch = (await settle(() => /sketch sketch1 on:/.test(doc()) && rendered())) ? line(/sketch sketch1 on:/) : doc();
    sketchTool.exitSketch();
    // sketch mode left the camera looking straight down: tilt it, as a user would orbit
    viewport.animateCamera({ elevation: Math.PI / 6 });
    await new Promise((r) => setTimeout(r, 1500));
    out.face_handle = await settle(() => !handle.hidden);
    if (out.face_handle) {
      await drag(handle, center(handle), P(0, 0, 18));
      await settle(() => /cut sketch1/.test(doc()) && rendered());
      out.cut = line(/cut sketch1/);
    }
    out.face_errors = errors();
    log(`SELFTEST-SVG ${JSON.stringify(out)}`);
    await quit();
  } else if (bench === "selftest-move") {
    // Moving sketches on a face (design doc §5.3, §5.4): a rectangle dragged
    // near the face's centre snaps onto it; a circle dragged near the face's
    // centre line snaps onto that line. Then the circle's diameter is typed
    // (design doc §6.1), and sketch mode on the face must not show the
    // extrude/cut handle. Checks the HUD, the guides and the written
    // literals, through the real UI and evaluator.
    const settle = async (pred: () => boolean, ms = 8000) => {
      const end = Date.now() + ms;
      while (Date.now() < end && !pred()) await new Promise((r) => setTimeout(r, 50));
      return pred();
    };
    const canvas = viewport.renderer.domElement;
    const fire = (type: string, p: { x: number; y: number }) =>
      canvas.dispatchEvent(
        new PointerEvent(type, { pointerId: 12, pointerType: "mouse", button: 0, buttons: type === "pointerup" ? 0 : 1, clientX: p.x, clientY: p.y, bubbles: true }),
      );
    const P = (x: number, y: number, z: number) => viewport.toClient(new Vector3(x, y, z));
    /** Drag, and report what the HUD and the guides showed just before the release. */
    const drag = async (from: { x: number; y: number }, to: { x: number; y: number }) => {
      fire("pointerdown", from);
      for (let i = 1; i <= 8; i++) {
        fire("pointermove", { x: from.x + ((to.x - from.x) * i) / 8, y: from.y + ((to.y - from.y) * i) / 8 });
        await new Promise((r) => setTimeout(r, 60));
      }
      const hud = document.getElementById("hud")?.textContent;
      const guides = viewport.overlays.children.filter((o) => o.userData.guide && !o.userData.helper).length;
      fire("pointerup", to);
      return { hud, guides };
    };
    const doc = () => editor.view.state.doc.toString();
    const line = (re: RegExp) => doc().split("\n").find((l) => re.test(l))?.trim();
    /** World centre of a sketch's first shape in the latest render. */
    const worldCenter = (name: string) => {
      const s = current?.data.meta.sketches?.find((r) => r.name === name);
      const c = s?.shapes?.[0]?.center;
      if (!s || !c) return null;
      return [0, 1, 2].map((k) => Math.round((s.frame.origin[k] + s.frame.u[k] * c[0] + s.frame.v[k] * c[1]) * 100) / 100);
    };
    const out: Record<string, unknown> = {};
    exampleSwitched = true;
    editor.setText(EXAMPLES[FILLET_DEMO]);
    await settle(() => !!current?.source.includes("body block"));

    sketchTool.setTool("rect");
    fire("pointerdown", P(-14, -2, 20));
    fire("pointermove", P(-4, 6, 20));
    fire("pointerup", P(-4, 6, 20));
    await settle(() => !!current?.data.meta.sketches?.some((s) => s.name === "sketch1"));
    out.drawn = line(/rect at:/);
    sketchTool.setTool("select");
    const before = doc();
    out.rect_drag = await drag(P(-9, 2, 20), P(-0.3, 0.2, 20));
    await settle(() => doc() !== before && current?.source === doc());
    out.rect_moved = line(/rect at:/);
    out.rect_center = worldCenter("sketch1");

    sketchTool.setTool("circle");
    fire("pointerdown", P(12, 9, 20));
    fire("pointermove", P(14, 9, 20));
    fire("pointerup", P(14, 9, 20));
    await settle(() => !!current?.data.meta.sketches?.some((s) => s.name === "sketch2"));
    sketchTool.setTool("select");
    const before2 = doc();
    out.circle_drag = await drag(P(12, 9, 20), P(0.3, 9, 20));
    await settle(() => doc() !== before2 && current?.source === doc());
    out.circle_moved = line(/circle at:/);
    out.circle_center = worldCenter("sketch2");

    const before3 = doc();
    const key = (target: EventTarget, k: string) =>
      target.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));
    (document.activeElement as HTMLElement | null)?.blur();
    key(window, "8");
    const input = document.querySelector<HTMLInputElement>(".sketch-dim input");
    out.dims_input = input?.value ?? null;
    if (input) key(input, "Enter");
    await settle(() => doc() !== before3 && current?.source === doc());
    out.circle_sized = line(/circle at:/);

    const top = current?.data.meta.faces.find((f) => f.plane && f.plane.n[2] > 0.99 && Math.abs(f.plane.origin[2] - 20) < 1e-6);
    if (top) sketchTool.sketchOn(top);
    await new Promise((r) => setTimeout(r, 100));
    out.sketch_mode = sketchTool.sketching;
    out.handle_in_sketch_mode = !document.querySelector<HTMLElement>(".extrude-handle")!.hidden;
    sketchTool.exitSketch();

    // Delete with a sketch selected removes its block, one undo brings it back
    await settle(() => current?.source === doc());
    const before4 = doc();
    const c = P(0.3, 9, 20);
    fire("pointerdown", c);
    fire("pointerup", c);
    await new Promise((r) => setTimeout(r, 100));
    out.selected_for_delete = sketchTool.selectedSketch?.name ?? null;
    key(document.body, "Backspace");
    out.sketch_deleted = await settle(() => !/sketch2/.test(doc()) && /sketch1/.test(doc()));
    undo(editor.view);
    out.sketch_delete_undone = doc() === before4;
    log(`SELFTEST-MOVE ${JSON.stringify(out)}`);
    await quit();
  } else if (bench === "selftest-snap") {
    // Snaps while moving on a face (design doc §5.3, §5.4): a sketch dragged
    // near the face's left edge goes flush with it, then onto a quarter
    // line, then onto the mirror of an identical sketch across the centre
    // line. Then a cut is moved by its knob onto the mirror of an identical
    // cut. Checks the HUD and the written literals, through the real UI and
    // evaluator. On `b.top` the sketch frame is world x, y.
    const settle = async (pred: () => boolean, ms = 8000) => {
      const end = Date.now() + ms;
      while (Date.now() < end && !pred()) await new Promise((r) => setTimeout(r, 50));
      return pred();
    };
    const canvas = viewport.renderer.domElement;
    const fire = (target: EventTarget, type: string, p: { x: number; y: number }) =>
      target.dispatchEvent(
        new PointerEvent(type, { pointerId: 14, pointerType: "mouse", button: 0, buttons: type === "pointerup" ? 0 : 1, clientX: p.x, clientY: p.y, bubbles: true }),
      );
    const P = (x: number, y: number) => viewport.toClient(new Vector3(x, y, 20));
    /** Drag on `target` with the pointer, and report the HUD just before the release. */
    const drag = async (target: EventTarget, from: { x: number; y: number }, to: { x: number; y: number }) => {
      fire(target, "pointerdown", from);
      for (let i = 1; i <= 8; i++) {
        fire(target, "pointermove", { x: from.x + ((to.x - from.x) * i) / 8, y: from.y + ((to.y - from.y) * i) / 8 });
        await new Promise((r) => setTimeout(r, 60));
      }
      const hud = document.getElementById("hud")?.textContent;
      fire(target, "pointerup", to);
      return hud;
    };
    const doc = () => editor.view.state.doc.toString();
    /** The `rect at:` line of sketch `name`. */
    const rectOf = (name: string) => {
      const lines = doc().split("\n");
      const i = lines.findIndex((l) => l.includes(`sketch ${name} `));
      return lines.slice(i + 1).find((l) => /rect at:/.test(l))?.trim();
    };
    const centre = (name: string) => current?.data.meta.sketches?.find((r) => r.name === name)?.shapes?.[0]?.center ?? null;
    const step = async (what: string, target: EventTarget, from: { x: number; y: number }, to: { x: number; y: number }) => {
      const before = doc();
      out[`${what}_hud`] = await drag(target, from, to);
      await settle(() => doc() !== before && current?.source === doc());
    };
    const out: Record<string, unknown> = {};
    exampleSwitched = true;
    editor.setText(`makeshift 0.1

body block
  b = box size: (40, 30, 20)
  sketch pad on: b.top
    rect at: (-12, 3) size: (6, 6)
  sketch twin on: b.top
    rect at: (5, 7) size: (6, 6)
  sketch hole_a on: b.top
    rect at: (-10, -8) size: (4, 4)
  sketch hole_b on: b.top
    rect at: (4, -9) size: (4, 4)
  cut hole_a depth: 3
  cut hole_b depth: 3
`);
    await settle(() => !!current?.source.includes("hole_b depth"));
    out.tol_mm = Math.round(8 * viewport.mmPerPx() * 100) / 100;
    sketchTool.setTool("select");

    // flush with the left edge (centre x = -20 + 3), and on the centre line y = 0
    let c = centre("pad")!;
    await step("edge", canvas, P(c[0], c[1]), P(-16.7, 0.3));
    out.edge = rectOf("pad");
    // the quarter line x = 10 (the sketch fits twice across the face)
    c = centre("pad")!;
    await step("quarter", canvas, P(c[0], c[1]), P(10.3, 3.5));
    out.quarter = rectOf("pad");
    // twin at (5, 7) mirrored across the centre line x = 0
    c = centre("pad")!;
    await step("mirror", canvas, P(c[0], c[1]), P(-5.3, 7.2));
    out.mirror = rectOf("pad");

    // a face of the cut hole_b: its knob moves the cut onto hole_a's mirror (10, -8)
    const meta = current!.data.meta;
    const face = meta.faces.find((f) => f.feature && current!.source.slice(f.feature.from, f.feature.to).startsWith("cut hole_b"));
    viewport.setSelection(face ? [{ kind: "face", id: face.id }] : []);
    await new Promise((r) => setTimeout(r, 100));
    out.knob_sketch = featureMove.knobSketch;
    const knob = document.querySelector(".feature-knob")!;
    const at = featureMove.knobAt();
    if (at) await step("feature", knob, at, P(10.3, -7.8));
    out.feature = rectOf("hole_b");
    out.feature_cut_faces = current?.data.meta.faces.filter((f) => f.feature && current!.source.slice(f.feature.from, f.feature.to).startsWith("cut hole_b")).length;
    log(`SELFTEST-SNAP ${JSON.stringify(out)}`);
    await quit();
  } else if (bench === "selftest-frame") {
    // Turning and scaling a whole sketch with its frame (design doc §5.4):
    // a rectangle on a face is turned a quarter turn by its knob, scaled by
    // a corner, then turned back by double-clicking the knob. Checks the
    // written literals, through the real UI and evaluator.
    const settle = async (pred: () => boolean, ms = 8000) => {
      const end = Date.now() + ms;
      while (Date.now() < end && !pred()) await new Promise((r) => setTimeout(r, 50));
      return pred();
    };
    const canvas = viewport.renderer.domElement;
    const fire = (target: EventTarget, type: string, p: { x: number; y: number }) =>
      target.dispatchEvent(
        new PointerEvent(type, { pointerId: 13, pointerType: "mouse", button: 0, buttons: type === "pointerup" ? 0 : 1, clientX: p.x, clientY: p.y, bubbles: true }),
      );
    const P = (x: number, y: number, z: number) => viewport.toClient(new Vector3(x, y, z));
    const centre = (el: Element) => {
      const r = el.getBoundingClientRect();
      return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
    };
    const drag = async (el: Element, to: { x: number; y: number }) => {
      const from = centre(el);
      fire(el, "pointerdown", from);
      for (let i = 1; i <= 8; i++) {
        fire(el, "pointermove", { x: from.x + ((to.x - from.x) * i) / 8, y: from.y + ((to.y - from.y) * i) / 8 });
        await new Promise((r) => setTimeout(r, 60));
      }
      const hud = document.getElementById("hud")?.textContent;
      fire(el, "pointerup", to);
      return hud;
    };
    const doc = () => editor.view.state.doc.toString();
    const line = () => doc().split("\n").find((l) => /rect at:/.test(l))?.trim();
    const written = async (before: string) => {
      await settle(() => doc() !== before && current?.source === doc());
      await new Promise((r) => setTimeout(r, 100));
      return line();
    };
    const out: Record<string, unknown> = {};
    exampleSwitched = true;
    editor.setText(EXAMPLES[FILLET_DEMO]);
    await settle(() => !!current?.source.includes("body block"));

    sketchTool.setTool("rect");
    fire(canvas, "pointerdown", P(-14, -2, 20));
    fire(canvas, "pointermove", P(-4, 6, 20));
    fire(canvas, "pointerup", P(-4, 6, 20));
    await settle(() => !!current?.data.meta.sketches?.some((s) => s.name === "sketch1"));
    out.drawn = line();
    sketchTool.setTool("select");
    fire(canvas, "pointerdown", P(-9, 2, 20));
    fire(canvas, "pointerup", P(-9, 2, 20));
    await new Promise((r) => setTimeout(r, 100));
    const knob = document.querySelector<HTMLElement>(".sketch-frame-rot")!;
    out.frame_shown = !knob.hidden;
    out.rect_knob_hidden = document.querySelector<HTMLElement>(".sketch-rot")!.hidden;

    // knob (above, +v) to +u of the centre: a quarter turn clockwise
    let before = doc();
    out.turn_hud = await drag(knob, P(5, 2, 20));
    out.turned = await written(before);

    // the far corner of the turned box (8 × 10 about (-9, 2)) out by half
    const corner = document.querySelectorAll<HTMLElement>(".sketch-frame-corner")[2];
    before = doc();
    out.scale_hud = await drag(corner, P(-1, 12, 20));
    out.scaled = await written(before);

    before = doc();
    knob.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    out.quarter = await written(before);
    log(`SELFTEST-FRAME ${JSON.stringify(out)}`);
    await quit();
  } else if (bench === "selftest-lines") {
    exampleSwitched = true;
    await selftestLines(
      {
        viewport,
        sketchTool,
        doc: () => editor.view.state.doc.toString(),
        setText: (t) => editor.setText(t),
        current: () => current,
        log,
      },
      EXAMPLES[FILLET_DEMO],
    );
    await quit();
  } else if (bench === "selftest-text") {
    exampleSwitched = true;
    await selftestText(
      {
        viewport,
        sketchTool,
        doc: () => editor.view.state.doc.toString(),
        setText: (t) => editor.setText(t),
        current: () => current,
        log,
      },
      EXAMPLES[FILLET_DEMO],
    ).catch((e) => log(`SELFTEST-TEXT failed: ${e instanceof Error ? e.stack : e}`));
    await quit();
  } else if (bench === "selftest-visibility") {
    // Body visibility (design doc §4.5) on example 13, whose `cells` body is
    // only subtracted: hidden by default, shown by its gutter eye, ghosted
    // while the caret is in it, and the menu presets. The text never changes.
    const settle = async (pred: () => boolean, ms = 15000) => {
      const end = Date.now() + ms;
      while (Date.now() < end && !pred()) await new Promise((r) => setTimeout(r, 50));
      return pred();
    };
    const frame = () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
    const out: Record<string, unknown> = {};
    loadDocument("13_gridfinity_baseplate", "", EXAMPLES["13_gridfinity_baseplate"]);
    const text = editor.view.state.doc.toString();
    // The baseplate is slow to evaluate in a debug build.
    out.settled = await settle(() => current?.source === text, 180_000);
    await frame();
    const tris = () => viewport.triangleCount;
    out.all_tris = current ? current.data.indices.length / 3 : 0;
    out.default_tris = tris();
    out.eyes = [...document.querySelectorAll(".cm-body-eye")].map((e) => `${e.textContent}`);
    out.menu = document.querySelector(".bodies-menu > button")?.textContent;
    const eye = () => document.querySelectorAll<HTMLElement>(".cm-body-eye")[0];
    eye().dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true }));
    await frame();
    out.toggled_tris = tris();
    out.toggled_menu = document.querySelector(".bodies-menu > button")?.textContent;
    eye().dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true }));
    await frame();
    out.back_tris = tris();
    editor.view.focus();
    editor.view.dispatch({ selection: { anchor: text.indexOf("receptacle at: p") } });
    await frame();
    out.has_focus = editor.view.hasFocus;
    out.ghost_in_cells = viewport.ghostedBody;
    editor.view.dispatch({ selection: { anchor: text.indexOf("subtract cells") } });
    await frame();
    out.ghost_in_baseplate = viewport.ghostedBody;
    document.querySelector<HTMLButtonElement>(".bodies-menu > button")!.click();
    const preset = (label: string) =>
      [...document.querySelectorAll<HTMLButtonElement>(".bodies-presets button")].find((b) => b.textContent === label)!.click();
    preset("All");
    await frame();
    out.all_preset_tris = tris();
    out.rows = [...document.querySelectorAll(".bodies-row")].map((r) => r.textContent);
    preset("Exported");
    await frame();
    out.exported_preset_tris = tris();
    out.text_unchanged = editor.view.state.doc.toString() === text;
    log(`SELFTEST-VISIBILITY ${JSON.stringify(out)}`);
    await quit();
  } else if (bench === "selftest-cancel") {
    // Typing during a long render (example 13 at 4×3): the running render
    // is cancelled (with MAKESHIFT_TRACE=1 the backend prints `[cache]
    // cancelled`), the edited text renders next, and later edits to the
    // last body reuse the cells (ADR 0002).
    const settle = async (pred: () => boolean, ms: number) => {
      const end = Date.now() + ms;
      while (Date.now() < end && !pred()) await new Promise((r) => setTimeout(r, 50));
      return pred();
    };
    const out: Record<string, unknown> = {};
    const big = EXAMPLES["13_gridfinity_baseplate"]
      .replace("units_x = 2", "units_x = 4")
      .replace("units_y = 2", "units_y = 3");
    const edit = (from: string, to: string) => {
      const text = editor.view.state.doc.toString();
      const at = text.indexOf(from);
      editor.view.dispatch({ changes: { from: at, to: at + from.length, insert: to } });
      return editor.view.state.doc.toString();
    };
    const timed = async (from: string, to: string) => {
      const t0 = Date.now();
      const text = edit(from, to);
      const ok = await settle(() => current?.source === text, 180_000);
      return ok ? Date.now() - t0 : -1;
    };
    loadDocument("13_gridfinity_baseplate", "", big);
    // Well into the 4×3 render (a debug app may start it a second late).
    await new Promise((r) => setTimeout(r, 3000));
    out.typed_during_render_ms = await timed("parallel(z) r: 4", "parallel(z) r: 3");
    out.last_body_edit_ms = await timed("parallel(z) r: 3", "parallel(z) r: 2.5");
    out.unchanged_ms = await timed("parallel(z) r: 2.5", "parallel(z) r: 2.5 ");
    out.status = $("status-render").textContent;
    log(`SELFTEST-CANCEL ${JSON.stringify(out)}`);
    await quit();
  } else if (bench === "selftest-chips") {
    // Selection chips (design doc §3.3) and the highlights, read back from the
    // real canvas: a clicked edge and its Parallel preview (example 03), a
    // face and its Whole feature preview, the caret's reference highlight.
    const settle = async (pred: () => boolean, ms = 8000) => {
      const end = Date.now() + ms;
      while (Date.now() < end && !pred()) await new Promise((r) => setTimeout(r, 50));
      return pred();
    };
    const vp = viewport as unknown as { draw(): void };
    // Diagnostics: GPU validation errors and console output into the log.
    const dev = (viewport.renderer.backend as unknown as { device?: EventTarget }).device;
    dev?.addEventListener("uncapturederror", (e) => log(`GPU-ERROR ${(e as unknown as { error: { message: string } }).error.message.slice(0, 300)}`));
    for (const k of ["warn", "error"] as const) {
      const orig = console[k].bind(console);
      console[k] = (...args: unknown[]) => {
        log(`CONSOLE-${k} ${args.map(String).join(" ").slice(0, 300)}`);
        orig(...args);
      };
    }
    const size = () => `${viewport.renderer.domElement.width}x${viewport.renderer.domElement.height}`;
    log(`SELFTEST-CHIPS start canvas ${size()} dpr ${devicePixelRatio}`);
    // Draw, then copy the canvas texture before it is presented.
    type Gpu = {
      context: { getCurrentTexture(): { width: number; height: number } };
      device: {
        createBuffer(d: { size: number; usage: number }): { mapAsync(m: number): Promise<void>; getMappedRange(): ArrayBuffer; destroy(): void };
        createCommandEncoder(): { copyTextureToBuffer(a: unknown, b: unknown, c: number[]): void; finish(): unknown };
        queue: { submit(c: unknown[]): void };
      };
    };
    const shot = async () => {
      await new Promise((r) => setTimeout(r, 100));
      const be = viewport.renderer.backend as unknown as Gpu;
      vp.draw();
      const tex = be.context.getCurrentTexture();
      const bpr = Math.ceil((tex.width * 4) / 256) * 256;
      const buf = be.device.createBuffer({ size: bpr * tex.height, usage: 0x0008 | 0x0001 }); // COPY_DST | MAP_READ
      const enc = be.device.createCommandEncoder();
      enc.copyTextureToBuffer({ texture: tex }, { buffer: buf, bytesPerRow: bpr }, [tex.width, tex.height]);
      be.device.queue.submit([enc.finish()]);
      await buf.mapAsync(1); // READ
      const src = new Uint8Array(buf.getMappedRange());
      const out = new Uint8Array(tex.width * tex.height * 4);
      for (let y = 0; y < tex.height; y++) out.set(src.subarray(y * bpr, y * bpr + tex.width * 4), y * tex.width * 4);
      buf.destroy();
      return out;
    };
    const changed = (a: Uint8Array, b: Uint8Array) => {
      let n = 0;
      for (let i = 0; i < a.length; i += 4) if (Math.abs(a[i] - b[i]) + Math.abs(a[i + 1] - b[i + 1]) + Math.abs(a[i + 2] - b[i + 2]) > 24) n++;
      return n;
    };
    const barRef = () => document.querySelector(".context-bar .ref")?.textContent ?? "…";
    const hint = () => document.querySelector(".context-bar .chip-hint")?.textContent ?? "";
    // Rest on a chip: what changes on the canvas, and the hint.
    const hover = async (label: string) => {
      const chip = [...document.querySelectorAll<HTMLButtonElement>(".context-bar button")].find((b) => b.textContent === label);
      const before = await shot();
      chip?.dispatchEvent(new PointerEvent("pointerenter", { pointerId: 9, pointerType: "mouse" }));
      await settle(() => hint() !== "");
      const res = { hint: hint(), pixels: changed(before, await shot()) };
      chip?.dispatchEvent(new PointerEvent("pointerleave", { pointerId: 9, pointerType: "mouse" }));
      return res;
    };
    const canvas = viewport.renderer.domElement;
    const fire = (type: string, x: number, y: number) =>
      canvas.dispatchEvent(
        new PointerEvent(type, { pointerId: 9, pointerType: "mouse", button: 0, buttons: type === "pointerup" ? 0 : 1, clientX: x, clientY: y, bubbles: true }),
      );

    // 0. Control: the readback sees a change of background colour.
    const sc = (viewport as unknown as { scene: { background: { getHex(): number; setHex(h: number): void } } }).scene;
    const bg = sc.background.getHex();
    const c0 = await shot();
    sc.background.setHex(0xff0000);
    const c1 = await shot();
    sc.background.setHex(bg);
    const control = changed(c0, c1);

    // 1. Example 03: click an edge (the bar anchors there), then Parallel.
    exampleSwitched = true;
    editor.setText(EXAMPLES["03_shelf_bracket"]);
    await settle(() => !!current?.source.includes("body bracket") && !!current.data.meta.edges?.length, 20000);
    const m3 = current!.data.meta;
    const n3 = (f: number) => m3.faces[f]?.name ?? "";
    const e3 = m3.edges!.find((e) => e.faces.map(n3).includes("l.end") && e.faces.map(n3).includes("l.side(foot.bottom)"));
    viewport.animateCamera({ elevation: -0.3, azimuth: 0.6 });
    await new Promise((r) => setTimeout(r, 1200));
    const none = await shot();
    const fr = e3 ? viewport.edgeFrame(e3.id) : null;
    if (fr) {
      const p = viewport.toClient(fr.mid);
      fire("pointermove", p.x, p.y);
      fire("pointerdown", p.x, p.y);
      fire("pointerup", p.x, p.y);
      canvas.dispatchEvent(new PointerEvent("pointerleave", { pointerId: 9, pointerType: "mouse", clientX: p.x, clientY: p.y }));
    }
    await settle(() => barRef() !== "…");
    const edge = { ref: barRef(), pixels: changed(none, await shot()) };
    const parallel = await hover("Parallel");

    // 2. The fillet demo: a face selected, then Whole feature.
    editor.setText(EXAMPLES[FILLET_DEMO]);
    await settle(() => !!current?.data.meta.edges?.length && current.source.includes("body block"));
    const meta = current!.data.meta;
    const top = meta.faces.find((f) => f.name === "b.top");
    viewport.animateCamera({ elevation: 0.5, azimuth: 0.6 });
    await new Promise((r) => setTimeout(r, 1200));
    viewport.setSelection([]);
    const plain = await shot();
    viewport.setSelection(top ? [{ kind: "face", id: top.id }] : []);
    const face = { pixels: changed(plain, await shot()) };
    const feature = await hover("Whole feature");

    // 3. Nothing selected: the caret's reference highlight (the same overlay).
    viewport.setSelection([]);
    const a = await shot();
    viewport.showReference(meta.faces.filter((f) => f.id !== top?.id).map((f) => f.id), []);
    const reference = changed(a, await shot());
    viewport.showReference([], []);

    const out = { control, edge, parallel, face, feature, reference };
    const ok = [control, edge.pixels, parallel.pixels, face.pixels, feature.pixels, reference].every((n) => n > 100) && parallel.hint !== "" && feature.hint !== "";
    log(`SELFTEST-CHIPS ${ok ? "ok" : "FAIL"} canvas ${size()} ${JSON.stringify(out)}`);
    await quit();
  } else if (bench === "selftest-progress") {
    // The render progress bar on a slow render (example 13 at 4×3): it
    // shows, its fraction only grows while the render runs, and it goes
    // once the mesh is in.
    const bar = $("render-progress");
    const big = EXAMPLES["13_gridfinity_baseplate"]
      .replace("units_x = 2", "units_x = 4")
      .replace("units_y = 2", "units_y = 3");
    const fractions: number[] = [];
    let shown = false;
    const sample = setInterval(() => {
      shown ||= bar.classList.contains("active");
      const f = Number(bar.getAttribute("aria-valuenow") ?? 0);
      if (f !== fractions[fractions.length - 1]) fractions.push(f);
    }, 20);
    loadDocument("13_gridfinity_baseplate", "", big);
    const end = Date.now() + 180_000;
    while (Date.now() < end && current?.source !== big) await new Promise((r) => setTimeout(r, 50));
    const rendered = current?.source === big;
    await new Promise((r) => setTimeout(r, 600));
    clearInterval(sample);
    // the startup render may have left the (hidden) bar full until this one reset it
    if (fractions[0] === 100) fractions.shift();
    const out = {
      rendered,
      shown,
      steps: fractions.length,
      monotone: fractions.every((f, i) => i === 0 || f >= fractions[i - 1]),
      fractions: fractions.join(","),
      hidden_after: !bar.classList.contains("active"),
    };
    log(`SELFTEST-PROGRESS ${JSON.stringify(out)}`);
    await quit();
  } else if (bench === "selftest-push") {
    // `push` and body moves (spec §13) through the real UI and evaluator: a
    // chamfer face (no literal of its own) dragged out appends `push`, a
    // second drag edits that push, then the body's x arrow appends `move`
    // and its z ring appends `rotate`; undo restores the text.
    const settle = async (pred: () => boolean, ms = 10000) => {
      const end = Date.now() + ms;
      while (Date.now() < end && !pred()) await new Promise((r) => setTimeout(r, 50));
      return pred();
    };
    const canvas = viewport.renderer.domElement;
    const fire = (type: string, p: { x: number; y: number }) =>
      canvas.dispatchEvent(
        new PointerEvent(type, { pointerId: 13, pointerType: "mouse", button: 0, buttons: type === "pointerup" ? 0 : 1, clientX: p.x, clientY: p.y, bubbles: true }),
      );
    const drag = async (from: { x: number; y: number }, to: { x: number; y: number }) => {
      fire("pointerdown", from);
      for (let i = 1; i <= 8; i++) {
        fire("pointermove", { x: from.x + ((to.x - from.x) * i) / 8, y: from.y + ((to.y - from.y) * i) / 8 });
        await new Promise((r) => setTimeout(r, 80));
      }
      const hud = document.getElementById("hud")?.textContent;
      fire("pointerup", to);
      return hud;
    };
    const P = (x: number, y: number, z: number) => viewport.toClient(new Vector3(x, y, z));
    const doc = () => editor.view.state.doc.toString();
    const line = (re: RegExp) => doc().split("\n").find((l) => re.test(l))?.trim();
    const out: Record<string, unknown> = {};
    const src = "makeshift 0.1\n\nbody block\n  b = box size: (40, 30, 20)\n  chamfer edge(b.top, b.front) d: 4\n";
    exampleSwitched = true;
    editor.setText(src);
    await settle(() => current?.source === src);
    const ch = current?.data.meta.faces.find((f) => f.push);
    out.push_ref = ch?.push?.reference;
    // the chamfer face's middle, pulled 3 mm along its normal
    const n = new Vector3(0, -1, 1).normalize();
    const mid = new Vector3(0, -13, 18);
    out.push_hud = await drag(P(mid.x, mid.y, mid.z), viewport.toClient(mid.clone().addScaledVector(n, 3)));
    await settle(() => /push /.test(doc()) && current?.source === doc());
    out.push_line = line(/push /);
    out.binding = line(/chamfer1 = /);
    // the pushed face edits its push now
    const pushed = current?.data.meta.faces.find((f) => f.edit?.remove);
    out.repush_draggable = !!pushed;
    const mid2 = mid.clone().addScaledVector(n, 3);
    const before2 = doc();
    out.repush_hud = await drag(viewport.toClient(mid2), viewport.toClient(mid2.clone().addScaledVector(n, 2)));
    await settle(() => doc() !== before2 && current?.source === doc());
    out.repush_line = line(/push /);
    // the body: select it, drag the x arrow 10 mm
    viewport.setSelection([{ kind: "body", name: "block" }]);
    await new Promise((r) => setTimeout(r, 100));
    out.gizmo = bodyGizmo.selectedBody;
    const box = viewport.bodyBox("block")!;
    const c = box.getCenter(new Vector3());
    const arrow = 0.6 * 70 * viewport.mmPerPx();
    const before3 = doc();
    out.move_hud = await drag(P(c.x + arrow, c.y, c.z), P(c.x + arrow + 10, c.y, c.z));
    await settle(() => doc() !== before3 && current?.source === doc());
    out.move_line = line(/move by/);
    // the z ring: a quarter turn by eye, snapped to 15°
    viewport.setSelection([{ kind: "body", name: "block" }]);
    await new Promise((r) => setTimeout(r, 100));
    const box2 = viewport.bodyBox("block")!;
    const c2 = box2.getCenter(new Vector3());
    const corners = [box2.min, box2.max].flatMap((a) => [box2.min, box2.max].map((b) => Math.hypot(a.x, b.y)));
    const r = Math.max(...corners) * 1.12 + 2;
    const before4 = doc();
    // from 45° (away from the x and y rings) a quarter turn on
    fire("pointerdown", P(r * Math.SQRT1_2, r * Math.SQRT1_2, c2.z));
    for (let i = 1; i <= 8; i++) {
      const a = Math.PI / 4 + ((Math.PI / 2) * i) / 8;
      fire("pointermove", P(r * Math.cos(a), r * Math.sin(a), c2.z));
      await new Promise((res) => setTimeout(res, 80));
    }
    out.rotate_hud = document.getElementById("hud")?.textContent;
    fire("pointerup", P(-r * Math.SQRT1_2, r * Math.SQRT1_2, c2.z));
    await settle(() => doc() !== before4 && current?.source === doc());
    out.rotate_line = line(/rotate axis/);
    // four undos: back to the start
    const mac = /Mac|iPhone|iPad/.test(navigator.platform);
    for (let i = 0; i < 4; i++) {
      editor.view.focus();
      editor.view.contentDOM.dispatchEvent(
        new KeyboardEvent("keydown", { key: "z", code: "KeyZ", keyCode: 90, metaKey: mac, ctrlKey: !mac, bubbles: true, cancelable: true }),
      );
    }
    out.undo_restored = doc() === src;
    log(`SELFTEST-PUSH ${JSON.stringify(out)}`);
    await quit();
  } else if (bench === "selftest-editor") {
    // Editor services end to end (spec §13): rename (and a refused one),
    // formatting of a GUI-written edit as one undo step, the Parameters
    // drawer, delete a feature with its uses marked and the error located in
    // the model, then "delete dependants".
    const settle = async (pred: () => boolean, ms = 20000) => {
      const end = Date.now() + ms;
      while (Date.now() < end && !pred()) await new Promise((r) => setTimeout(r, 50));
      return pred();
    };
    const doc = () => editor.view.state.doc.toString();
    const mac = /Mac|iPhone|iPad/.test(navigator.platform);
    const out: Record<string, unknown> = {};
    const src =
      "makeshift 0.1\n\n## Plate thickness\nparam t = 3mm min: 1mm max: 10mm\n\nbody plate\n" +
      "  w = 40\n  b = box size: (w, 30, t)\n  fillet b.top.edges r: 1\n\nexport plate\n";
    loadDocument("selftest", "", src);
    out.rendered = await settle(() => current?.source === src);
    const key = (init: KeyboardEventInit) =>
      editor.view.contentDOM.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init }));
    // rename b → base (F2, type, Enter)
    editor.view.focus();
    editor.view.dispatch({ selection: { anchor: src.indexOf("b = box") } });
    key({ key: "F2", code: "F2" });
    const input = () => document.querySelector<HTMLInputElement>(".rename-box input");
    await settle(() => !!input());
    out.rename_prefill = input()?.value;
    const type = (v: string) => {
      input()!.value = v;
      input()!.dispatchEvent(new Event("input"));
      input()!.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    };
    type("base");
    out.renamed = await settle(() => doc().includes("base = box") && doc().includes("fillet base.top.edges"));
    // a conflicting name is refused with a message
    editor.view.dispatch({ selection: { anchor: doc().indexOf("base = box") } });
    key({ key: "F2", code: "F2" });
    await settle(() => !!input());
    type("w");
    await settle(() => !!document.querySelector(".rename-box.error"));
    out.rename_refused = document.querySelector(".rename-message")?.textContent;
    input()?.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    out.unchanged_after_refusal = doc().includes("base = box");
    // a sloppy GUI edit is formatted in the same transaction; one undo restores
    const before = doc();
    const at = before.indexOf("box size: (w, 30, t)");
    await editor.applyChanges([{ from: at, to: at + "box size: (w, 30, t)".length, insert: "box size:(w,32,t)" }]);
    out.formatted = doc().includes("box size: (w, 32, t)");
    undo(editor.view);
    out.one_undo = doc() === before;
    // the Parameters drawer: a doc'd param with a slider; setting it rewrites the literal
    $("params").click();
    const slider = () => document.querySelector<HTMLInputElement>(".params-row input[type=range]");
    await settle(() => !!slider());
    out.param_doc = document.querySelector(".params-doc")?.textContent;
    out.param_value = document.querySelector(".params-value")?.textContent;
    await settle(() => current?.source === doc());
    slider()!.value = "5";
    slider()!.dispatchEvent(new Event("input"));
    slider()!.dispatchEvent(new Event("change"));
    out.param_committed = await settle(() => doc().includes("param t = 5mm min: 1mm max: 10mm"));
    $("params").click();
    out.rendered_after_param = await settle(() => current?.source === doc());
    // delete the `base` feature: its use in the fillet is marked, the error is located
    editor.view.focus();
    editor.view.dispatch({ selection: { anchor: doc().indexOf("base = box") + 3 } });
    key({ key: "Backspace", code: "Backspace", metaKey: mac, ctrlKey: !mac, shiftKey: true });
    out.deleted = await settle(() => !doc().includes("base = box"));
    out.fix_button = await settle(() => !!document.querySelector(".cm-diag-fix"));
    out.error_status = await settle(() => statusRender.classList.contains("error") && /shown in red/.test(statusRender.textContent ?? ""));
    out.status_after_delete = statusRender.textContent;
    document.querySelector<HTMLElement>(".cm-diag-text")?.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true }));
    out.status_after_click = statusRender.textContent;
    document.querySelector<HTMLElement>(".cm-diag-fix")?.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true }));
    out.dependants_deleted = await settle(() => !doc().includes("fillet"));
    out.final_ok = await settle(() => current?.source === doc() && !statusRender.classList.contains("error"));
    out.final_text = doc();
    log(`SELFTEST-EDITOR ${JSON.stringify(out)}`);
    await quit();
  } else if (bench === "selftest-intents" || bench === "selftest-clippy") {
    // The Simplify panel end to end (ADR 0003): a part as the viewport draws
    // it gets its intents after the render; a near miss previews on hover;
    // Apply rewrites the text in one undo step; the list follows.
    // `selftest-clippy` runs the same with the easter-egg look.
    const settle = async (pred: () => boolean, ms = 30000) => {
      const end = Date.now() + ms;
      while (Date.now() < end && !pred()) await new Promise((r) => setTimeout(r, 50));
      return pred();
    };
    const doc = () => editor.view.state.doc.toString();
    const out: Record<string, unknown> = {};
    await eggs;
    intentsPanel.setLook(bench === "selftest-clippy" ? "clippy" : "panel");
    out.look = bench === "selftest-clippy" ? "clippy" : "panel";
    const src =
      "makeshift 0.1\n\nsketch sketch1 on: xy\n  rect at: (0, -2.5) size: (50, 115)\n\nbody body1\n" +
      "  extrude1 = extrude sketch1 by: 25\n  sketch sketch2 on: extrude1.end\n" +
      "    l1 = line from: (-4, 33) to: (5, 33)\n    l2 = line from: l1.end to: (11, 27)\n" +
      "    l3 = line from: l2.end to: (11, 18)\n    l4 = line from: l3.end to: (5, 13)\n" +
      "    l5 = line from: l4.end to: (-3, 13)\n    l6 = line from: l5.end to: (-10, 18)\n" +
      "    l7 = line from: l6.end to: (-10, 27)\n    l8 = line from: l7.end to: l1.start\n" +
      "  cut sketch2 depth: through\n  sketch sketch3 on: extrude1.end\n    rect at: (0, -42.5) size: (50, 35)\n" +
      "  extrude sketch3 by: 75\n";
    const badge = () => document.querySelector<HTMLElement>("#simplify .badge");
    const badgeText = () => (badge()?.hidden ? "" : (badge()?.textContent ?? ""));
    loadDocument("stand", "", src);
    out.rendered = await settle(() => current?.source === src);
    out.badge = (await settle(() => badgeText() === "2")) ? "2" : badgeText();
    $("simplify").click();
    const rows = () => [...document.querySelectorAll<HTMLElement>(".intents-panel .intent-row")];
    await settle(() => rows().length > 0);
    out.cards = document.querySelectorAll(".intents-panel .intent").length;
    out.rows = rows().map((r) => ({
      id: r.dataset.id,
      title: r.querySelector(".intent-title")?.textContent,
      chip: r.querySelector(".intent-chip")?.textContent,
      code: r.querySelector(".intent-code")?.textContent ?? null,
    }));
    // hover the octagon: its lines are highlighted, the viewport previews it
    const octagon = rows().find((r) => r.dataset.id?.startsWith("regular-polygon"))!;
    octagon.dispatchEvent(new PointerEvent("pointerenter", { pointerType: "mouse" }));
    out.highlighted = await settle(() => !!document.querySelector(".cm-feature"));
    out.preview_shown = await settle(() => viewport.isPreviewing, 10000);
    log("SELFTEST-INTENTS-READY");
    await new Promise((r) => setTimeout(r, 4000)); // time for a screenshot
    octagon.dispatchEvent(new PointerEvent("pointerleave", { pointerType: "mouse" }));
    out.restored = await settle(() => !viewport.isPreviewing, 10000);
    // apply the flush rect: one edit, then the list has the octagon left
    rows()[0].querySelector<HTMLButtonElement>(".intent-apply")!.click();
    out.flush_applied = await settle(() => doc().includes("rect at: rect1.bottom.mid size: (rect1.w, 35) anchor: bottom"));
    out.binding_added = doc().includes("  rect1 = rect at: (0, -2.5) size: (50, 115)");
    out.badge_after = (await settle(() => current?.source === doc() && badgeText() === "1")) ? "1" : badgeText();
    // apply the octagon
    await settle(() => rows().length > 0 && !!rows()[0].dataset.id?.startsWith("regular-polygon"));
    rows()[0].querySelector<HTMLButtonElement>(".intent-apply")!.click();
    out.octagon_applied = await settle(() => doc().includes("polygon sides: 8 at: (0.5, 23) d: 20 across: flats angle: 22.5deg"));
    out.badge_final = (await settle(() => current?.source === doc() && badgeText() === "")) ? "" : badgeText();
    out.empty_text = await settle(() => !!document.querySelector(".intents-empty"));
    // one undo per accepted intent
    undo(editor.view);
    undo(editor.view);
    out.undone = doc() === src;
    out.final_text = doc();
    log(`SELFTEST-INTENTS ${JSON.stringify(out)}`);
    await quit();
  } else if (bench === "selftest-fix") {
    // The Fix panel end to end (spec §16.6): a thin fdm wall gets a
    // `thicken` remedy after the render; hover highlights what it is
    // about; Apply rewrites the text in one undo step; then nothing is left
    // to fix and the button goes once the panel closes.
    const settle = async (pred: () => boolean, ms = 30000) => {
      const end = Date.now() + ms;
      while (Date.now() < end && !pred()) await new Promise((r) => setTimeout(r, 50));
      return pred();
    };
    const doc = () => editor.view.state.doc.toString();
    const out: Record<string, unknown> = {};
    const src =
      "makeshift 0.1\n\nprinter = fdm\n\nparam wall = 0.8mm\n\nbody plate\n  box size: (30, 20, wall)\n\n" +
      "make plate with: printer\n";
    const button = $("fix");
    const badge = () => button.querySelector<HTMLElement>(".badge");
    loadDocument("plate", "", src);
    out.rendered = await settle(() => current?.source === src);
    out.button_shown = await settle(() => !button.hidden);
    out.badge = badge()?.hidden ? "" : badge()?.textContent;
    button.click();
    const rows = () => [...document.querySelectorAll<HTMLElement>(".fix-panel .intent-row")];
    await settle(() => rows().length > 0);
    out.rule = document.querySelector(".fix-panel .fix-rule")?.textContent;
    out.rows = rows().map((r) => ({
      id: r.dataset.id,
      title: r.querySelector(".intent-title")?.textContent,
      chip: r.querySelector(".intent-chip")?.textContent,
      code: r.querySelector(".intent-code")?.textContent ?? null,
    }));
    const thicken = rows().find((r) => r.dataset.id?.startsWith("thicken"))!;
    thicken.dispatchEvent(new PointerEvent("pointerenter", { pointerType: "mouse" }));
    out.highlighted = await settle(() => !!document.querySelector(".cm-feature"));
    log("SELFTEST-FIX-READY");
    await new Promise((r) => setTimeout(r, 4000)); // time for a screenshot
    thicken.dispatchEvent(new PointerEvent("pointerleave", { pointerType: "mouse" }));
    thicken.querySelector<HTMLButtonElement>(".intent-apply")!.click();
    out.applied = await settle(() => doc().includes("param wall = 1.2mm for: printer\n"));
    out.empty_text = await settle(() => current?.source === doc() && !!document.querySelector(".fix-panel .intents-empty"));
    button.click();
    out.button_hidden = button.hidden;
    undo(editor.view);
    out.undone = doc() === src;
    out.final_text = doc();
    log(`SELFTEST-FIX ${JSON.stringify(out)}`);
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
