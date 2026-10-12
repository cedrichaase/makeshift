# Evaluator notes: from `.shift` to 3MF

Date: 2026-10-11. OCCT 7.9.3 (Homebrew), macOS, Apple M1 (8 GB, shared with
another agent's builds while measuring). This covers the first evaluator:
`crates/makeshift-eval` plus the `makeshift render` command.

```sh
export PATH=/opt/homebrew/opt/rustup/bin:$PATH CARGO_TARGET_DIR=target/eval
makeshift render examples/01_spacer.shift -o spacer.3mf
makeshift render examples/04_enclosure.shift --out-dir out/      # follows `export`
makeshift render examples/01_spacer.shift -D h=12mm -o tall.stl
cargo run --release -p makeshift-eval --example corpus             # all examples → target/eval/renders/
MAKESHIFT_TRACE=1 cargo run --release -p makeshift-eval --example one -- FILE   # per-feature timings
```

## Result

10 of the 12 corpus examples render to valid, watertight, single-solid
parts. The other two (02, 05) stop at `text` with a clear
"unsupported" diagnostic. (Since then `text` is implemented, so all 12
render, and `13_gridfinity_baseplate` was added; the table below is the
2026-10-11 state.)

| Example | Status | Eval (ms, release) | Mesh + write (ms) | Checked against |
|---|---|---:|---:|---|
| 01_spacer | rendered | 10 | 14 | volume = π/4·(od² − d²)·h exactly; bbox; 4 faces; `-D h=12mm od=10` |
| 10_hex_bit_holder | rendered | 239 | 62 | bbox from cols/rows/pitch; volume = box − fillet corners − 12 hex pockets (chamfers within 0.5 %); 166 faces exactly; `-D cols=3 rows=1` |
| 03_shelf_bracket | rendered | 54 | 25 | bbox; volume between analytic bounds; slot and countersink positions by face centroids |
| 12_wall_hook | rendered | 204 | 101 | bbox; `-D double=false` removes one peg + ball |
| 04_enclosure | rendered | 258 | 123 | base and lid volumes match a closed-form sum to 1e-4 (shell, standoffs − insert pockets, USB cutout; plate − vents + lip ring) |
| 11_funnel | rendered | 3 | 58 | volume = Pappus over the profile to 1e-6; exported upside down, resting on z = 0 |
| 08_cable_clip | rendered | 13 | 12 | bbox incl. the mouth-trimmed ring top (4.6 + √(4.6² − 2.25²)) |
| 06_knob | rendered (example edited) | 997 | 103 | bbox; volume plausibility |
| 07_gridfinity_bin | rendered (example edited) | 523 | 86 | bbox; one solid; volume range; `-D units_x=3 magnets=false` |
| 05_name_tag | unsupported: `text` | – | – | diagnostic at line 18 |
| 02_calibration_cube | unsupported: `text` | – | – | diagnostic at line 15 |
| 09_phone_stand | rendered (solver) | 32 | 8 | solved top of the rest = hand calculation to 1e-3 mm; `-D lean=80deg` |

Timings are the median of three release runs of `--example corpus`. Eval is
parse plus evaluation plus every kernel op, including BRepCheck after each
op (since 2026-10-12, once per body; see "Performance: long bodies"). Mesh uses linear deflection 0.02 mm and angular 0.15 rad.

Renders are in `target/eval/renders/<example>/`: `spacer.3mf`,
`bracket.3mf`, `base.3mf`, `lid.3mf`, `knob.3mf`, `bin.3mf`,
`cable_clip.3mf`, `stand.3mf`, `holder.3mf`, `funnel.3mf`, `hook.3mf`.
Output is byte-identical across runs (there is a test for 3MF and one for
STL via the CLI). That needs BRepMesh in non-parallel mode (now the
default), the zip's fixed timestamps and fixed float formatting.

## Architecture

```
source ─parse→ rowan tree ─Evaluator→ Values ─features→ Kernel trait (OCCT)
                                        │                    │
                          sketch.rs: loops + tags     history maps (per op)
                          assemble(): containment     ↓ composed per feature
                          → kernel Region program     Timeline (naming.rs)
                                                      ↓
                              render.rs: export plan → mesh_with → 3MF/STL
```

`crates/makeshift-eval` (about 7k lines) is kernel-independent and talks
only to `&mut dyn Kernel`:

| File | What it does |
|---|---|
| `eval.rs` | The interpreter. Scopes are a stack; macro/function bodies push a *barrier* scope that falls through to the file scope (§9). Statements, expressions, `param` with `-D` overrides (checked against the default's dimension and `min:`/`max:`), `for` (loop names become lists), `if` (names bound in every branch survive), sketch entity name leaking with the ambiguity rule (§6.1), `export`. Dimension-checked arithmetic. |
| `value.rs` | `Value`, and `Num { v, dim: (len, ang) }`. Lengths are mm and angles radians internally; a bare number adopts mm/deg when combined with a length/angle or put in a length/angle slot (§4). `length*length` is an area and is rejected by length slots. |
| `sketch.rs` | Entities (point, line, arc ×3 forms, circle, rect with anchor/round/angle, slot, polygon across corners/flats, polyline) as 2D loops whose segments carry generator tags `"{entity id}.{part}"`. `assemble()` chains open lines into loops, classifies by containment depth with sampled polygons (§6.4), and emits a postfix region program. Bounding-box-disjoint pieces at the same depth use a no-boolean `Disjoint` op (an 18-circle pattern went from 17 chained 2D fuses to 0). Region arithmetic (`a + b`, `a - b`, `intersect(a, b)`) builds a tree and marks operands consumed. |
| `entities.rs` | Entity commands, with `at:` broadcasting. |
| `features.rs` | Body features. A **Composite** accumulates the kernel ops of one language feature and composes their histories (`naming::compose`) into one timeline step, so every reference error names the language feature and its line. |
| `members.rs` | Members, methods and built-ins. Reference resolution: generator names via `Timeline::resolve_keys` (by step index, so macro calls in loops need no unique names); selectors (`.where`, `.parallel`, `.max/.min`, `.near`, `.except`, `+`, `[i]` with a lint); `edge(a, b)`; coplanar-set check for single-face slots (§8.1). Face and edge sets carry the step they were taken at and are mapped through later histories at the point of use. |
| `solver.rs` | Sketch constraints (§6.5) by re-evaluation: each scalar inside a `~hint` is an unknown, the sketch block is re-run with trial values, and `constrain` statements produce residuals. Levenberg–Marquardt from the hints (forward-difference Jacobian) gives the solution closest to the hints. Over-constrained or inconsistent systems are an error that points at the worst constraints. |
| `render.rs` | Export plan (§11): `-o` puts everything in one file; otherwise each `export` names its file (default `<body>.3mf`), and with no `export` every body is exported. `rotate:` (x, then y, then z), `move:`, `on_bed:` (each export group rests on z = 0). 3MF writes one object per body; STL merges them. |
| `fastener.rs`, `geom.rs`, `diag.rs` | The §10.2 table, §6.2 frames (unit-tested against the spec table), diagnostics. |
| `text.rs`, `offset.rs` | *(added later)* `text` layout with bundled fonts (rustybuzz); the `offset` entity's outline. |
| `provenance.rs`, `refwriter.rs`, `locks.rs` | *(added later, for the app)* the face table and push/pull drivers, the reference writer, and which `constrain` lines are GUI locks. |
| `suggest.rs` | *(2026-10-12)* `makeshift fmt --suggest-refs`. |

### Kernel additions (`crates/makeshift-kernel`)

The trait got new operations, all returning `OpResult` with history:

- `extrude_region` and `revolve_region` take a general `Region`: loops of
  line, arc and circle segments plus a region program (loop, union,
  difference, intersection, disjoint). The C++ `build_profile` makes one
  planar face per loop and runs 2D BOPs. When any boolean ran, it then runs
  `ShapeUpgrade_UnifySameDomain`, so an L of two rects is one clean face.
  Edge tags are carried through both steps from `Modified()` (one edge can
  carry several tags). Sweeps then name faces by tag via `Generated(edge)`.
- **Draft** uses `LocOpe_DPrism`. It measures height along the slanted side
  (fixed by passing h / cos α), and it offsets the outline, so sharp convex
  corners round over. That is now in the spec.
- `extrude_faces` ("pull a face", with draft), `sphere`, `chamfer`,
  `transform` (translate/rotate/mirror), `unify`, `compound` (all of a
  `hole` feature's tools go into one cut), `bbox`, `mesh_with`.
- `OcctKernel` caches face/edge info per shape. That is safe because shapes
  are immutable, and it saves repeated `BRepGProp` work in the resolver.
- 3MF export supports several objects (`write_3mf_objects`).

### Feature details worth knowing

- **Cut through:** a sketch on a face cuts against the normal through the
  whole body. On a datum plane it cuts both ways (§7.1). The tool length
  comes from the body's bounding box.
- **Holes** are one revolved (radius, depth) outline per point: cap, walls,
  optional counterbore step or 90° countersink cone, floor. All points are
  combined into one compound and cut once. `.walls` and `.floors` are named.
- **Fillet/chamfer too large:** on failure the evaluator bisects (10 tries)
  for the largest size that works and reports `fillet r: 30 is too large for
  these edges (max ≈ 4.9mm)` on the feature's line.
- **Sliver faces:** if a feature adds zero-area faces (near-coincident
  geometry, which BRepCheck accepts but which breaks the mesh), the
  evaluator warns at that feature.
- The naming resolver's geometric guard (surface type or normal changed) is
  reported as a warning. It never fired on the corpus.

### Face provenance for the app (added 2026-10-11)

The app needs the reverse of reference resolution: given face N of the final
shape, which feature and generator name made it. `Timeline::face_origins`
(naming.rs) answers it for all faces in one forward pass. It starts from
each step's `named` faces and carries the labels through every later step's
`body_history` (`descendants()`). That is the same mapping `resolve_keys`
does, so a face is labelled `plate.end` exactly when `plate.end` resolves
to it. `tests/provenance.rs` checks that equivalence for every name in the
corpus. Because a feature's kernel ops are composed into one step, a face
generated midway through a multi-op feature is labelled with the feature,
not with the op.

`makeshift_eval::provenance` turns the labels into what the GUI shows and
writes (§13):
- The reference text. The binding name is recorded in `StepMeta.name` on
  first `bind`, and entity names for `.side(r.left)` in
  `Outcome.entity_names`.
- The feature's statement span.
- A `Driver`: the literal spans to rewrite (`StepMeta.labels` keeps each
  label's `Lit`) and how fast each changes per mm of face travel.

A face has no driver in these cases:
- it descends from two features (for example after a fuse)
- its feature ran more than once (a loop or a repeated macro)
- the number is not a literal in the feature itself

### Performance: long bodies (added 2026-10-12)

Benchmark: `examples/13_gridfinity_baseplate.shift` (2 × 2 cells by
default since this change; `-D units_x=4 -D units_y=3` for the old
default). Every cell adds about ten features to the helper body `cells`,
and every feature fuses its tool into the whole body, so each op costs
time in proportion to the body so far and the whole body is quadratic in
the number of cells (3 × the cells took 7 × the time). `MAKESHIFT_TRACE=1`
prints the time of every feature and boolean.

A sample of the 4 × 3 evaluation (macOS `sample`) split it into OCCT
booleans 41 %, BRepCheck of the result after every op 37 %, face
properties (`face_infos`: Gauss integration of every face's area, for the
sliver check and the naming signatures) 19 %, fillets 4 %. The changes:

| Change | 2 × 2 eval | Output |
|---|---|---|
| before | 2.97 s | |
| face infos cached per face (TShape + location + orientation), across shapes | 2.69 s | identical |
| bodies checked once at their end, not after every op on them | 1.93 s | identical |
| oriented bounding boxes in booleans (`SetUseOBB`) | 1.90 s | identical |

At 4 × 3: 20.9 s → 8.6 s. 06_knob: 0.76 s.

- **Deferred BRepCheck.** Ops that rebuild a shape the caller holds
  (boolean, fillet, chamfer, shell, unify) no longer check their result
  while the evaluator runs (`Kernel::set_check_rebuilds`). Tool shapes
  (extrude, revolve, face extrude) are still checked when they are made:
  they are small. Each feature that rebuilt the body records its result
  and the error it would have reported; at the end of the body
  (`Evaluator::check_body`, also when the body stopped with an error) the
  newest result is checked, and only if it is invalid the earlier ones,
  in order. The first invalid one is reported at its feature, which is
  the same feature checking every op would have named. The difference:
  a later op runs on an invalid intermediate before the error shows, and
  a later op that turns an invalid shape back into a valid one is now
  accepted. The kernel's default is unchanged (check every op).
- **Tried, not kept:** parallel booleans (`SetRunParallel`, no gain here),
  parallel BRepCheck (−11 % while it ran after every op, nothing once it
  runs once per body), and skipping the inverted-solid check (`SetCheckInverted(false)`, −5 %,
  but it guards against wrong results).
- **What is left** is the OCCT booleans themselves, mostly face/face
  intersection (`IntTools_FaceFace`, its tolerance computation in
  particular) and rebuilding the whole solid on every boolean. The final
  `subtract cells` is about 0.4 s at 2 × 2. Going further needs fewer,
  larger booleans, or reusing results across evaluations (e.g. memoised
  kernel ops in the app, so editing `baseplate` doesn't rebuild `cells`).
  The brief for that follow-up is `eval-performance-handoff.md`; the reuse
  part is done (below).

### Performance: reuse across renders (added 2026-10-12)

The app evaluates on one `MemoKernel<OcctKernel>` for its whole lifetime
(ADR 0002, `crates/makeshift-kernel/src/memo.rs`). Kernel ops are cached
by op, argument bits, input entries, check setting and occurrence count;
`is_valid`, `mesh_with` and `edge_polylines` are cached per shape. A
completed render evicts what it didn't use. Release build, example 13,
evaluation + viewport mesh (`cargo test --release -p makeshift-eval --test
memo -- --ignored --nocapture`):

| | 2 × 2 | 4 × 3 | ops (4 × 3) |
|---|---|---|---|
| fresh | 2122 ms | 8865 ms | 230 misses |
| unchanged | 1 ms | 5 ms | 230 hits |
| `baseplate` fillet r: 4 → 3 | 353 ms | 910 ms | 2 misses |
| `magnet_d` 6.5 → 6.4 (every cell) | 2042 ms | 8938 ms | 216 misses |

In the debug desktop app (`MAKESHIFT_TRACE=1
MAKESHIFT_BENCH=selftest-cancel npm run tauri dev`, 4 × 3), typing 1.4 s
into the first render cancelled it after 68 ops. The next render reused
those 68, a last-body edit took 1.3 s in the backend, and an unchanged
re-render 0.27 s, most of it building the face tables, not the kernel.

- **Pristine shapes.** BRepMesh writes triangulations onto shared
  TShapes. If cached shapes kept them, a shape built from meshed inputs
  could mesh differently. The app's kernel uses
  `OcctKernel::set_keep_meshes(false)`, which cleans a shape before and
  after meshing (`BRepTools::Clean`). The CLI keeps the old behaviour, and
  its output is byte-identical to before (2 × 2, 4 × 3, STEP).
- **Checks:** the tests in `crates/makeshift-eval/tests/memo.rs` cover an
  unchanged re-evaluation doing no kernel work, a last-body edit
  re-running only the fillet and the subtraction, and 3MF and STEP bytes
  after reuse matching a fresh kernel. They also cover viewport meshes
  not depending on the cache and a cancelled evaluation caching only
  finished ops.
- **Memory:** the 4 × 3 benchmark peaks at 223 MB RSS, against 171 MB
  for one fresh CLI render.
- **What is left:** a cold render, or an edit before the cells, still
  costs a full evaluation. Building each `receptacle` call as its own
  solid would help there, but it is a language question (spec §7–§8).

**Cancellation.** `makeshift_kernel::Cancel` is a shared flag. The
evaluator stops at the next statement, and the booleans, fillets,
chamfers and shells poll it through an OCCT progress indicator
(`UserBreak`), so a long op stops partway: a cancelled 4 × 3 baseplate
stops about 15 ms after the cancel (test `cancel_stops_a_running_evaluation`).
The app cancels the running render when the text changes and when a new
render is requested; a cancelled render comes back `stale`.

## Edits to examples

1. **06_knob:** `chamfer edge(k.bottom, k.side) d: 0.4` →
   `g = cut grooves …` and `chamfer edge(k.bottom, k.side + g.sides) d: 0.4`.
   The original selects only the 18 cylinder arcs between the grooves. OCCT
   cannot close a chamfer where a chamfered edge meets an unchamfered
   concave groove edge; it fails for any d > 0.2. Chamfering the whole
   bottom outline is what the comment intends and works.
2. **07_gridfinity_bin:** the tub (`box` + `fillet`) now comes before the
   feet loop. The geometry is the same. Filleting the tub after the fuse put
   its r = 3.75 arcs on top of the feet's identical r = 3.75 corners.
   BRepCheck accepted the result, but it had four zero-area faces, and the
   mesh had 88 non-manifold edges. The new sliver warning catches this.

No other example changed. All still pass `fmt --check` and `check`.

## Spec edits (`docs/language/spec.md`)

1. Status line: the v0 evaluator exists. It points here for the gaps.
2. §7.1 **Draft:** `by:` is the height along the normal, and the sides are
   an offset, so sharp convex corners round over.
3. §7.1 **hole sizes** were unspecified. They are now spelled out:
   clearance/tap/insert diameters, a counterbore `head_d` × `head_h`, a 90°
   countersink from `csk_d`, and **`style: insert` defaulting to
   `depth: insert_depth`**. 04_enclosure relies on that default; with
   `through` the insert pocket would pierce the enclosure floor.
4. §8 collections: `.parallel(dir)` is for edges (use `.where(normal:)` for
   faces), and `.max/.min` keep ties within 1e-6 mm, so a split coplanar
   face stays whole.
5. §10.1 `grid(at:)` accepts a vec3 (for example `a.start.center` in 07)
   and returns vec3 points, which a sketch or hole projects (§6.2).
6. §15.9 solver: a note on what v0 uses. The question stays open.

## Spec gaps and judgement calls (not edited)

- **Counterbore diameter** is exactly `head_d + fit`, with no extra
  clearance for the socket head. That is probably too tight to print;
  §10.2's print-fit question should cover it.
- **`FeatureRef` names** in messages use the op (`extrude`), not the binding
  name.
- **Unqualified sketch names leak into the enclosing scope** (§6.1). Inside
  a body this includes plain values bound in the sketch (`chord` in 06),
  not only entities. That is harmless, but worth saying.
- **Containment** (§6.4) is decided on sampled polygons (12 samples per
  arc, 48 per circle). Loops that touch or nearly touch could be
  misclassified.
- **`.max/.min` on edges** use the edge's parameter midpoint as the
  centroid.
- **Exports with `-o`** merge every export into one file. Each export group
  keeps its own orientation and rests on the bed separately, so a plate
  with base and lid overlaps. Layout on the plate is §15.8.

## Known gaps

- ~~**`text`** (02, 05) is unsupported.~~ Done: bundled Inter (§15.7
  decided), shaped with rustybuzz in `text.rs`, no system fonts. Multi-line
  text is `unsupported`.
- Not implemented, each reported as `unsupported: …`: `offset` of text or
  of a region, and offsets that would split an outline. (`offset`,
  `polyline round:`, `sketch.only` / `.region_near` and `symmetric(...)`
  constraints, then `push`, `style: nut`, `draft:` on `cut`, face profiles
  and STEP export were added on 2026-10-12.)
- **The §8.1 stability warning** (2026-10-12: done). Every reference
  records its face or edge count at its point of use under a key made of
  the enclosing top-level and body statements (binding name, or kind and
  ordinal), the reference text and its occurrence (`Outcome::ref_counts`).
  `Session` compares consecutive evaluations; the app keeps one for the
  document's renders. Only keys present in both are compared, and a
  changed reference that contains another changed one is not reported.
- ~~Mirrored copies have no generator names.~~ Since 2026-10-12 the
  mirror step's history maps each face to itself and its image (§8).
- **Coplanar faces from 3D booleans are not merged** (`UnifySameDomain` runs
  only on 2D profiles). The topology is valid, just with more faces.
  (2026-10-12: `push` runs it on the whole body afterwards, so it merges
  every coplanar face of the body, not only the pushed face's
  neighbours.)
- **Limits (2026-10-12):** no test covers the `shell` `help:` line (§14),
  which is only reached when OCCT reports a shelled face as removed; the
  open face normally survives as the rim (§8.1). `s.region_near(p)` keeps only holes that lie
  wholly inside one of the region's loops. `symmetric` takes points and
  lines, not arcs or circles.
- **Performance:** 06_knob takes about 1 s. Nearly all of it is one OCCT
  boolean: the 18 through-grooves against the chamfered cylinder, about
  55 ms per groove of cylinder/cylinder/cone intersection. BRepCheck after
  every op is on (spike recommendation 2); turning it off saves only about
  10–20 %. Parallel BOP was not tried, because it could put determinism at
  risk. (2026-10-12: 0.76 s. BRepCheck now runs once per body, and
  parallel BOP was tried on the baseplate without gain; see "Performance:
  long bodies".)
- The 3MF output has not been opened in a slicer yet (same as the spike),
  and the STEP output (2026-10-12, `STEPControl_Writer`, no XCAF metadata)
  has not been opened in another CAD program.
- Errors (2026-10-12): a failing top-level statement no longer stops
  evaluation (`Evaluator::run` returns every error). The scopes and
  context are reset, and the names the statement would have bound
  (its own, plus names bound in a sketch, loop or `if` block) are
  *poisoned*: using one raises a marked error that is dropped, so one
  cause gives one error. Inside a body the first error still ends the
  body. A failed evaluation still returns no `Outcome`, so a "last good
  model" for the viewport (§13) needs the caller to keep the previous one.

## Tests

- `crates/makeshift-eval/tests/corpus.rs` (27 tests):
  - Every rendered example, with the analytic checks in the table above.
    Each also asserts BRepCheck validity, a watertight mesh with no
    degenerate triangles, and outward winding.
  - `-D` overrides (bbox changes, unit errors, out-of-range values, unknown
    names).
  - Determinism.
  - Negatives:
    - a reference to a removed face ("reference `plate.left` no longer
      exists", label "removed by `cut` at line 5", reported on line 6)
    - "was never created"
    - unit error (`size: 45deg`, length + angle)
    - fillet too large (estimated max, on the right line)
    - empty edge set
    - non-coplanar single-face slot
    - undefined name with did-you-mean
    - the ambiguous sketch entity rule
    - over-constrained sketch
  - Macros/loops/lists, string interpolation, and draft volumes.
- `crates/makeshift-cli/tests/render.rs`:
  - `-o` and `-D`
  - export-statement file names and `rotate:`
  - byte-identical STL
  - error spans
- Unit tests for frames, containment and fasteners.
