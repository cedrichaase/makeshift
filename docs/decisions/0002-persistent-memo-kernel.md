# 0002 — The app evaluates on a persistent, memoizing kernel

- Status: accepted
- Date: 2026-10-12

## Context

The app re-evaluates the whole source after every edit (`.shift` text is
the source of truth). Until now, every render made a fresh `OcctKernel`,
so editing the last body of `examples/13_gridfinity_baseplate.shift`
rebuilt all its cells: 1.9 s at 2 × 2 and 8.5 s at 4 × 3, almost all of it
OCCT booleans. Most edits are local, though. A drag changes one number,
and typing usually touches the last body. See
`docs/research/eval-performance-handoff.md` and the performance section
of `docs/research/evaluator-notes.md`.

## Decision

**The app keeps one kernel for its whole lifetime and caches kernel ops
across evaluations.**

- `makeshift_kernel::MemoKernel<K: Kernel>` wraps any kernel and
  implements `Kernel`. It is kernel-independent; no OCCT type leaks
  through it.
- Every op that makes a shape is cached by a **structural key**:
  - the op and its exact arguments (floats by their bits, profile tags
    included);
  - its input shapes, by the cache entry that made them, so no `ShapeId`
    leaks into a key;
  - whether rebuilt shapes are checked (`set_check_rebuilds`);
  - and the number of times the same key has already been asked for in
    this evaluation. Two identical calls therefore still give two
    distinct shapes, as they would on a fresh kernel. `Kernel::begin_evaluation`,
    called by the evaluator, resets those counts.
- A hit returns the cached `OpResult`: the same shape, history and named
  faces. Shapes never change once made, so face and edge indices, naming
  and `face_infos` stay valid.
- **Errors are never cached,** and cancelled ops are errors.
- Validity (`is_valid`), viewport meshes (`mesh_with`) and edge polylines
  are cached per shape too. The evaluator checks every body's final shape
  on every evaluation, and the app meshes every body on every render.
- **Cached shapes stay pristine.** OCCT stores triangulations on shared
  topology, so a mesh can change a later mesh of a shape built from it.
  The app's kernel is set with `OcctKernel::set_keep_meshes(false)`:
  meshing starts from a clean shape and removes its triangulations again.
  A shape rebuilt from cached, meshed inputs meshes exactly like a fresh
  one (test `viewport_meshes_do_not_depend_on_the_cache`).
- **Eviction is by generation.** `MemoKernel::finish` releases every
  entry that no evaluation used since the previous `finish`, then calls
  `Kernel::compact` (OCCT drops its per-face info cache). The app calls
  `finish` after an evaluation that ran to the end, not after one that
  was cancelled or failed. Typing passes through broken text, and the last
  good results are the best guess for the next evaluation.
- **Threading.** OCCT shapes are not `Send`, so the engine
  (`model::Engine = MemoKernel<OcctKernel>`) lives on one thread,
  `makeshift-eval`, and `render` and `select_reference` send it jobs
  (`model::on_engine`). The `Renders` / `EVAL` rules are unchanged: one
  evaluation at a time, stale requests are skipped, and a new edit cancels
  the running render. If a job panics, the engine is replaced by a fresh
  one.
- **Export stays on a fresh kernel** (`export.rs`), exactly like
  `makeshift render`, so exported files remain byte-identical to the CLI
  without depending on the cache. The CLI doesn't use the cache at all.

## Consequences

- Re-renders cost what the edit invalidates (release build, example 13;
  each time is evaluation plus viewport meshing):

  | | 2 × 2 | 4 × 3 |
  |---|---|---|
  | fresh | 2.1 s | 8.9 s |
  | unchanged | 1 ms | 5 ms |
  | `baseplate` fillet edited | 0.35 s | 0.91 s |
  | `magnet_d` edited (every cell) | 2.0 s | 8.9 s |

  An edit early in the source still rebuilds everything after it.
- Memory: the cache holds every intermediate shape of the last
  evaluation (OCCT shares most of their topology) and its viewport
  meshes. The 4 × 3 benchmark peaks at about 220 MB RSS, against 170 MB
  for one fresh CLI render.
- Correctness rests on ops being pure functions of their key. Anything
  that later makes an op depend on state outside its arguments and input
  shapes (a global tolerance setting, for example) must go into the key or
  invalidate the cache.
- `select_reference` re-evaluates the text just rendered, so it is now
  answered from the cache instead of costing a full evaluation.
- Reverting: build a fresh `OcctKernel` per render in `model.rs` again.
  Nothing outside the app depends on `MemoKernel`.
- Not done: building each macro call (each `receptacle`) as its own solid
  and fusing it once would make cold renders faster too. That changes how
  features reference faces through a body's timeline (spec §7–§8), so it
  needs a language decision first.
