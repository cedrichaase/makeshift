# Changelog

All notable changes to makeshift are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/). There is no release
yet, so changes are grouped by date until 0.1.0.

## [Unreleased]

### Known gaps
- **Not supported yet** (each reports `unsupported: …`):
  - `text`: no default font has been chosen (spec §15.7). This blocks
    `examples/02_calibration_cube` and `05_name_tag`.
  - `push`, `style: nut`, the `offset` entity, `polyline round:`,
    `sketch.only` / `region_near`, `symmetric()` constraints, `draft:` on
    `cut`, STEP export.
- **Missing behaviour:**
  - The app's renderer is still a stub. It isn't connected to
    `makeshift-eval` yet.
  - The warning when a reference's face count changes between evaluations
    (§8.1) needs an editor session that persists state.
  - Mirrored copies have no generator names.
  - Coplanar faces left by 3D booleans aren't merged.
  - Evaluation stops at the first error.
- **Untested:**
  - 3MF output hasn't been opened in a slicer.
  - Linux (WebKitGTK).
  - Real iPad and Pencil hardware.
  - OCCT 8 and the iOS kernel build.
- **Likely wrong:** counterbore diameter is exactly `head_d + fit`, which is
  probably too tight to print.

## 2026-10-11

### Added
- **`makeshift render`** (`makeshift-eval`): `.shift` → OCCT → watertight,
  deterministic 3MF/STL.
  - Options: `-o`, `--out-dir`, `-D name=value` parameter overrides,
    `--tolerance`.
  - Without `-o` it follows the file's `export` statements (`rotate:`,
    resting on the bed).
  - 10 of the 12 corpus examples render. Evaluation takes 3–260 ms per part,
    except the knob at about 1 s.
- **Evaluator:**
  - unit-checked values (bare numbers mean mm or degrees)
  - scopes, `def` macros and functions, `for` / `if`
  - sketch profiles by containment depth, plus region arithmetic
  - all §7.1 features except `push`
  - generator and selector references, resolved where they are used
  - a Levenberg–Marquardt solver for `~` hints and `constrain`
- **Kernel:** general profiles with edge tags preserved through booleans,
  extrude with draft, revolve, extruding a face, sphere, chamfer,
  transforms and mirror, multi-object 3MF.
- **Desktop app spike** (`app/`): Tauri 2 + CodeMirror 6 + three.js.
  - `.shift` highlighting and Pointer Events navigation.
  - Face picking.
  - Binary mesh IPC: 6.7 ms for 100k triangles, against 45 ms as JSON.
  - Dragging a face rewrites the number in the source as an undoable edit.
  - On macOS it uses WebGPU and holds 60 fps at 1M triangles.
- **iPadOS spike:** the app builds and runs in the iPad Pro simulator. There
  WebGPU gets no adapter, so three.js falls back to WebGL2 by itself. Touch
  handling and Pencil event plumbing are in place.

### Changed
- **`examples/06_knob`:** the bottom chamfer now covers the whole bottom
  outline (`edge(k.bottom, k.side + g.sides)`). OCCT can't chamfer only the
  arcs between the grooves.
- **`examples/07_gridfinity_bin`:** the tub is filleted before the feet are
  fused. The other order left zero-area faces and a mesh with holes. The
  evaluator now warns about zero-area faces.
- **Spec:**
  - §7.1: draft semantics, and hole sizes per style. `style: insert`
    defaults to `depth: insert_depth`.
  - §8: `.parallel()` applies to edges only, and `.max` / `.min` keep ties.
  - §10.1: `grid(at:)` accepts a vec3.
  - §15.9: notes which solver v0 uses.

## 2026-10-10

### Added
- **Language spec v0.1** (`docs/language/spec.md`):
  - indentation blocks and comma-free labelled commands
  - units
  - sketches with `~` hints and constraints
  - features
  - references named by the feature that generated them
  - canonical formatting
  - the GUI ↔ text edit mapping
  - diagnostics
- **Example corpus:** 12 maker parts (`examples/`).
- **ADR 0001:** OCCT chosen as the geometry kernel over truck. Research is in
  `docs/research/kernel-comparison.md`.
- **Kernel spike:** C++ facade over OCCT 7.9, the `Kernel` trait, and a
  naming resolver over per-operation history.
  - References survive modify, split, fillet and parameter changes.
  - Deleted faces give errors that name the feature and line.
  - The enclosure rebuilds in about 64 ms, validity checks included.
- **Language front end:**
  - lossless rowan parser with error recovery
  - canonical formatter: idempotent, keeps comments, reorders labels
  - `makeshift fmt [--check|--stdout]` and `makeshift check`, which reports
    undefined names and unknown commands with did-you-mean
  - 78 tests, including corpus round-trip and fuzzing
- **Fastener presets** verified against ISO 273, 4762, 10642 and 4032 and
  against insert vendors (`docs/research/fasteners.md`).
- `tools/shiftcheck.py`: a prototype Python syntax checker.

### Decided
- File extension `.shift`.
- The formatter reorders labels into signature order.
- Sketch entity names are visible unqualified, with an ambiguity error
  (§6.1).

### Changed
- **§10.2 fastener presets:**
  - countersunk head diameter: M2 4.4 → 4.7, M2.5 5.5 → 5.88
  - M2.5 insert hole: 3.5 → 4.0
  - new `insert_len` column, and `insert_depth = insert_len + 1`
- **§8.1 resolution rules** from the kernel spike:
  - the open face of a shell means its rim
  - an empty fillet edge set is an error
  - coplanar sets are accepted where one face is expected
