# Re-modelling a STEP file as `.shift`: work log and tooling gaps

Status: research note, 2026-10-30. A log of how
`examples/25_rear_light_clamp.shift` was rebuilt from a two-body STEP
reference, what went wrong on the way, and what makeshift lacks for the job
"here is a STEP file, give me a parametric `.shift` that matches it". The
STEP files are not in the repository. The work ran over three agent
sessions; sections 1 and 2 are put together from their reports, the two
WIP commits (`1aa9fa9`, `8d1c5db`) and the probe sources, and re-run where
a number is quoted.

## Result

Both sides in the same print poses. "Reference" is the STEP rotated into
the pose and measured with `tools/step-probe/bin/bbox` (the clamp at
+90°, the cap at −120° about Y); "model" is `makeshift measure`.
(2026-10-30: `makeshift inspect --frame 0,90,0` / `0,-120,0` and
`compare --summary` reproduce the volumes, areas and face counts; the
reference sizes come out 32.128 × 22.000 × 29.906 and 29.274 × 22.000 ×
20.750, equal to the model's: the probe's box had a triangulation margin.
See `reverse-engineering-benchmarks.md`.)

| | clamp, reference / model | cap, reference / model |
|---|---|---|
| volume mm³ | 11028.27 / 11030.94 (+0.024 %) | 4207.92 / 4208.04 (+0.003 %) |
| area mm² | 4329.13 / 4335.60 (+0.15 %) | 2540.94 / 2540.98 |
| size mm | 32.130 × 22.006 × 29.911 / 32.128 × 22.000 × 29.906 | 29.277 × 22.006 × 20.753 / 29.274 × 22.000 × 20.750 |
| faces | 83 / 78 | 46 / 50 |
| solids, valid | 1, yes / 1, yes | 1, yes / 1, yes |

What the differences are (from `faces` run on both the reference and the
model exported with `render -o model.step`):

- **Width 22.006 vs 22.000:** the reference's side faces sit 0.003 mm
  outside 22 mm on each side. Treated as export noise; the model uses 22.
- **Clamp, 5 faces fewer, +6.5 mm² area:** the reference has 34 planes,
  37 cylinders, 4 tori and 8 B-spline patches; the model 34, 34, 6 and 4.
  The planes and the large cylinders match face for face (same areas to
  0.01 mm²). The difference is where the 0.5 mm round along the rear face
  meets the 1 mm rounds of the top and the foot: the reference's rounds
  there are split into more pieces (R0.5 patches of 0.71, 1.87, 1.88 and
  12.20 mm², R1 patches of 6.89 mm²) with B-spline corner blends, where
  OCCT makes fewer cylinders and two tori. The model also rounds the top
  edges before the slot is cut (see 2.1), which the reference may not
  have done. The extra area is in those blends; it was not traced further.
- **Cap, 4 faces more:** each side face of the cap (y = ±11) is one face of
  209.54 mm² in the reference and three coplanar faces (28.28 + 82.97 +
  98.28 mm²) in the model. The flanges' outer faces are coplanar with the
  cap's sides, and the union leaves them unmerged (no unify-same-domain,
  gap 4.4). Every other cap face matches by area.
- **Approximated, not measured:** the side profile's two small tilts
  (`cap_tilt = 1.274deg`, `foot_tilt = 6.883deg`) and `rail_z = 22.892mm`,
  `latch_z = 2.23mm`, `clip_window = 5.325mm` were decoded from face
  normals and offsets and kept as literals: no rounder value reproduced
  the reference. The fillet radii (0.5, 1, 2, 6.5 mm), the 20° lead-in and
  30° hook ramp are read from the dump and are exact.

## 1. Work log

### 1.1 Reading the reference

1. **Header.** The STEP header gives the authoring system, AP214, mm, and
   two `MANIFOLD_SOLID_BREP`s with no placement transforms. The
   "assembly" file and the two part files share coordinates (identical
   volumes and bboxes): one part split into two bodies, not an assembly.
2. **Whole-body numbers** (`faces`): per solid, bbox, volume, area,
   solid/face/edge counts, validity. Part 1 (the clamp): 11028 mm³,
   4329 mm², 83 faces, 215 edges. Part 2 (the cap): 4208 mm³, 2541 mm²,
   46 faces, 118 edges. Both valid. These became the acceptance numbers.
3. **Face dump** (`faces`, saved as text): one line per face with type,
   area, plane normal and offset, cylinder radius, axis and location,
   convex/concave, sweep, bbox. Part 1: 34 planes, 37 cylinders, 4 tori,
   8 B-splines; part 2: 27 planes, 15 cylinders, 4 B-splines. The first
   script printed the whole shape and then each solid, so every count
   came out doubled until that was noticed.
4. **Finding the frame.** Nothing in world coordinates was axis-aligned.
   The 13.5 mm bore (R 6.750, concave, 163° sweep on part 1, 180° on part
   2) had axis (0.5, 0, 0.866): 30° off world Z in the XZ plane. Rotating
   by −30° about Y made the bore run along z and most planes square to
   the axes. Everything after was done in this "tube frame". The rotation
   was hard-coded into a copy of the face-dump probe (`faces_rot30`,
   since merged back into `faces` as an argument).
5. **Shared planes.** The top plane (n = (0.143, 0, 0.990), d = 0) and the
   bottom plane appear on both bodies: they were cut from one 22 mm wide
   envelope. That gave the two side profiles their common lines.
6. **Gap and clearances** (`gap` on the two-body file): the bodies don't
   intersect; their closest points are 0.0394 mm apart, between the
   hooks' catch and the slots' walls. The split faces are 1 mm apart
   (x = −15.25 and −14.25 in the tube frame), so the reference is drawn
   open, not clamped. Nudging the cap by ±0.04…1 mm along x and z showed
   which way the overlap grows. These became `gap`, `snap_fit` and
   `snap_play`.
7. **Sections** (`section`): planar cuts at chosen offsets in the tube
   frame, printed as lines and arcs with end points, centres and radii.
   The clamp's and cap's side profiles, the T-channel's cross-section and
   the entry window's outline (two tangent arcs at each corner) were read
   from these.
8. **Print poses** (`bbox` at trial angles): +90° gave the clamp 32.130 ×
   29.911, lying on its rear face; −120° gave the cap 29.277 × 20.753,
   lying on its flat outer face.

### 1.2 From numbers to the model

- **Side profiles.** Both parts are 2.5D: a profile in the tube frame's xz
  plane, extruded symmetrically by the 22 mm width. The corners are
  computed from a few values (`rail_x`, `rail_z`, `cap_len`,
  `tube_angle`, `cap_tilt`, `foot_tilt`) rather than pasted as twelve
  coordinates. The tilts came from face normals: n = (0.022, 0, −1.000)
  is atan(0.022) = 1.27° from square.
- **Design values vs noise.** Values recognised as intent became params:
  13.5 (tube), 22 (width), 4 (wall), 1 (gap), 1.5 (flange), 10 × 10
  (flange), 2 × 4 × 1 (hook), the fillet radii, 20° and 30° ramps. The
  rest stayed literals with a comment.
- **The clip slot.** It is square to the light's rear face, which is 30°
  off the tube, so it is a helper body (`channel`) built in its own frame
  (x out of the rear face, z up it) and turned into place with `rotate`
  and `move`. The T-channel is an `extrude` of two rects; the entry window
  is a sketch of lines and four `arc`s chained end to end. Its dimensions
  are `clip_*` params, because the light's maker publishes none.
- **The snap joint.** First built as two helper bodies, `sockets` and
  `latch`, each with `mirror plane: xz`. Now: a macro `socket s:` called
  once per side in its own helper body, subtracted from the clamp; the
  flanges as two named extrudes in the cap, with a macro `flange_tip s:`
  for each lead-in and hook (see 2.2 and 2.5 for why).
- **Fillets** were added one family at a time, from the R 0.5 / 1 / 2 /
  6.5 cylinders and their convex/concave flags in the dump.
- **Print poses** last: `rotate by: (0, 90deg + tube_angle, 0)` plus a
  `move` computed from the rear face's position for the clamp,
  `rotate by: (0, -90deg, 0)` for the cap. Adding the tube frame's −30°,
  these are the +90° and −120° that `bbox` measured the reference at.
- **Checking:** `makeshift measure` (added for this job) against the
  numbers from step 2 after each change, and `faces` on the model's STEP
  export (`render -o`) to compare face by face.

## 2. What failed and how it was resolved

### 2.1 A fillet that left an invalid solid

The first draft (`1aa9fa9`) stopped at:

```
error: fillet r: 1mm failed: the result is not a valid solid (BRepCheck failed)
    --> examples/25_rear_light_clamp.shift:220:3
220 | /   fillet edge(c.side(top), sides) + edge(c.side(foot) + c.side(base) + bend.faces, c.start + c.end)
221 | |       r: 1mm
```

The statement rounded two edge families at once, after a 0.5 mm fillet
along the slot floor (`fillet edge(c.side(top), slot_floor.except(
c.side(rear))) r: 0.5mm`). Split into two statements, the foot/base/bend
family was valid (11036.9 mm³ at that point) and the top/sides family
failed in every split and order tried, as long as the 0.5 mm slot-floor
fillet existed on the same top edge. Six trial files were evaluated to
get there. Resolution: round the top's side edges first, right after the
extrude and before `subtract channel`, while the top edge is still one
straight line, and drop the separate 0.5 mm fillet along the slot floor
(the 0.5 mm round on the rear face's edges stays). The message names the
statement but not the edges or faces that failed to blend.

### 2.2 Disjoint helper bodies

With `mirror plane: xz`, both helper bodies warned:

```
warning: body `sockets` consists of 2 disjoint solids
warning: body `latch` consists of 2 disjoint solids
```

The two halves are meant to be apart: they are subtracted from or joined
to a body that connects them. The warning can't tell this from a bug,
and it appeared in every `check`. Resolution: the per-side geometry moved
into macros taking `s` (+1 or −1) and each side became a body of its own
(`sockets_pos`, `sockets_neg`).

### 2.3 Coplanar fragments from the entry window

Cutting the entry window into the T-channel left the channel's side walls
split into coplanar pieces, which doubled their face count and made later
edge picks ambiguous. Resolution: `push t.start by: 1mm` on the channel's
lower end, outside the clamp, which changes no geometry but rebuilds the
walls as single faces. It is a workaround for a missing merge operation.

### 2.4 Design-rule findings with `make`

The draft ended with `make clamp with: printer` and `make cap with:
printer` (FDM, PETG). `check` then reports, among others:

```
warning: fdm/min_wall: the wall between `c.side(split)` (line 226) and `fillet@232.faces` (line 232) is 0.07mm thick; this printer needs 1.2mm (three 0.4mm perimeters)
warning: fdm/overhang: a face overhangs up to 90deg over 482mm² as printed; as a bridge it would span 16mm, more than 10mm
warning: fdm/min_wall: the wall between `k.side(cap_split)` (line 244) and `fillet@247.faces` (line 247) is 0.06mm thick; ...
```

These are true of the reference: its split faces run into the rounded top
at a knife edge, and the slot floor is a 16 mm bridge in the print pose.
Changing them would stop the model matching. Resolution: no `make`; the
`export` comment says to print with support under the slot floor.

### 2.5 A fillet subject the reference writer can't name

The cap's flange roots were first selected with
`cap.edges.parallel(z).near((0, width / 2 - flange_t, latch_z))`, because
the flanges came from joined helper bodies and `join` has no generated
references. The corpus test `refwriter::corpus_fillet_subjects_round_trip`,
which asks the reference writer for a stable reference to every fillet
subject in `examples/`, failed:

```
assertion `left != right` failed: …/examples/25_rear_light_clamp.shift: `root + cap.edges.parallel(z).near((0, flange_t - width / 2, latch_z))` → cap.edge_near((0, -9.5, 2.23)) + cap.edge_near((0, 9.5, 2.23))
```

Only picks could name those edges: faces made in another body, or inside
a macro, have no name in the cap. Resolution: the flange plates became two
named extrudes in the cap (`fp`, `fn`, from top-level sketches), the lead-in
and hook stayed in a macro, and the roots are
`fillet edge(k.side(cap_split), fp.end + fn.end) r: 1mm`. The geometry is
unchanged (same volume, area and face count).

### 2.6 The golden test

A first version of the corpus test asserted on the evaluated bodies, but
`Outcome::bodies` holds the helper bodies too (`tube`, `channel`, the
sockets), so the count and the volume check did not hold. It also carried
a stale clamp volume (11030.3 against 11030.94). The test now checks both
volumes against the reference and the model, both bboxes against the
reference's print-pose extents, that only `clamp` and `cap` are exported,
and that each is one solid.

### 2.7 Frames and signs

Four frames were in play: STEP world, the tube frame (world rotated −30°
about Y), the slot's own frame, and the print poses. Signs cost
iterations: whether `rotate by: (0, a, 0)` turns the same way as OCCT's
`gp_Ax1` about +Y (it does), and which way `xy.offset(d)` and
`yz.offset(d)` move a plane (along its normal; `yz.offset(-clip_lip_t)` (`clip_slot_d - clip_gap`)
and `xy.offset(-rail_h - 3mm)` were settled by evaluating and measuring).

### 2.8 Checking small features

The hooks' 0.04 mm play, the 0.75 mm lead-in and the 2.23 mm latch offset
change the volume by fractions of a mm³ of 11000. A pocket 0.1 mm off
moves it by about 0.5 mm³, which `measure` can't distinguish from the
fillet differences in section "Result". These were checked by comparing
face dumps of the model's STEP export and the reference line by line.

### 2.9 The probes themselves

- The face-dump probe listed the whole shape and then each solid, so
  counts were doubled (now: a flag skips the per-solid dump).
- `BRepBndLib::Add` gives a loose bbox (35.134 vs 35.131 mm on one axis);
  the tight one needs a fine mesh and `AddOptimal`. Now `bbox` and
  `faces` both use `AddOptimal`.
- The tube frame's −30° was hard-coded in `faces_rot30` and `gap` and an
  argument in `bbox` and `section`; `faces_rot30` was also misnamed (it
  was the unrotated one). Now every probe takes the angle as an argument.

## 3. What was kept

`tools/step-probe/` keeps four probes (`faces`, `bbox`, `section`, `gap`),
`build.sh` and a README. They are enough to repeat this job on another
model. They are a stopgap: their jobs belong in `makeshift` itself (4.1),
where `makeshift-kernel` already links OCCT.

(2026-10-30: retired. `makeshift inspect`, `section` and `compare` do
their jobs; `tools/step-probe/README.md` maps each probe to its command,
and `docs/research/reverse-engineering-benchmarks.md` shows the commands
reproducing the "Result" table.)

## 4. Tooling that would have helped

Effort is a rough estimate of agent-days (S < 1, M 1–3, L > 3). "Saves"
refers to the steps and problems above.

### 4.1 Prioritised

| # | Tool | Saves | Effort |
|---|---|---|---|
| 1 | **`makeshift compare REF.step FILE.shift [--body NAME] [--rotate …]`**: load the STEP through the kernel, put it in the body's frame, print volume, area, bbox and face-count deltas, and the common and symmetric-difference volumes. | The result table and every intermediate check (1.1 step 8, 1.2 "Checking"); it catches a misplaced pocket that volume alone can't (2.8). | M |
| 2 | **Deviation report** (part of `compare`): sample the model's surface, measure the distance to the reference, print a histogram, the worst points as coordinates and the model faces (by reference) more than a tolerance away. | Finding *where* the model is wrong (2.8, the face-count analysis in "Result"), which was done by diffing face dumps by hand. | M |
| 3 | **`makeshift step-info FILE.stp [--frame auto\|--rotate …] [--json]`**: header, bodies, per-face table as the `faces` probe prints it, but grouped (same type, radius, axis, normal and offset on one row with a count), mirror pairs marked, normals also as angles from the frame's axes, and a proposed frame from the dominant cylinder axis. | Steps 1.1.1–1.1.5: the frame was found by eye and the tilts decoded by hand. | M |
| 4 | **`makeshift section (FILE.shift\|REF.step) --plane xz --at 3mm [--svg\|--shift]`**: a planar section as SVG (both overlaid in two colours when given both), or as a `sketch` of chained `line`/`arc` entities ready to paste. | Step 1.1.7 and the transcription of five-decimal numbers into sketches; the overlay shows a wrong profile at a glance. | M |
| 5 | **Fillet failure diagnostics**: when BRepCheck fails after a fillet, name the edges and faces involved and try variants (each edge alone, a smaller radius, the fillet moved before the previous subtract), reporting which are valid, as `makeshift remedies` does for design rules. | 2.1: the largest loop of trial files. | M–L |
| 6 | **`measure --against REF.step [--rotate …]`**: the cheap first half of #1 inside the existing command: reference columns and deltas. | The result table by hand. | S |
| 7 | **Explain a selection**: `makeshift select FILE.shift --line N` (or an expression) lists the faces or edges a reference resolves to, with type, centre and the reference writer's stable name, optionally as an SVG/3MF highlight. | Fillet subjects (2.1, 2.5) were found by trial; the writer's verdict (2.5) only showed up in a test. | M |
| 8 | **STEP as a reference overlay** in the app and in `render`: a ghost of the reference in the viewport and a non-printing second object in the 3MF, aligned with the body's transform. | Frame and sign confusion (2.7); makes #1 visual. | L |
| 9 | **No disjoint warning for helper bodies** that are only subtracted or joined, never exported or made. | The `_pos` / `_neg` body split (2.2). | S |
| 10 | **Unify coplanar faces** after booleans (`ShapeUpgrade_UnifySameDomain`), on by default or as a feature. | The `push` trick (2.3), the cap's 4 extra faces ("Result"), ambiguous picks. | S–M |
| 11 | **Faster single-body turnaround**: `measure --body NAME` evaluating only what the body needs, or a watch mode keeping the `MemoKernel` between runs. | Fillet-order experiments (2.1) re-evaluated every helper each time. | M |
| 12 | **`faces` output for a makeshift body** (`measure --faces --json`), in the same schema as #3, so a model and a reference diff face by face (match by type, normal, offset, radius). | The face-count analysis in "Result" needed a STEP export and a probe. | S–M |

### 4.2 Language and evaluator gaps hit (not changed)

- `join` and `subtract` have no generated references, and features made
  inside a macro can't be named outside it, so edges at a joined body's
  faces can only be picked (2.5).
- No local frames: a tilted feature is a helper body plus `rotate` and
  `move`, and the print pose repeats the arithmetic (2.7). A `frame`
  declaration, or `rotate … about: point`, would remove most of it.
- No print-pose helper that lays a named face on the bed; the clamp's
  `move` is computed by hand.
- No operation to merge coplanar faces (2.3).
- Fillet failures name the statement but not the failing geometry (2.1).
- Deliberately disjoint helper bodies warn (2.2).
- Nothing marks a parameter as "taken from a reference, measure the real
  part" other than a comment (the `clip_*` params).

## 5. To check on the real light

The light's maker publishes no dimensions for its clip, so the slot is the
reference model's. Before printing, measure the clip and adjust:

| Param | Value | What it is |
|---|---|---|
| `clip_slot_w` | 16mm | width of the undercut channel behind the lips |
| `clip_slot_d` | 4.7mm | total depth of the channel, floor to rear face (the floor stays put, a deeper channel makes the lips thicker) |
| `clip_gap` | 3.5mm | height of the gap the clip's hook sits in, floor to the inside of the lips (the lips are `clip_slot_d - clip_gap` = 1.2mm) |
| `clip_opening` | 8.5mm | gap between the lips |
| `clip_window` | 5.325mm | length of the entry window at the top, where the lips stop (an unround value decoded from the reference) |
| `clip_r` | 2mm | radius of the window's corners |

`rail_h` (30mm, the height of the rear face) bounds how far the clip can
slide down; the channel runs its whole length with no end stop.
