# UI framework spike: Tauri 2 + CodeMirror 6 + three.js

Status: spike done (2026-10-11). Code in [`app/`](../../app/), how to run it in
[`app/README.md`](../../app/README.md).

**Recommendation:**
- **Desktop (macOS): go.** Every functional goal of the spike works
  end to end, and the numbers leave a lot of headroom.
- **iPadOS: provisional go.** It builds, launches and works in the
  simulator. A final go needs one session on a real iPad with a Pencil
  (criteria in §8).
- **Linux:** not tested; a known risk (§7).

## 1. Stack and why

| Layer | Choice | Why |
|---|---|---|
| Shell | **Tauri 2** (Rust) | The backend is Rust anyway (`crates/*`), so the evaluator and kernel link straight into the app with no extra process and no FFI layer. The bundle is small (3.3 MiB .app). Tauri 2 supports iOS. The system webview means no bundled Chromium. |
| Frontend | **Vanilla TypeScript + Vite** | Both heavy parts are imperative engines with their own state: CodeMirror owns the document, three.js owns the scene. A reactive framework would only wrap them. The remaining UI (toolbar, status bar, splitter) is about 50 lines. Revisit Solid when the property panels and customizer UI arrive. Solid is a better fit than React for fine-grained updates next to a 60 fps canvas. |
| Editor | **CodeMirror 6** | Its transactions are exactly the "GUI edits the text" primitive. `ChangeSet.mapPos` maps stale source spans, history makes undo text undo, and it works with touch on iOS. |
| Highlighting | `StreamLanguage` (lexer level) | Structure-aware features (diagnostics, folding, rename) should come from `makeshift-syntax` through a language server, not from a second grammar in Lezer that would drift from the real one. |
| 3D | **three.js r186, `WebGPURenderer`** | One API. It uses WebGPU where an adapter exists and falls back to its WebGL2 backend automatically (verified both ways, §4). |

## 2. What was built

- **Split view:** CodeMirror on the left, three.js on the right, with a
  draggable divider. Highlighting covers keywords, `name:` labels, `name =`
  bindings, feature commands, numbers with a separately coloured unit
  (`20` `mm`), strings, `#` and `##` doc comments, and `.member` references.
- **Viewport:**
  - Z-up camera rig (orbit, pan, zoom to cursor) and a 220 × 220 mm print
    bed with a 10 mm grid and axes. Renders on demand only (no idle frames).
  - All input goes through **Pointer Events**:
    - mouse: left = orbit or push/pull, right/middle/shift = pan, wheel = zoom
    - trackpad: scroll = orbit, shift = pan, pinch = zoom through ctrl+wheel
      or WebKit `GestureEvent`
    - touch: one finger = orbit or push/pull, two fingers = pinch-zoom plus pan
    - pen: like touch, and hover highlights faces
  - Face picking by raycast, with hover and selection overlays. Faces come
    from per-triangle face ids in the payload, standing in for the kernel's
    history map.
- **Backend:**
  - `render(source) -> binary mesh`, stubbed in
    `app/src-tauri/src/stub.rs`. It understands `box size: (x, y, z)`,
    `extrude … by: n`, `# stub: stl <name>` (loads the kernel spike's
    `target/kernel/spike/*.stl` and recovers planar faces by edge adjacency
    plus normal) and `# stub: dense <n>` (a torus for performance tests).
  - Pipeline: edit → 150 ms debounce → render → viewport. Responses are
    latest-wins: a stale response is dropped. Errors dim the last good
    mesh instead of blanking it (spec §13).
- **Bidirectional prototype (spec §13):**
  - Dragging `b.top` (or `b.right`/`b.back`, or an extrude's `l.end`)
    previews the face moving along its normal. The value snaps to 0.5 mm;
    Alt gives 0.01 mm rounding.
  - On release, only the numeric literal is rewritten (the unit suffix is
    left alone), as a CodeMirror transaction with `userEvent:
    "input.viewport"`. It is undoable and flashes the edited text, and the
    re-render runs immediately instead of after the debounce.
  - The face → source span comes from the Rust side as **UTF-16 offsets**
    into the exact source that was rendered. The frontend tracks a
    `ChangeSet` for every in-flight render and maps the span onto the live
    document. If the user typed inside the literal in the meantime, the
    edit is refused. Unit tests cover this.
- **Tests:**
  - 9 Rust unit tests: payload layout, spans, UTF-16, the box, the torus,
    STL face recovery.
  - 10 vitest tests: payload round trip, rounding and formatting,
    span mapping and refusal, the tokenizer.
  - A `selftest` mode that drives a synthetic pointer drag on the real app
    (below).

## 3. IPC design

`render` returns a `tauri::ipc::Response` holding raw bytes, which arrives in
JS as an `ArrayBuffer`. The layout (`app/src-tauri/src/mesh.rs`) is a
24-byte header, then `f32` positions, `f32` normals, `u32` indices, `u32`
face ids per triangle, and finally a small JSON trailer (face table with
names, normals and edit spans, plus diagnostics and timings). All sections
are 4-byte aligned, so the frontend wraps them in typed arrays **without
copying** and hands them to `BufferAttribute` directly. Bulk data is binary;
the small structured part is JSON, where flexibility is worth more than
speed.

Measured on macOS 26.3, M1 MacBook Air 8 GB, normal power mode:

| Mesh | Payload | Binary round trip | JSON number arrays | Rust render | Decode |
|---|---|---|---|---|---|
| box, 12 tris | 2 KB | < 1 ms (p95 1 ms) | – | – | – |
| torus, 100k tris | 2.85 MB | **6.7 ms** | 45 ms (6.7×) | 1.3 ms | < 1 ms |
| torus, 1M tris | 28.4 MB | **62 ms** | 451 ms (7.3×) | 15 ms | 2 ms |

Binary is about 7× faster, and the gap grows with mesh size. The real
evaluator should also return binary. If 1M-triangle parts become common,
send per-face meshes incrementally, or move to Tauri's `Channel` for
streaming.

Caveat: `performance.now()` is coarsened to 1 ms in WKWebView, so
sub-millisecond figures are below its resolution.

## 4. Measurements (desktop, macOS)

Release build (`npm run tauri build`; LTO, `opt-level = "s"`, stripped).
Runs: `MAKESHIFT_BENCH=1|webgl|idle|100k|selftest|layout <app binary>`.
The app logs `[frontend] BENCH …` JSON to stderr and quits.

| | macOS 26.3 (normal power) | macOS 27.0.1 (Low Power Mode on) |
|---|---|---|
| Bundle | **3.29 MiB** .app (3.4 MB binary). JS 1.11 MB (320 KB gzip), mostly three/webgpu | same |
| Cold start, process → first frame with mesh | 2.8 s on the first-ever launch (WebKit and shader caches cold) | 5.7 s straight after a reboot with indexing load |
| Warm start | **0.41–0.51 s**. Of that, about 300 ms is the native window and WKWebView before navigation; `main()` runs 43 ms into the page, `renderer.init()` takes about 6 ms | 0.70–0.94 s |
| Renderer | **WebGPU**, adapter "apple"; features include `timestamp-query`, `shader-f16`; `maxBufferSize` 1.4 GB | WebGPU |
| Orbit 100k tris | **60.2 fps**, frame interval p95 17 ms | 30 fps flat |
| Orbit 1M tris | **59.7 fps**, p95 18 ms | 30 fps flat |
| Forced WebGL2 backend | 60 fps at 100k and 1M; IPC the same | – |
| Mesh upload, 100k | 161 ms, mostly `EdgesGeometry`. Without edges (the 1M path) about 17 ms. First frame 56 ms | 347 ms |
| CPU raycast pick | 6.4 ms at 100k, 60 ms at 1M (no BVH) | 10.6 / 89 ms |
| Memory, idle with the box (RSS) | – | app 101 MB + WebContent 97 + GPU 39 + Networking 14 ≈ 250 MB |
| Memory, orbiting 100k | – | app 94 + WebContent 170 + GPU 43 MB |
| Memory, peak of the full bench (1M meshes plus JSON variant) | app 259, WebContent 643, GPU 73 MB | app 375, WebContent 545 MB |

Notes:
- **Both runs are capped by display refresh or WebKit's rAF throttling,
  not by the GPU.** 60 fps at 100k and at 1M are the same number. With
  Low Power Mode on, WebKit throttles `requestAnimationFrame` to exactly
  30 fps (33.3 ms) at every mesh size. This matters on iPad (Low Power
  Mode and thermal state). WebKit also prefers 60 fps on ProMotion
  displays by default.
- Mid-spike the machine rebooted from macOS 26.3 into 27.0.1, so the two
  columns are not a controlled comparison. The 26.3 column is the
  representative one; the 27.0.1 run had Low Power Mode on and a loaded
  CPU.
- RSS double-counts shared WebKit pages, so the sums overstate real
  memory use. Even so, the WebContent process grows by about 3× the mesh
  bytes while big meshes are around (JS arrays, GPU staging). The
  evaluator should not ship 1M-triangle previews by default.

**WebGPU in WKWebView (macOS):** `navigator.gpu` exists and
`requestAdapter()` returns an Apple adapter. three.js picks its WebGPU
backend, and WebGL2 can be forced. The user agent is Safari's without a
version (`AppleWebKit/605.1.15`), so feature-detect, don't sniff.

**End-to-end self-test (verified, macOS and iOS simulator):**
`MAKESHIFT_BENCH=selftest` loads the box example, dispatches a synthetic
pointer drag from the top face 7 mm up along +Z, and checks the result:

```
SELFTEST face=b.top height_before=20 edited_line="b = box size: (40, 30, 27)" height_after=27
```

That covers picking, push/pull, snapping, the span → CodeMirror
transaction, the immediate re-render, and the new mesh in the viewport.

## 5. iPadOS

### 5.1 Setup (done on this machine, without sudo)

- Xcode 27.0, the iOS 27.0 simulator runtime, and the Rust targets
  `aarch64-apple-ios` and `aarch64-apple-ios-sim` were installed
  beforehand.
- `npx tauri ios init --ci` created `app/src-tauri/gen/apple/` (an
  XcodeGen project). On the way it installed through Homebrew:
  - `xcodegen` 2.46.0
  - `libimobiledevice` 1.4.0_2, with dependencies `libplist` 2.8.0,
    `libimobiledevice-glue` 1.3.3, `libtatsu` 1.0.5_1 and `libusbmuxd`
    2.1.1_1
- It then tried `gem install cocoapods`, which needs sudo. I installed
  **`brew install cocoapods` (1.17.0)** instead, and init then completed.
- The `[lib] crate-type = ["staticlib", "cdylib", "rlib"]` and
  `#[cfg_attr(mobile, tauri::mobile_entry_point)]` that iOS needs were
  already in place.

Problems found and their fixes:
1. **`DEVELOPER_DIR` is not enough.** With `xcode-select` on the Command
   Line Tools, Tauri's iOS tooling runs `xcodebuild` with a filtered
   environment that drops `DEVELOPER_DIR`, and fails with "requires
   Xcode". `app/scripts/with-xcode.sh` puts `xcodebuild`/`xcrun` shims that
   set it first on `PATH`, which is passed through. Nothing needed sudo
   or `xcode-select`.
2. **A custom cargo `target-dir` breaks the iOS build.** The Xcode
   "Build Rust Code" phase does not see `.cargo/config.toml` or
   `CARGO_TARGET_DIR`, so it builds into `src-tauri/target`. The CLI then
   looks for `libmakeshift_app_lib.a` in the configured directory. I
   removed the config; the app now uses the default `src-tauri/target`
   (gitignored).
3. **`tauri ios build --debug` shows a blank page.** Debug builds load
   `devUrl` (the Vite server on :1420). Use a release build, or
   `tauri ios dev` with the dev server running.
4. **stderr does not reach `simctl launch --console`.** On iOS the `log`
   command also appends to `tmp/makeshift.log` in the app container; read
   it with `simctl get_app_container … data`. A real device needs
   `os_log`/oslog (for example `tauri-plugin-log`) to show up in Console.app.
5. The CLI warns that the identifier `org.makeshift.app` ends in `.app`.
   Pick the final bundle id (for example `org.makeshift.makeshift`) before
   anything is signed, and rerun `tauri ios init`.

Release simulator build: `scripts/with-xcode.sh npx tauri ios build --target
aarch64-sim --ci` produces `gen/apple/build/arm64-sim/makeshift.app`
(3.9 MB). Then `simctl install` and `SIMCTL_CHILD_MAKESHIFT_BENCH=<mode>
simctl launch` (the `SIMCTL_CHILD_` prefix passes the environment variable
through; verified).

### 5.2 Verified in the simulator (iPad Pro 13-inch (M5), iOS 27.0)

Functional results (these count):
- **Launch:** yes. `app.exit()` (the `quit` command) also works on iOS.
- **Layout:** the split view renders with highlighting, toolbar, status
  bar and the box on the bed. Screenshots:
  - [`ui-spike/ipad-sim-box.png`](ui-spike/ipad-sim-box.png)
  - [`ui-spike/ipad-sim-torus100k.png`](ui-spike/ipad-sim-torus100k.png)
    (100k-triangle torus mid-orbit)
- **`navigator.gpu` exists, but `requestAdapter()` returns `null`**, so
  three.js fell back to **WebGL2** by itself and everything renders. The
  simulator has no WebGPU adapter; whether real iPad hardware returns one
  in WKWebView is the first thing to check on a device.
- **IPC works:** binary `render` round trip, decode, and the 100k mesh
  displayed. The push/pull **self-test passes** with the same output as
  on macOS (`edited_line="b = box size: (40, 30, 27)" height_after=27`).
- **Touch and scroll setup** (from the `layout` mode log):
  - `visualViewport.scale` = 1, and the document is not scrollable
    (`scrollHeight` = `innerHeight` = 1376)
  - body is `position: fixed` and the safe-area insets apply (32 px top,
    20 px bottom)
  - canvas `touch-action: none`; body `touch-action: manipulation` (no
    double-tap zoom)
  - document-level `gesture*` events and `touchmove` outside `.cm-scroller`
    are `preventDefault`ed to stop WebKit page pinch-zoom and rubber-banding
  - viewport meta: `maximum-scale=1, user-scalable=no, viewport-fit=cover`
- **Input APIs present:** `maxTouchPoints` 5, `(pointer: coarse)`,
  `getCoalescedEvents`, `getPredictedEvents`, `PointerEvent.altitudeAngle`
  and `azimuthAngle`, `GestureEvent`, `TouchEvent`. `(hover: hover)` and
  `(any-hover)` are false in the simulator.
- The user agent says "Macintosh": iPadOS WKWebView defaults to
  desktop-class browsing. Detect touch with `maxTouchPoints` or media
  queries, not the UA.

Timings (**simulator, not representative of iPad hardware**; the host is
an 8 GB fanless M1 at 100% CPU):
- startup 4.3–14.7 s to the first frame with a mesh
- IPC: box p50 26 ms; 100k binary 151 ms; 100k JSON 394 ms
- orbiting 100k on WebGL2: 36 fps (status bar showed 50 fps at times)
- raycast at 100k: 6.8 ms

The simulator cannot inject touches or Pencil from the command line (no
touch input in `simctl`), so no real gesture went through it.

### 5.3 Pen input design

The same Pointer Events path handles every input; `pointerType` decides
the policy:
- **`pen` contact** acts like one finger: push/pull on an editable face,
  otherwise orbit. Precision features (sketching later) read `pressure`,
  `tiltX`/`tiltY` (or `altitudeAngle`/`azimuthAngle`) and `twist`, and use
  `getCoalescedEvents()` to get the full 240 Hz Pencil sample rate rather
  than one sample per frame, plus `getPredictedEvents()` for latency
  hiding.
- **Pen hover** (M2 and later iPad Pro, M-series Air with Pencil Pro or
  USB-C) arrives as `pointerover`/`pointermove` with `pointerType: "pen"`
  and `buttons === 0`. It drives the hover highlight now, and later a
  preview of where a sketch point would land.
- **Touch while the pen is active** is the classic palm-rejection
  question. Plan: once a `pen` pointer has been seen, one-finger touch
  stops push/pulling and only navigates (orbit/pan/zoom). This is the
  Shapr3D model: pen edits, fingers navigate.
- `app/src/pointer-log.ts` logs every pen and touch event (type, buttons,
  HOVER flag, pressure, tangential pressure, tilt, altitude/azimuth,
  twist, contact size, coalesced and predicted counts) to the device log,
  throttled to 4 per second for moves. The status bar shows live pen
  pressure and tilt.

### 5.4 What needs a real iPad and Pencil

1. Does `navigator.gpu.requestAdapter()` return an adapter in WKWebView on
   iPadOS 26/27 hardware (Safari has WebGPU from 26)? If not, WebGL2 still
   works, but record the frame rate.
2. Frame rate orbiting 100k and 1M triangles on WebGPU vs WebGL2. Does
   ProMotion give 120 fps in WKWebView, or the 60 fps cap? Low Power Mode
   gives 30 fps.
3. Pencil events in `POINTER` logs: pressure range, tilt/altitude values,
   `coalesced` > 1 per frame, `predicted` > 0, Pencil Pro barrel roll in
   `twist`, and whether squeeze or double-tap reach the web at all
   (probably not; they would need a native plugin).
4. Hover: `HOVER` lines with `pointerType=pen` on a Pencil-hover iPad, and
   whether `(any-hover: hover)` turns true.
5. Touch gestures: one-finger orbit and two-finger pinch/pan without page
   zoom, rubber-banding, the text-selection loupe or the callout menu;
   whether `GestureEvent` and two-pointer pinch conflict; palm resting
   while drawing.
6. Soft keyboard with CodeMirror:
   - typing, selection handles, the autocorrect-off attributes (added after
     the last device build, so not yet in a bundle)
   - the keyboard covering the editor bottom (`visualViewport` resize
     handling is not done yet)
   - the Shortcuts bar
   - dictation
   - Undo via three-finger swipe and shake mapping to CodeMirror history
7. Hardware keyboard (Magic Keyboard):
   - Cmd+Z / Cmd+Shift+Z going to CodeMirror's history rather than
     WKWebView's native undo manager
   - arrow keys and Tab
   - the Cmd-hold shortcut overlay
8. Memory: WebContent jetsam limits with 1M-triangle meshes on 8 GB iPads.
9. Background and foreground: WebGL/WebGPU context loss and restore.

Not verifiable in the simulator: programmatic `editor.focus()` did not take
(`hasFocus=false`). iOS only raises the keyboard from a user gesture. The
same call also failed on macOS when the window was not key, so this says
nothing about tap-to-edit, which needs a person.

### 5.5 Signing and a real device

- A device build needs a signing identity and a team. Today no codesigning
  certificates are installed (`tauri ios init` warns about it). Options:
  - a free Apple ID personal team: 7-day profiles, device only, no
    TestFlight
  - a paid Apple Developer Program team: TestFlight and the App Store
- Set `bundle.iOS.developmentTeam` in `tauri.conf.json` (or
  `APPLE_DEVELOPMENT_TEAM`), add the account in Xcode → Settings →
  Accounts, enable Developer Mode on the iPad, then run
  `scripts/with-xcode.sh npx tauri ios dev --host` (the device must reach
  the Vite server on the LAN) or `tauri ios build` with
  `ExportOptions.plist`.
- Fix the bundle id first (§5.1, item 5), because profiles are tied to it.
- Not attempted here.

## 6. Risks

- **WebKit is the only engine on Apple platforms.** The rAF policy
  (60 fps preference, 30 fps in Low Power Mode), the 1 ms timer
  resolution, GestureEvents instead of ctrl+wheel, and WebGPU availability
  are all Apple's to decide. The mitigation is three.js's transparent
  WebGL2 fallback, already proven.
- **CPU raycasting does not scale:** 60 ms per pick at 1M triangles, and
  hover runs it every frame. Add `three-mesh-bvh`, or do GPU face-id
  picking (render face ids to an offscreen target) before real parts.
- **Mesh upload extras:** `EdgesGeometry` costs about 150 ms at 100k. The
  kernel should send B-rep edges (real feature edges, which it has) in the
  payload instead of the frontend recomputing them.
- **Memory:** a 1M-triangle mesh costs about 30 MB per copy, and peak
  WebContent RSS reached 640 MB with the JSON path. Keep the binary path
  only, and cap the preview tessellation.
- Tauri iOS tooling is young (the environment filtering and target-dir
  issues above). Budget for workarounds.
- Single-threaded stub: real OCCT renders take 100 ms+. `render` is
  already an `async` command off the main thread with latest-wins
  dropping; add cancellation once the evaluator exists.

## 7. Linux (WebKitGTK), not tested

- Tauri on Linux uses WebKitGTK. **No WebGPU there** in practice (behind
  flags, if built at all), so Linux will run three.js's **WebGL2 backend**.
  The automatic fallback is already exercised on macOS.
- Known WebKitGTK trouble:
  - flaky GPU compositing on NVIDIA proprietary drivers and some Wayland
    setups (the usual workaround is `WEBKIT_DISABLE_DMABUF_RENDERER=1`)
  - lower WebGL performance than Chromium
  - older WebKitGTK in LTS distros (Ubuntu 22.04 ships 2.4x) means fewer
    features
- Trackpad pinch likely arrives as ctrl+wheel (handled), not GestureEvent.
- If WebKitGTK proves too weak, the fallback is Tauri's experimental CEF
  or Chromium runtime, at a large bundle-size cost. Next step: one session
  on Ubuntu 24.04 plus Fedora (Wayland, Intel or AMD and NVIDIA) running
  `MAKESHIFT_BENCH=1`.

## 8. Go/no-go

**Desktop (macOS): go.** All criteria are met:
- edit → render → viewport works end to end, with a 150 ms debounce and
  latest-wins
- the viewport → text edit works, is undoable, maps stale spans, and is
  verified by the self-test
- 60 fps at 1M triangles, display-capped
- 7 ms IPC for 100k triangles
- warm start in about 0.5 s
- 3.3 MiB bundle
- WebGPU available, WebGL2 fallback proven

Open follow-ups, none of them blockers: BVH or GPU picking, kernel-supplied
edges, the language server for structure, visualViewport handling,
Linux validation.

**iPadOS: provisional go. Final go/no-go after one session on real
hardware.**
- Go if all of these hold:
  1. it launches and stays stable for 10 minutes of use
  2. 100k triangles orbit at ≥ 55 fps on WebGL2 or WebGPU (on a recent
     iPad Pro or Air)
  3. Pencil events deliver pressure and tilt, and hover works on a
     hover-capable iPad
  4. one-finger orbit and two-finger pinch/pan work with no page
     zoom, scroll or selection side effects
  5. the soft keyboard and a hardware keyboard edit in CodeMirror,
     including Cmd+Z going to the editor's history
  6. push/pull by Pencil rewrites the text
- No-go, meaning go native for the iPad viewport (a Swift/Metal view
  with a native text view, sharing the Rust core), if any of these hold:
  - Pencil hover or coalesced events are unavailable
  - gestures cannot be separated from WKWebView's own
  - the frame rate is below 45 fps at 100k
  - the keyboard and CodeMirror conflict in a way that cannot be fixed
