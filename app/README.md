# makeshift app

Tauri 2 shell with a CodeMirror 6 editor (left) and a three.js viewport
(right). The text is the source of truth: edits are debounced (150 ms),
sent to the Rust side's `render` command, and the returned mesh replaces the
one in the viewport. Dragging an editable face in the viewport rewrites a
number in the text.

`render` (`src-tauri/src/model.rs`) runs `makeshift-eval` on the OCCT kernel
on a worker thread, one evaluation at a time. A request that is no longer the
newest when its turn comes is skipped (`meta.stale`), so a slow part (06_knob,
about 1 s) never queues up a backlog while you type. The payload carries a
face table: each B-rep face's generator reference (`plate.end`), the span of
the feature that made it, and, when a single literal drives it, the push/pull
edit (`makeshift_eval::provenance`, spec §13). macOS only for now: on iOS the
kernel is not built yet, and `render` returns a diagnostic saying so. See
[`docs/research/ui-spike.md`](../docs/research/ui-spike.md) for the spike's
findings.

## Run

Needs Node 20+ and Rust (`export PATH=/opt/homebrew/opt/rustup/bin:$PATH`).

```sh
cd app
npm install
npm run tauri dev        # dev app with hot reload
npm run tauri build      # release bundle: src-tauri/target/release/bundle/macos/makeshift.app
```

`src-tauri` is a standalone crate with its own `[workspace]`, so
`cargo test --workspace` at the root does not build Tauri. Cargo output goes
to `src-tauri/target/` (gitignored). For desktop builds you can redirect it
with `CARGO_TARGET_DIR=../target/app`, but don't for iOS: the Xcode build
phase does not see that variable, and the CLI then looks for the static
library in the wrong place. (The spike's measured builds used
`CARGO_TARGET_DIR=../target/app`.) On small machines, set
`CARGO_BUILD_JOBS=4`.

Other scripts:

```sh
npm run build            # typecheck + Vite build into dist/
npm test                 # frontend unit tests (vitest)
(cd src-tauri && cargo test)   # Rust: face table, renderer, export, payload encoding (needs OCCT)
npm run dev              # frontend only, in a browser (fixed fallback cube, no IPC)
```

## Using it

- Pick an example with File → Open Example (three demos, then the corpus
  in `examples/`), or open a `.shift` file with File → Open… (⌘O).
- **Save** (⌘S) writes back to the opened or last saved file; for an example
  it asks where, like **Save As…** (⇧⌘S). The Rust side
  keeps the current path, so the webview never chooses where to write, and
  writes go through a temporary file and a rename. A `•` in the toolbar and
  window title marks unsaved changes. There is no prompt about unsaved
  changes when opening another file or quitting yet.
- **Export…** (⇧⌘E, also File → Export…) writes the model to a `.3mf`,
  `.stl` or `.step` file, like `makeshift render -o FILE`: every exported
  body in its export orientation, at print tessellation (STEP from the
  B-rep). A file with errors is not
  exported.
- Hovering a face shows its reference in the status bar, and either "drag to
  edit" or why it is not draggable yet. Clicking a face highlights the
  feature that made it in the editor.
- Draggable faces (spec §13): an extrude's `.end` / `.start` edits `by:`, a
  blind cut's floor edits `depth:`, a box face edits its `size:` component
  and `at:` (inserting `at:` if missing) so the opposite face stays put, a
  cylinder's `top` / `bottom` / `side` and a sphere edit `h:` / `d:` / `r:`.
  The number must be a literal or a bare `param` name (`by: 12mm` or
  `by: h`, which edits the param's default; `by: 2 * h` is read-only), and
  the feature must run once (not in a loop or a macro called several
  times). A non-symmetric extrude's `.start` sits on
  its sketch plane, so dragging it makes the extrude thicker at the `.end`.
  A side swept from a sketch `rect` edits its `size:` (and `at:`), a
  circle's side its `d:` / `r:`, a `line`'s side its two points. Any other
  planar face appends
  `push <ref> by: <d>` to its body; dragging it again edits that push (0
  removes it). With two or more faces selected, dragging one of them
  moves them all by the same distance, each along its own normal, in one
  edit (one undo step); faces that are not draggable stay put, and faces
  one number drives share that number's change. A selected body (double-click anywhere on it) shows
  a gizmo: arrows and a bed square append or edit a trailing `move by:`,
  rings a trailing `rotate axis: angle:` (15° steps, Alt for 0.1°; the
  rings sit on the world axes through the origin, which `rotate` turns
  about).
- Selecting faces shows **Whole feature** / **Edges between** chips; edges
  show the fillet/chamfer bar with **Loop**, **Parallel** and **Whole
  feature**. Resting the pointer on a chip previews what it selects.
- Sketch tools (strip on the viewport): Select (V), Line (L), Rectangle
  (R), Circle (C), Teardrop (D: like a circle, its point up, Shift to
  point it along the drag), and xy / xz / yz datum planes. With Select, a picked
  line, arc or slot shows point handles, a rotation knob, and length /
  angle / corner labels with locks; a constrained sketch shows its degrees
  of freedom.
- On an evaluation error the last good model stays, dimmed, and the error is
  underlined in the editor with its message at the end of the line. Errors
  in independent top-level statements are all reported.
- Viewport input (Pointer Events throughout):
  - mouse: left-drag = orbit, or push/pull when it starts on an editable
    face; right/middle-drag or shift+drag = pan; wheel = zoom to cursor;
    click = select a face
  - trackpad: two-finger scroll = zoom, shift+scroll = pan, pinch = zoom
  - touch: one finger = orbit (fingers drag handles, never faces), two
    fingers = pinch-zoom and pan
  - pen: like a finger; hovering highlights faces and the status bar shows
    pressure and tilt
  - push/pull snaps the value to 0.5 mm; hold Option/Alt for 0.01 mm. Esc
    cancels. `F` fits the view.
- Undo (Cmd+Z in the editor) undoes viewport edits too: they are ordinary
  text transactions (`userEvent: "input.viewport"`). Before a viewport edit
  lands, the statements it touches are formatted (`format_touched`, spec
  §13), in the same transaction.
- **F2** renames the name under the caret everywhere it is bound or used
  (scope-correct; conflicts, keywords and built-ins are refused).
- **⇧⌘⌫** in the editor deletes the statement at the caret; **⌘⌫** or
  Delete in the viewport deletes the selected face's feature or the
  selected body. Uses of what it bound are marked in the text with a
  **delete dependants** button.
- **Fit**, **Parameters**, **Simplify**, **Fix** (only while a `make` has
  a finding with a verified fix) and **Bodies** sit at the top
  right of the viewport. **Parameters** opens the customizer: every top-level `param`
  with its `##` doc comment, as a slider, number field, picker or switch.
- On an error, the dimmed model shows where it is in red; click the
  message at the end of the line to select it and show only it.

## Benchmark

Headless-ish from a terminal (or `?bench=1` in a browser):

```sh
MAKESHIFT_BENCH=1 src-tauri/target/release/bundle/macos/makeshift.app/Contents/MacOS/makeshift-app
MAKESHIFT_BENCH=webgl …   # same, with three.js forced onto its WebGL2 backend
```

It logs `[frontend] BENCH …` JSON lines (WebGPU availability, IPC latency
binary vs JSON, raycast cost, frame pacing while orbiting 100k and 1M
triangles) to stderr and quits.

## Layout

| Path | What |
|---|---|
| `src/main.ts` | wiring: edit → debounce → render → viewport; viewport buttons; File menu; `MAKESHIFT_BENCH` modes |
| `src/editor.ts` | CodeMirror setup, change tracking, viewport-driven edits |
| `src/shift-lang.ts` | `.shift` highlighting (StreamLanguage) |
| `src/viewport.ts` | three.js scene, input, picking, push/pull |
| `src/camera-rig.ts` | Z-up orbit/pan/zoom-to-cursor math, perspective ↔ orthographic |
| `src/mesh.ts` | binary mesh payload decoder |
| `src/bridge.ts` | Tauri `invoke` wrappers |
| `src/selection.ts` | selection model (faces, edges, bodies) |
| `src/face-push.ts`, `src/prism.ts`, `src/preview-loop.ts` | push/pull text plans (literal, param, sketch dimension, `push`), the prism ghost, preview-then-commit |
| `src/edge-tool.ts`, `src/edge-ops.ts` | fillet/chamfer handle and context bar; Loop, Parallel, Whole feature, Edges between, with hover preview |
| `src/body-gizmo.ts`, `src/body-ops.ts` | body move/rotate gizmo and its `move` / `rotate` text plans |
| `src/sketch-tool.ts`, `src/sketch-text.ts` | sketching on faces, the bed and datum planes; extrude/cut from a sketch |
| `src/sketch-edit.ts`, `src/sketch-lines.ts` | line tool, point drags, rotation knobs, locks, hint settling |
| `src/sketch-snap.ts`, `src/sketch-dims.ts` | moving a sketch with centre snaps, the turn/scale text plan; typing its size |
| `src/sketch-frame.ts` | the selected sketch's frame: corners scale it, the knob turns it |
| `src/face-dims.ts`, `src/measure.ts`, `src/numbers.ts` | face and edge sizes, value rounding |
| `src/visibility.ts`, `src/bodies-menu.ts` | showing and hiding bodies |
| `src/render-progress.ts` | the render progress bar along the bottom of the window |
| `src/edit-services.ts` | wrappers of the text-only editor commands (`src-tauri/src/edit.rs`) |
| `src/rename.ts`, `src/delete-feature.ts` | F2 rename; delete a feature, marking uses and "delete dependants" |
| `src/customizer.ts` | the Parameters drawer |
| `src/intents.ts` | the Simplify panel: verified intent suggestions (ADR 0003) |
| `src/reference-layer.ts`, `reference-state.ts`, `reference-view.ts`, `heat-ramp.ts`, `section-outline.ts`, `worst-regions.ts`, `reference-inspect.ts` | the reference layer (reverse engineering, concept §3.13): ghost, deviation heatmap, section view, Alt-inspect; pure modules tested, `reference_view` command in `src-tauri/src/reference_view.rs` |
| `src/remedies.ts` | the Fix panel: verified remedies for a `make`'s design-rule findings (spec §16.6) |
| `src/error-locate.ts` | where a diagnostic is in the last good model |
| `src/selftest-lines.ts`, `src/selftest-text.ts` | the `selftest-lines` and `selftest-text` bench modes |
| `src/text-box.ts`, `src/text-edit.ts` | a picked text's box and bar (string, font, size, corner scaling) and their text plans |
| `src/freehand.ts` | the Freehand tool's suggestion chip and stroke helpers (ADR 0005); recognition is the `freehand` command (`makeshift-freehand`) |
| `src/examples.ts` | example picker sources (demos and the corpus) |
| `src/bench.ts` | spike measurements |
| `src/pointer-log.ts` | logs pen/touch Pointer Events (pressure, tilt, hover) |
| `scripts/with-xcode.sh` | runs iOS tooling against full Xcode without xcode-select |
| `src-tauri/gen/apple/` | generated Xcode project (`tauri ios init`) |
| `src-tauri/src/lib.rs` | Tauri commands |
| `src-tauri/src/model.rs` | the renderer: `makeshift-eval` on OCCT → mesh, face/edge tables, sketch rows, reference commands |
| `src-tauri/src/edit.rs` | rename, delete, range formatting and params on the syntax tree (UTF-16 offsets) |
| `src-tauri/src/files.rs`, `src-tauri/src/export.rs` | New / Open / Save; Export to `.3mf`, `.stl` or `.step` |
| `src-tauri/src/mesh.rs`, `src-tauri/src/bench_mesh.rs` | mesh type and binary encoding; the benchmarks' synthetic torus |

## iPadOS (simulator)

Needs full Xcode, the Rust targets `aarch64-apple-ios` and
`aarch64-apple-ios-sim`, and Homebrew `cocoapods`; `tauri ios init`
installs `xcodegen` and `libimobiledevice` itself. The Xcode project is
generated in `src-tauri/gen/apple` (already done; rerun
`npx tauri ios init --ci` after changing the identifier or the plugins).

If `xcode-select` points at the Command Line Tools, wrap every iOS command
in `scripts/with-xcode.sh`. It puts `xcodebuild`/`xcrun` shims with
`DEVELOPER_DIR` on PATH, since Tauri's tooling drops `DEVELOPER_DIR` from
the environment:

```sh
scripts/with-xcode.sh npx tauri ios build --target aarch64-sim --ci   # release, frontend embedded
export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
xcrun simctl boot "iPad Pro 13-inch (M5)"
xcrun simctl install booted src-tauri/gen/apple/build/arm64-sim/makeshift.app
SIMCTL_CHILD_MAKESHIFT_BENCH=lite xcrun simctl launch booted com.cedrichaase.makeshift
cat "$(xcrun simctl get_app_container booted com.cedrichaase.makeshift data)/tmp/makeshift.log"
```

- A `--debug` build loads the dev server (`devUrl`, port 1420), so it shows a
  blank page unless `npm run dev` is running. Use `tauri ios dev` for that
  workflow, or a release build.
- stderr does not reach `simctl launch --console`. On iOS the `log` command
  also appends to `tmp/makeshift.log` in the app container.
- Bench modes (`SIMCTL_CHILD_MAKESHIFT_BENCH=…`, or `MAKESHIFT_BENCH` on
  desktop): `1` (full), `lite` (no 1M mesh), `webgl`, `idle`, `100k` (orbit),
  `selftest` (drags the extrude demo's cap 6 mm down and then 7 mm up,
  checks the ghost shows the candidate both ways, the `by:` rewrite and the
  new geometry, then Cmd+Z), `selftest-fillet` (clicks a box edge,
  drags its handle, checks the appended `fillet`, toggles to `chamfer`,
  undoes both), `selftest-sketch` (cuts a rectangle into a face, extrudes a
  circle from the bed), `selftest-move` (drags a sketch onto a face's
  centre and another onto its centre line, then deletes one with Backspace),
  `selftest-snap` (drags a sketch flush with a face edge, onto a quarter
  line and into the mirror of an identical one, then moves a cut by its
  knob into the mirror of another cut),
  `selftest-frame` (turns a sketch with its frame's knob, scales it by a
  corner, double-clicks the knob for a quarter turn), `selftest-lines` (draws and
  closes a triangle with the line tool, locks, drags and rotates, unlocks,
  draws on xz), `selftest-push` (pushes a chamfer face and re-pushes it,
  then moves and rotates the body with the gizmo, and undoes),
  `selftest-visibility` (example
  13's `cells` hidden by default, shown by its gutter eye, ghosted under
  the caret, menu presets), `selftest-editor` (F2 rename and a refused
  one, a GUI edit formatted in one undo step, the Parameters slider, ⇧⌘⌫
  delete with the error shown in red and "delete dependants"),
  `selftest-cancel` (example 13 at 4 × 3: types during the first render,
  then edits the last body; add `MAKESHIFT_TRACE=1` to see each render's
  cache counters, cancelled ones included), `selftest-intents` (the Simplify
  panel on a viewport-drawn stand: the badge, a near miss previewed on
  hover, two suggestions applied and undone; `selftest-clippy` runs it
  with the `Clippy=1` easter-egg look), `selftest-fix` (the Fix panel on
  a thin fdm wall: the button and badge, the highlight on hover, the
  `thicken` remedy applied and undone), `selftest-progress` (example
  13 at 4 × 3: the progress bar shows, only grows, and goes),
  `selftest-chips` (clicks an edge of example 03 and rests on Parallel,
  selects a face and rests on Whole feature, shows a caret reference: each
  highlight read back from the real canvas),
  `selftest-svg` (example 14 finds its `emblem.svg`; an imported `svg` is
  moved and extruded from the bed, and cut into a face in sketch mode),
  `selftest-freehand` (a rough right triangle on a face picked from the
  chip, a rough circle on the bed held at its end, a rough rect dropped
  with Esc), `selftest-text` (places a text by dragging its height on the
  bed, types a string with quotes and braces, picks a font from the list,
  types a size, scales it by a corner, double-clicks it), and
  `layout` (touch, scroll and
  keyboard checks). The IPC and viewport benchmarks use a synthetic torus
  from the `bench_mesh` command, not the evaluator.

## iPadOS (device)

The bundle id is `com.cedrichaase.makeshift`, signed with Cedric's
personal team (`bundle.iOS.developmentTeam = "355XP8YW89"`). Once per
machine and device:

- Xcode → Settings → Accounts: the Apple ID, then Manage Certificates →
  `+` → Apple Development. If `security find-identity -v -p codesigning`
  still lists no valid identity, the login keychain lacks Apple's
  `AppleWWDRCAG3.cer` intermediate (from apple.com/certificateauthority).
- The iPad: trust the Mac, Developer Mode on (Settings → Privacy &
  Security), `xcrun devicectl manage pair --device <UDID>`.
- The first provisioning profile: `tauri ios build` archives for a generic
  device, so it can't register the iPad with the team. One `xcodebuild`
  run aimed at the device does; it then stops at the Rust phase, which only
  runs under the Tauri CLI, and that's fine:

  ```sh
  scripts/with-xcode.sh xcodebuild -project src-tauri/gen/apple/makeshift-app.xcodeproj \
    -scheme makeshift-app_iOS -configuration release -destination id=<UDID> \
    -allowProvisioningUpdates -allowProvisioningDeviceRegistration build
  ```
- After the first install: Settings → General → VPN & Device Management →
  the developer → Trust.

Then:

```sh
xcrun devicectl list devices                                   # the UDID
scripts/with-xcode.sh npx tauri ios build --target aarch64 --export-method debugging --ci
xcrun devicectl device install app --device <UDID> src-tauri/gen/apple/build/arm64/makeshift.ipa
xcrun devicectl device process launch --device <UDID> com.cedrichaase.makeshift
```

A personal team's profiles last 7 days: after that the app won't launch
until it is built and installed again.
