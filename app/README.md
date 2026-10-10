# makeshift app (UI spike)

Tauri 2 shell with a CodeMirror 6 editor (left) and a three.js viewport
(right). The text is the source of truth: edits are debounced (150 ms),
sent to the Rust side's `render` command, and the returned mesh replaces the
one in the viewport. Dragging an editable face in the viewport rewrites a
number in the text.

The renderer is a **stub** (`src-tauri/src/stub.rs`) until the evaluator and
kernel exist. It understands `box size: (x, y, z)`, `extrude … by: n` and the
directives `# stub: stl <name>` (loads `target/kernel/spike/<name>.stl`)
and `# stub: dense <triangles>` (a test torus). See
[`docs/research/ui-spike.md`](../docs/research/ui-spike.md) for the findings.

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
(cd src-tauri && cargo test)   # Rust: stub renderer, payload encoding
npm run dev              # frontend only, in a browser (fixed fallback cube, no IPC)
```

## Using it

- Pick an example from the toolbar. *Box* and *Extrude* have editable faces.
- Viewport input (Pointer Events throughout):
  - mouse: left-drag = orbit, or push/pull when it starts on an editable
    face; right/middle-drag or shift+drag = pan; wheel = zoom to cursor;
    click = select a face
  - trackpad: two-finger scroll = orbit, shift+scroll = pan, pinch = zoom
  - touch: one finger = orbit / push-pull, two fingers = pinch-zoom and pan
  - pen: like a finger; hovering highlights faces and the status bar shows
    pressure and tilt
  - push/pull snaps the value to 0.5 mm; hold Option/Alt for 0.01 mm. Esc
    cancels. `F` fits the view.
- Undo (Cmd+Z in the editor) undoes viewport edits too: they are ordinary
  text transactions (`userEvent: "input.viewport"`).

## Benchmark

The toolbar's *Benchmark* button, or headless-ish from a terminal:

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
| `src/main.ts` | wiring: edit → debounce → render → viewport; toolbar |
| `src/editor.ts` | CodeMirror setup, change tracking, viewport-driven edits |
| `src/shift-lang.ts` | `.shift` highlighting (StreamLanguage) |
| `src/viewport.ts` | three.js scene, input, picking, push/pull |
| `src/camera-rig.ts` | Z-up orbit/pan/zoom-to-cursor math |
| `src/mesh.ts` | binary mesh payload decoder |
| `src/bridge.ts` | Tauri `invoke` wrappers |
| `src/bench.ts` | spike measurements |
| `src/pointer-log.ts` | logs pen/touch Pointer Events (pressure, tilt, hover) |
| `scripts/with-xcode.sh` | runs iOS tooling against full Xcode without xcode-select |
| `src-tauri/gen/apple/` | generated Xcode project (`tauri ios init`) |
| `src-tauri/src/mesh.rs` | mesh type and binary encoding |
| `src-tauri/src/stub.rs` | stub renderer + fake face → source-span map |
| `src-tauri/src/lib.rs` | Tauri commands |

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
SIMCTL_CHILD_MAKESHIFT_BENCH=lite xcrun simctl launch booted org.makeshift.app
cat "$(xcrun simctl get_app_container booted org.makeshift.app data)/tmp/makeshift.log"
```

- A `--debug` build loads the dev server (`devUrl`, port 1420), so it shows a
  blank page unless `npm run dev` is running. Use `tauri ios dev` for that
  workflow, or a release build.
- stderr does not reach `simctl launch --console`. On iOS the `log` command
  also appends to `tmp/makeshift.log` in the app container.
- Bench modes (`SIMCTL_CHILD_MAKESHIFT_BENCH=…`, or `MAKESHIFT_BENCH` on
  desktop): `1` (full), `lite` (no 1M mesh), `webgl`, `idle`, `100k` (orbit),
  `selftest` (synthetic push/pull drag), and `layout` (touch, scroll and
  keyboard checks).
- Real devices need a signing team (`bundle.iOS.developmentTeam` or
  `APPLE_DEVELOPMENT_TEAM`). See the research note.
