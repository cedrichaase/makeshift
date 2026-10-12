# Handoff: evaluation performance, part 2 (2026-10-12)

> **Status (2026-10-12): Tasks 1 and 2 are done.** Results are in ADR
> 0002 and in `evaluator-notes.md` ("Performance: reuse across renders").
> Still open: the out-of-scope item at the end, which needs a decision
> from the user.

A brief for the next agent picking up evaluation performance. Read
`CLAUDE.md` first: it covers the toolchain, the 8 GB machine limits
(`CARGO_BUILD_JOBS=4`, one heavy build at a time), the git workflow and
the determinism rule.

## Context

Part 1 is merged on `main` (84840b4, "Faster evaluation of long bodies;
editing cancels the running render"). The notes are in
`docs/research/evaluator-notes.md`, under "Performance: long bodies
(added 2026-10-12)".

**Benchmark:** `examples/13_gridfinity_baseplate.shift`, 2×2 cells by
default. Use `-D units_x=4 -D units_y=3` for the larger case.

| Case | Before part 1 | After part 1 (release eval) |
|---|---|---|
| 2×2 | 2.97 s | 1.90 s |
| 4×3 | 20.9 s | 8.6 s |

Measure with:

```sh
cargo run --release -p makeshift-cli -- render examples/13_gridfinity_baseplate.shift -o /tmp/bp.3mf
```

It prints `eval … ms`. Set `MAKESHIFT_TRACE=1` to get per-feature and
per-boolean timings.

**Before changing anything,** render both sizes on current `main` and keep
the `.3mf` files. Every change must keep the output byte-identical (use
`cmp`), or the change has to explain why.

## What part 1 did

- **Validity check once per body.** BRepCheck runs once at the end of each
  body, not after every op on it.
  - `Kernel::set_check_rebuilds` in `crates/makeshift-kernel/src/lib.rs`
    switches the per-op check for booleans, fillet, chamfer, shell and
    unify; tool shapes are still checked when made.
  - The evaluator records each body-modifying feature's result in
    `BodyState::unchecked`, in `commit()` in
    `crates/makeshift-eval/src/features.rs`.
  - `Evaluator::check_body` in `eval.rs` checks the newest result. Only if
    it is invalid does it check the earlier steps in order, reporting the
    first invalid one at its feature.
- **Face info cache.** It's keyed per face (same TShape, location and
  orientation) and owned by `OcctKernel` (`FaceInfoCache` in
  `crates/makeshift-kernel/cpp/facade.{h,cpp}`).
- **Booleans** now use `SetUseOBB(true)`.
- **Cancellation.**
  - `makeshift_kernel::Cancel` is a shared flag, set on a kernel with
    `OcctKernel::set_cancel`.
  - The evaluator checks it at every statement (`Evaluator::stmt`).
  - OCCT booleans, fillets, chamfers and shells check it while they run,
    through a `CancelIndicator` progress indicator in `facade.cpp`.
  - In the app (`app/src-tauri/src/lib.rs`), the `Renders` state cancels
    the running render when a new one is requested. The `cancel_render`
    command does the same and is called from `schedule()` in
    `app/src/main.ts` on every edit.
  - `model::render_cancellable` returns `meta.stale` when cancelled.
- **Tried, not kept:** parallel booleans (no gain), parallel BRepCheck (no
  gain once it runs once per body), and `SetCheckInverted(false)` (−5%,
  but it guards against wrong results).

## Where the time goes now (2×2)

- OCCT booleans are about 89% of eval.
  - About a third is face/face intersection
    (`BOPAlgo_PaveFiller::PerformFF`), mostly the curve tolerance
    computation (`IntTools_FaceFace::ComputeTolReached3d` →
    `GeomLib_CheckCurveOnSurface`).
  - The rest is OCCT rebuilding the whole solid on every boolean
    (`FillImagesSolids`, `BuilderSolid`, `FillIn3DParts`,
    `BOPDS_DS::Init`). That part still grows with body size.
- The final `subtract cells` takes about 0.4 s, around 21%.
- **Profiling method:** run the CLI in the background, then
  `sample makeshift 2 -f out.txt`. Sum inclusive samples per function from
  the call graph; the throwaway script used for part 1 is gone, so write a
  small one.

## Task 1 (main): reuse results across evaluations in the app

Today every render in `app/src-tauri/src/model.rs` creates a fresh
`OcctKernel` and re-evaluates everything. Interactive edits are usually
local: editing the `baseplate` body shouldn't rebuild `cells`, and a
sketch drag only affects the features after it. The goal is a re-render
that skips unchanged work.

Suggested approach: memoize kernel ops in a kernel that persists across
renders.

- Wrap or extend `OcctKernel` so each op is cached by a structural key:
  the op kind, its exact argument bits, and the keys of its input shapes.
  A shape's key is the key of the op that made it, so no ShapeId from a
  previous run leaks into the key.
- A cache hit returns the same `OpResult`: the same ShapeId and a clone of
  its history and named faces. Naming, face indices and `face_infos` stay
  valid because the shape is the same object.
- Evict by generation: drop entries (and call `release()` on their shapes)
  that the latest evaluation didn't use. Memory is tight at 8 GB.
- Never cache errors, and especially not cancelled ops.

Constraints and gotchas:

- **Threading:** `OcctKernel` is deliberately not `Send`. Renders currently
  run in `tauri::async_runtime::spawn_blocking`, which uses any pool
  thread. A persistent kernel needs one dedicated evaluation thread that
  owns it, fed by a channel. Keep the existing `Renders` and `EVAL`
  semantics: one evaluation at a time, skip stale requests, cancel the
  running render.
- **Other callers:** `select_reference` (`model.rs`) and `export_file`
  (`export.rs`) also evaluate. Decide whether they share the cache. Export
  must stay byte-identical to `makeshift render`.
- **Tessellation:** meshing writes triangulations onto shared OCCT
  topology. Check that a cached shape's viewport mesh comes out the same
  when re-meshed, and that viewport meshing doesn't change the export
  output.
- **Kernel boundary:** per `CLAUDE.md`, kernel types must not leak past the
  `Kernel` trait, and errors are diagnostics, never panics.
- **Cache growth:** the face info cache grows with the kernel's lifetime.
  With a persistent kernel, evict it too (or key it so `release()` can
  drop entries).

How to verify:

- Run the full suites: `cargo test --workspace`,
  `(cd app/src-tauri && cargo test)`, `npm --prefix app test`.
- Add a test that an unchanged second render does near-zero kernel work,
  measured by an op or hit counter.
- Add a test that editing the last body of example 13 reuses `cells`.
- Check byte-identical exports.

**Record the decision in an ADR (`docs/decisions/`).** A persistent kernel
changes the app's architecture and is hard to reverse.

## Task 2 (small): check cancellation in the real app

Cancellation is only tested at the evaluation level
(`cancel_stops_a_running_evaluation` in
`crates/makeshift-eval/tests/corpus.rs`, `cancelled_render_is_stale` in
`model.rs`). Run the desktop app (`cd app && npm run tauri dev`, or the
`MAKESHIFT_BENCH=selftest-*` modes in `main.ts`). Load example 13 and set
the defaults to 4×3 in the editor, then type during a render. Confirm
that:

- the old render stops (watch the status bar and CPU),
- the new result appears after the debounce,
- the preview loop (`app/src/preview-loop.ts`) still works during drags,
  since a cancelled preview comes back stale and gets re-requested.

## Out of scope unless the user agrees

Building each `receptacle` call as its own solid and fusing it once would
cut the number of booleans a lot. But features reference faces through the
body's timeline (e.g. `extrude a.end`, `fillet edge(w.side(...))`), so that
is a language-semantics change (spec §7–§8). Ask the user before doing it.

## Housekeeping

- Add an entry under **Unreleased** in `CHANGELOG.md`.
- Update the performance section of `docs/research/evaluator-notes.md`
  with new numbers, and this file's status.
- Work on a branch, then merge `--no-ff` into `main` and push. Clean up
  afterwards as described in `CLAUDE.md`.
- Shut down the simulator if you used it (`xcrun simctl shutdown all`).
