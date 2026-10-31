# makeshift — notes for Claude

Text-first CAD for makers and 3D printing, inspired by OpenSCAD (code) and
Shapr3D (push/pull, sketch on faces). `.shift` files are the **source of
truth**: the GUI never edits geometry, only text, which is then
re-evaluated. Targets: macOS, Linux, iPadOS with Apple Pencil. The text
format is meant to be easy for LLMs to read and write.

Read before changing behaviour:
1. `docs/language/spec.md` (normative)
2. `CHANGELOG.md` (what exists and what is missing)
3. The `docs/research/` note for the area you're touching

## Layout

| Path | What |
|---|---|
| `crates/makeshift-syntax` | lexer, lossless rowan syntax tree, parser with error recovery, typed AST, label signature table (`signatures.rs`); editor services on the tree: name resolution for rename (`names.rs`), delete a statement / delete dependants (`stmt_edit.rs`), params with doc comments for the customizer (`params.rs`) |
| `crates/makeshift-fmt` | canonical formatter (spec §12), and range formatting of only the statements an edit touched (`range.rs`, `format_ranges`) |
| `crates/makeshift-eval` | evaluator: values and units, scopes and macros, sketches and profiles, constraint solver, features, references → `Kernel` calls. Also `text.rs` (bundled fonts), `svg.rs` (`svg` import via usvg, relative to `Options::base_dir`, ADR 0004), `offset.rs` (`offset` entity), `pocket.rs` (the cells of `pocket`; `dogbone` and `gusset` are in `features.rs`), `locks.rs` (which constraints are GUI locks), `provenance.rs` / `refwriter.rs` (face table and reference writing for the GUI), `suggest.rs` (`fmt --suggest-refs`), `intent.rs` (`makeshift intents`: likely intents of viewport literals as verified rewrites, ADR 0003), `cleanup.rs` (`intents --reference` detectors for reverse-engineered text: repeated-literal, feature-size, derived, round-within-tol, measured, rect/circle outlines, symmetric), `reference.rs` (`reference` statements recorded, never read, §7.2; `name_faces` for reports), `manufacture.rs` (§16: requirements, `bear` joints, targets including service targets, `make`, profile lookup (`machine_profile`, `Options::profile_dir`), and the made body handed to `makeshift-make`), `reference.rs` (`reference` statements, `pose_rewrite` for `align`), `explain.rs` (`makeshift explain`, `explain_final` for `render --png --highlight`, and `check`'s lint for fillet subjects only picks name), `failure.rs` (fillet/chamfer failures retried edge by edge, notes naming the failing edges), `reverse.rs` (shared by the CLI and the app's reference layer: `place_reference` for a `reference` statement's STEP solid, placed and carried by the rigid steps after it, `vertex_deviation`, heatmap `refine`), `failure_remedy.rs` (`remedies` for failed fillets and chamfers: `fillet-earlier`, `fillet-split`, `fillet-smaller`, verified by evaluation), `pin.rs` (`make --pin`: derived choices written as labels, verified), `remedy.rs` (`makeshift remedies`: verified rewrites for design-rule findings and a violated `weight`: thicken, orient, thickness, router corners as fillets or dogbones, sideways holes as teardrops, drain holes, lightening pockets, weak loads as fillets, gussets or thicker sections), `Session` (§8.1 stability warning), `Options::unify` (experimental, off: unify after booleans, only for the D4 measurement `tests/d4_unify.rs`). Kernel-independent |
| `crates/makeshift-kernel` | `Kernel` trait, OCCT backend (C++ facade in `cpp/`, bridged with `cxx`), history-based naming (`naming.rs`), mesh and STL/3MF export (`write_3mf_package` for extra entries such as slicer configs), STEP from the B-rep (`write_step`), STEP reading from bytes (`read_step`, header scan in `step.rs`) and analysis queries for reverse engineering (`surfaces`, `curves`, `section` with loop chaining in `loops.rs`, `min_distance`, `nearest`, `inertia`, `face_adjacency`; ADR 0008), `MemoKernel` (`memo.rs`: op cache the app keeps across renders, ADR 0002) |
| `crates/makeshift-freehand` | freehand shape recognition (ADR 0005): a stroke → ranked sketch entities with round values. No dependencies, no kernel, so the app uses it on iOS too. Tuned on synthetic hand-drawn strokes (`tests/synthetic.rs`); recorded misses go in `tests/strokes/` |
| `crates/makeshift-make` | manufacturing intent (spec §16, ADR 0006): requirement vocabulary, the bundled material and stock table (`materials.toml`), the processes (machine values, their own material/stock catalogues, derivation of material/stock and settings, requirement statuses, design rules, outputs): `fdm`, `laser` (SVG/DXF), `resin` (`resin.rs`), `cnc_router` (`router.rs`, with 2.5D slicing, corners and gaps in `milling.rs`), `sls`/`mjf` (`powder.rs`), and services wrapping one of them (`service.rs`); machine and service profiles (`profile.rs`: schema, hash, the bundled ones in `profiles/`), per-object 3MF slicer configs (`slicer.rs`), the order sheet (`order.rs`), strength estimates for `load … held:` (`strength.rs`: cuts in equilibrium through connected pieces, `bear` joints, beam theory, corner factors, the `strength` rule, ADR 0007), mesh analysis (`geometry.rs`: ray-cast thickness, overhangs, plates, outlines, closed voids) and the text report `check` prints. No kernel, no evaluator: `makeshift-eval` hands it plain data (`manufacture.rs`) |
| `crates/makeshift-reverse` | reverse-engineering analysis on plain face tables and section loops (concept `docs/design/reverse-engineering.md` §4.1): `group.rs` (grouping by surface type and parameters, coplanar splits merged first, plane angles from the axes), `frame.rs` (`propose_frames`: `rotate by:` frames scored by square planar area, square plane count and square axial area), `symmetry.rs` (mirror planes), `relations.rs` (shared planes, parallel faces and their distance; kernel-filled distance, interference, nudges), `summary.rs` (`compare --summary` numbers), `section.rs` (loop analysis with tangency, deterministic SVG with an `--against` overlay, PNG via resvg), `decode.rs` / `features.rs` / `sketchfit.rs` (phase 3: value classes, feature candidates, section loops to a rounded `sketch` and `loops_distance` to verify it), `fmt.rs` (`r3`/`f3`, a hand-written ordered JSON writer), `view.rs` (software PNG views for agents: z-buffered, ghost, heatmap, highlight); phase 2 on plain meshes (`mesh.rs`): deterministic surface samples (`sample.rs`: vertices plus R2-sequence points, capped), a BVH with exact closest points and a ray-parity inside test (`bvh.rs`), two-way signed deviation with histograms, percentiles, clusters by face, exceptions and a verdict (`deviation.rs`, `refine_max` for kernel-exact maxima), face-by-face matching with radius/offset hints (`facematch.rs`), ICP alignment from inertia guesses with mirror detection and snapping to round values (`align.rs`); text and JSON renderers in each. No kernel, no evaluator: the CLI converts kernel types into `types.rs` and `Mesh` |
| `crates/makeshift-cli` | `makeshift` binary: `fmt` (also `--suggest-refs [--write]`, which evaluates), `check`, `render` (`.3mf`, `.stl`, `.step`; `--png` draws a picture instead), `measure` (`--json`; exact B-rep volume, area, bbox, counts, validity per exported body; `measure.rs`), `intents` (`--near`, `--json`, `--apply ID`), `remedies` (`--json`, `--apply ID`), `make` (`--pin`; `make.rs`), `freehand STROKE.json` (replay a stroke copied from the app); reverse engineering (phase 1): `inspect` (STEP or `.shift`: header, totals, `--frame auto`, `--faces`/`--group`, mirror planes, relations, `--nudge`), `section` (`--plane --at`, loops, `--svg`/`--png`, `--against`), `align` (`--apply align@LINE`; `align.rs`), `explain` (`--line`, `--ref --at`, `--png`; `explain.rs`), `compare` (phase 2: every body's `reference` statements, or `--ref`/`--solid`/`--ref-frame`/`--ref-move`; summary, `--deviation --tol --except`, `--faces`, `--heatmap`; `compare.rs`), `check --references` and the picks-only fillet subject lint, `--frame ref` in `inspect`/`section`, phase 3: `inspect --decode`/`--features`, `section --sketch NAME [--into FILE [--apply sketch@LINE]]` (`section_sketch.rs`: fit, then verified by evaluating and cutting the sketch), `render FILE --png` (`render_view.rs`: `--view`, `--ghost`, `--heatmap`, `--highlight REF`); `propose REF.step` (`propose.rs`: a draft `.shift` from slabs of verified sketches, holes, fillets, params and TODOs, compared); phase 4: `intents --reference` (`intents_ref.rs`: cleanup candidates verified exact or within the `reference` statements' `tol:`, `--apply all`), `flex` (`flex.rs`: params ×0.9/×1.1 or swept, breaks, failing statements, reference count changes); with input loading, frames and kernel-to-`makeshift-reverse` conversion in `reference.rs` |
| `app/` | Tauri 2 + TypeScript/Vite + CodeMirror 6 + three.js. `app/src-tauri` is a **standalone crate**, not in the root workspace; it renders with `makeshift-eval` (`model.rs`, macOS only); `reference_view.rs` is the reference layer's command (ghost, face rows, heatmap data as a binary payload `app/src/reference-view.ts` decodes, layout fixture `app/src/fixtures/reference-view.hex`) |
| `examples/*.shift` | the corpus: golden tests, and they must always parse and be fmt-clean |
| `docs/decisions/` | ADRs. Add one for any decision that is hard to reverse |
| `docs/design/` | interaction concept: what the viewport does vs. what stays in code, desktop and iPad (`interaction.md`); reverse-engineering tool suite concept, from a STEP reference to a parametric `.shift` (`reverse-engineering.md`, ADR 0008 accepted) |
| `docs/research/` | kernel comparison and spike, fasteners, evaluator notes, UI spike |
| `tools/step-probe/` | retired OCCT probes: only a README mapping each to `inspect` / `section` / `compare` |
| `tools/shiftcheck.py` | original Python checker, superseded by `makeshift check`; kept for reference |
| `tools/re-bench/` | reverse-engineering benchmark scripts (`params_recovered.py`: the phase 4 metric) |
| `.claude/skills/reverse-engineering/` | agent guide (`SKILL.md`): re-modelling a STEP file as a parametric `.shift` with the suite's commands |

## Commands

```sh
export PATH=/opt/homebrew/opt/rustup/bin:$PATH   # cargo is not on PATH otherwise
export CARGO_BUILD_JOBS=4                         # see "Machine" below

cargo test --workspace                            # all crates; needs OCCT
cargo run -p makeshift-cli -- fmt --check examples
cargo run -p makeshift-cli -- check examples
cargo run --release -p makeshift-cli -- render examples/01_spacer.shift -o /tmp/spacer.3mf
cargo run --release -p makeshift-cli -- render examples/04_enclosure.shift --out-dir /tmp -D wall=3mm
cargo run --release -p makeshift-cli -- render examples/01_spacer.shift -o /tmp/spacer.step
cargo run -p makeshift-cli -- measure FILE.shift [--json]    # volume, area, bbox, solids, faces, valid per body
cargo run -p makeshift-cli -- fmt --suggest-refs FILE.shift   # stable refs for face_near/edge_near picks
cargo run -p makeshift-cli -- intents --near FILE.shift        # likely intents (flush rects, regular polygons), verified
cargo run -p makeshift-cli -- remedies FILE.shift              # fixes for design-rule findings and failed fillets, verified
cargo run --release -p makeshift-cli -- intents --reference FILE.shift   # cleanup verified against its reference statements, --apply ID|all
cargo run --release -p makeshift-cli -- flex FILE.shift [--param NAME=LO..HI --steps N]   # does it survive its params changing
cargo run -p makeshift-cli -- make --pin FILE.shift            # write a make's derived choices into it, verified
cargo run -p makeshift-cli -- freehand STROKE.json             # what a copied Freehand stroke is recognised as
cargo run --release -p makeshift-cli -- align MODEL.shift        # fit a reference statement's rotate:/move:, --apply align@LINE
cargo run -p makeshift-cli -- explain MODEL.shift --line N       # what the face/edge references on a line resolve to (--png)
cargo run -p makeshift-cli -- inspect REF.step --frame auto --group   # STEP (or .shift) faces, frame, relations
cargo run -p makeshift-cli -- inspect REF.step --solid 1 --frame 0,-30,0 --faces --json
cargo run -p makeshift-cli -- section REF.step --frame 0,-30,0 --plane xz --at 0 --svg /tmp/s.svg --png /tmp/s.png
cargo run -p makeshift-cli -- compare FILE.shift --body NAME --ref REF.step --solid 1 --ref-frame 0,90,0 --ref-move 12.2,0,0
cargo run -p makeshift-cli -- compare FILE.shift --deviation --tol 0.02mm --faces   # every body's `reference` statement
cargo run -p makeshift-cli -- check --references FILE.shift    # compare where the reference file is present, fail on tol
cargo run -p makeshift-cli -- inspect REF.step --frame 0,-30,0 --decode --features   # value classes, feature candidates
cargo run -p makeshift-cli -- section REF.step --plane xz --at 0 --sketch side --into FILE.shift   # verified sketch, --apply sketch@LINE
cargo run -p makeshift-cli -- render FILE.shift --png /tmp/v.png --body NAME --ghost --heatmap --view iso   # picture for agents
cargo run -p makeshift-cli -- propose REF.step --frame auto -o draft.shift   # a draft from a STEP file, compared (--append, --json)

cd app && npm install && npm run tauri dev        # desktop app
npm --prefix app test                             # frontend unit tests
(cd app/src-tauri && cargo test)                  # app Rust side
MAKESHIFT_BENCH=selftest-push <app binary>        # end-to-end selftests, see app/README.md
app/scripts/with-xcode.sh npx tauri ios build --target aarch64-sim --ci   # iPad simulator, see app/README.md
```

## Toolchain gotchas

- **OCCT:** Homebrew `opencascade` 7.9.3 at `/opt/homebrew/opt/opencascade`
  on macOS; on Linux (Arch) the `opencascade` 7.9.3 package under `/usr`,
  which `build.rs` defaults to there. Override it with `OCCT_DIR`. ADR 0001 targets OCCT 8.0.x, which is not
  built yet (it will be needed for iOS).
- **Xcode 27** is installed, but `xcode-select` points at the Command Line
  Tools, and changing it needs sudo, which agents don't have. Tauri's iOS
  tooling drops `DEVELOPER_DIR`, so **wrap every iOS command in
  `app/scripts/with-xcode.sh`**.
- **iOS builds:**
  - Use release builds for the simulator. Debug builds load the Vite dev
    server and show a blank page without it.
  - Don't set `CARGO_TARGET_DIR` for iOS builds; the Xcode build phase
    can't find the library then.
  - On iOS, app logs go to `tmp/makeshift.log` in the app container,
    because stderr doesn't reach the simulator console.
- **Parallel worktrees sharing one `CARGO_TARGET_DIR`** overwrite each
  other's artefacts unless each sets `__CARGO_DEFAULT_LIB_METADATA=<unique>`.
  They also fill the disk quickly (each app library is about 380 MB), so
  check `df -h` and clean up targets you no longer need.

## Machine

An 8 GB, fanless M1 MacBook Air. Keep it usable:
- Always set `CARGO_BUILD_JOBS=4`.
- Don't run more than one heavy build (or build-heavy agent) at a time.
- Shut the simulator down when you're done (`xcrun simctl shutdown all`).
- Treat performance numbers from the simulator, or from a run while another
  build is going, as not representative.

## Conventions

- **The spec is normative.** If code and spec disagree, fix one of them in
  the same change and say which. Keep spec edits minimal and dated where
  they record a decision.
- **Kernel types never leak past the `Kernel` trait.** Every operation
  returns `Result` plus a history map (spec §8, ADR 0001).
- **OCCT pitfalls** (`docs/research/kernel-spike.md`):
  - Validate every result with BRepCheck: `IsDone()` doesn't mean valid.
    The evaluator does it once per body, at its end, and blames the first
    invalid step (`Evaluator::check_body`); keep that when adding features.
  - Don't trust `IsDeleted` alone; check the output topology.
  - Copy history lists immediately.
  - Keep meshing single-threaded so output stays deterministic.
- **Determinism:** the same input must give byte-identical output files.
- **Errors are diagnostics with source spans,** never panics. Unsupported
  features report `unsupported: <what>` at their line.
- **Corpus:** `examples/` must stay parseable and fmt-clean. If you change an
  example's geometry, give the reason in the commit and in `CHANGELOG.md`.
- Add an entry under **Unreleased** in `CHANGELOG.md` for every
  user-visible change.

## Fixed decisions

Don't reopen these without the user:
- extension `.shift`
- the formatter reorders labels into signature order
- OCCT is the kernel
- sketch entity names are usable unqualified unless ambiguous (§6.1)
- the fastener table (§10.2)
- the default font for `text`: bundled Inter (§6.3, §15.7)
- the UI stack is Tauri 2 + CodeMirror 6 + three.js

**Ask the user** before deciding any of these:
- the counterbore print allowance
- print-fit variants (§10.2)
- device signing beyond the personal team (the bundle id is
  `com.cedrichaase.makeshift`, decided 2026-10-18)
- the OCCT LGPL / App Store question
- anything else in spec §15

## Git workflow

Work on a branch, commit with descriptive messages, and push the branch to
`origin` (`git@github.com:cedrichaase/makeshift.git`, private). Until the
first release, when a deliverable is finished, merge the branch into `main`
(`--no-ff`) and push `main` too, without asking. Once there is a release,
the user merges into `main` again.

**Clean up after every merged deliverable.** Once your branch is merged
into `main` and pushed, remove your own worktree and delete its branch,
locally and on `origin`. Then sweep for strays, removing only what is
safe:
- worktrees whose branch is fully merged into `main` and that have no
  uncommitted changes. **Skip locked worktrees** whose lock names a
  process that is still running (`ps -p <pid>`): another session is using
  them. A lock whose pid is gone is stale, and that worktree can go.
- local and `origin` branches that are fully merged into `main`
  (`git branch --merged main`, `git branch -r --merged main`), except
  `main`, the GitHub default branch (`origin/HEAD`), and branches checked
  out in a remaining worktree.
- then `git worktree prune` and `git fetch --prune`.

Never delete anything unmerged or dirty; mention it in your report
instead.
