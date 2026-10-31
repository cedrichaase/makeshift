# Kernel spike: generator naming through OCCT history

Date: 2026-10-10. OCCT 7.9.3 (Homebrew) on macOS 26.3, Apple M1, Rust
1.99. The ADR targets OCCT 8.0.x; see "OCCT 8" below for what should change.

## Verdict

**Generator-based face names are viable on OCCT's per-op history.** All seven
experiments (a–g) passed on the first real run, including face splitting,
fillet trimming, complete consumption, and re-evaluation after an upstream
parameter edit. Performance is two orders of magnitude inside the budget:
every op on a realistic enclosure takes 0.1–7 ms in release mode.

The history API needs a few defensive rules (below). The biggest risk is not
OCCT; it is **semantics the spec hasn't pinned down yet**: what a reference
means when it changes cardinality after an edit, what a shell's "removed"
face resolves to, and how coplanar merging should behave.

## What was built (`crates/makeshift-kernel/`)

| Path | What it is |
|---|---|
| `cpp/facade.{h,cpp}` | The C++ facade (~550 lines, 19 functions). It covers box, cylinder, extrude of a planar profile, fuse/cut/common, fillet, shell (`MakeThickSolidByJoin`), topology queries, BRepCheck, volume, and BRepMesh tessellation. OCCT exceptions become `std::runtime_error`, which cxx turns into `Err`. |
| `src/ffi.rs` | The `cxx` bridge. `Shape` is an opaque C++ type. Shared POD structs carry history, face/edge info and the mesh. |
| `build.rs` | `cxx-build`, C++17, links 15 TK* dylibs. `OCCT_DIR` overrides the Homebrew path. |
| `src/lib.rs` | The `Kernel` trait, `ShapeId` handles, `OpResult`, `History`, `Fate`, `KernelError`, profile/plane types. No OCCT type is visible. |
| `src/occt.rs` | `OcctKernel` implementing `Kernel`. It owns the shapes and validates every boolean/fillet/shell result with BRepCheck. |
| `src/naming.rs` | The kernel-independent resolver: `Timeline`, `FaceRef`, `resolve`/`resolve_at`, `shared_edges` (`edge(f, g)`), and a geometric guard. |
| `src/mesh.rs` | Mesh welding plus a report: watertightness, winding consistency, degenerate triangles, bbox, divergence-theorem volume. |
| `src/export.rs` | Binary STL and a minimal 3MF. The zip writer is hand-rolled (stored entries, CRC32), so there are no dependencies. |
| `tests/naming_experiment.rs` | Experiments a–g plus extras: coplanar fuse, shell history, pocket-cut composition, topology-changing edit, disjoint cut, error paths. |
| `tests/export_spacer.rs` | The spacer-like part, written to `target/kernel/spike/spacer.{stl,3mf}` and checked. |
| `examples/timing.rs` | The release-mode timing run. It also writes `target/kernel/spike/enclosure.{stl,3mf}`. |

Run with:

```sh
export PATH=/opt/homebrew/opt/rustup/bin:$PATH CARGO_TARGET_DIR=target/kernel
cargo test -p makeshift-kernel -- --nocapture --test-threads=1   # 12 tests
cargo run --release -p makeshift-kernel --example timing
```

## History-map design

**Identity is a position within one shape.** Each facade `Shape` builds
`TopTools_IndexedMapOfShape` maps of its faces and edges once, at creation.
A face or edge is a 0-based index into those maps. Indices mean nothing
across shapes. They are only ever translated by a history map.

**Every op returns `OpResult { shape, history, named }`:**

- `history.operands[k]` has one entry for each face and edge of input
  operand `k`: `Fate::{Kept(i), Modified(vec), Deleted, Vanished}` plus
  `generated_faces` and `generated_edges`. Booleans have two operands
  (body, tool); fillet and shell have one. Primitives and extrude have none,
  because their inputs aren't shapes the caller holds.
- `named` lists the output faces the op generated under a caller-visible
  name:
  - extrude: `start`, `end`, and one entry per profile-edge tag (`r.left`,
    `c`)
  - box: `left right front back bottom top`
  - cylinder: `top bottom side`
  - fillet: `faces`
  - shell: `inner`

**One generic extractor** (`collect_history`) works for every op, because
MakePrism, BRepAlgoAPI_*, MakeFillet and MakeThickSolid all derive from
`BRepBuilderAPI_MakeShape`. For each input sub-shape it calls `IsDeleted`,
`Modified` and `Generated`, and maps the results into the output's index
maps. It also records whether the input itself is still present in the
output (same TShape and location). That last check matters (see the gotchas).

**The resolver works on feature-level steps, not kernel ops.** A `Timeline`
step is one language feature. It holds the body's new shape, the history
from the previous body state, and the step's named faces together with a
geometric fingerprint (surface type and normal) taken at generation time.

- Tool-based features (a `cut`/`join` of a primitive or of an extruded
  profile) are composed: the feature's names are the tool's named faces
  mapped through the boolean's operand-1 history (`apply_with_tool`). That is
  how `hole1.side` (the bore), `pocket.end` (a blind cut's floor) and
  `slot.right` work.
- `resolve_at(ref, step)` starts from the generating step's face set. It maps
  each generated face's lineage separately through every later step's body
  history. If the set becomes empty at step *s*, it returns
  `Consumed { by_op, by_feature, line }`. The error renders exactly as in the
  spec: `plate.side(r.left) no longer exists: removed by 'cut' at line 5`.
- A tool face that never ends up in the body (a through-cut's caps, or the
  start cap of a pocket on a face) gives `NothingGenerated`, a different
  error from `Consumed`.
- `edge(A, B)` is not tracked through history. At the point of use it is the
  intersection of the two resolved face sets' boundary edges, which fits the
  spec ("edge naming follows the same scheme").
- **Geometric guard.** Each descendant is compared with its own ancestor's
  fingerprint. A change of surface type, or a different normal on a planar
  face, is returned in `Resolved::suspicious`. It never fired in any test, but
  it is cheap insurance against a history bug and it is what a lint would
  key on.

## Experiments

The chain: rect W×30 on XY with edges `r.left/right/top/bottom`, extruded by
20 as `plate`. Then:

1. a blind ⌀6 hole into the middle of the left face
2. a 3 mm slot through the full height, splitting the left face
3. a fillet r2 on the four vertical outer corners, picked by reference
4. a cut that removes x < 6

| # | Experiment | Result | Details |
|---|---|---|---|
| a | `plate.side(r.left)` after the extrude | **pass** | MakePrism `Generated(edge)` gives exactly one face per profile edge. That face is planar with normal −X and centroid (0, 15, 10). `FirstShape`/`LastShape` give `start`/`end`. |
| b | After the hole inside the face | **pass** | Fate `Modified([1])`: one face of area 600 − 9π with 5 boundary edges (4 outer + 1 circle). `hole1.side` resolves to the cylindrical bore and `hole1.top` to the hole floor (normal −X). `hole1.bottom` (outside the plate) gives `NothingGenerated`. |
| c | After the slot that splits the face | **pass** | Fate `Modified([1, 9])`: two faces, both −X, areas 100 and 440 − 9π. `plate.end` is notched but still one face (area W·30 − 15). |
| d | After the fillet of the vertical edges | **pass** | The edges were chosen as `edge(side(left), side(bottom))` and so on, 1 edge each. `side(left)` is still 2 faces, trimmed to areas 60 and 400 − 9π. `plate.end` resolves to 1 face through all steps. `round.faces` gives the 4 cylindrical fillet faces (`Generated(edge)`). |
| e | Cut away the whole left side | **pass** | `Consumed` naming `cut`, `trim`, line 5. The message matches the spec format. `plate.end` and `plate.side(r.right)` still resolve. `resolve_at` an earlier step still gives 2 faces (point-of-use semantics work). |
| f | Change W 40 → 60 and rerun | **pass** | The same references land on the corresponding faces: the left-side centroids are identical, `side(right)` moves by exactly +20 in x, and `end` grows to the right. Face indices happened to be equal too ([5, 10]); they are not guaranteed to be and nothing relies on that. |
| f′ | Edit that changes the topology: the slot moved onto the corner | **pass, with a caveat** | `side(left)` now resolves to 1 face (trimmed, not split), and `edge(side(left), side(bottom))` resolves to **0 edges**. The naming is correct, but a downstream `fillet` would silently get fewer edges. See the spec suggestions. |
| g | `edge(side(left), end)` before and after the fillet | **pass** | Before: 2 line edges at x=0, z=20, lengths 5 and 22. After: 2 edges, trimmed to 3 and 20. |

Extra experiments:

- **Pocket cut (`cut` of a sketch circle on `plate.end`, depth 5).** The tool
  is an extrude with **negative** distance, which gives a valid solid with
  positive volume. `pocket.end` is the floor (normal +Z, z = 15) and
  `pocket.side(c)` is the bore. `pocket.start` is coplanar with `plate.end`
  and gives `NothingGenerated`. `edge(plate.end, pocket.side(c))` is the one
  circular entry edge.
- **Shell, box 70×50×30, open `outer.top`, 2 mm.**
  - The five outer faces come out `Kept`.
  - Each generates one inner wall (`Generated(face)`), so `shell.inner` is
    5 faces.
  - Surprise: **the removed face is not `Deleted`. It is `Modified` into the
    rim**, the 464 mm² ring at z=30. So `outer.top` after the shell resolves
    to the rim.
- **Coplanar/flush fuse** (a block abutting `side(r.right)`, flush top and
  bottom):
  - The contact faces are `Deleted`, so `plate.side(r.right)` gives a
    `Consumed` error naming the join.
  - The coplanar tops are **not merged**: 10 faces, with `plate.end` and
    `ext.top` as separate faces, because there is no `UnifySameDomain`.
- **Disjoint cut.** Every body face is `Kept` and every tool face `Deleted`,
  as expected.
- **Errors.**
  - A zero-size box, an open profile and a bad edge index all come back as
    `KernelError`.
  - A fillet with r = 20 on a 10 mm cube fails `IsDone`.
  - But see the r = 6 case in the gotchas.

### What OCCT reported, op by op (W = 40)

Counts are kept / modified (1) / split (>1) / deleted / vanished, for faces
then edges.

| Op | Operand | Faces | Edges | Notes |
|---|---|---|---|---|
| hole cut | body | 5/1/0/0/0 | 12/0/0/0/0 | |
| hole cut | tool | 1/1/0/1/0 | 1/1/0/1/0 | The tool's far cap is **Kept**: the result shares that TShape (reversed) with the tool. |
| slot cut | body | 5/2/1/0/0 | 13/0/2/0/0 | Left face split. The two left-face edges crossing the slot are split. |
| fillet | body | 5/7/0/0/0 | 13/10/0/4/0 | Before the fix, IsDeleted was true for 17 edges, 13 of them present unchanged in the output. |
| trim cut | body | 4/5/0/7/0 | 11/5/0/23/0 | |
| shell | body | 5/1/0/0/0 | 12/0/0/0/0 | The "removed" top is the 1 modified face. 5 inner faces are generated. |

`Vanished` (not deleted, not modified, not present) never occurred.

## Gotchas found

1. **`BRepFilletAPI_MakeFillet::IsDeleted()` lies for edges.** It returned
   true for 13 edges that are present, unchanged, in the result. Faces were
   fine. Mitigation (implemented): the topology check wins. If the input
   sub-shape is still in the output's map, it is `Kept`, and a diagnostic is
   recorded. Never trust `IsDeleted` alone.
2. **`Modified()`/`Generated()` return a reference to one internal list**
   that the next call overwrites. Copy each result immediately.
3. **`IsDone()` is not validity.** A fillet with r = 6 on a 10 mm cube
   reports success and returns an invalid solid (BRepCheck fails, and its
   volume of 1037 mm³ is *larger* than the cube). Mitigation (implemented):
   `OcctKernel::validate` (on by default) runs `BRepCheck_Analyzer` after
   every boolean, fillet and shell. That costs about 2.4 ms per check on the
   enclosure, or about 30% of total build time.
4. **The "open" face of a shell is reported `Modified` into the rim**, not
   `Deleted`. That might be what users want (`outer.top` names the rim
   afterwards), but the spec has to decide.
5. **No coplanar merge.** Booleans leave coplanar faces separate. Adding
   `ShapeUpgrade_UnifySameDomain` (or `BRepAlgoAPI_*::SimplifyResult`)
   would give cleaner topology and meshes, but its history then has to be
   composed onto the boolean's, and two references can then resolve to the
   **same** face. That is expected, not an error.
6. **Kept faces are shared TShapes.** Results share untouched faces with
   their inputs, including faces of the *tool*. BRepMesh writes its
   triangulation onto those shared TShapes, so tessellating one shape
   mutates faces that also belong to earlier shapes. That is harmless for a
   single thread, but `OcctKernel` must stay `!Send`, or meshing must work on
   a copy, before re-evaluation runs on a worker thread.
7. **MakePrism history is complete.** `Generated(edge)` gives faces,
   `Generated(vertex)` gives the lateral edges (4/4, 5/5 with a circle), and
   `Generated(face)` gives the solid. A full circle gives one cylindrical
   face (with a seam edge).
8. **Profile edges must not be copied.** `BRepBuilderAPI_MakeWire` copies an
   edge whose vertices aren't shared, which would break the tag-to-edge
   mapping. The facade builds shared vertices first and checks that each
   tagged edge is still in the profile face.
9. **Face normal orientation.** `BRepGProp_Face::Normal` already accounts
   for `TopAbs_REVERSED`. Using `gp_Pln::Axis()` directly would be wrong for
   reversed faces.
10. **Tessellation.** Faces are meshed separately, so shared boundary nodes
    and cylinder seams arrive duplicated and have to be welded. With welding
    at 1e-6 mm, every mesh tested was watertight with consistent winding.
    The angular deflection (0.35 rad) dominates at small linear tolerances,
    so the triangle count hardly changes from 0.1 to 0.02 mm. Expose both.
11. The Homebrew dylibs have absolute install names, so no rpath tricks were
    needed. The build script adds one anyway, for relocated `OCCT_DIR`s.
12. *(2026-10-12)* **`BRepPrimAPI_MakeRevol::Generated(edge)` is empty for a
    segment perpendicular to the axis.** The swept surface becomes a plane
    and the history entry is lost (a revolved rectangle's top and bottom,
    a hole's cap and floor). The facade falls back to geometry: the
    segment's midpoint, revolved by half the sweep, lies inside its face.
13. *(2026-10-12)* **`LocOpe_DPrism`'s angle is relative to the face
    normal**, not the direction of growth: with a negative height a positive
    angle flares. The facade flips it so positive draft always tapers.
14. *(2026-10-12)* **STEP output is not deterministic by default.** The
    header has the time, and `STEPControl_Writer` appends a process-wide
    counter to product names (`plate 3`). The facade sets fixed header
    values and rewrites the `PRODUCT` names after the transfer. It also
    replaces the transfer's messenger, which prints statistics to stdout.
15. *(2026-10-31)* **Some OCCT builds die of SIGSEGV on valid-looking
    input** (`BRepFilletAPI_MakeFillet::Build` on fillets meeting another
    rounding; `tests/diagnostics.rs`,
    `a_fillet_that_crashes_occt_is_a_diagnostic`). The facade's
    `catching_signals` (`cpp/facade.cpp`) wraps the fillet, chamfer and
    shell builds:
    - *What it does.* A SIGSEGV/SIGBUS handler is installed once per
      process (`std::call_once`, `SA_SIGINFO | SA_ONSTACK | SA_NODEFER`).
      Inside a guarded call (a `Standard_ErrorHandler` plus a scope
      counter), a fault becomes `OSD_SIGSEGV`/`OSD_SIGBUS` and
      `Standard_Failure::Jump()` longjmps to that handler; the build
      reports an error and the evaluator a diagnostic at the feature.
      Outside a guarded call it chains to the handler that was there
      before (Rust's stack-overflow handler, or the default, restored so
      the process dies as it would have). We don't call `OSD::SetSignal`,
      which would replace a dozen signal handlers process-wide.
    - *Threads.* The scope depth is `thread_local`, so only the faulting
      thread's own guard counts: the app evaluates on its engine thread
      (`app/src-tauri/src/model.rs`, a Rust `std::thread`, which has a
      `sigaltstack` from Rust), and a fault on the main/UI thread or any
      other thread is never swallowed by a guard running on the engine
      thread. A process-wide atomic count of open guards is read first,
      so a fault outside any guard never touches the thread-local from the
      handler (on macOS the first touch of a `thread_local` in a thread
      may allocate). OCCT finds the jump target with
      `Standard_ErrorHandler::FindHandler`, per thread id. Tested on Linux
      off the main thread (cargo runs tests on worker threads).
    - *Leak on fault.* A longjmp skips destructors: the algorithm object
      (on the heap on purpose, released and leaked), the progress handle
      and whatever OCCT had allocated in the abandoned frames are leaked,
      and any lock OCCT held there stays held. A fault per bad edit is
      rare, so the leak is accepted; the shapes the call was reading are
      left untouched.
    - *Depends on `OCC_CONVERT_SIGNALS`* in the OCCT build: only then does
      `Jump()` longjmp; without it `Jump()` throws a C++ exception from the
      signal handler, which is undefined. Arch's OCCT 7.9.3 has it (its
      `libTKernel.so` exports `Standard_ErrorHandler::Callback::RegisterCallback`,
      which exists only in such builds). **Unverified on macOS** (the
      user's primary machine, Homebrew OCCT 7.9.3): check with
      `nm -gU $(brew --prefix opencascade)/lib/libTKernel.dylib | grep RegisterCallback`
      and run `cargo test -p makeshift-eval --test diagnostics a_fillet_that_crashes`
      there (if Homebrew's OCCT doesn't crash on that input at all, the
      test passes without exercising the guard). Also unverified on macOS:
      that `longjmp` out of a handler running on the `sigaltstack` leaves
      the alternate stack usable for the next fault.

## Export

Spacer-like part: 20×20×5 box, vertical edges filleted r3, ⌀3.4 through hole.

| Linear tolerance | Triangles | Vertices | Non-manifold edges | Misoriented edges | bbox | Mesh / B-rep volume |
|---|---|---|---|---|---|---|
| 0.1 mm | 304 | 152 | 0 | 0 | exact | 1915.49 / 1915.96 |
| 0.01 mm | 404 | 202 | 0 | 0 | exact | 1915.86 / 1915.96 |

- Euler characteristic V − E + F = 0, as it should be for genus 1.
- The STL size is 84 + 50·T bytes.
- The 3MF passes `unzip -t` and parses with Python's `zipfile` and
  `minidom` (202 vertices, 404 triangles, `unit="millimeter"`).
- The enclosure also exports watertight (1612 triangles at 0.02 mm).
- Not yet checked in a slicer (PrusaSlicer, Bambu Studio). Do that before
  calling 3MF done.

## Timings (release, M1, median of 7 runs; 28 samples for the per-standoff ops)

The part is the enclosure from `examples/timing.rs`:
- a 70×50×30 box
- the 4 vertical edges filleted (r5)
- shelled 2 mm with the top open
- 4 standoffs (⌀6) fused in, then 4 ⌀2.5 holes cut

That gives 31 faces and 72 edges.

| Op | Median ms | Max ms |
|---|---:|---:|
| box | 0.10 | 4.5 (first call, cold) |
| fillet (4 edges) | 2.3 | 11.5 (first call) |
| shell (open top) | 7.2 | 14.4 |
| cylinder | 0.08 | 0.10 |
| fuse standoff | 4.9 | 5.3 |
| cut hole | 6.1 | 7.2 |
| BRepCheck (final part) | 2.4 | 2.7 |
| face + edge queries (all faces) | 1.3 | 1.5 |
| resolve `outer.left` through 11 steps (incl. guard) | 1.25 | 2.6 |
| tessellate, tol 0.1 | 4.0 | 7.8 |
| tessellate, tol 0.02 | 4.1 | 4.5 |
| **whole build, validate = false** | **44.8** | 45.4 |
| **whole build, validate = true** | **63.5** | 63.8 |

- Every op is far below the 100 ms ADR budget, and the whole part
  re-evaluates in about 64 ms.
- Timings include history extraction, which loops over every input face and
  edge.
- The resolver cost is almost entirely the face-info query for the guard
  (area and centroid of all faces). It can be cached per shape.

## Recommendation

Go ahead with generator naming on OCCT history, with these rules built into
the kernel layer:

1. **Topology beats flags.** Derive `Kept` from the output's index map, and
   use `IsDeleted` only when the sub-shape really is absent (gotcha 1).
2. **Validate every result** (BRepCheck), and turn invalid-but-done results
   into errors that name the feature. Leave validation on by default; it is
   cheap.
3. **Keep the geometric guard.** Flag descendants whose surface type or
   planar normal differs from the generated face. Report these as warnings
   ("history is suspicious"), not errors.
4. **Track cardinality across re-evaluations.** The resolver works, but
   experiment f′ shows that an edit can legitimately change a reference from
   2 faces to 1, or an `edge()` from 1 to 0. The evaluator should remember
   each reference's cardinality from the previous evaluation and warn when it
   changes. That is the only way a user learns that a fillet silently lost
   edges.
5. **Build feature-level history, not kernel-op history.** A language feature
   may take several kernel ops (a tool extrude plus a boolean, or later a
   boolean plus UnifySameDomain). Compose their maps into one step, as
   `apply_with_tool` does, so that error messages name the language feature
   and line.
6. Next to stress-test, in this order:
   - `UnifySameDomain` history
   - chamfer
   - `hole` with counterbores (one feature, several tool faces)
   - `mirror` (`BRepBuilderAPI_Transform` plus fuse: the mirrored copy's
     faces need names like `plate.end` *and* its mirror)
   - fillets that consume a whole small face
   - text/emboss (`Font_BRepTextBuilder` has no history; tag by glyph
     instead)

### Changes the spec (§7–§8) probably needs

- **Removed faces of `shell open:`.** Say what `outer.top` means after
  `shell open: outer.top`. OCCT naturally gives the rim; I suggest the spec
  adopt that, since it is useful for lids. Alternatively it could be an
  error, "consumed by 'shell'".
- **Cardinality.** Where a feature needs exactly one face (`hole on:`, a
  sketch plane), say what happens when the reference resolves to several.
  I suggest: allowed if the faces are all coplanar (same plane), otherwise an
  error. For `fillet`/`chamfer`, an **empty** edge set should be an error
  ("`edge(plate.side(r.left), plate.side(r.bottom))` is empty"), not a
  silent no-op.
- **Two errors, not one.** "Generated nothing" (a tool face that never
  became part of the body, such as a through-cut's caps or `pocket.start`)
  is different from "removed by X". The spec's §7.1 already limits `cut.end`
  to blind cuts; it should say the same for every name and give the error
  wording.
- **Merging.** If booleans unify coplanar faces, two references may resolve
  to the same face (`plate.end` and `ext.top` after a flush join). The spec
  should state that this is fine and that sets are deduplicated.
- **Primitive role conventions.** The spike uses left/right = −X/+X,
  front/back = −Y/+Y, bottom/top = −Z/+Z. §7.1 lists the names but not the
  axes.
- **Edges stay derived.** Edges as `edge(f, g)` / `face.edges` worked well
  and need no history of their own. Keep it that way. A later
  `plate.edge(vertex)` generator name is possible (MakePrism reports
  `Generated(vertex)` → lateral edge), but isn't needed.

## OCCT 8 vs 7.9 (expectations, unverified)

- The facade uses only long-stable APIs: BRepPrimAPI, BRepAlgoAPI,
  BRepFilletAPI, `MakeThickSolidByJoin` (the old `MakeThickSolid`
  constructor is already deprecated in 7.x), BRepMesh, `Poly_Triangulation`
  (`Node(i)`/`Triangle(i)` access as in ≥7.6), BRepGProp and BRepCheck.
- Expected changes in 8:
  - Removal of deprecated typedefs and macros (`Standard_Boolean` → `bool`
    and similar; the facade already uses plain C++ types).
  - Possibly `Standard_Failure` deriving from `std::exception`. If so,
    `guarded()` still works, and cxx would catch those exceptions even
    without it.
  - Module/toolkit renames in the CMake build (7.8 already split DataExchange
    into `TKDE*`). Re-check the `OCCT_LIBS` list in `build.rs`.
- Verify on 8.0 by re-running this test suite. The history counts in the
  table above are the regression baseline. A change in `IsDeleted`/`Modified`
  behaviour would show up there.

## Plan: OCCT 8 for iOS/iPadOS (not attempted)

1. **Configuration.** Build with CMake for three slices: `iphoneos` arm64,
   `iphonesimulator` arm64 (+ x86_64 if needed), and optionally Mac
   Catalyst. Use the Xcode generator or the `ios.toolchain.cmake` approach
   with `CMAKE_SYSTEM_NAME=iOS` and `CMAKE_OSX_DEPLOYMENT_TARGET=16.0`.
   Settings:
   - `BUILD_LIBRARY_TYPE=Static`
   - `BUILD_MODULE_Draw=OFF`, `BUILD_MODULE_Visualization=OFF`,
     `BUILD_MODULE_ApplicationFramework=OFF`
   - DataExchange only if STEP export is wanted (2026-10-12: it is;
     `Kernel::write_step` uses `STEPControl_Writer`)
   - `USE_TCL/TK/FREEIMAGE/OPENGL/GLES2/VTK/TBB=OFF`
   - `USE_FREETYPE=ON` with a static FreeType built for the same slices.
     Text/emboss (`Font_BRepFont`) needs it. (2026-10-12: not any more;
     `text` is laid out in Rust with rustybuzz and bundled fonts and
     reaches OCCT as Bézier profile segments, so FreeType can stay off.)
2. **Toolkits.** Only these are needed: TKernel, TKMath, TKG2d, TKG3d,
   TKGeomBase, TKBRep, TKGeomAlgo, TKTopAlgo, TKPrim, TKBO, TKBool,
   TKFillet, TKOffset, TKMesh, TKShHealing, plus TKService (for Font) once
   text lands.
3. **Packaging.** Merge each slice's `.a` files into one `libocct.a` with
   `libtool -static`, then
   `xcodebuild -create-xcframework -library … -headers …` gives
   `OCCT.xcframework`. Build it in CI (GitHub Actions macOS runner, cached by
   OCCT version) and publish it as a release artifact. Don't build it on
   developer machines.
4. **Rust side.**
   - Targets `aarch64-apple-ios` and `aarch64-apple-ios-sim`.
   - `build.rs` switches to `rustc-link-lib=static=occt` plus `c++` when
     the target OS is iOS, and points `OCCT_DIR` at the matching XCFramework
     slice.
   - `cxx-build`/`cc` already picks the iOS SDK from the target. The facade
     itself needs no change.
   - The makeshift core then ships as a static lib (or via UniFFI/swift-bridge)
     into the Swift app.
5. **Size and speed.** Expect tens of MB of static archives before
   dead-stripping. Measure the app-size delta with `-dead_strip` and LTO.
   Run the timing example on an iPad (M-series iPads should be close to the
   M1 numbers above).
6. **Licensing.** LGPL-2.1 with static linking in an App Store app needs the
   legal review already flagged in ADR 0001, before any TestFlight
   distribution.

## Didn't do / known gaps

- ~~Chamfer, revolve, sphere, draft, `UnifySameDomain`, transforms (`move`,
  `mirror`) are not in the facade yet.~~ All added with the evaluator
  (2026-10-11), plus face extrude/revolve, `push`, nut traps and STEP
  output (2026-10-12).
- ~~Profiles are line segments and full circles only (no arcs).~~ Arcs, and
  cubic Béziers for `text`, are supported now.
- No multi-threading.
- No OCCT 8, and no iOS build.
- 3MF is not yet checked in a slicer, and STEP output (2026-10-12) not yet
  opened in another CAD program.
- The workspace `Cargo.lock` gained `cxx` and `cxx-build`, and their deps.
- `cargo test --workspace` now needs OCCT installed (CI too).
