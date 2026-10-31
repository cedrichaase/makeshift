# Changelog

All notable changes to makeshift are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/). There is no release
yet, so changes are grouped by date until 0.1.0.

## [Unreleased]

### Changed
- App viewport: wheel zoom is gentler. A mouse notch is x1.04 (was x1.08),
  a scroll not recognised as a mouse wheel (WebKitGTK/Chromium notch of
  ~50-100 px, trackpad) zooms 0.0005 per pixel instead of 0.005, ctrl+wheel
  pinch 0.003 per pixel, and no single event zooms more than two notches.
- App viewport: scrolling always zooms (to the cursor), whether it comes
  from a mouse wheel or a trackpad; it no longer orbits the model. A mouse
  wheel on Linux (WebKitGTK) was sometimes taken for a trackpad and
  rotated the view. Shift+scroll still pans; drag to orbit.
- Example `25_rear_light_clamp`: `clip_slot_d` is now the depth of the
  slot the clip's hook sits in (floor to the underside of the lips, 3.5mm),
  not how deep the channel is cut. The floor and the rear face stay where
  they are (new fixed param `clip_depth`, 4.7mm, floor to rear face), so the
  body's outer shape does not change with it. The lips are `clip_depth -
  clip_slot_d` thick (1.2mm), derived, and an `assert` stops
  `clip_slot_d >= clip_depth`. A smaller `clip_slot_d` makes the lips thicker
  (tighter fit), a larger one thins them. The `clip_lip_t` param is gone
  and the rear-face fillet is `min(0.5mm, lip / 2)`. Reason: user feedback
  (a smaller slot depth should mean thicker lips, with the floor and rear
  face fixed). At the defaults the geometry and the 3MF are byte-identical
  to before.

### Added
- App viewport: dragging one face of a selection of two or more faces moves
  them all (design doc §4.1). Each face moves by the same travel, measured
  along the grabbed face's normal and snapped to the grid, along its own
  outward normal; selecting a block's two opposite sides and pulling
  thickens it on both sides. All the edits (literals, params, `push`
  statements, new `push`es appended per body) are one text transaction and
  one undo step. Faces one number drives share it (the grabbed face, or the
  first of them, sets it); faces that are not draggable stay put and the
  label says so. The preview offsets every face, shows a prism ghost per
  flat face and renders the combined source, falling back to the last value
  that evaluated. Pressing an unselected face still drags only that face.
- Reverse engineering, phase 4 (concept §3.14, T17): `makeshift intents
  --reference FILE [--json] [--top N] [--apply ID|all]`: cleanup for a
  model re-made from a reference, each rewrite verified against the
  file's `reference` statements: `repeated-literal` and `feature-size`
  (a value written in several places, or a feature's size, as a `param`
  with a `##` line saying where it was found; a radius becomes a
  diameter), `derived` (a literal that is a param, half or twice one, or
  the sum or difference of two), `round-within-tol` (an unround value to
  the nearest 0.05 mm), `measured` (kept as a param with `## … Measured
  from the reference.`), `rect` / `circle` (a closed run of lines and arcs
  that is an axis-aligned, possibly rounded rect, or arcs of one circle)
  and `symmetric` (mirrored extrude pairs as one half and `mirror plane:`).
  Class `exact` when every body stays identical, `within-reference` when
  each changed body keeps its max deviation within `tol:` and raises it by
  at most half of it (a body already over `tol:` gets only exact
  rewrites). `--apply all` applies the best verified candidate and looks
  again (at most 60 rounds); `--json` gives `makeshift.intents-reference/1`.
  Detectors in `makeshift_eval::cleanup`; `intent::Class` gains
  `WithinReference`.
- `makeshift flex FILE [--param NAME=LO..HI]... [--steps N] [--json]`
  (concept §3.14, T18): each numeric param at ×0.9 and ×1.1 (or a sweep),
  one evaluation per run through the memo kernel; reports bodies whose
  solid count or validity changed, failing statements with lines and
  references whose face or edge count changed (§8.1). Exit 1 when a run
  breaks; `--json` gives `makeshift.flex/1`. On the corpus: 227 runs, 5
  breaks (benchmarks, phase 4).
- Agent guide `.claude/skills/reverse-engineering/SKILL.md`: the
  reverse-engineering loop as commands, JSON and exit codes, pitfalls.
- `makeshift_eval::Options::unify` (`Unify::Off` by default,
  `BodyBooleans`, `AllBooleans`): **experimental**, unifies faces after
  booleans to measure decision D4; nothing sets it but the measurement
  test (`crates/makeshift-eval/tests/d4_unify.rs`, ignored). Results in
  the benchmarks ("D4 measurement"); the default is unchanged.
- `tools/re-bench/params_recovered.py`: the phase 4 acceptance metric
  (47 % of 47 params recovered by value on the 2.5D set; the target of
  80 % is not met, see the benchmarks).
- App, reverse engineering (concept §3.13, T15; desktop only; built and
  unit-tested, not yet tried in a real window): a body with a `reference` statement gets a **reference
  ghost** (translucent, unpickable, in the reference colour, placed as the
  statement and the rigid steps after it put it; toggled per body in the
  Bodies menu or the new Reference panel, view state only), a **deviation
  heatmap** (the body coloured blue -tol, white 0, red +tol as
  `compare --heatmap`, with a legend, the tolerance, the share within it
  and the worst regions, each with "show" to fly to it), a **section
  view** (a clipping plane per axis through model and ghost, both outlines
  drawn on it) and **inspect** (hold Alt over the ghost: it becomes
  pickable, hovering a face shows its type, radius, angles and a literal,
  "Copy value" copies it). New command `reference_view(source, body,
  heat)`; STEP files are read once per content through the memo kernel.
  Placing the reference, the per-vertex deviation and the heatmap's mesh
  refinement are shared with the CLI in `makeshift_eval::reverse`
  (`compare --heatmap` and `render --png --ghost --heatmap` give the same
  output as before).

### Changed
- `inspect --frame auto` (and `section --frame auto`) score a frame by
  0.4 × the share of planar area it squares, 0.4 × the share of planar
  faces, and 0.2 × the share of cylinder, cone and torus area whose axis
  it squares (was planar area alone). On the light mount's STEP the tube
  frame `(0, -30deg, 0)` now ranks first (0.722; the file's own frame
  0.412), where planar area alone preferred the file's frame.
- examples/25: hook slots moved 1 mm to match the reference; found by
  `compare --deviation` (the slots in the clamp's pocket floors were `gap`
  further from the tube than the reference's: the `+ gap` in the slot's
  `at:` in `def socket` is gone). The pockets' helper bodies
  `sockets_pos`/`sockets_neg` are one tool body `sockets` again (no
  disjoint-solids warning for tool bodies); the export is byte-identical
  to the two-body version.
- **No disjoint-solids warning for tool bodies** (spec §7, 2026-10-31; concept §3.10, T9): a body that is used as the operand of `join`, `subtract` or `intersect` and neither exported (an `export` names other bodies) nor made may be several disjoint solids without a warning. Without any `export` every body is exported, so the warning stays.
- Viewport zoom is finer: a mouse-wheel notch zooms about 8% (was 16%) and a
  trackpad pinch half as far per event. Touch pinch is unchanged (it tracks
  the fingers 1:1).

### Added
- **`makeshift propose REF.step`** (reverse engineering, phase 3, T13;
  concept §3.12): a draft `.shift` from a STEP file, `[--solid N | all]
  [--frame auto|rx,ry,rz] [--name NAME] [-o DRAFT.shift | --append
  MODEL.shift] [--json]`. Per solid: a body with a `reference` statement
  (its own frame, `--frame auto` by default, squared exactly on the
  solid's near-axis faces before sectioning); the solid along the frame
  axis whose slabs best reproduce its volume, as one verified sketch and
  extrude per slab between the planes across that axis (sections taken
  clear of the faces across it; a B-spline run is drafted as a straight
  line, and a slab that still doesn't fit takes its leaner neighbour's
  section, each noted as a `# TODO`); full holes across it as subtracted
  `cylinder` tool bodies; round and fillet families across it as `fillet`
  statements where the reference writer names their edges on the draft
  (largest first, before the cuts); params for round values that occur in
  more than one place (`width`, `hole_d`, `fillet_r`, else `p1`…); and a
  `# TODO` with the faces for every candidate it doesn't express. Each
  hole and fillet is kept only while the draft evaluates; the draft is
  formatted, evaluated and compared with the reference (volume, common
  volume, max deviation at the statement's `tol:`), the comparison on
  stderr; `--json` gives `makeshift.propose/1`. Synthetic benchmark: the
  2.5D corpus parts, exported and turned, come within 1 % volume
  (`docs/research/reverse-engineering-benchmarks.md`, phase 3b).
- **`makeshift remedies` for evaluation failures** (reverse engineering,
  phase 3, T14; concept §3.9): when a fillet or chamfer fails (the kernel
  rejects it, or the body check finds the result invalid), `remedies FILE`
  prints the diagnostic and offers rewrites, each verified by evaluating
  the rewritten file (at most 40 evaluations in all, without the
  edge-by-edge diagnosis, through a memo kernel): `fillet-earlier` (the
  statement, with the value bindings it uses, moved before the latest
  `subtract`/`cut`/`join`/`intersect`/`hole`/`pocket` of its body where
  the file then evaluates: log 2.1's fix, offered first), `fillet-split`
  (one statement per `+` term of the subject, or per face pair as the
  reference writer names them, neighbours merged back while it works) and
  `fillet-smaller` (the largest radius in 0.1 mm steps below `r:` that
  works, by bisection; flagged as changing geometry); `chamfer-*` for
  chamfers. Same shape as the design-rule remedies (id `kind@line`, rule
  `evaluation`, `--apply ID`, `--json`); the exit code stays 1 while the
  file doesn't evaluate. The T8 failure diagnostic's help now ends with
  "`makeshift remedies FILE` tries other orders and sizes".
- **`makeshift render FILE --png OUT.png`** (reverse engineering, phase
  3, T16; concept §3.13): a picture of the exported bodies (or `--body
  NAME`) instead of the exports, from the software view renderer (the
  same bytes for the same input): `--view iso|front|back|top|bottom|left|right`,
  `--width`/`--height`; `--ghost` adds the body's `reference` solid,
  translucent, where the statement places it and carried by the `move`s
  and `rotate`s after it; `--heatmap` colours the body by its signed
  distance to that solid (blue −tol, white, red +tol; long triangles are
  split first so a colour doesn't smear across a face); `--highlight REF`
  marks the faces or edges a reference expression names on the finished
  body (resolved as `explain` does, `makeshift_eval::explain::explain_final`).
- **`makeshift section --sketch NAME`** (reverse engineering, phase 3,
  T12; concept §3.4): the section's loops as a `sketch NAME on: PLANE`
  block (lines, `arc r: at: start: end:` or `arc from: to: through:`,
  circles; values rounded to 0.5 / 0.1 / 0.05 mm, else 0.01 mm), printed
  only after it is verified: evaluated, extruded 0.2 mm about the same
  plane and cut again, its section within `--tol` (default 0.01 mm) of
  the original both ways. Sampled (B-spline) pieces are refused as
  `unsupported: …` with their span (exit 1). `--into FILE.shift` offers it
  as a rewrite (id `sketch@LINE`, inserted before the first body and its
  comments; FILE must still evaluate), `--apply ID` writes it; `--json`
  adds a `sketch` object to `makeshift.section/1`.
- **`makeshift inspect --decode`** (reverse engineering, phase 3, T10;
  concept §3.11): every measured value in the chosen frame (radii,
  distances between parallel planes, plane offsets, axis positions,
  tilt angles) classified as round (with its step), derived (a sum,
  difference or `atan` of two earlier values, a hint only), relation
  (equal to or symmetric with another), noise (within 0.01 mm of another)
  or unround (measured). JSON: a top-level `decode` object in
  `makeshift.inspect/1`.
- **`makeshift inspect --features`** (T11): feature candidates per solid
  with their faces and an evidence score: prisms (extrude direction,
  length, symmetry), revolves, holes and bores (through or blind),
  round and fillet families by radius with the face pairs they join,
  chamfers, patterns and mirrors; the faces no candidate covers are
  listed. JSON: a `features` object per solid.
- **`makeshift inspect FILE`** (reverse engineering, phase 1; concept
  `docs/design/reverse-engineering.md` §3.3): for a STEP file's solids
  (`--solid N`) or a `.shift` file's exported bodies (`--body NAME`, `-D`),
  the STEP header (schema, system, units, products, placements), per solid
  volume, area, exact bbox, centre of mass, solid/shell/face/edge counts and
  validity, mirror planes, faces one per line (`--faces`) or grouped by type
  and parameters with coplanar splits merged (`--group`), and for two
  solids their relations: shared planes, parallel faces, minimum distance
  with its points, interference volume, and with `--nudge` the common
  volume under ±0.04…1 mm moves. `--frame rx,ry,rz` turns the input first
  (as `rotate by:`); `--frame auto` lists frames that square the faces and
  uses the best. STEP solids and `.shift` bodies print the same schema;
  `--json` gives `makeshift.inspect/1`.
- **`makeshift section FILE --plane xy|xz|yz --at OFFSET`**: the section by
  a standard plane offset along its normal (as `xz.offset(OFFSET)`), as
  closed loops of lines and arcs with centres, radii and tangency, in the
  plane's sketch coordinates (spec §6.2); `--svg`/`--png` draw it, and
  `--against FILE2` overlays a second input with the difference hatched.
  `--json` gives `makeshift.section/1`. Outputs are byte-identical across
  runs and only written where asked.
- **`makeshift compare MODEL --ref REF.step [--solid N] [--ref-frame
  rx,ry,rz] [--ref-move x,y,z]`** (`--summary`, the phase 1 form):
  reference and model volume, area, size, face counts by type (coplanar
  splits merged), validity and shells, with deltas, plus the common volume
  and both differences (model − reference, reference − model). `--json`
  gives `makeshift.compare/1`. `--deviation`, `--faces` and `--tol` report
  `unsupported` (phase 2).
- **Reading STEP in the kernel** (ADR 0008, decision D2):
  `Kernel::read_step` reads AP203/AP214/AP242 bytes (50 MB cap, malformed
  or truncated input is an error, never a crash) into solids in mm with
  their product names, placements and the header as written;
  `MemoKernel` caches it by content. Analysis queries `surfaces`, `curves`,
  `section`, `min_distance`, `nearest`, `inertia`, `face_adjacency`,
  `shell_count`. The kernel-free analysis is the new crate
  `makeshift-reverse`.
- **`reference` statement** (spec §7.2, ADR 0008): `reference "<file>" solid: product: rotate: move: tol: except:` in a body block parses and formats (labels in that order). It has no geometric effect and evaluation never reads the file: every output of `render`, `export` and `make` is byte-identical with or without it. Evaluation records each statement in `Outcome::references` (file as written and resolved, solid or product, rotate, move, tol, the `except:` faces of the body at the statement, its line, the body's state there, and the `move`/`rotate` steps after it). Errors at their spans: outside a body, before the body has material, `solid:` with `product:`, wrong label types.
- **`makeshift compare MODEL.shift`** (reverse engineering, phase 2; concept §3.5, §3.6): compares every body's `reference` statements (`--body NAME` picks one) at the statement, in the modelling frame; `--ref`, `--solid`, `--ref-frame`, `--ref-move` and `--tol` override. A missing reference file is an error naming the statement's line (exit 2). `--deviation [--tol L] [--except REF]...`: two-way signed surface deviation of meshes at a fixed deflection (a tenth of the tolerance, 0.001…0.01 mm, single-threaded) with histograms and p50/p95/p99, the worst samples and every region's worst sample re-measured exactly on the B-rep, regions over the tolerance per face with the model face as a stable reference (the `fmt --suggest-refs` writer) and the line that made it, and the reference face's type and parameters; exit 1 when a region outside `except:` / `--except` (face references or indices) is over the tolerance. `--faces`: face-by-face match with parameter hints. `--heatmap OUT.3mf`: a separate debug 3MF of the model mesh with vertex colours (3MF materials extension), never written into an export. The JSON schema is now `makeshift.compare/2` (a `comparisons` array).
- **`makeshift check --references`**: every `reference` whose file is present is compared (summary and deviation) and fails beyond its `tol:`; a missing file is a warning. Without the flag `check` reads no reference file.
- **`makeshift align MODEL.shift [--body NAME] [--ref REF --solid N] [--json] [--apply ID]`** (reverse engineering, phase 2; concept §3.7, T6): the `rotate:` and `move:` that lay each `reference` statement's solid onto the body at the statement. Guesses from both solids' principal axes (24 axis maps, and mirrored), the statement's current pose and `inspect`'s frame proposals; iterative closest point on samples of the reference's mesh against the body's mesh, refined on the samples near the body (so where the model departs from the reference doesn't pull the fit), snapped to round values (15°/1°/0.1°, 0.5/0.1/0.01 mm) while the median distance stays within twice the fit's plus the mesh deflection. Offered as a verified rewrite of the statement (`align@LINE`, formatted, evaluated): the deviation (largest distance both ways, outside `except:`) with the new pose is not worse than with the current one. A mirror image is reported as `MIRRORED` and never offered (exit 1). Without a statement, `--ref` names the file and the pose prints as `--ref-frame`/`--ref-move` flags and as a statement to paste. `--json` gives `makeshift.align/1`.
- **`makeshift explain MODEL.shift (--line N | --ref EXPR --at LINE) [--json] [--png OUT.png --view V --width PX]`** (concept §3.8, T7): every face or edge reference on a line (subjects and label values of its statements), or one expression, evaluated at its point of use (the body before the statement, as `fmt --suggest-refs` cuts the source): how many faces or edges, each with type (and radius), centre and area or length, the reference writer's most stable name for the selection and for each element (with the lazy bindings it needs), and a verdict on what is written (the same, a pick, a selector that only names them while nothing else matches, or another name that coincides). `--png` draws the body there with the selection highlighted (faces in the accent colour, edges as thin tubes; `makeshift_reverse::view`, merged from `re-view`). `--json` gives `makeshift.explain/1`. `refwriter::write_references` names several edge sets with one verifying evaluation.
- **Fillet and chamfer failures name their edges** (concept §3.9, T8): when a fillet or chamfer fails, or the body check blames it for an invalid solid, it is retried one edge at a time (at most 24 edges, on the evaluator's kernel, only after a failure), and the diagnostic gains a note listing the edges that fail alone, each by its most stable name (found in the source cut before the statement) or index, a point on it, and the earlier fillets or chamfers whose faces it meets, with their size as written; when each edge works alone, the edges without which the rest works (leaving one out at a time), else that they fail only together. A help line suggests a smaller size or an earlier fillet. `Diagnostic` has a `notes` field; the CLI prints them as `= note:`.
- **`check` warns about fillet and chamfer subjects only picks can name** (concept §3.10, T9): a subject written with a pick (`face_near`, `edge_near`, `.near(…)`) for which the reference writer finds no generator name or selector at its point of use gives `this subject can only be named by picks: …; build the faces in this body, or name the feature` at the subject. The file is evaluated only when it has such a subject. The corpus has none.
- **`inspect` / `section --frame ref`**: a `.shift` file's bodies as they are at their `reference` statement; a STEP file's solid placed by the statement of `--ref-of MODEL.shift [--ref-body NAME]` (`section` also `--against-ref-of`, `--against-ref-body`).
- **`write_3mf_vertex_colors`** in the kernel's 3MF writer (debug output only); **`refwriter::write_face_references`** names several face sets with one verifying evaluation; `makeshift_eval::reference::name_faces` names faces of a body state (stable reference in the final body, and the feature that made them).
- **`makeshift measure FILE [--json] [-D name=value]...`**: prints, for each
  exported body, the exact B-rep volume, surface area, bounding box (OCCT
  optimal box) and size, solid and face counts and validity, with three
  decimals; `--json` gives a stable array. New `Kernel::surface_area`.
- **Corpus example `25_rear_light_clamp`**: a screwless two-part mount
  for a clip-on bike rear light on a 13.5mm tube, re-modelled from a STEP
  reference and within 0.03 % of its volumes and 0.01mm of its extents.
  The clamp carries an undercut slot for the light's clip, cut by a helper
  body built in the slot's own frame and rotated into place; the cap's
  flanges snap into pockets on the clamp's sides. The clip's dimensions
  are `clip_*` params to check with calipers. Both parts are in print
  poses; there is no `make` (the reference's sharp tips and 16mm bridge
  break the FDM rules). No existing example changed.
- **`tools/step-probe/`**: small stand-alone OCCT programs (face dump,
  tight bbox in a rotated frame, planar sections, clearance between two
  solids) used to read the STEP reference for example 25. A stopgap until
  makeshift can inspect STEP itself; `docs/research/reverse-engineering-step.md`
  logs the job and lists the tooling it lacked. Retired again on
  2026-10-30 by `inspect`, `section` and `compare`: only its README is
  left, mapping each probe to the command that replaces it.
- **Corpus example `24_climbing_hold`**: a bolt-on climbing jug, about
  100 x 90 x 58mm, for an M10 bolt. A drafted mound with a filleted rim and
  a scoop cut across it whose lip overhangs, a bolt hole with a head and
  washer recess (explicit dimensions: M10 is not in the fastener table),
  a `load 1kN … held:` on the scoop wall with the back held, and an FDM
  `make` in PETG. `check` reports a load factor of 14 and no findings.
- **The desktop app and CLI build on Linux** (tested on Arch, x86_64).
  Without `OCCT_DIR` the kernel now looks for OCCT under `/usr` on
  non-Apple targets (Arch's `opencascade` package) instead of Homebrew's
  path. Arch's OCCT 7.9.3 heals an invalid fillet into a valid solid when
  a cylinder is fused onto it afterwards (accepted since validity is checked
  once per body), so `invalid_result_is_blamed_on_its_feature` now follows
  the fillet with a `move`, which stays invalid on every build.
- **The app runs on a real iPad.** The bundle id is now
  `com.cedrichaase.makeshift` (was the placeholder `org.makeshift.app`),
  signed with a personal development team; `app/README.md` has the steps.
  As in the simulator, the evaluator isn't built for iOS yet, so the
  viewport shows no model there. On macOS the app's config directory
  moves to `~/Library/Application Support/com.cedrichaase.makeshift/`;
  move `makeshift.ini` there by hand to keep it.
- **Slicer presets in the 3MF** (spec §16.7). When the machine profile
  names its slicer presets, a made body's 3MF now opens in OrcaSlicer
  with the printer, print and filament preset selected:
  `Metadata/project_settings.config` names them, one filament slot per
  distinct preset, and each object prints with its own. Keys the file
  leaves out come from the named system preset, so the presets open
  unmodified. A profile's `[slicer]` takes `bed` (Orca's bed type).
  PrusaSlicer still gets per-object settings only: it fills a partial
  project config with its defaults.
  - **The app's File → Export and `render -o`** now carry a made body's
    slicer settings and presets too; they used to write a bare mesh. A
    made body there lies as its `make … rotate:` turns it. `export`
    statements' 3MFs carry them as well, in the export's orientation.
  - **`creality/k1`**: the filament presets are now OrcaSlicer's real
    names (`Creality Generic PLA`, `… PETG`, `… ABS`, and new `… ASA`,
    `… TPU`); the old `Generic PLA @Creality` names don't exist in
    OrcaSlicer 2.4.2. `bed = "High Temp Plate"`.
  - Without a profile (`printer = fdm`) there is no preset to name, so
    the 3MF carries settings only.
- **Example `23_spring_carabiner`**: a smaller carabiner (1 kN, factor
  2.4 in nylon) whose gate is a printed spring. A 2.4mm leaf grown out
  of the gate side is both hinge and spring, and its head keylocks on the
  nose. A `bear` joint there lets the leaf share the pull; without it the
  frame holds about half as much. Opening it 10mm bends the leaf to about
  27 MPa by hand estimate (`flex` stays unverified).
  Its edges around the gate are rounded: the frame's ends at the gap, the
  nose, the barb's root and the notch (fillets of 0.5 to 3mm, each corner of
  the head opposite one keeping 0.5mm clear); the estimate is unchanged.
- **`bear A on: B`: joints for strength estimates** (spec §16.9, ADR 0007
  item 7). In a body block, it says that faces bear on each other once the
  load is on, a gap that closes, such as a gate's nose in its notch. The
  estimate takes the pieces on either side as one. A body whose solids
  its joints join into one, such as parts printed in place, no longer
  gets the disjoint-solids warning.
- **Example `22_carabiner`**: a carabiner in nylon whose gate carries
  load, sized so the strength estimate holds 5 kN along its long axis
  (factor 2.1, 2 wanted). The gate prints in place on a knuckle in a
  socket and opens 12mm; two `bear` joints let it carry part of the pull.
  Without them, the frame is a hook and the estimate falls to a factor
  of 0.5.
- **Strength estimates** (spec §16.9, ADR 0007). `load 40N on: shelf.top
  dir: -z held: plate.back` says where the body is held, and the load is
  estimated:
  - the body as made is cut by planes that separate `held:` from the
    load. Each cut's force and moment come from equilibrium, and beam
    theory spreads them across it;
  - inner corners raise the stress by a concentration factor from their
    radius;
  - FDM parts are weaker across their layers and in their infill.

  The weakest spot gives a factor against the material's strength. A
  static load wants 2, a cyclic one 4, an impact 5. A load that reaches
  it is **estimated** (a new status, apart from met), else violated.

  The new rule `strength` reports the weak spot, for example "about 46
  MPa at the sharp inner corner between `base.top` and `plate.right`
  (×2.1 for the corner), where PLA takes about 45 MPa: factor 1, 2
  wanted". Without `held:` a load stays unverified, as before.

  Every bundled material has `strength` (MPa), and FDM and powder
  materials `layer_strength`; profiles can override both.
- **Remedies for a weak load** (spec §16.6), each `for: <load>`,
  verified, smallest first and one of each kind:
  - a fillet in the corner;
  - a gusset on the corner's edge (`gusset edge(base.top, plate.right)
    size: 16mm thickness: 4mm for: books`);
  - a thicker section;
  - for FDM, when the weak cut lies along the layers, turning the part.
- **A Teardrop tool in the app** (spec §6.3, design doc §5.2). The sketch
  strip has a Teardrop tool (D), drawn like a circle: drag from the
  centre outwards, with a live outline of the circle and its point. It
  writes `teardrop at: (x, y) d: N`, with `tip:` only when it isn't the
  default 90deg (+v). The point is the quarter turn nearest world up, so
  a hole drawn on a side face points up; Shift while dragging points it
  along the drag. A drawn teardrop is sized (its ⌀ label edits `d:` or
  `r:`), moved by its centre handle and snapped to like a circle:
  `makeshift_eval::SketchShape::Circle` carries a teardrop's circle with
  its `tip`, and a teardrop written without `at:` gets one inserted when
  it is moved, as a circle does.
- **The app's Fix panel** (spec §16.6, design doc §7.5). Next to Simplify,
  in the same look: the verified remedies for the design-rule findings of
  the file's `make`s, as `makeshift remedies` lists them. One entry per
  finding (`fdm/min_wall · plate`), its remedies best first, each with its
  title, a "changes shape" or "same shape" chip, the rewritten code and
  what the check now says; hover highlights what it is about in the text,
  and **Apply** writes it as one undoable, formatted edit. The Fix button
  shows only while there is something to fix (a file without a `make`
  never asks), with a badge counting the findings. A new `remedies`
  command computes the list after each render as the lowest-priority job
  on the engine, like `intents` (a render cancels it); on iPadOS it says
  evaluation is unsupported. `MAKESHIFT_BENCH=selftest-fix` runs it end
  to end.
- **Text in the app** (design doc §5.8, spec §13). A **Text** tool (T) in
  the sketch strip places a `text` like a shape: on a face, the face being
  sketched on or the datum plane, into the open sketch there or a new one,
  so it is moved, extruded and cut as a sketch. A click places it at a
  size that reads at the zoom; a drag sets the cap height (on the grid).
  The new text is picked with its string selected, so typing replaces
  "Text". A picked text (a click in its ink box; a double click edits the
  string) has a bar below it: the string, previewed while typing and
  written on Enter (quotes and braces escaped); a font list with each
  name in its own face, previewed on hover; and the size (cap height).
  Dragging a corner of its ink box scales it about the opposite corner,
  rewriting `size:` and `at:` together. Values written as expressions are
  read-only and say why. The render payload has each text's values and
  literals (`TextRow`) and its glyph outlines; new `fonts` and `font_file`
  commands feed the picker. `MAKESHIFT_BENCH=selftest-text` runs it end to
  end.
- **Six more bundled fonts** (spec §6.3), all SIL OFL: `"IBM Plex Mono"`,
  `"Zilla Slab"`, `"Varela Round"`, `"Bebas Neue"`, `"Allerta Stencil"`
  (bridged counters, for cutting through) and `"Pacifico"` (a joined
  script: overlapping letters union, §6.4). About 0.95 MB in the binary.
  Each licence is beside its font in `crates/makeshift-eval/fonts/`.
- **Face snaps when moving a sketch** (design doc §5.3). Besides
  centring, a dragged sketch now snaps:
  - **flush with a straight edge** of the face it sits on, its own side
    touching the edge (also a hole's edge). The edges come from the B-rep,
    so rounded or L-shaped faces work too;
  - onto the face's **quarter lines**, when the sketch fits twice across
    the face that way (two copies, one in each half);
  - into the **mirror position** of an identical sketch on the same face,
    across one of the face's centre lines. "Identical" means the same shape,
    moved or mirrored. The other sketch can be one an extrude or cut has
    used, so bosses and pockets mirror too.
  While dragging, the face's centre and quarter lines show faintly; the
  HUD says what snapped ("flush with an edge of b.top and on a quarter
  line of b.top", "mirroring pocket across b.top"). Any face, not only
  rectangles, now offers its centre and centre lines (the middle of its
  box). Alt still turns snapping off.
- **Moving an extrude or cut on its face** (design doc §5.4): select one of
  its faces and drag the knob at its sketch's centre. It snaps like a
  sketch, including into the mirror of an identical feature, previews as
  a ghost, and writes the sketch's moved literals on release.
- **Copy reference with ⌘C** (Ctrl+C on Windows and Linux; design doc
  §3.4). With faces, edges or a body selected in the viewport and the
  focus outside the editor, ⌘C puts its reference on the clipboard to
  paste into the code: `b.top`, `boss.sides`, `edge(b.top, b.front)`, the
  body's name. It is the same verified reference the GUI writes itself
  (`select_faces` has a new `"exact"` mode for faces). If it names a
  feature that has no name yet, the name is added in the same step
  (`cut1 = `, spec §13), undoably, so the pasted reference resolves; the
  status line says so.
- **Manufacturing intent, phase 1** (spec §16, ADR 0006). Optional: a file
  without it evaluates, renders and checks exactly as before.
  - **Requirements** are values: `environment`, `temperature min: max:`,
    `chemical`, `contact`, `load`, `flex`, `accuracy`, `finish`, `weight`,
    `cost`, `quantity`. Written in a body they apply to it; a top-level
    one is adopted with `require name`, and a `def` can supply a set.
  - **`for:` on any statement** links it to the requirement or target it
    is for, even one written later (`param wall = 5mm for: block.radial`).
    Unknown or wrong links are errors, the formatter puts `for:` last and
    rename follows links.
  - **`fdm` targets** (`printer = fdm nozzle: 0.4 enclosure: false`) with
    values the geometry can use explicitly (`printer.min_wall`,
    `printer.hole_fit`, `printer.press_fit`), usable as `param` options.
    `via:` profiles are reported as unsupported for now.
  - **`make block with: printer`** derives the material from a bundled
    TOML material table (filter by hard requirements, rank by soft ones in
    written order) and the print settings, with overrides (`material:`,
    `perimeters:`, `infill:`, `layer:`). It writes no files yet.
  - **`makeshift check`** evaluates intent files and prints, per body, the
    material and why, the settings, and each requirement as met,
    violated, unverified, traded off or not checked, with the statements
    that address it. A violated requirement is a warning.
  - **Units** `N` `kN` `Nm` `g` `kg` `degC`, without a default unit.
  - New crate `makeshift-make` (requirements, materials, the FDM process,
    derivation), and `examples/15_bearing_block.shift`.
- **Manufacturing intent, phase 2** (spec §16.3–§16.6): design rules,
  remedies, and a second process. Still optional: rules run only for
  bodies with a `make`, and plain files are unchanged.
  - **Design rules** on the body as it is made, each a warning at the
    statement that made the face, naming it (`` `b.side(seat)` (line
    34) ``): `fdm/min_wall` (ray-cast wall thickness against three nozzle
    widths), `fdm/overhang` (faces steeper than 45deg, with hole ceilings
    and flat ceilings held on both sides up to `max_bridge:` 10mm counted
    as bridges), `fdm/bed` with `bed:`. `check` lists every rule as ok,
    failed or not checked. A `load` with `dir:` says how it runs to the
    layers as printed.
  - **`laser` targets** (`cutter = laser stock: plywood_6mm`) cut stock
    from a bundled table (plywood, MDF, acrylic at nominal thicknesses).
    The stock is chosen by the plate's thickness, then by the
    requirements. Rules: `laser/plate` (a flat plate of constant
    thickness, else the faces that break it), `laser/thickness`,
    `laser/min_web`, `laser/bed`. Values `cutter.thickness`,
    `cutter.kerf`, `cutter.min_web`; the kerf is never compensated
    implicitly.
  - **`make` writes files** with `makeshift render`: `<body>.3mf` for
    fdm, turned by the new `make … rotate:`; `<body>.svg` and `<body>.dxf`
    (the plate's outline, inner contours first) for laser. A body with a
    `make` and no `export` is no longer also exported by default.
  - **`makeshift remedies FILE [--json] [--apply ID]`**: verified
    rewrites that fix findings: raise the literal or `param` behind a thin
    wall, turn the body for printing (`rotate:`, ranked to keep loads
    where they were relative to the layers), or set a plate's thickness
    to `cutter.thickness`. Geometry changes get `for: <target>`.
  - **`for:` on value bindings** (`t = cutter.thickness for: cutter`), as
    §16.2 already said every binding takes it; it used to be a syntax
    error.
  - `examples/15_bearing_block.shift` now prints lying on its back
    (`make block with: printer rotate: (-90, 0, 0)`, the remedy `check`
    led to): upright, the top of the bearing seat overhangs 90deg. No
    geometry change; its `make` writes `block.3mf` in that orientation
    instead of the default export. New `examples/16_tool_rack.shift`, a
    laser-cut rack.
- **Manufacturing intent, phase 3** (spec §16.7): machine profiles,
  slicer settings, order sheets and pinning. Still optional.
  - **Profiles** with `via:` (`printer = fdm via: "creality/k1"`): TOML
    files with the machine's values, materials or stock (with spool,
    price, slicer preset and datasheet overrides), values of its own
    (`printer.snap_clearance`) and slicer preset names. Looked up in
    `profiles/` next to the file, then the user's profile directory
    (`$MAKESHIFT_PROFILES`, else `makeshift/profiles` in the XDG config
    directory), then the
    bundled ones. Labels win over the profile. `check` names the profile
    with its content hash, notes a profile that only the user directory
    has, and shows spool, a price estimate and laser cut settings.
  - **Bundled `creality/k1`** profile for the original Creality K1 (0.4
    nozzle, 220 × 220 × 250 bed, enclosed; PLA, PETG, ABS, ASA, TPU with
    OrcaSlicer's Creality presets). It assumes the stock copper-alloy
    nozzle (`hardened_nozzle = false`); a K1 with a hardened one sets it
    in a project copy.
  - **3MF slicer settings:** a `make`'s 3MF carries layer height,
    perimeters and infill per object for PrusaSlicer and for
    OrcaSlicer / Bambu Studio, applied on top of your own printer and
    filament presets. No project config, which would replace them.
    `export` 3MFs are unchanged.
  - **Order sheet** `<body>.order.md` when the profile has
    `order_sheet = true`: machine, material, settings, presets,
    tolerances on their faces, requirements and design rules.
  - **`makeshift make FILE [--pin]`** writes only the `make` files;
    `--pin` writes the derived material and settings into each `make` as
    labels, and only if the pinned file derives the same.
  - Material and stock words accept any name the target has
    (`materials: [pla_cf]` for a profile's own material).
  - New `examples/17_bag_hook.shift`, a hook for a table edge printed on the bundled K1.
  - Not yet: service profiles (phase 4), a printer preset in the 3MF,
    `cost low` ranked by profile prices, the profile hash in the 3MF, the
    app searching the user's profile directory, the app's Fix panel.
- **Manufacturing intent, phase 4** (spec §16.8): resin, CNC routing,
  powder-bed printing and services. Still optional: plain files are
  unchanged.
  - **`resin` targets** (`printer = resin via:
    "elegoo/saturn-4-ultra-16k"`): five bundled resins (standard, tough,
    water-washable, flexible, high-temp), values `printer.min_wall`,
    `.min_hole`, `.drain_d`, `.hole_fit`, `.clearance`, a layer that
    `finish smooth` makes finer, and exposure left to the resin's slicer
    profile. Rules `resin/min_wall`, `resin/drain` (closed voids that
    trap resin, with where to drain them) and `resin/bed`. `make` writes
    `<body>.stl`.
  - **`cnc_router` targets** (`router = cnc_router via:
    "carbide3d/shapeoko-5-pro-4x4" stock: plywood_18mm`): 2.5D plates
    milled from the top, stock chosen by the plate's thickness, values
    `router.thickness`, `.tool`, `.tool_r`, `.flute`. Rules
    `cnc_router/2.5d` (slanted faces, undercuts), `/thickness`,
    `/depth` (against the flute), `/corner` (inner corners against the
    tool's radius), `/slot`, `/min_web`, `/bed`. `make` writes
    `<body>.svg` (Easel-style grey fills by depth), `<body>.dxf` (layers
    `POCKET_<d>mm`, `PROFILE_THROUGH_<t>mm`) and `<body>.step`;
    toolpaths and tabs stay in CAM. New router stock (plywood, MDF and
    hardwood 12–18mm, HDPE, acrylic, aluminium 6061).
  - **`sls` and `mjf` targets**: PA12, PA11 and TPU 88A; values
    `.min_wall`, `.min_hole`, `.escape_d`, `.clearance`, `.hole_fit`;
    rules `<process>/min_wall`, `/escape` (closed cavities keep their
    powder), `/bed` (in any orientation). `make` writes `<body>.3mf`.
  - **Service profiles** (`kind = "service"`, `shop = service via:
    "generic/sls-pa12"`): a profile of one process plus `[service]`
    (`url`, `upload`, `finishes`, `kerf_compensated`, `notes`). The
    service wraps that process's target; `materials:` / `stock:`
    narrow it, and `make … finish: dyed_black` picks a finish (derived
    for `finish smooth`, and pinned). Services write an order sheet by
    default, with the url, finish, upload files and notes. A service
    profile on a process command, or a machine profile on `service`, is
    an error that says which to write.
  - **`laser/min_hole`** for stock with a `min_hole` (sheet metal), and
    `kerf_compensated` laser services, for which `target.kerf` is 0 and
    the files are at nominal size.
  - **Corner remedy:** `makeshift remedies` fixes a router's tight
    inner corners in one step: a fillet of `router.tool_r` after the
    body's last statement on a verified edge reference, or a fillet
    radius that is too small raised to it, with `for:`. Thicken, orient
    and thickness remedies apply to the new rules too.
  - **Bundled profiles:** `elegoo/saturn-4-ultra-16k`,
    `anycubic/photon-mono-m7-pro` (resin), `carbide3d/shapeoko-5-pro-4x4`,
    `sienci/longmill-mk2-48x30` (cnc_router), and the generic services
    `generic/sls-pa12`, `generic/mjf-pa12` and `generic/sheet-metal`
    (aluminium 5052, mild and stainless steel, acrylic), without prices.
  - **`makeshift-make` API:** `Process::outputs()` returns a `Vec`, with
    a new `Output::Step`; the `Configure` trait (`labels`, `generic`,
    `from_profile`, `set`, with `LabelKind` / `LabelValue`) builds the
    new targets; `Process::check_finish`, `Overrides::finish`,
    `Fix::Radius`; stock rows have `processes` and `min_hole`;
    `geometry::closed_voids`; `Profile::kind` and `Profile::service`.
  - New `examples/18_keycap.shift` (resin, `finish smooth`),
    `19_tool_tray.shift` (cnc_router pockets rounded to `router.tool_r`)
    and `20_strap_clip.shift` (an SLS service with `finish:`). No
    existing example's geometry changed.
  - Not yet: resin cupping and suction, remedies for drain and escape
    holes and for slots, floor webs under router pockets, tabs, several
    processes in one service profile, prices in the bundled service
    profiles, the app's Fix panel.
- **Manufacturing intent, phase 5: the features remedies want** (spec
  §6.3, §7.1, §16.6). Built in, since `use` (§15.5) is still open:
  - **`teardrop`**, a sketch entity: a circle drawn out to a point
    (`tip:` its direction, default up the sketch; `angle:` 45deg; `cap:`
    cuts the point flat), so a hole printed on its side needs no support.
    `.d` and `.r` are the circle's.
  - **`pocket <face> pattern: hex|grid|tri cell: rib: depth: margin:
    round: angle:`** lightens a plate with whole cells only, each
    `margin` from the face's edges and holes; `.walls`, `.floors`.
  - **`dogbone <edges> d:`** relieves a router's inner corners so a
    square part fits; **`gusset <edges> size: thickness: count:`** fills
    inner corners with triangular ribs (`.slope`, `.sides`).
  - **Remedies:** an `fdm/overhang` of a sideways hole drawn as a
    `circle` becomes a `teardrop` pointing up as printed (ranked before
    turning the part); a router's sharp corners get `dogbone … d:
    <target>.tool` as an alternative to the fillet.
  - New `examples/21_motor_mount.shift`: a NEMA 17 bracket with gussets,
    a teardrop boss hole and hex pockets. No existing example changed.
  - Not yet: remedies that write `gusset` (no rule fails for a weak
    corner), T-bones, teardrops in the app's sketch tools.
- **Manufacturing intent, phase 6** (spec §7.1, §16.5, §16.6):
  - **`shell` without `open:`** makes a closed hollow (the solid minus its
    inward offset) instead of leaving the body unchanged. `.inner` is the
    cavity.
  - **`hole … tip:`**: a clearance or tap hole as a 45deg teardrop, its
    point in the `on:` face's frame.
  - **`resin/cup`**: hollows open upwards as printed, which pull a vacuum
    on each peel; turning the part fixes them.
  - **Remedies:** closed voids get drain or escape holes from below
    (`hole printer.drain_d at: [...] on: … depth: …`); a violated
    `weight` gets hex `pocket`s with the target's own wall as ribs; the
    overhang remedy also gives `hole` statements a `tip:`.
- **Turn and scale a whole sketch** (design doc §5.4). A selected sketch
  shows a dashed frame: drag a corner to scale it uniformly about the
  opposite corner (the larger side snaps to the grid, Alt: free), drag the
  knob above it to turn it about its centre (15° detents, Alt: 1°), or
  double-click the knob for a quarter turn. The release rewrites the
  literals themselves (points, `angle:`, sizes, radii, widths), inserting
  `at:`, `angle:` or an svg's `w:` where they were left out, after a
  preview render. Constrained or computed sketches are refused with the
  reason, as for moving; `text` scales but can't be turned. A sketch of a
  single rectangle no longer shows the rectangle's own knob, since the
  frame's does the same. `MAKESHIFT_BENCH=selftest-frame` covers it.
- **Freehand tool: draw a shape, get the real one** (design doc §5.2,
  ADR 0005). With the Freehand tool (F, ✎ in the tool strip) a shape is
  drawn by hand on a face or a datum plane. Lifting the pointer offers
  what it looks like, best first: a line or chained lines, a circle, a
  rect or square (tilted with `angle:`), a right triangle (three chained
  lines with their right angle locked), an equilateral triangle or a
  regular polygon (`polygon sides: n`), any polygon as chained lines, or
  "keep freehand" as a simplified `polyline`. The first is previewed;
  click, 1–5 or Enter writes one, like the shape tools, with round values
  close to what was drawn (40 × 25, not 38.7 × 26.1); Esc drops the
  stroke. Holding still at the end of a stroke takes the best shape
  straight away. ⧉ copies the stroke. Works with every pointer for now.
  Recognition is the new kernel-free crate `makeshift-freehand`, so it
  runs on iOS too, and `makeshift freehand STROKE.json` replays a copied
  stroke from the command line. The app's `selftest-freehand` bench mode
  draws, picks, holds and drops strokes through the real UI.
- **Delete a selected sketch** (design doc §4.4). With a sketch picked in
  the viewport (Select tool), Delete or Backspace removes its whole block
  as one undoable edit, like Delete on a face's feature or a body. Uses of
  its name are marked in the text with "delete dependants".
- **All edges chip for faces** (design doc §3.3). With faces selected, the
  context bar offers **All edges** next to Whole feature / Edges between:
  it selects every edge around the selected faces, like Loop does from an
  edge, ready to fillet or chamfer. It writes the face's loop selector
  (`plate.top.edges`), or a union / picks for several faces. Hovering
  previews it. Backed by `select_faces(…, "edges")`.
- **`scale` feature** (spec §7.1). `scale by: 2` or `scale by: (1, 1, 0.1)`
  scales the body about the world origin, uniformly or along each axis
  (OCCT `BRepBuilderAPI_GTransform`), which is how OpenSCAD's
  `scale([1, 1, k]) sphere()` domes translate. References made before it
  follow the scaled faces without a "suspicious history" warning.
- **SVG import: the `svg` sketch entity and File → Import SVG…** (spec
  §6.3, ADR 0004). `svg "logo.svg" at: (0, 5) w: 30mm` adds the filled
  shapes of an SVG file to a sketch, so a drawing works like anything else
  drawn there: on a datum plane or a face, extruded, cut, inside a rect as
  a hole, moved by dragging its sketch. The path is relative to the
  `.shift` file. The drawing keeps the file's own size (96 user units per
  inch, so `width="30mm"` is 30 mm); `w:` or `h:` scale it uniformly,
  `anchor:` (default `center`) picks the point of its bounds placed at
  `at:`, `angle:` turns it. Each filled path's subpaths are classified by
  containment, and the paths are unioned, so overlapping layers merge and
  unpainted helper boxes drop out. Stroke-only paths are left out with a
  warning; text and raster images in the file are `unsupported`. Parsing
  is `usvg` without fonts or system access, cached by file content. The
  app's File menu (and the toolbar's **SVG…**) picks a file and adds the
  entity to the sketch on the face in sketch mode, or as a new sketch on
  the datum plane picked in the tool strip, written relative to the
  document when the file is beside it; drawings under 5 mm or over 200 mm
  get `w:` / `h:` of 50 mm. `makeshift_eval::Options` has a `base_dir`
  (the CLI and the app set it from the file; `Outcome::base_dir` keeps it
  for the reference writer). New example `14_coaster` with
  `examples/emblem.svg`.
- **Easter egg: Clippy.** With `Clippy=1` in `makeshift.ini` in the app's
  config directory (on macOS `~/Library/Application Support/org.makeshift.app/`),
  the Simplify panel appears as a paperclip with a speech balloon: "It looks
  like you're trying to make `l1`–`l8` a regular octagon." Same list, same
  hover preview, same one-step Apply ("Do it"); only the look and wording
  change. No UI switch; in a browser, `?clippy`. The paperclip is our own
  drawing. `MAKESHIFT_BENCH=selftest-clippy` runs the Simplify selftest in
  this look.
- **Intent suggestions: `makeshift intents` and the app's Simplify panel**
  (ADR 0003). What the literals the viewport wrote probably mean, as ranked
  one-edit rewrites: a rect drawn flush with another rect's side becomes
  `rect at: rect1.bottom.mid size: (rect1.w, 35) anchor: bottom` (it then
  follows the other rect; an unnamed one gets a lazy `rect1 = ` binding),
  a closed chain of lines drawn on the grid becomes a regular `polygon`
  (`polygon sides: 8 at: (0.5, 23) d: 20 across: flats angle: 22.5deg`) or
  one closed `polyline`, and a rect sharing a corner is placed on
  `.corners[i]`. Every suggestion is applied, formatted and re-evaluated
  first: "exact" ones must give identical meshes, "near misses" (the
  drawing made exact) report how far the furthest point moves and the
  volume change. `makeshift intents FILE` lists the exact ones, `--near`
  adds near misses, `--json` prints them for tools and LLMs, and `--apply
  ID` writes one. In the app, a **Simplify** button shows how many there
  are after each render (computed at the lowest priority; a render cancels
  it); the panel previews a near miss on hover and applies one with a tap
  as one undoable edit. Design doc principle 1 gains a fourth exception for
  accepted intents. `makeshift_eval::intent` holds the detectors;
  `SketchEntity` now carries its entity `id`. `MAKESHIFT_BENCH=selftest-intents`
  checks the panel end to end.
- **Members on sketch entity edges** (spec §6.3): a rect side
  (`base.bottom`), a polygon edge (`p.edges[0]`) or a polyline segment
  (`l.segments[1]`) now has `.start` `.end` `.mid` `.length` `.angle`, like
  a `line`, so `rect at: base.bottom.mid … anchor: bottom` works instead of
  failing with `entity edge has no member .mid`. Points are in sketch
  coordinates like `.corners`; a rect side runs corner to corner and a
  polyline segment point to point, ignoring `round:`. Edges still name side
  faces in `plate.side(base.bottom)`.
- **Render progress bar in the app**: a thin line along the bottom of the
  window fills while a render runs (document renders and drag previews),
  shown only once a render takes over 150 ms so quick ones don't flash it.
  Evaluation fills the first 85 % by how far it is through the source,
  meshing the bodies the rest. The evaluator reports this through
  `Options::progress` (`makeshift_eval::Progress`, a callback with the start
  of the furthest statement reached as a fraction of the source; it only
  grows); `Options` is now `Default`. The app's `render` command takes an
  `onProgress` channel. `MAKESHIFT_BENCH=selftest-progress` checks it on
  example 13 at 4 × 3.
- **Lazy names for sketch entities** (spec §13, design doc §3.4): selecting
  an edge or face swept from an unnamed entity (`rect at: …` with no
  binding) used to fall back to a `body.edge_near((x, y, z))` pick. The
  reference writer now names the entity the way it names unbound features:
  it writes `edge(l.end, l.side(rect1.left))` and inserts `rect1 = ` before
  the entity's statement. A lone unnamed side is still `l.sides`, which
  needs no binding. Entities made by a broadcast `at:`, a loop or a macro
  can't be named this way. A reference can now need several bindings (an
  unbound feature and an entity), so `Written`, `WrittenFaces`, the app's
  `RefResult` and `FaceRef`, and `fmt --suggest-refs` replacements carry
  a `bindings` list instead of one optional `binding`. The evaluator records
  which statement made each entity (`Outcome::entity_stmts`).
- **`push <faces> by: d`** (spec §7.1, §15.3): each planar face is swept
  along its own outward normal; a positive `by:` joins the prism, a
  negative one cuts it. The body's coplanar faces are merged afterwards,
  so the sides grow instead of gaining a seam, and the pushed face's
  references follow it (`b.top` after `push b.top by: 5` is the new top;
  `.end` of the push names the moved faces). Curved faces report
  `unsupported: push on a non-planar face`.
- **`draft:` on `cut`** (spec §7.1): positive tapers inward as the cut goes
  deeper. A drafted `through` cut stops 1 mm past the body's bounding box;
  on a datum plane each direction tapers from the plane.
- **Face profiles everywhere** (spec §7.1): `extrude <face> symmetric: true`,
  `cut <face> depth: d | through` (against the outward normal) and
  `revolve <face> axis: u | v | line`, with `Kernel::revolve_faces`.
- **`hole … style: nut`** (spec §7.1): a hex nut trap at the far side (where
  the drill leaves the body, or at `depth:`), `nut_af + fit` across flats
  with no hidden allowance and `nut_h` deep, flats parallel to the `on:`
  face's u axis, over the clearance hole. Its flats are in `.walls`, the
  ledge in `.floors`.
- **References after `mirror keep: true`** cover the original face and its
  mirror image (§8): the mirror step's history maps each face and edge to
  both, so `b.top` is a set of two tops afterwards.
- **Cylinder corner anchors** (spec §7.1): `anchor: bottom_left_front` and the
  like now place the cylinder's bounding box (across the axis in the u/v
  of a frame with the axis as normal; world x/y for axis z). The x/y parts
  used to be ignored.
- **STEP export** (spec §11): `makeshift render -o part.step`, `export … file:
  "part.step"` and the app's Export dialog (a STEP filter). Written from
  the B-rep by `Kernel::write_step` (AP214, mm, one product per body named
  after it), in export orientation (`rotate:` / `move:` / on the bed as
  B-rep transforms). Byte-identical for the same input: fixed header
  values and product names. Write failures are diagnostics on the `export`
  line. `makeshift_eval::render::write_file` writes any format.
- **`offset` sketch entity** (spec §6.3): `offset r by: 2mm` moves a
  closed entity's outline outward, or inward for a negative `by:`, with
  round joins where the outline would open up and sharp corners where it
  overlaps (spec decision, 2026-10-12). Works on circles, rects (rounded
  too), slots, polygons, closed polylines and other offsets, and with a
  list subject (`offset holes by: 1`). The subject stays in the profile, so
  `offset r by: -2` inside `r` makes a wall; the offset is a profile and a
  region-arithmetic operand, and `.side(o)` names its faces. Open entities
  are an error; text, and offsets that would split an outline, are
  `unsupported`. `construction:` is in its signature.
- **`polyline round: r`** (spec §6.3) fillets every corner of a closed
  polyline, or the interior corners of an open one. A segment too short
  for its fillets is an error at `round:` that gives the largest radius
  that fits.
- **`s.only(a, b, …)` and `s.region_near(p)`** (spec §6.4): the profile
  of just some entities, classified among themselves, and the single
  material region containing `p` (or the nearest one). Both are regions:
  extrude or cut them, or combine them with `+`, `-` and `intersect`.
- **`symmetric(a, b, about: l)` constraints** (spec §6.5) for two points,
  or two lines (start and end points mirrored pairwise). Constraint
  predicates now take **labelled arguments** by their spec names
  (`parallel(a: l1, b: l2)`), with errors for unknown, repeated or missing
  ones.
- **Evaluation goes on after an error** (spec §14): a failing top-level
  statement (a body, a sketch, an `assert`, a binding) no longer stops
  the program. Every independent error is reported, in source order. Names
  the failed statement would have bound are poisoned: using them fails
  quietly instead of repeating the error. Inside a body the first error
  still ends the body.
- **`body.face_near(p)`** (spec §8): picks the face nearest to `p`, by the
  exact distance to the face (`Kernel::face_distances`, OCCT
  `BRepExtrema_DistShapeShape`, which leaves triangulations alone), with
  the same "fragile" warning as `edge_near`.
- **`.bounds` on planar faces** (spec §4): in the face's sketch frame
  (§6.2), so `.w` / `.h` run along u / v and `.min` / `.max` are vec2.
  Works on coplanar face sets; curved faces are an error.
- **`param` `options:` and `step:`** (spec §5) are enforced for the default
  and for `-D` overrides. `step:` counts whole steps from `min:` (from 0
  without it), to within 1e-6 of a step. Other labels on `param` warn, with
  "did you mean".
- **`==` / `!=` on tuples, points, lists and directions** (spec §4):
  component-wise and exact; directions compare normalised
  (`(0, 0, 2) == z`). They used to be always false.
- **Shadowing lint** (spec §5): a binding in an inner scope (a body, a
  sketch, a loop, an `if`, a macro body) that hides an outer name or a
  built-in (`x`, `z`, `m3`, `floor`, …) warns. `def` parameters don't, and
  top-level names (07's `param floor`) aren't inner scopes. Repeated
  warnings (a loop, a solver re-run) are reported once.
- **`help:` lines for reference errors** (spec §14): a face a `shell`
  removed suggests the shell's `.inner` faces (`walls.inner.min(z)`); one a
  `cut`, `hole`, `fillet` … removed suggests that feature's own faces
  (`cut1.end`, `cut1.sides`, or a binding to add); a misspelt generated
  name gets "did you mean" (`blk.tpo` → `.top`). The CLI prints them.
- **`makeshift fmt --suggest-refs [--write]`** (spec §8): for every
  `face_near` / `edge_near` pick, the most stable reference that names the
  same faces or edges where the pick is used (resolved in the source cut
  off before the pick's statement, so a fillet that consumes the picked
  edge doesn't matter), with any lazy binding it needs. `--write` applies
  them and formats. `makeshift_eval::suggest`,
  `refwriter::write_face_reference`. Plain `fmt` still doesn't evaluate.
- **Reference stability warning** (spec §8.1): `makeshift_eval::Session`
  compares each evaluation with the previous one and warns at references
  whose face or edge count changed. References are keyed by their text,
  occurrence and enclosing statements (binding name, or kind and ordinal),
  so edits elsewhere don't disturb the comparison
  (`Outcome::ref_counts`, `stability_warnings`). The app keeps one session
  for the document's own renders (`render(source, session, reset)`; drag
  candidates don't take part), so the warning shows in the editor.
- **Drag any other face → `push`** (spec §13): a planar face that no
  literal drives (a chamfer face, a polygon's side, a face several
  features made) is draggable; the release appends `push <ref> by: <d>`
  at the end of its body, with the most stable reference and a lazy
  binding if needed (`chamfer1 = …`). Once pushed, dragging the face edits
  that `push` (the latest one): `by:` may cross zero, and dragging it to 0
  removes the line. Previewed like other push/pulls (prism ghost, then the
  evaluated candidate); a value that doesn't evaluate is never committed.
  Curved faces say why they can't be pushed. Faces driven by an
  expression stay read-only. Payload: `meta.faces[].push`, and `FaceEdit`
  gains `signed`, `remove` and `radial`; `FaceSource::pushable` in
  `makeshift_eval::provenance`.
- **Dragging a side face driven by a sketch dimension** (spec §13): the
  side of an `extrude` or `cut` swept from a `rect` edits its `size:`
  component and `at:` so the opposite side stays put (inserting `at:` when
  missing; anchors, `angle:` and drafted sides are handled), a circle's
  side edits `d:` / `r:` (a hole's wall shrinks the hole when pulled), and
  a `line` with two literal points moves both. A sketch with constraints,
  or an entity statement that makes several entities, falls back to
  `push`. `Outcome::entity_dims` records what each entity statement wrote.
- **Same feature and Shared** (design doc §3.3): the edge bar gains
  **Same feature** (`feat.edges`); a face selection shows a small bar with
  **Same feature** (one face → `boss.sides`, or `b.faces` for a cap or a
  primitive's face) or **Shared** (two faces, or the faces of two
  features → the edges between them, `edge(b.top, boss.sides)`, which then
  get the fillet/chamfer handle). New `select_faces` command;
  `refwriter::Expansion::Feature`, `Writer::expand_face`,
  `Writer::shared_edges`, and `F.sides` / `F.faces` face candidates.
- **Body gizmo** (design doc §4.3, spec §13): a selected body (double-click
  a curved face or an edge) shows x/y/z arrows, a bed-plane square and
  three rotation rings. Moving appends `move by: (dx, dy, dz)` at the end
  of the body, or edits the trailing `move` (removed when it returns to
  zero); 0.5 mm steps (Alt: 0.01 mm), and the z arrow snaps the body onto
  the bed. A ring appends `rotate axis: z angle: 30deg`, or edits the
  trailing rotate about the same axis; 15° steps (Alt: 0.1°), and a
  double-click on a ring turns exactly 90°. The body's ghost follows the
  pointer; the candidate is evaluated and the release commits the last
  value that evaluated, as one undoable edit. `rotate` turns about the
  world axis through the origin (§7.1), so each ring sits on that axis
  (pending user confirmation, design doc §4.3).
  `MAKESHIFT_BENCH=selftest-push` runs push, re-push, move and rotate end
  to end.
- **Lines, points, rotation and locks in the app** (design doc §5.2,
  §5.4–§5.6, spec §13):
  - **Line tool (L):** click point after point; each segment is written
    as it is clicked, as a named `line` chained to the previous one
    (`l2 = line from: l1.end to: (30, 20)`). Clicking the first point
    closes the chain (`to: l1.start`); Esc, Enter or clicking the last
    point again ends it. Points snap to the grid, the chain's first point
    and the sketch's points; a rubber band shows length and angle.
  - Sketches now draw every entity (open lines, arcs, construction
    geometry), and a sketch of only lines is shown and pickable.
  - With Select, clicking a line, arc or slot picks it: **point handles**
    drag the literal or `~` hint that controls the point (following
    `from: l1.end` to `l1`'s `to:`). A **rotation knob** turns a line about
    its start keeping its length, a slot about its middle (rewriting both
    end points), and a rectangle about its `at:` (writing `angle:`).
    Detents every 15°, strong ones at right angles to the axes and to the
    adjacent line; Alt gives 1°.
  - A picked line shows its **length, angle and corner** (to the line
    chained before it) with a **lock** each. Locking appends `constrain
    l.length == v`, `horizontal(l)` / `vertical(l)` / `l.angle == v`, or
    `perpendicular(a, b)` / `corner(a, b) == v` at the end of the sketch
    and turns the chain's free points into `~` hints (the first point
    stays plain); unnamed lines get a lazy `lN = ` binding. Unlocking
    removes that line; when none is left, the hints become plain values
    at their solved positions. Typing a value into a label sets and locks
    it. Locks with an expression value show `{}` and stay in code.
  - In a constrained sketch, every drag or lock rewrites all hints to the
    solved positions (0.01 mm); the strip shows the remaining **degrees of
    freedom** and dotted rings mark the points that are still free.
  - **Datum planes:** xy / xz / yz buttons in the tool strip choose the
    plane shapes go on off the model (`sketch sketchN on: xz`).
  - Every edit is preview-rendered first and only written if it evaluates.
  - Render payload: sketch rows carry `entities` (path, ends, point labels
    with their literal spans and hint flag, a rectangle's `angle:`),
    `constraints` (with the lock forms recognised), `hints` (literal,
    written and solved value, free) and `dof`. Evaluator side:
    `SketchUse::entities` / `constraints` / `solution`, the solver reports
    the remaining degrees of freedom (unknowns minus the Jacobian's rank)
    and which unknowns stay free, and `makeshift_eval::locks`.
  - `MAKESHIFT_BENCH=selftest-lines` draws and closes a triangle, locks,
    drags and rotates, unlocks, and draws on xz end to end.
- **Rename in the editor** (spec §13): F2 on a name opens a field at the
  caret; Enter renames the binding and every use of it as one undoable
  edit. Resolution follows the scoping rules (`makeshift_syntax::names`):
  inner scopes and loop bodies, names bound in a loop or in every branch
  of an `if … else` and used after it, sketch entity names unqualified and
  qualified (`profile.foot`), macro namespaces (`s.post.top`), `def`
  parameters with their call labels, and `{expr}` interpolations. A name
  that is a keyword or built in, already bound in that scope, or that
  would change what another name refers to is refused with a message.
- **Delete a feature** (spec §13): ⇧⌘⌫ in the editor deletes the statement
  at the caret; ⌘⌫ or Delete in the viewport deletes the selected face's
  feature, or the selected body. Its lines go (block and `##` doc comment
  included; a block left empty takes its owner along), as one undoable
  edit. Every use of a name it bound is then marked in the text, "`cut1`
  was deleted", with a **delete dependants** button that removes every
  statement that uses it, transitively (`makeshift_syntax::stmt_edit`).
  The evaluator's "undefined name" errors offer the same fix.
- **Parameters drawer** (design doc §7.4): the toolbar's **Parameters**
  lists every top-level `param` with its `##` doc comment: a slider with
  `min:` and `max:` (stepping by `step:`), a number field otherwise, a
  picker for `options: [...]` and fastener presets, a switch for booleans.
  Changing one rewrites only the number of the default literal, keeping its
  unit, rounded to 0.01 mm / 0.1°; the slider previews in the viewport, and
  a value that doesn't evaluate is never committed (the last one that did
  is). `makeshift_syntax::params` reads params, doc comments and labels.
- **Errors located in the model** (spec §13): when an edit breaks
  evaluation, the dimmed last good model shows in red what the error's
  reference resolved to (`plate.end`, `l.top.edges`), or the faces of the
  feature it is in. Clicking the message at the end of the line selects the
  error's span and shows just that error in the model.
- **GUI edits format the statements they touch** (spec §13 "Minimal
  edits"): `makeshift_fmt::format_ranges` formats only the statement heads
  overlapping given ranges and leaves the rest of the file byte-identical;
  the app's viewport edits go through it in the same transaction, so one
  undo still reverts the whole gesture.
- **Showing and hiding bodies** (design doc §4.5): the viewport shows only
  the exported bodies by default (those named by `export`, or every body
  when there is none), so cutters and helpers that are only subtracted
  stay out of the way. An eye in the editor gutter on each `body` line
  toggles a body; the viewport's Bodies menu lists every body with
  Exported / All presets and solo. Hidden bodies are not drawn, picked or
  fitted; with the caret inside a hidden body (or hovering its menu row)
  it shows as a ghost. Bodies created during the session are shown.
  Visibility is view state and never touches the `.shift` text. The render
  payload's body rows say whether each body is exported
  (`makeshift_eval::render::exported`). Spec §5 no longer says the
  viewport shows every body. `MAKESHIFT_BENCH=selftest-visibility` checks
  it on example 13.
- **Typing a sketch's size** (design doc §6.1): a selected sketch shows
  its size beside the shape, width and height for a rectangle, ⌀ for a
  circle. Typing a number (or clicking a label) edits it in place: Tab
  moves from width to height, Enter writes, Esc cancels. Values take a unit
  (`mm`, `cm`, `in`) or `+n`/`-n` relative to the current size. Enter
  rewrites `size: (w, h)`, or `d:` (`r:` gets half the diameter), in each
  literal's own unit, once a preview render shows the result still
  evaluates. With several shapes, the one clicked (or just drawn) is sized.
  A computed size shows in yellow and the status bar says why it can't be
  typed. The render payload's sketch shapes carry their size literals.
  `MAKESHIFT_BENCH=selftest-move` types a circle's diameter end to end.
- **Moving sketches, with centre snaps** (design doc §5.3, §5.4, spec
  §13): with Select, dragging a visible sketch moves the whole sketch on
  its plane; the release shifts its point literals (`at:`, `from:`, `to:`,
  `through:`, in each literal's own unit) and writes `at:` where it was
  left at the origin. Its centre (its only shape's centre, or the middle
  of its regions) snaps to the grid, and to the centre of the face it is
  on, a hole in that face, or a rectangle or circle of another sketch on
  the same plane, when the face or hole is a rectangle or a circle. Near
  one of a rectangle's centre lines it snaps onto that line only (inside
  the rectangle, for another sketch's). Dotted guides show the snap: a
  ringed centre dot and a radius for a circle, a line of dots joining two
  opposite edge midpoints (with a mark on each edge) for a rectangle; the label
  says what it is centred on. Alt turns snapping off. A click still
  selects. Sketches with constraints, computed positions, `at:` lists or
  polylines say so in the status bar and stay put. The render payload's
  sketch rows carry the profile's rectangles and circles and the literals
  a move rewrites. `MAKESHIFT_BENCH=selftest-move` checks a face-centre
  snap and a centre-line snap end to end.
- **Push/pull preview** (design doc §4.1): while a face is dragged, the
  volume it adds shows as a translucent blue ghost; pushing in shows the
  resulting part solid with the removed volume as the ghost. The ghost is
  the evaluated candidate, rendered while dragging like a fillet preview;
  a flat face's swept prism stands in until the candidate arrives. A value
  that doesn't evaluate is no longer committed: the drag holds at the last
  one that did (the label says why), and the release writes that
  (principle 6). The `selftest` bench mode checks the ghost both ways.
- **Undo/redo outside the editor** (design doc §8): ⌘Z / ⇧⌘Z (Ctrl+Z,
  Ctrl+Shift+Z or Ctrl+Y elsewhere) now undo and redo while you work in
  the viewport or on a toolbar button, not only while the editor has
  focus. It is the editor's own text history either way. Other text fields,
  such as the fillet radius input, keep their native undo.
- **Sketch mode with an orthographic camera** (design doc §5.1):
  double-clicking a flat face turns the camera to face it and animates into an orthographic view (a dolly zoom,
  so the face's scale doesn't jump). Shapes then go on that plane, with the
  Rectangle tool picked. ✓, Esc, or extruding/cutting the sketch animates
  back to perspective, and so does dragging anywhere off the face, which
  then orbits as usual. `CameraRig` has both projections at a matched scale
  and a tween that direct input interrupts.
- **Selection glow and sizes** (design doc §3.1): the selection gets a soft
  outline glow (three's `OutlineNode`, rendered only while something is
  selected). A selected face shows its extent in its own plane beside its
  edges (`30 mm`, `20 mm`, `⌀` for a disc). A selected edge shows its length (`⌀` for a full
  circle) in the fillet/chamfer bar. Edge highlights sit just outside the
  solid so they don't z-fight.
- **Edge selection, Rust side** (design doc §3.3–§3.4, §4.2):
  - `Kernel::edge_polylines`: every B-rep edge as a polyline.
  - Render payload **v2**: edge line segments with per-segment edge ids,
    and `meta.edges` (adjacent faces, curve kind, seam flag, a stable
    `edge(a, b)` reference), `meta.bodies` (span, append point, indent)
    and `meta.refs` (each reference expression's span → the face and edge
    ids it resolves to, for code → viewport highlighting).
  - `makeshift_eval::refwriter`: edges → the most stable reference
    (`edge(a, b + c)`, `f.edges`, `feat.edges.parallel(z)`, unions,
    then picks), verified by re-evaluating each candidate at the end of the
    body (`evaluate_probe`). Unbound features get a lazy binding
    (`cut1 = `). Loop and Parallel expansions. It rewrites every corpus
    fillet/chamfer subject back to an equivalent reference.
  - `select_reference` app command.
- **Sketch on a face, Rust side** (design doc §4.1, §5; spec §13):
  - Planar rows of `meta.faces` carry `plane` (the exact `sketch on:`
    frame, from the evaluator's own `Frame::on_face`) and `sketch_on` (the
    most stable reference valid in a `sketch on:` slot at the end of the
    body, e.g. `b.top`, `cut1.end` with a lazy binding `cut1 = `).
  - `meta.sketches`: every evaluated sketch block with its name, body,
    span, append point, indent, frame, and its profile's material regions
    as polygons (outer CCW, holes CW), read back from the kernel the way
    `extrude` builds them (`sketch::outlines`). Blocks evaluated more than
    once are listed once, marked `repeated`. `Outcome::sketches` in the
    evaluator.
  - Push/pull follows a bare `param` name: a face whose value is just a
    top-level `param` with a literal default (`by: height`, or a box
    `size:` component like 04_enclosure's `height`) drags that default.
    `FaceEdit` gains `param` and `uses` (for "used N×"). Expressions stay
    read-only; a face whose `at:` compensation would also need a param is
    refused with a note.
- **Edge selection and fillet/chamfer in the app** (design doc §3, §4.2):
  - The viewport draws the kernel's B-rep edges and picks them within a
    screen-space band (6 px mouse, 10 px pen, 22 px finger) unless they are
    hidden behind the part. Selected and hovered edges are drawn thick.
  - Selection: click replaces, Shift/Cmd-click toggles; taps toggle on
    touch and pen; a double-click or double-tap selects the whole body; Esc
    or a click on empty space clears. The selection survives re-renders by
    face and edge names.
  - Selecting edges shows a context bar (Fillet | Chamfer, the value, Loop,
    Parallel, the reference that will be written) and an orange handle on
    the edge. Dragging the handle into the material previews the result
    live and, on release, appends `fillet <ref> r: <v>` to the body (with a
    lazy binding if needed) as one undoable edit. Re-selecting the same
    edges, or the faces a fillet made, edits that statement instead:
    drag, type a value, toggle Fillet ↔ Chamfer (the value is kept), or
    delete it; dragging to 0 removes it. A value the kernel rejects is never
    committed: the drag stops at the last value that evaluated and says why.
  - With the editor's caret on a reference (`b.edges.parallel(z)`,
    `edge(l.end, l.side(r.left))`, `plate.top`), the faces and edges it
    resolves to light up in the viewport.
  - "Demo: fillet and chamfer edges" in the example picker.
  - `MAKESHIFT_BENCH=selftest-fillet` runs that flow end to end.
- **Sketching on faces and the bed in the app** (design doc §5, spec §13):
  - A tool strip on the viewport: Select (V), Rectangle (R), Circle (C).
    With a shape tool, dragging on a flat face draws on its plane; on empty
    space, on the bed. Values snap to a grid that follows the zoom (Alt:
    0.01 mm), with live dimensions. Fingers only draw while no Pencil has
    been seen.
  - The first shape writes a named sketch (`sketch sketch1 on: b.top`, with
    a lazy binding when the face's feature is unbound) at the end of the
    face's body, or `sketch sketchN on: xy` at the end of the file; further
    shapes on the same plane are added to it.
  - The sketch being worked on, and named sketches nothing uses yet, are
    shown filled; clicking one selects it. Its handle drags along the
    normal: out extrudes (`extrude sketch1 by: …`, a new `body bodyN` for a
    bed sketch), in cuts (`cut sketch1 depth: …`), and past the far side
    snaps to `depth: through`. Candidates are previewed; the release writes
    the last one that evaluated.
  - `MAKESHIFT_BENCH=selftest-sketch` cuts a rectangle into a face and
    extrudes a circle from the bed.
  - `body.edge_near(p)` picks (spec §8), with a "fragile" warning.
- **The app renders with the real evaluator** (macOS). `render` runs
  `makeshift-eval` on OCCT instead of the stub. All bodies are shown in
  model space, and the example picker loads the corpus.
  - Evaluation runs on a worker thread, one at a time, 150 ms after the last
    keystroke. A request that is no longer the newest when its turn comes
    is skipped, so the knob's 1 s evaluation doesn't pile up while you type.
  - **Face table:** every face carries its generator reference
    (`plate.end`, `l.side(foot.top)`, `extrude@12.end` when unbound), the
    span of the feature that made it, and its push/pull edit when a single
    literal drives it. It comes from `makeshift_eval::provenance` on top of
    the new `Timeline::face_origins`, which is the inverse of reference
    resolution (tested on the whole corpus).
  - **Push/pull (spec §13):**
    - An extrude's `.end` / `.start` edits `by:`. Negative and symmetric
      extrudes and `cm` / `in` literals are handled.
    - A blind cut's floor edits `depth:`.
    - A box face edits its `size:` component, plus `at:` so the opposite
      face stays put. If `at:` is missing, the edit inserts it.
    - A cylinder's `top` / `bottom` / `side` and a sphere's surface edit
      `h:` / `d:` / `r:`.
    - Each drag is one undoable transaction.
    - Faces driven by an expression are read-only; hovering one says why.
      Param names, sketch dimensions and `push` are covered by the
      entries above.
  - **Selection:** clicking a face highlights its feature's statement in the
    editor.
  - **Errors:** the last good model stays, dimmed. Diagnostics are
    underlined in the editor, with the message at the end of the line, and
    warnings show too.
  - `MAKESHIFT_BENCH=selftest` drags the extrude demo's cap, checks the
    `by:` rewrite and the new geometry, then undoes it with Cmd+Z.
- **Interaction concept** (`docs/design/interaction.md`): what the viewport
  does and what stays in code, selection, fillet/chamfer by edge handle,
  sketching on faces, dimension locks, angle dragging, one-number entry,
  and the desktop and iPad layouts and input mapping.
- **Spec §13, from the interaction concept:** rows for a blind cut's floor
  (edits `depth:`), the fillet/chamfer handle and toggle, selection expansions, chained line drawing, rotating
  sketch lines, locking and unlocking sketch dimensions, body move and
  rotation rings, and dragging param-driven faces; editor rules for what
  the GUI may write, read-only driven values, and never committing a value
  that fails to evaluate. The old "add a sketch constraint" row is narrowed
  to locks; other constraints are authored in text only.
- **`corner(a, b)`** (spec §6.5): the inside angle, 0–180°, at the end
  point two lines share, for constraints such as
  `constrain corner(l1, l2) == 120deg`.
- **File → New (⌘N)** in the app, also as a toolbar button: starts an
  unsaved "untitled" document holding only the version header
  (`makeshift 0.1`). Save then asks where to write it.
- **File → Open… (⌘O), Save (⌘S) and Save As… (⇧⌘S)** in the app, also as
  toolbar buttons. They use native dialogs (`tauri-plugin-dialog`) and are
  desktop only.
  - Save writes back to the opened file, atomically (a temporary file, then
    a rename).
  - The file name shows in the toolbar and the window title, with `•` when
    there are unsaved changes.
  - There is no "discard unsaved changes?" prompt yet.
- **File → Export… (⇧⌘E)** in the app, also as a toolbar button: writes the
  model to a `.3mf` or `.stl` file picked in a native save dialog. It works
  like `makeshift render -o FILE`: every exported body goes into that file,
  in export orientation (`rotate:` / `move:`, on the bed) and at print
  tessellation, not the coarser viewport mesh. The status bar reports the
  bodies, the triangle count, and whether the mesh is watertight. Desktop
  only.
- **`text` sketch entity** (spec §6.3). Glyph outlines come from bundled
  fonts, Inter 4.1 Regular and Bold (SIL OFL, in
  `crates/makeshift-eval/fonts/`), shaped with rustybuzz (kerning,
  ligatures). `size:` is the cap height. `align:` / `valign:` use the
  advance width and font metrics. Glyph contours take part in containment
  like any other loop, so letters cut into a plate keep their counters, and
  text works as a region-arithmetic operand. An unknown `font:` is a
  diagnostic that lists the bundled fonts. Output is deterministic: no
  system fonts are used.
  - All 12 corpus examples now render. `02_calibration_cube` evaluates in
    about 80 ms and `05_name_tag` in about 40 ms.
- **Kernel:** cubic Bézier profile segments (`Seg::Bezier`), so letters
  are smooth curves, not polygons.
- **`examples/13_gridfinity_baseplate`:** a Gridfinity baseplate of any
  size (`units_x`, `units_y`) that the bins of `07` fit into. It has
  optional magnet pockets (`magnets`, `magnet_d`, `magnet_h`, and `skin`
  under them), which add a floor; without them the cells are open at the
  bottom. With `lite` (the default) each cell's floor is opened up, leaving
  a `rim` under the cell walls and a `pad` around each magnet, joined by
  curves of radius `blend` rather than sharp corners: about a third less
  material. It was written before `draft:` on `cut` existed, so the
  cell receptacles are a helper body `cells` of drafted extrudes that is
  subtracted; that body is hidden in the viewport by default and isn't
  exported. The default is 2 × 2 cells (see Changed).

### Fixed
- `section --sketch` wrote an arc in the `r: at: start: end:` form when its
  end points came within 1e-4 mm of the rounded ones, but the evaluator
  chains entities at 1e-6 mm, so such a sketch could fail with "open
  outline" (the R 3.175 router corners of example 19): the form is now
  kept only within 1e-7 mm, else the arc is written `from: to: through:`.
- **A fillet that crashed OCCT is now a diagnostic.** On some fillets that
  meet an earlier fillet (e.g. `fillet p.top.edges r: 2` after rounding the
  floor of a pocket 2 mm from the outer wall),
  `BRepFilletAPI_MakeFillet::Build` dies of SIGSEGV inside OCCT (a null 2D
  curve in `BRepBlend_SurfRstConstRad`), which killed `render`, `check`
  and the app. The facade now turns a SIGSEGV/SIGBUS inside a fillet,
  chamfer or shell build into an error (OCCT's own signal-to-exception
  mechanism, scoped to that call; faults elsewhere still go to the previous
  handler), so the fillet reports "too large" at its line with the edges
  that fail.
- **The app names edges on offsets and rounded polyline corners.** Their
  faces have no member to name them by (`offset` exposes none, a rounded
  corner isn't a segment), so the reference writer fell back to a
  position (`edge_near`). It now names the whole entity,
  `c.side(outer)`, when that picks out the same edges.
- **Polyline segments and polygon edges are written as the language spells
  them.** Reports and the app's reference writer named their faces
  `f.side(inner.segment1)`, which doesn't parse, so the app fell back to a
  position (`edge_near`) for edges on them. They are now
  `f.side(inner.segments[1])` and `f.side(p.edges[2])`.
- **A missing face names the reference you wrote.** `f.side(arm.bottom)`,
  when the profile has no such edge left, said "has no face named
  `8.bottom`" (an internal key); it now says "has no face
  `f.side(arm.bottom)`".
- **Strength estimates count only connected material.** A cut counted
  everything a plane met as one section, so a part fixed at one end only
  (a gate, a tongue beside a beam) made the body look stronger than it
  is. Now a section counts only where it joins the loaded part to a piece
  that is held. The examples' estimates are unchanged.
- **A load's settings note shows what is printed.** `check` said
  "settings: perimeters 3, infill 25 % gyroid" under a load even when the
  `make` set `infill: 100`. The estimate itself already used the set
  values; the note now names them, marked "(set)".
- **The context bar no longer covers the face you sketch on.** Sketch on
  a face from the context bar and the camera centers that face, right
  where the bar was anchored. The bar now moves to the bottom edge of
  the viewport for as long as sketch mode lasts; the next selection after
  it anchors the bar at the pointer again.
- **Delete and rename are their own undo step.** A delete or rename made
  within half a second of a viewport edit next to it was undone together
  with that edit; it is now always a separate step.
- **The mouse wheel orbited instead of zooming on macOS.** The app told a
  wheel from a trackpad by `wheelDeltaY` in multiples of 120, but WKWebView
  reports a notch as 0.1 line (`deltaY` 4.000244…, `wheelDeltaY` 12). It
  now recognises that fingerprint as well as the 120-per-notch and
  line-mode ones (`wheel.ts`), keeps the verdict for a whole scroll stream
  so a fast spin or a trackpad's momentum can't flip half way, and zooms
  about 16% to the cursor per notch. The device log gets one `WHEEL` line
  per stream, for wheels that are still misread.
- **Sketch drawing tools showed a hand cursor** over faces that can be
  pushed or pulled, because hovering reset the cursor to the push/pull
  `grab`. With Line, Rect or Circle armed the cursor is now a point (a dot
  with hairlines, hotspot at its centre) everywhere in the viewport.
- **`svg` rejected files with a DOCTYPE** ("not valid XML: XML with DTD
  detected"), which is every file potrace writes. The pre-check for text
  and images now parses with DTDs allowed, as usvg itself does.
- **Regular polygons drawn at a tilt** (ADR 0003): a triangle drawn by eye
  and turned about 53° got no "make it regular" suggestion, because the fit
  only tried round rotations (multiples of 15° and of half a sector), and
  45° or 60° moved a corner 1 mm, past the tolerance. A shape whose tilt is
  more than 2° from every round angle now keeps it, to the nearest degree:
  `polygon sides: 3 at: (-15.5, 2) d: 13 angle: 53deg`, corners within
  0.45 mm. Such fits rank lower (a rotation taken from the drawing is one
  more fitted value), and so do polygons with few corners, which are less
  evidence; a triangle still ranks above its plain `polyline` rewrite.
  Intent ids are now unique (a second variant on the same line gets `-2`).
- **Regular polygons drawn on a finer grid** (ADR 0003): an octagon drawn
  on a 0.5 mm grid, 7.5 mm across flats, got no "make it regular"
  suggestion, because the fit only tried centres on a 0.5 mm grid and its
  centre was at (7.25, 16.75). The fit now snaps centre and size to half
  the step of the grid the corners lie on, widens the tolerance by that
  grid's scatter, and always considers the width between flats drawn
  along the axes (and prefers it), so the octagon becomes `polygon sides:
  8 at: (7.25, 16.75) d: 7.5 across: flats angle: 22.5deg`. Fits within
  25 % of the best RMS count as equally good, so a carefully drawn size is
  no longer rounded to the next whole millimetre. A near miss in a sketch
  no body uses yet stays "changes shape" (it moves the drawing) instead of
  being reported as exact.
- **Highlight overlays not drawn** (design doc §3.3): in some sessions,
  every time, the viewport drew none of its highlights: no selection fill
  or edge highlight, no hover tint, no chip preview (only its hint showed)
  and no caret reference highlight. The overlays replace their geometry on
  every change, and three's WebGPU renderer kept their old render state and
  drew nothing for them; a fresh mesh with the same geometry drew fine. Each
  overlay now gets a fresh material along with new geometry. The selection
  glow is also added on top of the normal render as a full-screen quad (one
  scene render instead of two). `MAKESHIFT_BENCH=selftest-chips` clicks an
  edge of example 03, hovers Parallel and Whole feature, and reads the
  highlights back from the real canvas.
- **Planar faces of `revolve`** swept by segments perpendicular to the axis
  had no name (`rv.side(r.top)` was "never created"), and neither had the
  floors of blind, insert and counterbore holes (`h.floors`). OCCT's
  `MakeRevol` drops their history; the facade now finds them by geometry.
- **`extrude … by: <negative> draft:`** flared where positive draft should
  taper (OCCT's draft angle follows the face normal, not the direction of
  growth).
- **Keywords as label names:** `arc from: a through: m to: b` parses
  (`through` is a keyword, as in `depth: through`). Any keyword followed
  by `:` is a label, also on continuation lines and in call arguments, so
  `fmt` sorts it and `check` and the evaluator see it. A `def` parameter
  named after a keyword is an error, since its body could not refer to it.
- `polyline.segments` counts the polyline's segments, not its tags.

### Decided
- **Default font for `text`:** Inter, bundled (spec §15.7).
- **`push`** (spec §15.3, user decision 2026-10-12): a prism along the
  face's outward normal, planar faces only; positive joins, negative cuts.
- **Nut traps** are exactly `nut_af + fit` across flats, no hidden
  allowance (user decision 2026-10-12).
- **Manufacturing intent** (ADR 0006, spec §15.14, user decision
  2026-10-14): a direction only, not implemented yet. Requirements are
  values, `for:` links say why a statement exists, and process targets
  with TOML profiles derive materials and settings but never change
  geometry implicitly. All of it is optional, temperatures are `degC`,
  targets can be `param` options, and print allowances come from
  profiles, not fastener-table variants (spec §15.4, §10.2).

### Changed
- **Fit, Parameters and Simplify moved into the viewport; the toolbar
  keeps only the file name.** They sit in a row at the viewport's top
  right, followed by the Bodies menu, next to the drawers they open
  (44 pt tall on touch screens). The **Benchmark** button is gone; the
  measurements still run with `MAKESHIFT_BENCH=1` (or `?bench=1` in a
  browser). The **Example** picker moved to **File → Open Example**, which
  lists the demos and the corpus. iPadOS has no native menu yet, so it
  shows the default example only, as it already had no File → Open.
- **Context bar: icons on every chip, grouped by what they do** (design
  doc §3.3). The buttons sit in runs separated by a divider: entering a
  mode (**Sketch**), the operation (**Fillet | Chamfer** and its value),
  the selection chips (**Loop**, **Parallel**, **Whole feature**, **Edges
  between**, **All edges**), and the statement (**Code**, **Delete**).
  Selection chips are pills with a blue icon, the colour of their hover
  preview, so they read as "change what is selected" rather than as
  actions on the model. The icons are inline SVG (`app/src/icons.ts`).
- **The app's toolbar no longer repeats the File menu.** New, Open…, Save,
  SVG… and Export… are gone from it; they stay in the native File menu
  with their shortcuts (⌘N, ⌘O, ⌘S, ⇧⌘S, ⇧⌘I, ⇧⌘E). On iPadOS, which has
  no native menu yet, only New was working; start from an example there.
- **Double-click selects the body anywhere; sketch mode via a Sketch
  chip** (design doc §3.1, §5.1). A double-click or double-tap on any
  face of a body, flat ones included, now selects the whole body, as in
  Shapr3D; before, a flat face started a sketch and only curved faces and
  edges selected the body. Sketch mode on a face is the **Sketch** chip,
  shown first in the context bar when one flat face is selected. It needs
  no keyboard, so it works the same with the Pencil.
- **Selection chips renamed and previewed** (design doc §3.3): **Same
  feature** is now **Whole feature** and **Shared** is now **Edges
  between**, named for what they select. Resting the pointer on a chip (or
  hovering the Apple Pencil) highlights what it would select and shows the
  count and reference in the bar (`4 edges · edge(b.top, boss.sides)`);
  the click reuses that result. `Viewport.showChipPreview`.
- **The app reuses unchanged work between renders** (ADR 0002). It keeps
  one kernel for its lifetime and caches every kernel op, plus validity
  checks and viewport meshes, so a re-render only redoes what the edit
  changed. On the 4 × 3 Gridfinity baseplate (`13`), editing the
  baseplate's fillet re-renders in 0.9 s instead of 8.9 s, and an
  unchanged re-render takes 5 ms. Picking an edge for a reference is
  answered from the cache instead of a full evaluation. A cancelled
  render keeps the ops it finished. File → Export and `makeshift render`
  still evaluate from scratch, and their output is byte-identical to
  before. `MAKESHIFT_TRACE=1` prints the cache counters per render, and
  the `MAKESHIFT_BENCH=selftest-cancel` mode checks cancellation and
  reuse in the running app.
- **`.near(p)` uses the nearest point** of each face or edge, not its
  centroid (spec §8). Ties within 1e-6 mm go to the closer centroid, then
  the lower index; `edge_near` breaks ties the same way.
- **Spec §3.5:** no longer cites "a block-taking `def`" as an example of a
  command with a block; §9 defines no block arguments, and the evaluator
  rejects a block after any command (wording fixed, behaviour unchanged).
- **Spec, catching up with the code** (behaviour unchanged): keywords as
  label names in the grammar (§2, §3.2, §3.5), a feature's `.faces` (§8),
  `move` / `rotate` about the world origin (§7.1), and dated notes in §13
  for push, sketch-dimension drags, moves back to zero and rename.
- **Faster evaluation of bodies built in many steps:** the Gridfinity
  baseplate (`13`) evaluates in 1.9 s instead of 3.0 s at 2 × 2 cells, and
  in 8.6 s instead of 20.9 s at 4 × 3; the output files are byte-identical.
  Each body is now checked with BRepCheck once, when it ends, instead of
  after every boolean, fillet, chamfer, shell and unify (each check cost
  time in proportion to the whole body). An invalid result is still
  reported at the feature that made it: the evaluator then checks the
  body's earlier steps and blames the first invalid one. Face properties
  (area, normal, bounding box) are computed once per face instead of once
  per face per shape, and booleans use oriented bounding boxes. Details in
  `docs/research/evaluator-notes.md`.
- **Editing cancels the render in progress:** in the app, changing the text
  stops the running evaluation within a few tens of milliseconds, also in
  the middle of a long OCCT boolean or fillet, and the debounced render of
  the new text (150 ms) starts right away instead of queueing behind it.
  A new render request cancels the running one too (`cancel_render`
  command, `makeshift_kernel::Cancel`).
- **`examples/13_gridfinity_baseplate` is 2 × 2 cells by default** (was
  4 × 3), so it renders quickly in the app and serves as the evaluation
  benchmark. `-D units_x=… units_y=…` still sets any size up to 12 × 12.
- **Sketch mode has no extrude/cut handle** (design doc §5.1): there a
  sketch is only drawn, moved and sized. Leave sketch mode (✓ or Esc) to
  extrude or cut it.
- Double-clicking a flat face starts a sketch on it instead of selecting
  the body; double-clicking a curved face or an edge still selects the
  body. A click on a draggable face that doesn't move now selects like any
  other click, so double-clicks work there too.
- **`examples/05_name_tag`:** `text_size` is 5 mm, down from 6 mm. With
  `size:` defined as the cap height, "MAKESHIFT" in Inter Bold at 6 mm is
  about 48 mm wide, which fails the example's own 44 mm assertion.
- The IPC and viewport benchmarks get their synthetic torus from a
  `bench_mesh` command. The `# stub:` directives are gone along with the
  stub.
- Click-dragging (or one-finger dragging) the viewport now orbits the other
  way horizontally. Vertical drag and trackpad scroll are unchanged.
- A one-finger drag that starts on a face now orbits; only the mouse and the
  Pencil push/pull faces directly (design doc §4.1).

### Known gaps
- **Not supported yet** (each reports `unsupported: …`):
  - multi-line `text`, and fonts other than the bundled ones.
  - `offset` of text, of an `svg` or of a region-arithmetic result, and
    offsets that would split an outline or make it touch itself.
  - text and raster images inside an imported SVG; strokes are left out
    (with a warning), clip paths and masks ignored.
  - `push` on a curved face.
- **Missing behaviour, language and evaluator:**
  - `s.region_near(p)` keeps only the holes that lie wholly inside one of
    the region's loops; a hole that partly overlaps the region is left out.
  - `symmetric(a, b, about: l)` takes points and lines, not arcs or
    circles.
  - Coplanar faces left by 3D booleans aren't merged, except by `push`,
    which merges every coplanar face of the body, not only the pushed
    face's neighbours.
  - Inside a body, evaluation still stops at the body's first error.
  - STEP output has no XCAF metadata (colours, layers, assembly
    structure).
  - The print lints of spec §14 (`min_wall`, overhangs).
- **Missing behaviour, app:**
  - The app doesn't watch imported SVG files: a change to one shows on the
    next render. File → Import SVG… is desktop only.
  - The app evaluates on macOS only. iPadOS needs the OCCT 8 build, so
    `render` reports that there.
  - The line tool takes no typed length or angle while drawing, and the
    tool strip has no Arc or Slot tool.
  - Hints written as angles aren't settled to their solved values after a
    drag in a constrained sketch; point and length hints are.
  - A side swept from a `line` is dragged only when both of its points
    are plain literals; chained lines (`from: a.end`), hints and
    constraints get a `push` instead. Rotated rects without `at:` too.
  - The body gizmo snaps only to the bed, not to other bodies' faces, and
    has no stronger detent at 90°.
  - Not built yet (design doc §12): the long-press pick list, Copy
    reference, the Join | Cut | New body control, the body overflow menu
    (Duplicate, Join / Subtract / Intersect), the corner `round:` handle,
    the iPad layout (code peek, keypad popover, gesture undo), and a
    "discard unsaved changes?" prompt.
- **Untested:**
  - The `shell` help line is only reached when OCCT reports a shelled face
    as removed; the open face normally survives as the rim (§8.1), so no
    test covers it.
  - `selftest-sketch` was only run with the screen locked, where WebKit
    suspends the page's timers after a few seconds. It got as far as the
    face sketch being written and the cut previewing live; the commit on
    release and the bed half are covered by unit tests of the text plans and
    by rendering the text they produce, not end to end.
  - 3MF output hasn't been opened in a slicer, and STEP output hasn't been
    opened in another CAD program.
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
