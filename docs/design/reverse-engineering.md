# Reverse engineering: from a STEP reference to a parametric `.shift`

Status: **concept, decisions taken** (2026-10-30). The user decided
D1-D8 of §8.1 on 2026-10-30 (outcomes in §8.1); ADR 0008
(`docs/decisions/0008-reference-models.md`) is accepted. Implementation is
in progress following the §7 roadmap. The spec is untouched until phase 2
adds `reference`.

Builds on:
- `docs/research/reverse-engineering-step.md` (the work log of
  re-modelling `examples/25_rear_light_clamp.shift` from STEP; "the log"
  below, its sections cited as *log 2.1* etc.)
- `tools/step-probe/` (the four OCCT probes used for that job)
- spec §1 (principles), §8 (references), §11 (export), §15 (open
  questions), §16 (manufacturing)
- ADR 0001 (OCCT), 0002 (memo kernel), 0003 (intents: verified
  rewrites), 0004 (`svg` import), 0005 (freehand)
- `docs/design/interaction.md` (viewport rules, §10 hooks for LLMs)

---

## 1. Goals, non-goals, users

### 1.1 The job

> Here is a STEP file of a part (or several). Give me a `.shift` file
> that makes the same part, whose numbers say what the part *is*
> (a 13.5 mm tube, 4 mm walls, a 1 mm gap) and that still makes a
> sensible part when I change them.

That is three jobs in one, and they pull in different directions:

| Level | Question | Measured by |
|---|---|---|
| **Fidelity** | Does the model make the same solid? | volume, area, extents, deviation of the surfaces, face-by-face match |
| **Structure** | Is it built the way a designer would build it? | features map to design features (a profile and an extrude, not 40 boxes), no picks (`face_near`), every fillet subject has a stable name, no helper hacks |
| **Intent** | Do the numbers mean something? | params for the functional dimensions, derived values as expressions, round values where the original was round, literals only where the reference is genuinely unround (and then marked as measured), the model survives changing its params |

The log reached high fidelity (0.03 % volume, 0.01 mm extents) and good
structure, but intent and fidelity were checked by hand, and most of
the time went into *reading* the reference (frames, tilts, sections) and
into *finding* where the model differed.

### 1.2 Goals

1. **Read** a STEP reference inside makeshift: bodies, faces, a frame
   in which it is square, features, symmetries, relations between
   bodies, the values it was probably designed with. Retire
   `tools/step-probe/`.
2. **Compare** a `.shift` body with the reference continuously: numbers
   first, then *where* they differ, named in the model's own references.
3. **Draft**: turn sections and recognised features into `.shift` text
   that a human or an agent then edits, never a black box.
4. **Repair**: when a step fails (an invalid fillet, a reference with no
   stable name), say what failed and offer verified alternatives.
5. **Clean up into intent** with the same verified-rewrite machinery as
   `intents` and `remedies` (ADR 0003, spec §16.6), verified against the
   reference instead of against the unchanged mesh.
6. **Serve two users equally:** a person in the app and CLI, and an LLM
   agent through the CLI with stable JSON. Every tool has both.

### 1.3 Non-goals

- **Automatic B-rep → feature-tree conversion** of arbitrary parts. That
  is a research field (feature recognition) and the output would be
  "what you see" again. The suite recognises a few well-defined patterns
  (2.5D prisms, revolves, holes, fillet families) and otherwise hands the
  author data, sections and checks.
- **Using the STEP as geometry** (`subtract reference`, "import and edit
  a dumb solid"). A `.shift` that needs a STEP to make its part is a
  different product (direct editing of imported solids) and would break
  the self-contained text principle (spec §1.1, §1.7). See §8, D3.
- **Mesh-first reverse engineering** (scans, STL from Thingiverse) in the
  first phases. Mesh references come last (phase 5), for comparison and
  overlay only.
- **Making the reference's flaws manufacturable.** That is `make` and
  `remedies` (§16), after the model matches.

### 1.4 Users and how they work

| User | Where | Loop |
|---|---|---|
| Person, desktop | app + CLI | ghost of the reference in the viewport, heatmap on the body, section view, inspect a reference face by hovering it, accept proposals in the Simplify/Fix panels |
| Person, iPad | app | the same views once the reference can be read there (§4.6); drafting by Pencil is out of scope |
| LLM agent | CLI, `--json` | `inspect` → write/`propose` a draft → `compare` after each edit → `remedies`/`intents --reference` → `check` passes; reads PNG/SVG sections and overlays if it is multimodal |
| Both | app with an agent attached | the person points (selection → reference, design doc §10), the agent writes; both look at the same `compare` result |

The agent is the demanding user: it cannot see the viewport, it pays
per call, and it is confident when wrong. So every tool must (a) print
numbers it can act on, in the model's own vocabulary (references,
statement lines, param names), (b) be deterministic so two runs can be
diffed, and (c) verify what it proposes.

---

## 2. The workflow, end to end

```
 ┌──────────┐   ┌──────────┐   ┌──────────┐   ┌─────────┐   ┌─────────┐   ┌──────────┐
 │ 1 inspect│──▶│ 2 frame &│──▶│ 3 draft  │──▶│4 compare│──▶│ 5 repair│──▶│ 6 clean  │
 │ reference│   │  values  │   │ sketches,│   │ & locate│   │ failures│   │ into     │
 │          │   │          │   │ features │   │         │   │         │   │ intent   │
 └──────────┘   └──────────┘   └──────────┘   └────┬────┘   └────┬────┘   └────┬─────┘
                                     ▲             │             │             │
                                     └─────────────┴─────────────┴─────────────┘
                                         (iterate; compare after every edit)
```

| Step | What the author needs | Tool(s) (§3) | Log section it replaces |
|---|---|---|---|
| 1. Inspect | bodies, totals, face table grouped, features, symmetry, relations between bodies | `inspect` | 1.1.1–1.1.3, 1.1.5, 1.1.6 |
| 2. Frame and values | a frame in which the part is square; tilts as angles; which numbers are round, derived or measured | `inspect --frame auto --decode` | 1.1.4, 1.2 "Side profiles", "Design values vs noise" |
| 3. Draft | profiles as sketches, a skeleton of bodies and features | `section --sketch`, `propose` | 1.1.7, transcription of sections |
| 4. Compare and locate | how far off, and where, named as model references | `compare` (summary, deviation, faces), `align`, overlay and heatmap | "Result" table, 1.2 "Checking", 2.8 |
| 5. Repair | why a feature failed and a verified alternative | evaluator diagnostics, `remedies` (new kinds), `explain`, `check` lint for unnameable subjects | 2.1, 2.5, 2.2 |
| 6. Clean into intent | params, round values, derived expressions, symmetry, measured markers; still matching | `intents --reference`, `flex` | 1.2 "Design values vs noise", 4.2 last item |

Steps 3–6 interleave. The point of the suite is that step 4 is cheap
enough to run after *every* edit, so the loop is "edit, compare", like
"edit, render" in the app.

---

## 3. Tool inventory

Conventions for all tools:
- **Inputs:** a reference is a `.step`/`.stp` file (phase 5: `.stl`,
  `.3mf`); a model is a `.shift` file, with `-D name=value` overrides
  like `render`. Most tools take either, so a model and a reference can
  be read by the same command and diffed (log item 12).
- **Frames:** `--frame` takes `auto`, `ref` (the frame a `reference`
  statement declares, §4.3), or Euler angles `rx,ry,rz` in degrees
  (x then y then z, as `rotate by:` and `export rotate:`). Output
  coordinates are always in the chosen frame and say so.
- **JSON:** `--json` prints one object with `"schema":
  "makeshift.<tool>/1"`; numbers rounded to 3 decimals (6 for unit
  vectors), never `-0.000`; arrays in a stable order (§4.5).
- **Exit codes:** 0 success, 1 a check failed (`compare --tol`), 2 usage
  or I/O errors, as `check`.
- **Verified rewrites** use the `intents`/`remedies` shape: `id`
  (`kind@line`), `title`, `detail`, `code`, line `edits`, `--apply ID`.

### 3.1 Summary

| # | Tool | Phase | Effort | Reuses | Replaces log item |
|---|---|---|---|---|---|
| K | **Kernel: read STEP, surface/curve parameters, sections, distances** | 1 | M | OCCT facade, `MemoKernel` | (prerequisite) |
| T1 | **`makeshift inspect`** (STEP or `.shift`): totals, grouped faces, frame, relations | 1 | M | `measure`, K | 3, 12, `gap` probe |
| T2 | **`makeshift section`**: planar section as text/SVG/PNG, overlay of two inputs | 1 | M | K, `usvg`/`resvg` | 4 (first half) |
| T3 | **`makeshift compare`**: summary deltas, common/symmetric-difference volume | 1 | S–M | `measure`, K | 1, 6 |
| T4 | **`compare` deviation**: sampled distances, histogram, worst regions as model references | 2 | M | `refwriter`, mesh | 2 |
| T5 | **`reference` statement** (if D1 is accepted): the reference, its solid, its frame and tolerance, in the body | 2 | M | `svg` file pattern (ADR 0004) | (new) |
| T6 | **`makeshift align`**: fit the reference's pose to the body, as a verified rewrite | 2 | M | T4 | 2.7 |
| T7 | **`makeshift explain`**: what a reference or line resolves to | 2 | M | `refwriter`, app `select_reference` | 7 |
| T8 | **Fillet/boolean failure diagnostics**: name the failing edges and faces | 2 | S–M | `check_body`, `refwriter` | 5 (first half) |
| T9 | **`check` lint: subjects with no stable name; helper bodies don't warn as disjoint** | 2 | S | `refwriter` corpus test | 2.5, 9 |
| T10 | **`inspect --decode`**: round, derived and unround values; tilts as angles | 3 | M | intents' round-value snapping (ADR 0003) | 3 (decoding part) |
| T11 | **`inspect --features`**: prisms, revolves, holes, fillet families, mirror planes | 3 | M–L | K | (new) |
| T12 | **`section --sketch`**: a section as a verified `sketch` of chained `line`/`arc` | 3 | M | intents verifier | 4 (second half) |
| T13 | **`makeshift propose`**: a draft `.shift` from T10–T12 | 3 | L | T10–T12, `fmt` | (new) |
| T14 | **`remedies` for failures**: fillet split / earlier / smaller, verified | 3 | M–L | `remedies` pipeline | 5 (second half) |
| T15 | **App: reference ghost, heatmap, section view, inspect-on-hover** | 3 | L | memo kernel, viewport ghosts (design doc §4.5) | 8 |
| T16 | **`render --png --view` with ghost and heatmap** | 3 | M | design doc §10 | (new; for agents) |
| T17 | **`intents --reference`**: cleanup detectors verified against the reference | 4 | M–L | ADR 0003 | (new) |
| T18 | **`makeshift flex`**: wiggle each param and report what breaks | 4 | S–M | evaluator, `-D` | (new) |
| T19 | **Mesh references** (STL/3MF): compare, section, overlay; primitive fitting later | 5 | L | `makeshift-make` mesh analysis | (new) |
| T20 | **`makeshift serve`**: a JSON-lines session that keeps the memo kernel | 5 | M | ADR 0002 | 11 (reframed) |

Effort in agent-days as in the log: S < 1, M 1–3, L > 3.

### 3.2 K — Kernel extension (prerequisite)

The probes needed four things the `Kernel` trait doesn't have: reading
STEP, the parameters of each surface (radius, axis, sweep, convexity),
planar sections, and distances between shapes. Proposed additions
(the shape of ADR 0008, decision 1):

```rust
/// Parse a STEP file (AP203/AP214/AP242) from bytes. One entry per
/// solid, in file order, converted to millimetres. Each OpResult has an
/// empty History (no input shapes, like a primitive) and no named faces.
fn read_step(&mut self, bytes: &[u8]) -> KResult<StepImport>;

pub struct StepImport {
    pub solids: Vec<ImportedSolid>,
    pub header: StepHeader,        // schema, originating system, units, file name/date AS WRITTEN
    pub warnings: Vec<String>,     // e.g. "solid 2 is not closed; sewn with tolerance 1e-4"
}
pub struct ImportedSolid { pub result: OpResult, pub product: Option<String>, pub placed: bool }

/// Surface parameters per face (FaceInfo stays as it is).
fn surfaces(&self, s: ShapeId) -> KResult<Vec<Surface>>;
pub enum Surface {
    Plane { origin: Vec3, normal: Vec3 },                       // normal outward
    Cylinder { origin: Vec3, axis: Vec3, radius: f64, sweep: f64, concave: bool },
    Cone { apex: Vec3, axis: Vec3, half_angle: f64, concave: bool },
    Sphere { center: Vec3, radius: f64, concave: bool },
    Torus { center: Vec3, axis: Vec3, major: f64, minor: f64, concave: bool },
    Other { kind: i32 },                                        // B-spline, offset, …
}
/// Curve parameters per edge: Line, Circle { center, axis, radius, sweep }, Other.
fn curves(&self, s: ShapeId) -> KResult<Vec<Curve>>;
/// Planar section, chained into loops, in the plane's (u, v) frame.
fn section(&self, s: ShapeId, plane: &Plane) -> KResult<Vec<Vec<Seg>>>;
/// Minimum distance between two shapes, with up to `n` closest pairs.
fn min_distance(&self, a: ShapeId, b: ShapeId, n: usize) -> KResult<Vec<(f64, Vec3, Vec3)>>;
/// Exact nearest distance and face for many points (batch of face_distances).
fn nearest(&self, s: ShapeId, points: &[Vec3]) -> KResult<Vec<(f64, FaceIdx)>>;
/// Centre of mass and principal axes (for frames and alignment).
fn inertia(&self, s: ShapeId) -> KResult<Inertia>;
```

- Bytes in, handles out: no path handling and no OCCT type past the
  trait. The CLI and the evaluator read the file (relative to
  `Options::base_dir`, as `svg`); `MemoKernel` keys `read_step` by a hash
  of the bytes, so the app parses a reference once per content.
- `Seg` is the existing region segment type (lines, arcs, Béziers), so a
  section is already a sketchable loop; other curves are sampled into
  short arcs/lines with a flag.
- Validity: `read_step` runs `BRepCheck` on each solid and reports
  invalid ones as a warning, not an error: a broken reference is still
  worth comparing against (OCCT pitfall list, CLAUDE.md).
- Untrusted input: the reader only parses. Size limit (e.g. 50 MB) and
  `Cancel` support, so the app can abandon a slow file.
- Linking: OCCT's STEP reader (`TKDESTEP`, `TKXSBase`, …) joins the
  libraries already linked for `write_step`; nothing new for desktop.

### 3.3 T1 — `makeshift inspect`

```sh
makeshift inspect light_mount.step                         # all solids, world frame
makeshift inspect light_mount.step --frame auto --group    # propose a frame, group faces
makeshift inspect light_mount.step --solid 1 --frame 0,-30,0 --faces
makeshift inspect examples/25_rear_light_clamp.shift --body clamp --frame 0,-120,0 --group
makeshift inspect light_mount.step --json
```

Merges log items 3 and 12 and the `gap` probe. Same schema for a STEP
solid and an evaluated `.shift` body, so `diff` (or `compare --faces`)
works on two outputs.

Sections of the output:

1. **Header** (STEP only): schema, originating system, units, products,
   whether solids carry placements (log 1.1.1).
2. **Totals per solid**: volume, area, optimal bbox in the frame, size,
   counts of solids/shells/faces/edges, validity, centre of mass. No
   doubled counts (log 2.9): a solid is listed once.
3. **Frame proposal** (`--frame auto`): candidate frames from the
   dominant cylinder axes and plane normals, weighted by area, each
   scored by the share of planar area that becomes axis-aligned
   (since phase 3: 0.4 of it, plus 0.4 times the share of planar faces
   and 0.2 times the share of axial area whose axis does); printed
   as the `rotate:` that takes the file into the frame, rounded to
   0.1° when the rounding costs less than 1e-4 rad.
4. **Faces**, flat (`--faces`) or grouped (`--group`): type, area,
   normal (also as angles from the frame axes), plane offset `d = n·p`,
   radius, axis, sweep, convex/concave, bbox. Grouped: same type and
   parameters within 1e-4 on one row with a count. **Coplanar splits are
   merged** in grouped output (same plane, adjacent), so a model with
   unmerged coplanar faces (log 2.3, the cap's +4 faces) groups the same
   as the reference.
5. **Relations** (more than one solid): shared planes (same `n`, `d` on
   two solids: one envelope, log 1.1.5), parallel faces between solids
   and their distance (the 1 mm split gap), minimum distance with point
   pairs, interference volume, and the nudge test of the `gap` probe
   (`--nudge x,z`: common volume when one solid moves by ±0.04…1 mm).
6. **Symmetry**: mirror planes of each solid (planes through the centre
   of mass, normal to a frame axis or a principal axis, that map the face
   table onto itself within 1e-3 mm).

Illustrative text output. Numbers the log quotes are real; the rest
(face counts after the frame, areas, indices) are made up to show the
format:

```
light_mount.step: AP214, mm, 2 solids, no placements (system: …)
frame auto: rotate (0, -30deg, 0)  [concave cylinder R6.750, 163deg, on solid 1;
             axis (0.5, 0, 0.866) → z; 29 of 34 planes of solid 1 square after it]

solid 1 (product "Part 1")         in frame (0, -30deg, 0)
  volume 11028.270 mm³  area 4329.130 mm²  valid
  bbox  (-15.250, -11.003, -12.910) .. (16.871, 11.003, 22.892)
  faces 83 (plane 34, cylinder 37, torus 4, bspline 8)  edges 215
  mirror plane: y = 0
  planes (grouped)
    n ( 0.000,  1.000, 0.000)  d  11.003   x2  209.540 mm²   ±y sides
    n (-1.000,  0.000, 0.000)  d  15.250   x1   … mm²       split
    n ( 0.143,  0.000, 0.990)  d   0.000   x1   … mm²       8.226deg from +z about y  [shared with solid 2]
    n ( 0.022,  0.000,-1.000)  d  …        x1   … mm²       1.274deg from -z about y
    …
  cylinders (grouped)
    R 6.750  concave  axis z  through (0, 0)  sweep 163deg  x1    bore
    R 1.000  convex   axis y  …                             x6
    R 0.500  convex   …                                     x14
    …
relations
  shared planes: n (0.143, 0, 0.990) d 0.000 (solid 1 face 12, solid 2 face 7) …
  parallel faces: solid 1 x = -15.250 / solid 2 x = -14.250, 1.000 apart
  min distance 0.0394 mm  (solid 1 (…), solid 2 (…))   interference 0 mm³
```

The JSON carries the same data with face indices, so later tools and
agents can refer to `solid 1 face 12`.

### 3.4 T2 / T12 — `makeshift section`

```sh
makeshift section light_mount.step --solid 1 --frame 0,-30,0 --plane xz --at 0
makeshift section model.shift --body clamp --plane xz --at 0 --against light_mount.step --solid 1 --svg /tmp/s.svg
makeshift section light_mount.step --solid 1 --frame 0,-30,0 --plane xz --at 0 --sketch clamp_side   # phase 3
```

- **Text and JSON** (phase 1): closed loops in order (not the probe's
  unordered edges, log 1.1.7), each segment a line or arc with end
  points, centre, radius, and tangency to its neighbours marked; outer
  loop first, holes after, counter-clockwise outside. Coordinates are
  the plane's (u, v) as in spec §6.2, so they paste into a sketch `on:`
  the same plane.
- **SVG/PNG** (phase 1): the section filled, with dimensions of each
  segment on hover (SVG title elements); with `--against`, both sections
  in two colours and their symmetric difference hatched. PNG through
  `resvg` (pure Rust, same project as the `usvg` already used), so a
  multimodal agent can look at it.
- **`--sketch NAME`** (phase 3, T12): a `sketch NAME on: <plane>` block
  of chained `line` and `arc` entities, with points rounded by T10
  (0.01 mm unless a rounder value is within 1e-3 mm), names for lines
  (`l1`, … or by direction: none; names are the author's job), and the
  arcs in the `arc r: at: start: end:` form example 25 uses. **Verified**:
  the sketch is evaluated and its profile compared with the section
  (max distance < `--tol`, default 0.01 mm), so the pasted sketch is
  known to close and to match. It is printed, or with `--into FILE`
  offered as an `intents`-style rewrite that inserts it.

B-spline segments in a section (blends) are reported, never fitted
silently: `--sketch` refuses them with the segment's span, so the author
decides whether it is a fillet to model later (usually it is).

### 3.5 T3 / T4 — `makeshift compare`

```sh
makeshift compare model.shift                                    # every body with a `reference` (T5)
makeshift compare model.shift --body clamp --ref light_mount.step --solid 1 --ref-frame 0,60,0   # CLI-only form
makeshift compare model.shift --summary                          # phase 1: numbers only
makeshift compare model.shift --deviation --tol 0.02mm           # phase 2
makeshift compare model.shift --faces                            # face-by-face match
makeshift compare model.shift --heatmap /tmp/clamp_dev.3mf       # vertex-coloured mesh, debug only
makeshift compare model.shift --json
```

Merges log items 1, 2 and 6. `measure --against` is **not** added:
`measure` stays "what the kernel knows about my bodies", and alignment
flags belong in one place.

**Summary** (phase 1): per body, reference and model columns and the
delta for volume, area, optimal bbox size, face counts by type (after
merging coplanar splits), solids, validity; then the **common volume**
and the **symmetric difference** (model − reference and reference −
model). The symmetric difference is the number volume alone can't give:
a pocket 0.1 mm off (log 2.8) leaves the volume equal and the
difference at 2 × 0.1 mm × its wall area.

**Deviation** (phase 2): sample both surfaces (§4.5), compute each
sample's distance to the other shape, signed (outside positive), and
print:
- a histogram and p50/p95/p99/max, both directions (model → reference
  catches extra material, reference → model catches missing material);
- **worst regions**: samples over `--tol` clustered by face, each cluster
  reported with its size, mean and max deviation, a point, the *model
  face as a stable reference* (via `refwriter`, the same writer as
  `fmt --suggest-refs`) and the statement that made it, and the
  *reference face* (index, type, parameters from T1);
- a verdict: pass if max deviation ≤ `--tol` outside regions the author
  declared as different (`--except "fillet@232"`, or the `reference`
  statement's `except:`; §4.3).

**Faces** (`--faces`): match faces by type and parameters (plane `n`,
`d`; cylinder radius, axis, position) with an area check, and list the
unmatched ones on each side. This is what the log did by diffing two
`faces` dumps (log "Result").

Illustrative output after the clamp's first draft (made-up numbers):

```
clamp  vs  light_mount.step solid 1   (frame: reference statement, line 186)
                 reference      model         delta
  volume mm³     11028.270      11036.900     +8.630 (+0.078 %)
  area mm²       4329.130       4341.020      +11.890
  size mm        32.130 × 22.006 × 29.911     32.128 × 22.000 × 29.906
  faces          83 (34 P 37 C 4 T 8 S)       74 (34 P 30 C 6 T 4 S)
  common 11019.4  model−ref 17.5  ref−model 8.9 mm³
deviation (tol 0.02mm, 48 213 samples each way)
  model→ref  p50 0.000  p95 0.003  p99 0.012  max 0.214
  ref→model  p50 0.000  p95 0.002  p99 0.031  max 0.198
  over tol:
  1. 41.2 mm²  max +0.214  mean +0.120  at (12.40, -8.00, 21.95)
     model: fillet@220.faces → `edge(c.side(top), c.start)` (line 220)
     ref:   solid 1 face 57, cylinder R 0.500 convex
     the model has more material here: a radius 0.5mm smaller than the model's?
  2. 12.3 mm²  max -0.198  …  model: c.side(foot) (line 213); ref: face 31, plane 6.883deg …
FAIL  2 regions over 0.02mm
```

The "radius 0.5mm smaller?" line is a hint from comparing the matched
faces' parameters, never a rewrite; rewrites are T14 and T17.

**Heatmap** (`--heatmap out.3mf`): the model's mesh with per-vertex
colours (blue −tol … white … red +tol) as a separate debug 3MF that a
viewer can open. It is **never** written into `export`/`make` outputs:
log item 8 suggested a non-printing second object in the 3MF, but
slicers import every object as printable, and a printed reference is an
expensive mistake.

### 3.6 T5 — the `reference` statement (needs D1)

Without it, every `compare`, `section --against` and the app's ghost
need the file, the solid and the alignment given again on every call,
and the agent must carry them in its context. With it, they live in the
text, next to the body they describe:

```
tube_frame = (0, -30deg, 0)  # the STEP's tube axis is 30deg off z

body clamp
  c = extrude clamp_side by: width symmetric: true
  …
  subtract tube

  reference "light_mount.step" solid: 1 rotate: tube_frame tol: 0.02mm

  # print pose; the reference above follows it in the viewport
  rotate by: (0, 90deg + tube_angle, 0)
  move by: (0, 0, rail_x * cos(tube_angle) + rail_z * sin(tube_angle))
```

Semantics (proposed, ADR 0008):
- **No geometric effect.** The body, its references and every output
  file are the same with or without the statement, and with or without
  the file present. Evaluation records it (file, solid, transform,
  tolerance, the statement's position in the body) and does not read
  the file.
- **It compares at its point in the body.** The body's state *at the
  statement* is what `compare` uses, in the modelling frame. The
  reference is turned into that frame by `rotate:` (x, y, z angles as in
  `rotate by:`) then `move:`. This removes the print-pose problem of the
  log (log 1.2 "Print poses", 2.7): the reference is aligned once, in the
  frame the model is built in, and rigid `rotate`/`move` features after
  the statement carry it along for display. Features after it that change
  the shape are deliberate departures from the reference ("re-modelled,
  then improved"), and `compare` says it compared at line N.
- **Labels**: subject file name (relative to the `.shift` file, as
  `svg`); `solid:` (1-based index in file order) or `product:` (name);
  `rotate:` `move:`; `tol:` (default 0.05 mm); `except:` (references to
  model faces whose deviation is expected, e.g. fillets the reference
  rounds differently).
- **Missing file**: a warning on `check --references`, silent otherwise;
  `compare` reports it as an error. A `.shift` with a reference therefore
  renders anywhere, including iOS and CI without the STEP.
- **`check --references`** runs `compare --summary --deviation` for every
  reference and fails on `tol:`. That turns example 25's hand-written
  golden numbers into one line of source and makes the comparison part
  of `check` when the file is there.

Alternatives (CLI flags only, a sidecar file) are in ADR 0008 and §8 D1.

### 3.7 T6 — `makeshift align`

```sh
makeshift align model.shift --body clamp                   # uses the body's reference statement
makeshift align model.shift --body clamp --ref light_mount.step --solid 1 --json
makeshift align model.shift --apply align@186
```

Finds the `rotate:`/`move:` that best lays the reference onto the body
at the statement: initial guesses from principal axes (`Kernel::inertia`,
24 axis permutations and signs) and from T1's frame proposal, then an
iterative closest point fit on deviation samples. The result is snapped
to round values (angles to 15°, then 1°, then 0.1°; offsets to 0.5, 0.1,
0.01 mm), keeping the roundest that is within the fit's noise, the same
rule as intents' polygon fitting (ADR 0003). It is offered as a verified
rewrite of the `reference` statement (or printed as `--ref-frame` flags
without one): the deviation with the new pose must not be worse than
with the old one.

It settles in one call what took iterations in log 2.7 (which way a
`rotate` turns, which way an offset plane moves), and it catches a
mirrored model (a determinant −1 fit is reported as "mirrored", never
applied).

### 3.8 T7 — `makeshift explain`

```sh
makeshift explain model.shift --line 220                 # every reference on that line
makeshift explain model.shift --ref 'c.side(rear).edges' --at 222
makeshift explain model.shift --line 247 --svg /tmp/sel.svg --json
```

For each reference expression on the line (or the one given, evaluated
at the point of use `--at`, as `suggest.rs` cuts the source): how many
faces/edges it resolves to, each with type, centre, length or area and
the reference writer's most stable name, and whether that name differs
from what is written (a pick, or a selector that only resolves by
coincidence). `--svg`/`--png` renders the body with the selection
highlighted (T16). It is the CLI twin of the app's selection inspector,
and the first thing an agent should run when a fillet does something
unexpected. Log item 7, unchanged in substance.

### 3.9 T8, T14 — failures: say what failed, then offer what works

**T8 (phase 2)**: when `check_body` blames a fillet, chamfer or boolean
for an invalid solid, the diagnostic names the geometry, not only the
statement (log 2.1):

```
error: fillet r: 1mm failed: the result is not a valid solid (BRepCheck failed)
    --> examples/25_rear_light_clamp.shift:220:3
    = note: 6 edges; filleting them one at a time, these fail:
            edge(c.side(top), c.start)  at (2.10, -11.00, 13.31), meets fillet@218.faces (R 0.5mm)
            edge(c.side(top), c.end)    at (2.10,  11.00, 13.31), meets fillet@218.faces (R 0.5mm)
    = help: `makeshift remedies` tries other orders and radii
```

The per-edge retry is bounded (at most 24 edges, each one kernel op on
the memo kernel) and happens only after a failure.

**T14 (phase 3)**: `remedies` today takes design-rule findings
(§16.6). It gains *evaluation failures* as findings, with three kinds,
each verified by evaluating (and, with a `reference`, by `compare` not
getting worse):

| Kind | Rewrite |
|---|---|
| `fillet-split` | split one fillet statement into one per edge family (by the subject's `+` terms, then by face pair), keeping valid ones together |
| `fillet-earlier` | move the fillet before the latest `subtract`/`cut` that touches its edges (the log's actual fix: round the top before `subtract channel`) |
| `fillet-smaller` | the largest radius in 0.1 mm steps below `r:` that works, flagged as changing geometry |

The log needed six trial files for this; `remedies` would have run them
and offered `fillet-earlier` first.

### 3.10 T9 — two small `check` changes

- **Lint: fillet/chamfer subjects with no stable name.** The corpus test
  `refwriter::corpus_fillet_subjects_round_trip` found log 2.5 only after
  the model was finished. The same check as a `check` warning
  (`this subject can only be named by picks: …; build the faces in this
  body, or name the feature`) finds it while writing.
- **No disjoint-solids warning for tool bodies** (log item 9): a body
  that is never exported or made and is only used as the operand of
  `subtract`/`join`/`intersect` doesn't warn when it is several solids.
  That is an evaluator rule change with a one-sentence spec edit in §7
  ("A body may end up as several disjoint solids…"), not a syntax change.
  It lets example 25's `sockets_pos`/`sockets_neg` become one mirrored
  body again (done in phase 3: `body sockets`). Independent of reverse
  engineering; can land any time.

### 3.11 T10, T11 — decode values, recognise features

**T10 `inspect --decode`** looks at every measured quantity in the
chosen frame (plane offsets, distances between parallel planes, radii,
axis positions, angles of normals from the frame axes) and classifies
it:

| Class | Rule | Example (light mount) |
|---|---|---|
| round | within 1e-3 mm of a multiple of 0.5 / 0.1 / 0.05 mm, or 1e-3° of 1° / 0.5° / 0.1° | 22.000 (after the 0.003 export noise), R 6.750, 20°, 30° |
| derived | a sum/difference of two round or earlier values, or the angle `atan(Δ/L)` of two round lengths, within 1e-3 | cap x = 6.750 + 4.000 (bore + wall), rail x = 6.750 + 8.500 |
| relation | equal to another value, or symmetric about a frame plane | flange faces y = ±9.5, mirror y = 0 |
| unround | none of the above; kept as a literal and marked `measured` | 1.274°, 6.883°, 22.892, 2.23, 5.325 |
| noise | a pair of values within 0.01 mm of each other that differ (one probably meant equal); listed for the author | 22.006 vs 22.000 |

The derived search is small and bounded (pairs of values from the same
solid, three operators, depth 1) so it stays fast and deterministic;
its candidates are hints in the output, never applied. The log reports
that no rounder value reproduced the tilts; T10 makes that a recorded
fact rather than a search by hand.

**T11 `inspect --features`** groups faces into candidate features, with
the faces they cover:

- **prism**: planar and cylindrical faces all parallel to one direction,
  capped by two planes normal to it → "extrude along y, 22.006 mm,
  symmetric about y = 0, profile = section at y = 0" (both parts of the
  light mount, log 1.2);
- **revolve**: all surfaces of revolution about one axis;
- **bore/hole**: concave cylinder, full (hole) or partial (bore, with
  its sweep), blind or through;
- **fillet/round family**: cylinders and tori tangent to both
  neighbours, grouped by radius and convexity, with the edge pairs they
  replace ("R 1 round on 12 edges between the top and the ±y sides");
- **chamfer**: narrow planes between two faces at equal setback;
- **pattern/mirror**: repeated face groups under a translation, rotation
  or the mirror planes of T1.

Features are candidates with an evidence score, ranked as intents are
(ADR 0003). Anything not covered stays listed as plain faces.

### 3.12 T13 — `makeshift propose`

```sh
makeshift propose light_mount.step --frame auto -o draft.shift
makeshift propose light_mount.step --solid 2 --name cap --append model.shift
```

Writes a **draft** from T1, T10–T12: the `reference` statement (or a
comment with the CLI flags), params for round and derived values that
occur in more than one place (named by role where T11 knows it: `bore_d`,
`width`; otherwise `p1`…, which the author renames with the existing
rename service), the prism's profile as a verified sketch, the extrude,
holes, and fillet families as statements in a conservative order (rounds
before cuts, largest radius first: the lesson of log 2.1). Whatever it
cannot express is a `# TODO` comment with the face group and its section.

The draft is formatted, evaluated and compared, and the comparison is
printed after it. It is a starting point for the author, with no claim
of being the design: names, structure and params are theirs to fix.
For the light mount it would get the two side profiles, the extrudes,
the bore and the R 6.5/2/1 rounds; the clip slot (a tilted helper body
with an S-curve window) and the snap joint remain hand work, as they
should.

### 3.13 T15, T16 — seeing it

**App (T15, phase 3):**
- **Reference ghost**: for each body with a `reference` statement, the
  reference solid as a translucent, unpickable ghost in the reference
  colour, transformed to where the statement puts it plus the rigid
  features after it. Toggled per body in the Bodies menu (view state,
  never text, as design doc §4.5). Loaded on the engine thread through
  the memo kernel, keyed by file content; meshed once.
- **Deviation heatmap**: the body coloured by T4's deviation, with a
  legend and the tolerance; worst regions listed in the Fix panel next
  to findings, each with "show" (fly to and highlight) and, where T14 or
  T17 has one, a verified rewrite.
- **Section view**: a clipping plane through model and ghost, outlines
  of both drawn on it (T2's overlay in 3D).
- **Inspect reference**: with Alt held over the ghost, it becomes
  pickable; hovering a face shows its T1 row (type, radius, angles in
  the reference frame, decoded value), and "Copy value" copies a literal
  or a derived expression to paste in the editor.

**CLI (T16):** `makeshift render --png --view iso|front|top|… [--ghost]
[--heatmap] [--highlight REF]` is the hook design doc §10 already asks
for; with a reference it draws the ghost and the heatmap. For a
multimodal agent this is how it sees what `compare` reports.

### 3.14 T17, T18 — clean into intent

**T17 `intents --reference`** adds detectors for reverse-engineered
text. The verification class changes: instead of "identical mesh"
(exact) or "evaluates" (near miss), a **within-reference** candidate
must keep `compare` within the `reference`'s `tol:` and not raise its
max deviation by more than half of it.

| Detector | Rewrite |
|---|---|
| `repeated-literal` | a literal used in several statements → a `param` (with a `##` doc line naming where it was found) |
| `round-within-tol` | `5.325mm` → `5.3mm` if the deviation stays within tolerance; otherwise left and marked |
| `derived` | `10.75mm` → `tube_d / 2 + cap_wall` (T10 relations, restricted to names in scope) |
| `symmetric` | two mirrored statements → one with `mirror` or `symmetric: true` |
| `measured` | an unround literal from the reference → a param with a `## … Measured from the reference.` doc line, so the customizer shows it as a value to check (log 4.2 last item, §5 below) |

**T18 `makeshift flex`** is the test for "the model survives changing
its params" (§1.1, intent level):

```sh
makeshift flex model.shift                  # each param ×0.9 and ×1.1, one at a time
makeshift flex model.shift --param tube_d=12mm..16mm --steps 5 --json
```

Each run evaluates and reports, per param, whether every body is still
one valid solid, which statements fail, and whether references changed
their face counts (the §8.1 stability warning, reused). It is generic,
not reverse-engineering specific, but it is the only measurable proxy
for "parametric" and it is cheap (one evaluation per run, mostly memo
hits).

### 3.15 T19, T20 — later

- **Mesh references** (STL, 3MF; phase 5): read in pure Rust
  (`makeshift-kernel`'s STL/3MF code already writes them), usable for
  `compare` (the deviation core is mesh-based, §4.5), `section` (mesh
  slicing, as `makeshift-make`'s router slicing does), `align` and the
  ghost. `inspect` gets only totals and, later, primitive fitting
  (planes, cylinders by RANSAC) for frames and decoding. No B-rep
  feature recognition on meshes.
- **`makeshift serve`** (phase 5): a JSON-lines session on stdin/stdout
  holding one memo kernel, so an agent's many `compare`/`explain` calls
  on one file reuse every op and the parsed STEP. This is log item 11
  reframed: the cost the log hit is re-evaluating helpers on every run,
  which the memo kernel already solves inside the app. A partial
  evaluator (`--body` evaluating only what the body needs) is rejected:
  it is an evaluator architecture change justified by one case.

### 3.16 What happened to the log's list

| Log item | Verdict | Why |
|---|---|---|
| 1 `compare` | **kept** (T3, T4) | the core of the loop |
| 2 deviation report | **merged** into `compare` (T4) | same inputs, alignment and output; one command for agents |
| 3 `step-info` | **merged** into `inspect` (T1) | one command for STEP and `.shift`, so their outputs diff |
| 4 `section` | **kept and split**: text/SVG/overlay in phase 1, `--sketch` verified in phase 3 | the sketch output must be verified (closure, tangency, match) before anyone pastes it |
| 5 fillet diagnostics | **split**: naming the failing edges (T8, phase 2), variants as `remedies` kinds (T14, phase 3) | the first is cheap and helps every model; the second reuses the remedies pipeline |
| 6 `measure --against` | **rejected** as a separate flag; it is `compare --summary` (T3) | one home for alignment flags; `measure` stays about the model |
| 7 explain a selection | **kept** (T7) | general; the app already has the inverse (selection → reference) |
| 8 overlay | **kept** for the app and PNG renders (T15, T16); the **"non-printing object in the 3MF" part rejected** | slicers print every object; a debug 3MF is separate |
| 9 no disjoint warning for helpers | **kept** as an evaluator rule (T9) | small, independent; spec §7 wording |
| 10 unify coplanar faces | **reframed**: `Kernel::unify` already exists (used by `push`, `pocket`, `gusset`); whether booleans should unify by default changes the faces and references of every model → user decision D4; the comparison tools merge coplanar splits on their side meanwhile | not a tooling question |
| 11 faster turnaround | **reframed** as `serve` (T20, phase 5); partial evaluation rejected | the memo kernel is the existing answer |
| 12 faces for a `.shift` body | **merged** into `inspect` (T1) | same schema is the point |

Added that the log did not list: `align` (T6), decoding (T10), feature
recognition (T11), `propose` (T13), the `check` lint for unnameable
subjects (T9), PNG renders for agents (T16), cleanup verified against
the reference (T17), `flex` (T18), and the `reference` statement (T5),
which most of the others lean on.

---

## 4. Architecture

### 4.1 Where things live

| Piece | Crate | Kernel? |
|---|---|---|
| STEP reading, surface/curve parameters, sections, distances, inertia | `makeshift-kernel` (trait + OCCT facade) | is the kernel |
| Face-table analysis: grouping, coplanar merge, frames, symmetry, decoding, feature recognition, face matching | **new `makeshift-reverse`** | no: plain data in (`Surface`, `Curve`, `FaceInfo`, adjacency), like `makeshift-make` |
| Deviation core: sampling meshes, BVH point-to-triangle distance, clustering, histograms, ICP | `makeshift-reverse` | no: meshes in |
| Section loops → SVG/PNG | `makeshift-reverse` (`usvg`/`resvg`) | no |
| `reference` statement: parse, signature, fmt | `makeshift-syntax`, `makeshift-fmt` | no |
| Evaluating `reference` (record, don't read), `check --references`, `explain`, failure diagnostics, verified rewrites (`section --sketch`, `align`, `propose`, T14, T17) | `makeshift-eval` (`reverse.rs`, next to `intent.rs`/`remedy.rs`) | through `dyn Kernel` |
| Commands | `makeshift-cli` (`inspect.rs`, `section.rs`, `compare.rs`, `align.rs`, `explain.rs`, `propose.rs`, `flex.rs`) | |
| Ghost, heatmap, section view | `app/src-tauri/src/model.rs` (engine thread), viewport TS | |

Keeping the analysis kernel-free means it works on meshes too (phase 5),
on iOS once a reference can be read there (§4.6), and is testable with
hand-made face tables.

### 4.2 STEP reading in the `Kernel` trait

The trait is the only door to OCCT (ADR 0001), and reading STEP needs
OCCT, so reading belongs in the trait; anything else would leak kernel
types or link OCCT twice. The shape in §3.2 keeps the rules:
- bytes in, `ShapeId`s and plain data out;
- `OpResult` with an empty `History` (an import has no input shapes,
  like `make_box`), so every op still returns `Result` + history;
- validity checked and reported, never assumed;
- deterministic: the same bytes give the same solids, faces in the same
  order (OCCT's reader is deterministic single-threaded; the facade
  disables parallel reading to be sure).

`MemoKernel` caches `read_step` by content hash. Other kernels (a future
non-OCCT backend, a test kernel) return `unsupported: STEP import`.

### 4.3 How a reference is represented

Three options, detailed in ADR 0008 (decision D1, the user's):

| | A. CLI only | B. sidecar file | C. `reference` statement (recommended) |
|---|---|---|---|
| Where file, solid, frame live | flags on every call | `model.shift.ref.toml` | in the body, in text |
| Language change | none | none | one statement, no geometric effect |
| Agent ergonomics | must repeat flags; easy to compare against the wrong pose | must know about a second file | reads it with the model |
| App ghost | needs a dialog and per-session state | reads sidecar | reads the text |
| Compare point in the body | final shape only, so poses get in the way | same as A | at the statement: solves print poses |
| "Text is the source of truth" | holds | splits truth across two files | holds; the reference is declared, not used |
| Reversibility | trivial | easy | removing a statement later is a breaking change for files that use it |

Recommendation: **C**, phased: A first (phase 1, no decision needed),
C in phase 2 once accepted. A remains as flags that override the
statement.

### 4.4 Alignment: print pose vs reference frame

The log compared in the print pose because that was where `measure`
measured the model, which forced the reference through two rotations
(STEP world → tube frame → print pose) and caused the sign hunts of log
2.7. The suite separates the frames:

1. **Reference frame → modelling frame**: the `reference` statement's
   `rotate:`/`move:` (found by `inspect --frame auto` or `align`).
2. **Compare at the statement**, before any pose.
3. **Modelling frame → print pose**: rigid features after the
   statement, or better, `export … rotate:` / `make … rotate:` (spec §11,
   §16.3), which change no geometry. With a reference in the modelling
   frame there is no reason to bake the pose into the body; example 25
   would move its two `rotate`/`move` pairs into `export`/`make`.

Non-rigid transforms (`scale`, `mirror`) after the statement are fine
for evaluation; the ghost then shows the reference at the statement's
pose, not following, and says so.

### 4.5 Determinism

All outputs (text, JSON, SVG, PNG, debug 3MF) are byte-identical for
the same inputs:
- the mesh used for sampling is made with fixed deflections,
  single-threaded (CLAUDE.md);
- samples are mesh vertices plus area-weighted points on a fixed
  low-discrepancy sequence per triangle (no RNG), capped per body so
  run time is bounded (default 50 000 per side);
- distances are exact (`Kernel::nearest`) for B-rep references and
  BVH-exact for meshes; the reported max is re-measured exactly at its
  sample;
- ties sort by (value, face index, coordinates); floats print at three
  decimals and never `-0.000` (as `measure`);
- STEP header fields that vary (file date) are printed as written, never
  replaced by "now".

The `reference` statement doesn't change any output file of `render`,
`export` or `make`, so it cannot affect their determinism.

### 4.6 iOS

OCCT 8 for iOS is not built yet (ADR 0001), and the app's evaluation is
macOS only (`model.rs`). Consequences:
- a `.shift` with a `reference` statement evaluates everywhere, because
  evaluation never reads the file;
- the ghost, heatmap and section view need a reference *mesh* on the
  iPad. Options: wait for OCCT on iOS (then everything works as on
  desktop), or let desktop write a cached mesh of the reference next to
  it (`light_mount.step.ref.3mf`, content-hashed) that the kernel-free
  deviation core can use on iOS. Recommendation: wait; reverse
  engineering is a desktop and agent task first (D6).

### 4.7 Security and size

STEP files from the internet are untrusted data. The reader only
parses (no scripts in STEP), with a size cap, `Cancel` support, and the
CLI never writes next to the reference. Fuzzing OCCT's reader is not in
scope; the app reads the file on the engine thread, whose panics are
already contained (ADR 0002).

---

## 5. Language implications

Kept strictly apart: almost everything above is tooling.

### 5.1 Tooling only (no spec change)

`inspect`, `section`, `compare`, `align`, `explain`, `propose`, `flex`,
`render --png`, the app views, diagnostics wording (T8), the new
`remedies` and `intents` kinds (they write only source the language
already has, as ADR 0003 requires), the `check` lint for unnameable
subjects, and the "measured" doc-comment convention:

```
## Length of the entry window at the top, where the lips stop. Measured from the reference.
param clip_window = 5.325mm
```

A doc-comment convention, not syntax: the customizer (`params.rs`)
already shows doc comments, and a later UI can badge "Measured" params.
Syntax for this (`param x = 5.325mm measured`) is rejected: it states
provenance, not geometry, and a comment says it as well.

### 5.2 Small evaluator/spec edits (no new syntax)

- **§7**: tool bodies (never exported or made, only operands) don't
  warn when disjoint (T9).
- **§1.7**: "No I/O beyond declared exports, fonts, the drawings `svg`
  imports *and the reference files tools compare against (§7), which
  never affect geometry*" — only if D1 = C.

### 5.3 One language change: `reference` (proposed, D1)

```
reference "<file>" solid: N | product: "<name>" rotate: (rx, ry, rz) move: (x, y, z) tol: L except: <faces>
```

A body-block statement with no geometric effect; justification in §3.6
and §4.3, decision in ADR 0008. It is the only new construct this
concept proposes.

### 5.4 Gaps from the log, and what to do with them

| Gap (log 4.2) | Proposal | Why |
|---|---|---|
| `join`/`subtract` have no generated references; macro features can't be named outside | **defer**; T9's lint surfaces it at once, T7 explains it | a §8-wide change (naming across bodies and macros) that deserves its own design; the workaround (build the faces in the body) is clean |
| no local frames; tilted features need a helper body + `rotate` + `move` | **defer**; most of the frame arithmetic in example 25 was the print pose, which §4.4 removes; if a construct is needed, `rotate … about: point` is the minimal one (a label on an existing feature) | §15.8 (placement) is the user's open question; one example is not enough evidence |
| no print-pose helper laying a named face on the bed | **defer** to §15.8; `make … rotate:` and the `orient` remedy cover `make` | not reverse-engineering specific |
| no coplanar merge | **D4** (unify after booleans by default?) | changes every model's faces |
| fillet failures name only the statement | **tooling** (T8) | |
| disjoint helper warnings | **evaluator rule** (T9) | |
| "taken from a reference" params | **convention** (§5.1) plus the `reference` statement | |

---

## 6. The light mount with the suite

How example 25 would have gone with phases 1–4 in place. Commands as an
agent would run them; output abbreviated. The findings in step 1 are the
log's; the numbers in later steps are illustrative.

**1. Read the reference** (log 1.1.1–1.1.6, one session's worth of
probing):

```sh
makeshift inspect light_mount.step --frame auto --group --decode
```
→ 2 solids, AP214, mm; frame `(0, -30deg, 0)` from the R 6.75 bore; both
solids prisms along y, 22.006 mm, mirror y = 0; shared top and bottom
planes; parallel split faces 1.000 apart; min distance 0.0394 mm, no
interference; tilts 1.274° and 6.883° unround; cap x = 6.75 + 4,
rail x = 6.75 + 8.5 derived; R 0.5/1/2/6.5 round families.

**2. Draft** (log 1.1.7, 1.2):

```sh
makeshift propose light_mount.step --frame auto -o 25_rear_light_clamp.shift
makeshift compare 25_rear_light_clamp.shift --summary
```
→ two bodies from the two section profiles, the bore, the rounds; a
`reference` statement in each body; compare says the clamp is 2 % under
in volume (no slot) and the cap 0.4 % over (no flanges cut yet).

**3. Model the hand-work parts**: the clip slot (helper body in its own
frame) and the snap joint, with `section … --against` to see the
window's S-curve and `compare --deviation` after each feature. The
pocket 0.1 mm off (log 2.8) shows up as a region over tolerance on
`socket` faces, named by line, instead of half a mm³ of volume.

**4. Repair**: the R 1 fillet fails (log 2.1); the error names the two
edges that meet the 0.5 mm slot-floor fillet; `makeshift remedies`
offers `fillet-earlier@220` (round the top before `subtract channel`),
verified. The flange-root fillet subject (log 2.5) gets the `check` lint
the moment it is written, not from the corpus test after.

**5. Clean up**:

```sh
makeshift intents --reference 25_rear_light_clamp.shift
makeshift flex 25_rear_light_clamp.shift
```
→ repeated `22mm` → `width`, `10.75mm` → `tube_d / 2 + cap_wall`,
`clip_*` literals → params marked "Measured from the reference", the
two mirrored socket bodies → one body with `mirror` (T9 makes that
warning-free); `flex` shows `tube_d` from 12 to 16 mm stays valid,
`width` below 18 mm breaks the sockets (a useful fact for the param's
doc comment).

**6. Pose and check**: poses move to `export … rotate:`, and the golden
test is `check --references` within `tol: 0.02mm`, with `except:` on
the rear-face blends whose B-spline corners OCCT builds differently
(log "Result").

Estimated against the log's three agent sessions: phase 1 removes the
probe writing and most of the reading (about a session); phase 2 removes
the alignment and small-feature checking loops; phase 3 removes the
fillet trial files and most transcription; phase 4 is new value (the log
did cleanup by judgement and never tested params).

---

## 7. Roadmap

Each phase is measured against re-doing example 25 from the STEP with
the suite and without `tools/step-probe/`. Because the light mount's
STEP is not in the repository (D5), each phase also gets a **synthetic
benchmark**: corpus examples exported with `render -o x.step`, turned
by an arbitrary rotation, and re-modelled; the original `.shift` is the
ground truth for fidelity *and* intent.

| Phase | Contents | Unlocks | Acceptance |
|---|---|---|---|
| **1. Read** | K (read STEP, surfaces, curves, section, distances, inertia); T1 `inspect` (no decode/features); T2 `section` (text, SVG, PNG, overlay); T3 `compare --summary` with `--ref`/`--ref-frame` flags | the probes retire; an agent can do log 1.1 and the "Result" table alone | `inspect` and `compare --summary` reproduce every number in the log's "Result" table; step-probe README points to the commands |
| **2. Locate** | T4 deviation and `--faces`; T5 `reference` statement (if D1 = C) and `check --references`; T6 `align`; T7 `explain`; T8 failure diagnostics; T9 lint and tool-body warning | "where is it wrong" in the model's own references; alignment in one call; golden tests as a statement | the 0.1 mm pocket shift of log 2.8 is reported as a region on the socket faces; example 25's golden test becomes `check --references` (where the STEP is available) |
| **3. Draft and repair** | T10 decode; T11 features; T12 `section --sketch`; T13 `propose`; T14 failure remedies; T15 app ghost, heatmap, section view, inspect-on-hover; T16 `render --png` | a draft in minutes; failures with verified fixes; the person in the app sees what the agent sees | `propose` on the synthetic benchmark gives a draft within 1 % volume for 2.5D examples; `remedies` finds the log 2.1 fix |
| **4. Intent** | T17 `intents --reference`; T18 `flex`; agent guide (a SKILL.md: the loop of §2 with the commands) | "clean parametric" becomes checkable | on the synthetic benchmark, the cleaned file recovers ≥ 80 % of the original params by value (names are the author's) — **measured 47 % (2026-10-31), not met**, see the status below |
| **5. Beyond STEP** | T19 mesh references; T20 `serve`; iPad ghost (D6) | scans and downloaded STLs; fast agent sessions | |

Phases 1 and 2 are the MVP: after them an agent never needs a probe and
never compares by hand.

**Phase 1 status (implemented 2026-10-30, branch `re-phase1`).** K, T1,
T2 and T3 as above; `tools/step-probe/` is retired to a README that maps
each probe to its command. On the light mount's STEP (local only),
`inspect --frame 0,90,0` / `0,-120,0` and `compare --summary` reproduce
the "Result" table's volumes, areas and face counts and the 0.0394 mm
clearance (`inspect --nudge`, printed as 0.039); the sizes come out as the
model's (22.000, not 22.006: the probe's box had a triangulation margin).
Benchmarks: `docs/research/reverse-engineering-benchmarks.md`. Deviations
from §3:
- `section --against` takes the second input's selection as
  `--against-solid M` / `--against-body B` (not a positional `--solid`).
- `compare`: `--solid N` picks the reference's solid; a STEP model takes
  `--model-solid N`; `--ref-move x,y,z` (mm) follows `--ref-frame`.
- `inspect` relations cover the first two solids (min distance,
  interference, nudges); shared planes and parallel faces cover all.
- Face indices are the kernel's, 0-based.
- `--frame auto` scores frames by squared planar area, as specified. On
  the light mount that ranks the file's own frame (0.636: the rear face
  and sides are square in it) above the tube frame (0, −30°, 0) (0.603,
  but 47 of 61 planes square against 21), which is listed second. Whether
  to weigh plane counts or the dominant concave cylinder is an open
  question (§8.3). Phase 3 weighs both (§3.3 point 3): the tube frame
  now ranks first (0.722 against 0.412).

**Phase 2 status: complete (2026-10-31, branch `re-phase2`).** Done: **T5** (the
`reference` statement is evaluated and recorded, spec §7.2; geometry and
every output file are byte-identical with or without it; `check
--references`) and **T4** (`compare --deviation`, `--faces`, `--heatmap`,
and `compare MODEL.shift` comparing every body's statements at the
statement), **T6** (`align`, a verified `align@LINE` rewrite of the
statement), **T7** (`explain`, with `--png`), **T8** (fillet and chamfer
failures retried edge by edge, the failing edges named) and **T9** (the
picks-only subject lint in `check`; no disjoint-solids warning for tool
bodies, spec §7). On the light mount's STEP (local only), `align` finds
`rotate: (0, -30deg, 0) move: (15.25, 0, 22.89)` from a statement at the
identity, i.e. `(rail_x, 0, rail_z)` to 0.01 mm. The acceptance cases hold on synthetic files: the 0.1 mm pocket
shift of log 2.8 is reported as regions on the socket faces (`made by
\`subtract sockets_pos\``, with the line), and example 25 against its own
export passes `check --references` at `tol: 0.02mm`, compared before the
print poses (benchmarks, phase 2). Deviations from §3.5/§3.6:
- The JSON schema is `makeshift.compare/2`: a model can now give several
  comparisons, so the root has `model`, `pass` and a `comparisons` array
  (each with the phase 1 fields plus `line`, `tol`, `except`,
  `deviation`, `faces`, `pass`). Phase 1's `/1` root object had one
  comparison's fields at the top.
- `--except` takes face references of the body (resolved at the
  statement, or at the end of the body without one) or face indices of
  the compared state, not `fillet@232`.
- A model face is named by the `fmt --suggest-refs` writer in the body's
  final shape (faces followed forward from the statement through the
  history); faces a boolean brought in from a helper body (`subtract
  sockets_pos`) have no generator name there and print as `face N, made
  by \`<the statement>\` (line N)`.
- `--frame ref` (inspect, section): a `.shift` input is taken at its
  statement; a STEP input needs `--ref-of MODEL.shift [--ref-body NAME]`.
- The meshes' linear deflection is a tenth of the tolerance, clamped to
  0.001…0.01 mm (angular 0.1 rad), so chord errors stay below `tol`;
  the worst samples and each region's worst sample are re-measured on
  the B-rep (`Kernel::nearest`), signed as the mesh says.
- `align` (T6) refines the ICP fit on the samples within three median
  distances of the body (at least twice the mesh deflection), so the
  places where the model departs from the reference don't pull the fit,
  and snaps on the **median** distance (round values while it stays
  within twice the fit's median plus the mesh deflection), not on the
  RMS: on the light mount the RMS rule accepted 0.1 mm steps (15.3, 22.9)
  because the real departures dominate it. The verification compares the
  **max** deviation both ways outside `except:`. `--json` gives
  `makeshift.align/1`. `align` takes a `.shift` model only.
- `explain` (T7) takes `--png` (not `--svg`) with `--view` and `--width`;
  the line form explains the subjects and label values of the statements
  on the line that resolve to faces or edges. Whether what is written is a
  pick, a selector or a generator name is judged by its form (`face_near`,
  `edge_near`, `.near(…)`; a query such as `.where(…)` or `.edges`).
  `--json` gives `makeshift.explain/1`.
- T8: the notes come from retrying the op on single edges, and when each
  edge works alone, on all edges but one; the help says "try a smaller
  size, or round these edges before the fillet they meet" (the
  `remedies` of T14 are phase 3). The diagnosis runs after any failed
  fillet or chamfer, also in the app (through its memo kernel), and not
  in probe evaluations. Failing edges are named only when the source cut
  before the statement gives the same input shape (checked by edge
  count and positions) and the name needs no lazy binding.
- T9 lint: only subjects written with a pick are checked (`face_near`,
  `edge_near`, `.near(…)`), so `check` evaluates a plain file only when it
  has one; the corpus has none and stays warning-free. A body without
  any `export` exports every body, so a tool body there still warns.

**Phase 3 status (2026-10-31, branch `re-phase3`; completed by phase 3b and T15, below).** Done:
**T10** (`inspect --decode`), **T11** (`inspect --features`), **T12**
(`section --sketch NAME`, verified, with `--into FILE` as a `sketch@LINE`
rewrite), **T16** (`render FILE --png` with `--ghost`, `--heatmap`,
`--highlight`), the `--frame auto` scoring of §8.3 (planar area, plane
count and axial area), and example 25's hook slots moved 1 mm to match
the reference (found by `compare --deviation`; `sockets_pos` /
`sockets_neg` are one tool body `sockets` again). Not yet: **T13**
(`propose`), **T14** (failure remedies), **T15** (the app); T13 and T14
are done in phase 3b, below. Deviations
from §3.4, §3.11, §3.13:
- `inspect --decode` decodes all selected solids together (a value of
  the second may be derived from the first's); positions are relative
  to the file's origin, so the derived search finds the first sum that
  reproduces a value, not necessarily the meant one (benchmarks, phase 3
  (c): rail x = 15.25 decodes as `1 + 14.25`). Tilts are from the
  chosen frame's nearest axis (`foot_tilt` shows as 23.117° in the tube
  frame). The JSON gains a top-level `decode` and a `features` object per
  solid (still `makeshift.inspect/1`).
- `inspect --features` takes blends only up to a quarter of the solid's
  smallest extent: the cap's R 6.5 rounds decode as round but stay plain
  faces.
- `section --sketch` verifies by evaluating the sketch on the section's
  plane (`xz.offset(AT)`; its (u, v) are the section's), extruding it
  0.2 mm symmetrically and cutting it again: the two sections must lie
  within `--tol` (0.01 mm) both ways. Stdout is the sketch alone (the
  verification note goes to stderr), so it pastes; under `--frame` the
  sketch is in the turned frame (a note says so). `--into FILE` inserts
  before the first body and the comments right above it, and is offered
  only when FILE still evaluates (a name already bound is not offered,
  exit 1).
- `render --png` draws without writing exports; `--ghost` and
  `--heatmap` take the body's first `reference` statement (a note names
  it when there are several), and the heatmap colours the **final** body
  against the reference carried by the rigid steps after the statement
  (so features after the statement show as deviation). `--highlight`
  resolves on the finished body (`explain_final`).


**Phase 3b (2026-10-31, branch `re-phase3b`).** Done: **T14** (failure
remedies) and **T13** (`propose`); **T15** (the app) followed, below.
Acceptance: on example 25's first draft `remedies` offers the log 2.1 fix
first (`fillet-earlier@220`, verified), and `propose` drafts every 2.5D
example of the corpus within 1 % volume, as exported and turned by
(17°, 31°, 9°) (benchmarks, phase 3b). Deviations from §3.9 and §3.12:
- T14: verification is by evaluation only (the file must evaluate, or
  with several independent errors have fewer); the optional "compare not
  worse with a `reference`" is not done. `fillet-earlier` moves the
  statement before the latest boolean or cut of its body
  (`subtract`/`cut`/`join`/`intersect`/`hole`/`pocket`, at most 3 tried,
  latest first) where the file then evaluates, with the value bindings it
  uses (transitively); it does not check that the boolean "touches its
  edges". It is not flagged as changing geometry (the cut now cuts the
  rounds). `fillet-smaller` bisects over the 0.1 mm steps (assuming
  smaller works when larger does), so it is the largest step under that
  assumption. Rule name `evaluation`, kinds `chamfer-*` for chamfers;
  budget 40 evaluations, through a memo kernel.
- T13: the draft is built from slabs, not from one prism: the solid is
  cut at the planes across the chosen axis, each slab's section becomes a
  verified sketch and an extrude (neighbours with the same section
  merged), and the axis is the frame axis whose slabs best reproduce the
  volume. A B-spline run in a section is drafted as a straight line and a
  slab that still doesn't fit takes its leaner neighbour's section (both
  `# TODO`). Each solid gets its own frame (`--frame auto` per solid),
  squared exactly on its near-axis faces before sectioning, because the
  rounded frame tilts turned cylinders into B-spline sections.
- T13: holes across the axis are tool bodies (`cylinder … axis:` and
  `subtract`), not `hole`; partial bores, chamfers across the axis,
  countersinks and drill points stay `# TODO`. Fillet families are drafted
  only where the reference writer names their edges on the draft without
  a pick; on the light mount none is (the edges lie between slab
  extrudes), so its R 2 / R 1 rounds are TODOs.
- T13: params only for round values (0.05 mm steps, from 1 mm) that recur
  in two places (a sketch counts once); role names `width` (the extrude,
  when it is the only one), `hole_d`, `fillet_r`.
- T13: the comparison goes to stderr (`--json`: `makeshift.propose/1`,
  with the text and the comparison per body).

**Phase 3 complete (2026-10-31, branch `re-app`).** **T15** (the app) is
done: `reference_view` (`app/src-tauri/src/reference_view.rs`) and the
reference layer in the frontend, on `makeshift_eval::reverse`, which the
CLI's `compare --heatmap` and `render --png --ghost --heatmap` now share
(their output unchanged). Deviations from §3.13:
- Only a body's **first** `reference` statement is drawn (as `render
  --png`); `scale` and `mirror` after it are not followed, and a note
  says so. Only STEP references are drawn (a `.shift` reference is the
  CLI's).
- The heatmap is the final body's mesh (refined to edges under 1/150 of
  its diagonal, at most 400 000 triangles), each vertex coloured by its
  signed distance to the placed reference's mesh, as `compare
  --heatmap`; not T4's exact two-way deviation. The worst regions are
  listed in the Reference panel, not the Fix panel, with "show" but no
  verified rewrite next to them.
- Inspect shows the face's kind, radius, angles, axis or normal and
  plane offset in the document's frame, and copies a literal; no decoded
  value or derived expression.
- **Untested in a real window**: the Rust side is unit-tested (payload
  layout, a shared Rust/TS byte fixture, an end-to-end view of a box's
  own STEP export carried by a `move`), the frontend's pure modules are
  tested, and the frontend type-checks; the ghost, heatmap, section
  clipping and Alt-inspect have not been seen in the app (no window on
  the build machine). The first manual run should check: the ghost's
  placement against the body, colours and legend, the clipping plane on
  both, Alt-hover rows, and that a render after a cancelled one still
  shows the ghost.

**Phase 4 status: complete, acceptance not met (2026-10-31, branch
`re-phase4`).** Done: **T17** (`intents --reference`, detectors in
`makeshift_eval::cleanup`, verification in the CLI), **T18** (`flex`) and
the agent guide (`.claude/skills/reverse-engineering/SKILL.md`). The D4
measurement is in §8.1. Acceptance: on the 2.5D set of the phase 3b
benchmark, unturned, `propose` then `intents --reference --apply all`
recovers **22 of 47 params by value (47 %)**, against a target of 80 %;
the drafts alone recover 21 %. Only 25 of the 47 values occur as a
literal anywhere in the drafts: the rest are sums and clearances, extents
across slabs, and features `propose` does not draft (benchmarks, phase 4).
Reaching the target is a `propose` question (more features recognised),
listed under phase 5 below. Deviations from §3.14:
- Two detectors beyond the table: `feature-size` (a round value used once
  as a feature's size, e.g. `extrude by:`, `cylinder d:`, a radius as a
  diameter `d1 / 2`, becomes a param) and `rect` / `circle` (a closed run
  of lines and arcs that is an axis-aligned, possibly rounded rectangle,
  or arcs of one circle; `propose` writes them as lines and arcs, so their
  sizes never appear as literals).
- `repeated-literal` counts places, not statements: a sketch is one place
  (as `propose`'s params), a body statement another; an unround
  coordinate repeated across slab sketches is not offered (it repeats
  because the profile does), and `measured` takes only sizes. A value
  that is already a param's is `derived` (`= the param`).
- `derived` writes expressions (half, twice, sum, difference of params)
  only for sizes and plane offsets, never for coordinates; a literal equal
  to a param is replaced anywhere.
- `round-within-tol` rounds to 0.05 mm (0.5° for angles) and rewrites
  every occurrence of the value at once (outlines stay closed); a value
  that does not verify is left (the `measured` alternative is in the same
  group). There is no separate "marked" state.
- Verification: a body already over its `tol:` gets only exact rewrites
  (its max deviation would not see a change elsewhere); a body without a
  `reference` statement likewise. "Exact" is ADR 0003's (same meshes).
- `symmetric` handles one construct: a body whose leading extrudes are, in
  pairs, mirror images about their common base plane (or symmetric about
  it), rewritten as the first of each pair and `mirror plane:`. Mirrored
  sketch entities, mirrored bodies and other statements are not detected
  (no existing construct states them as cleanly). On the bracket draft it
  is found but not offered (the body is over its `tol:`).
- `--apply all` (not in §3.14) applies the best verified candidate, looks
  again and repeats (at most 60 rounds, failed candidates skipped);
  `--json` gives `makeshift.intents-reference/1` with a `not_offered` list
  saying why each other candidate failed.
- `flex`: a run breaks when the file no longer evaluates or an exported
  body changes its **solid count** or validity against the unchanged file
  (not "one solid": the name tag's letters are 9 by design); a value
  outside a limit the evaluator checks is `out-of-range`, not a break.
  Corpus: 114 params, 227 runs, 5 breaks in 5 examples (benchmarks).

**Phase 5 (follow-up, not started).** T19 mesh references (STL, 3MF; §3.15),
T20 `serve` (§3.15), the iPad ghost (D6: after OCCT 8 on iOS). From phase
4: `propose` recognising more features (cylinders and their diameters, a
body's extent as one extrude with cuts, slots, patterns with pitch), which
is what the 80 % acceptance needs; the unturned benchmark only (a turned
reference gives unround positions that the cleanup rounds or marks
measured, not measured here).

---

## 8. Risks, open questions, decisions

### 8.1 Decisions for the user

Per CLAUDE.md, hard-to-reverse decisions get an ADR and some need the
user. All eight were decided on 2026-10-30, accepting every
recommendation; see the outcomes below.

| # | Decision | Options | Recommendation | ADR |
|---|---|---|---|---|
| **D1** | How a reference is declared | A. CLI flags only; B. sidecar file; C. a `reference` statement in the body (no geometric effect) | **C**, after phase 1 has shipped A; A stays as overrides | 0008 (accepted) |
| **D2** | STEP reading behind the `Kernel` trait | read-only `read_step` + query methods in the trait (§3.2); or a separate OCCT-linking crate outside the trait | **in the trait**: the trait is the only door to OCCT (ADR 0001) | 0008 (accepted) |
| **D3** | May a reference ever be used as geometry (`subtract ref`, editing imported solids)? | no; later as a separate feature with its own ADR; yes now | **no** for this suite; a `.shift` must make its part without the STEP (§1.1, §1.7) | 0008 records "no" |
| **D4** | Unify coplanar faces after booleans by default (log item 10) | default for `join`/`subtract`/`intersect`; a `unify: true` label; leave as is (tools merge splits on their side) | **measure first**: run the corpus with unify-after-boolean, count references whose face sets change; decide on that data. Leave as is until then | its own ADR if changed |
| **D5** | Reference files in the repository | commit third-party STEPs (licence?); keep them out and use synthetic references from the corpus; a private fixtures location | **synthetic references in the repo** (our own exports, no licence question); third-party STEPs only with a licence that allows it | — |
| **D6** | Reverse engineering on iPad | wait for OCCT 8 on iOS; desktop writes a cached reference mesh for iPad | **wait**; also linking `TKDESTEP` on iOS touches the open OCCT LGPL / App Store question, which is the user's (CLAUDE.md) | — |
| **D7** | Local frames / `rotate … about:` (log 4.2) | none; `about:` label; a `frame` declaration | **none now**; revisit with §15.8 and more examples | — |
| **D8** | Stability of the JSON schemas for agents | versioned (`makeshift.compare/1`) and kept; unstable until 0.1.0 | **versioned from the start**, breaking changes bump the number | — |

**Outcomes (2026-10-30).** The user accepted every recommendation.

| # | Outcome |
|---|---|
| **D1** | C: a `reference` statement in the body, shipped after phase 1's CLI flags; the flags (A) stay as overrides. |
| **D2** | STEP reading in the `Kernel` trait. |
| **D3** | A reference never becomes geometry. |
| **D4** | Measure first: run the corpus with unify-after-boolean and report how many references have their face sets change. The default is not changed now; changing it is a later user decision on that data. Measured 2026-10-31, see below. |
| **D5** | Only synthetic reference files in the repo (corpus examples exported to STEP and transformed); no third-party STEPs. |
| **D6** | No iPad/iOS work now; wait for OCCT 8 on iOS. |
| **D7** | No local frames or `rotate … about:` now; revisit with spec §15.8. |
| **D8** | Versioned JSON schemas from the start (`makeshift.<tool>/1`); breaking changes bump the number. |

**D4 outcome (measured 2026-10-31).** With an experimental evaluator
switch (`Options::unify`, off by default, set by nothing but the
measurement test `crates/makeshift-eval/tests/d4_unify.rs`), the corpus was
evaluated with `Kernel::unify` after every `join`/`subtract`/`intersect`
and, separately, after every boolean any feature makes (benchmarks, "D4
measurement"). After the body booleans only (6 statements in the corpus):
1 of 34 bodies changes (1941 → 1940 faces), 2 of 179 references resolve to
a different face or edge set in the final shape and 1 of 290 reference
counts at use changes; no statement fails and volumes change by at most
0.004 mm³. After every boolean: 5 bodies change (27 faces fewer), 9 of 170
final references and 9 of 240 counts change, and one example (13, the
gridfinity baseplate) fails with an invalid extrude. The default is
unchanged; whether to change it is the user's decision.

### 8.2 Risks

| Risk | Mitigation |
|---|---|
| Feature recognition (T11) and `propose` (T13) grow without bound | restricted to prisms, revolves, holes, fillet families, mirrors; everything else is a TODO with data; judged on the synthetic benchmark |
| Deviation sampling is slow on big parts | capped samples, BVH, memo kernel; `--fast` (summary only); `serve` later |
| Agents over-trust `propose` and stop at a matching but unstructured model | `propose` output is labelled a draft; §1.1's three levels are printed by `compare` as a checklist (fidelity numbers, picks and unnameable subjects from `check`, `flex` result) |
| OCCT reader differences (units, sewing, assemblies with placements) | header and warnings printed; placements applied and reported (`placed: true`); assemblies with instances read as their solids, products named |
| Fillet blends differ between CAD systems even when the design is the same (log "Result": B-spline corners vs tori) | `except:` on the `reference`, coplanar/blend-aware face matching, deviation near fillets reported separately from the rest |
| The `reference` statement becomes a crutch that later wants geometry semantics | ADR 0008 states "never geometry" (D3); changing it needs a new ADR |
| Two frames in one file (reference rotate vs model) confuse authors | `align` writes the frame; `explain`/`inspect --frame ref` print it; the ghost shows it |

### 8.3 Open questions (not blocking phase 1)

- Should `compare` understand two references for two bodies that were
  one part (the mount was one solid split in two, log 1.1.1): compare
  the union of `clamp` and `cap` (closed by `gap`) with the union of the
  reference's solids? Probably a `--union` flag, later.
- Should `check --references` run by default when the file is present?
  It reads a file and costs time; proposed: only with the flag, and in
  the corpus test.
- Tolerance defaults: 0.05 mm for `tol:` (an FDM printer's ±0.1 mm halved)
  vs 0.01 mm (CAD export noise was 0.003 mm). Proposed 0.05 mm.
- Naming `inspect` vs `info`, `compare` vs `diff`: chosen for clarity to
  agents; `diff` suggests text.
