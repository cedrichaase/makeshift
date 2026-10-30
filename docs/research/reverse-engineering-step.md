# Re-modelling a STEP file as `.shift`: process, friction, tooling wishes

Status: research note, 2026-10-30. Written after `examples/25_rear_light_clamp.shift`
(a two-part snap-fit bike-light mount rebuilt from two STEP bodies). The
first agent on the job was cut off by an API error after writing the draft;
a second agent finished it. Section 1 is therefore partly *inferred* from
the committed draft and the probe scripts, not from a transcript.

The goal of this note is to find what makeshift is missing for the job
"here is a STEP file, give me a parametric `.shift` that matches it".

## Result in one table

Print poses; "original" is the STEP rotated into the same pose and measured
with OCCT (`tools/step-probe`, `bbox`).

| | clamp (Part1) | cap (Part2) |
|---|---|---|
| volume mm3, original / `.shift` | 11028.3 / 11030.3 (+0.02 %) | 4207.9 / 4208.0 (+0.003 %) |
| area mm2 | 4329.1 / 4333.2 (+0.1 %) | 2540.9 / 2541.0 |
| size mm | 32.130 x 22.006 x 29.911 / 32.128 x 22.000 x 29.906 | 29.277 x 22.006 x 20.753 / 29.274 x 22.000 x 20.750 |
| faces | 83 / 79 | 46 / 48 |
| solids, valid | 1, yes | 1, yes |

Face counts differ because the original splits some faces (fillets end in
four small B-spline patches per rounded corner, 8 on Part1, 4 on Part2) and
the model merges or doesn't. The 22.006 vs 22.000 width is the original's
0.003 mm per side of tolerance noise (a 22 mm envelope).

## 1. The process

### 1.1 What was measured (and with what)

1. **Header and structure.** `head` of the STEP: authoring system, units
   (mm), number of `MANIFOLD_SOLID_BREP`s, whether there are placement
   transforms. Finding: one part, two bodies (a multi-body split), no
   transforms, so the "assembly" file and the two part files share
   coordinates.
2. **Whole-body numbers** (`faces`): bbox, volume, area, solid/face/edge
   counts, validity, centre of mass, per solid. These become the acceptance
   numbers.
3. **Face dump** (`faces`, `raw_*.txt`): every face with type, area,
   plane normal and offset, cylinder radius/axis/location, a
   CONVEX/CONCAVE flag, sweep angle, bbox. This is the main source of
   truth: 34 planes + 37 cylinders + 4 tori + 8 B-splines on Part1.
4. **Find the natural frame.** In world coordinates nothing is aligned.
   Cylinder axes cluster: the 13.5 mm bore's axis was (0.5, 0, 0.866), i.e.
   30 deg off world Z. Rotating by -30 deg about Y (`faces_rot30`,
   `local_*.txt`) makes the bore run along z and most planes axis-aligned.
   Everything after is in this "tube frame".
5. **Shared planes.** Both bodies were cut from one 22 mm envelope: the top
   plane (n = (0.143, 0, 0.990), d = 0) and the bottom plane appear on both.
   That gave the cap's and clamp's side profiles their common lines.
6. **Gap and clearances** (`gap`): the bodies are 1 mm apart (unclamped), the
   hook-to-slot clearance is 0.039 mm, and nudging along x/z tells which way
   overlap grows. This became `gap`, `snap_fit`, `snap_play`.
7. **Sections** (`section`): planar cuts at chosen offsets, printed as 2D
   lines and arcs with endpoints, centres and radii. The side profile
   (`clamp_side`, `cap_side`), the T-slot's cross-section and the entry
   window's outline (two tangent S arcs per corner) were read this way.
8. **Exact extents in the target pose** (`bbox`): rotate by a trial angle,
   tight bbox by fine mesh. Used at the end, to compare with
   `makeshift measure`, and to choose the print poses (rotating by 90 deg
   gave 32.130 x 29.911, matching the clamp lying on its rear face).

### 1.2 From numbers to the model (inferred from the draft)

- The *side profile* is the dominant shape; 2.5D parts are `sketch` +
  `extrude symmetric`. The draft computes corners from a few independent
  numbers (`rail_x`, `rail_z`, `cap_len`, `tube_angle`, two small tilts
  `cap_tilt = 1.274deg`, `foot_tilt = 6.883deg`) instead of pasting twelve
  coordinates. The odd tilts are what the face dump's normals decoded into
  (n = (-0.481, 0, -0.877) etc.): design intent was lost in the export, so
  the angles had to be reconstructed.
- *Real design values* were recognised among the noise: 13.5 (tube), 22
  (width), 4 (wall), 1 (gap), 1.5 (flange), R2 / R1 / R0.5 fillets, 20 and
  30 deg hook ramps. Values like 5.325, 2.23, 22.892 stayed as literals with
  a doc comment, because they trace to no intent.
- The *clip slot* (undercut T-channel plus entry window) is built in its own
  frame on a `yz` plane and `rotate`d/`move`d into the tube frame, because
  it is square to the light's rear face, not to the tube. Its dimensions
  are `clip_*` params since the light's dimensions are unpublished.
- The *snap joint* (flanges, hooks, pockets, slots) is built as helper
  bodies for one side and `mirror`ed across `xz`; the helpers are
  subtracted from or joined into the real bodies.
- *Fillets* were added last, one family at a time, from the R = 0.5/1/2
  cylinders and the CONVEX/CONCAVE flags in the dump.
- *Print poses* were added at the very end (`rotate`, `move`), after the
  geometry matched in the tube frame, so the acceptance numbers could be
  checked in a frame where they were easy to read.

## 2. Where the time went

Roughly, in decreasing order. Numbers are the shape of the effort, not
timings.

1. **Fillets that produce invalid solids.** The draft ended here:

   ```
   error: fillet r: 1mm failed: the result is not a valid solid (BRepCheck failed)
       --> examples/25_rear_light_clamp.shift:220:3
   220 | /   fillet edge(c.side(top), sides) + edge(c.side(foot) + c.side(base) + bend.faces, c.start + c.end)
   221 | |       r: 1mm
   ```

   One statement combined two edge families. Splitting it showed that the
   `foot/base/bend` family is fine (`d`: valid, 11036.9 mm3) and the
   `top` + side family fails *however it is split or ordered* once the
   0.5 mm fillet along the slot floor exists on the same top edge. The fix
   was to round the top edges with the 1 mm fillet **before** `subtract
   channel`, when the top edge is still one straight line. The message says
   the *result* is invalid but not which faces are sick; there is no way to
   ask "what failed to blend" and it took four trial files (a-d) plus two
   (e-f) to find the combination. Order of fillets is the part of CAD that
   a text format cannot hide: a hand-drawn model has the same problem.
2. **Frame and rotation confusion.** Four frames are in play: STEP world,
   tube frame (world rotated -30 about Y), the slot's own frame (square to
   the light's rear face), and the print pose. Questions that cost
   iterations: is `rotate by: (0, -tube_angle, 0)` the same sign as OCCT's
   `gp_Ax1` rotation used in `bbox`? (yes: tube frame = -30, clamp print
   pose = +120 in `.shift`, net +90 in OCCT, and `bbox` at 90 reproduces
   the measured 32.130 x 29.911.) Which of `rotate`'s origin, `move`'s
   order and `xy.offset(...)` signs applies? `yz.offset(-clip_lip_t)` and
   `xy.offset(-rail_h - 3mm)` are signed distances along a plane normal
   that you have to work out by trial.
3. **Reading the face dump by eye.** 83 + 46 faces, each a line with
   numbers in a frame that must be rotated mentally. Many faces are
   mirrors (y and -y) or repeat (4 hook-slot fillets), which is not
   visible in the dump. The first step "which numbers are intent" is
   manual.
4. **Disjoint helper bodies.** `makeshift measure`/`check` warns:

   ```
   warning: body `sockets` consists of 2 disjoint solids
   warning: body `latch` consists of 2 disjoint solids
   ```

   Here it is intended (`mirror` of a pocket/hook to both sides), but the
   warning cannot be told from a bug. It comes up on every mirrored helper.
   The draft kept them; they are subtracted/joined into one body each and
   the result has 1 solid.
5. **Verifying position of tiny features.** The hooks' 0.04 mm play, the
   0.75 mm lead-in and the 2.23 mm latch offset are checked against the
   original only by numbers: volume and area change by fractions of a mm3.
   A wrong pocket 0.1 mm off moves the volume by about 0.5 mm3 of 11000,
   below the 2 % tolerance, so `measure` alone cannot catch it. The face
   dump was compared by hand.
6. **Reference picks.** `edge(c.side(top), sides)`, `slot_floor.except(
   c.side(rear))`, `bend.faces`, `ends.edges.except(edge(ends,
   k.side(cap_split)))`: selecting the right faces for 7 fillet families
   took trial and error because there is no way to print "these are the
   edges this expression selected" (picture or list), apart from the
   `fillet@220.faces` labels in later warnings.
7. **`push` to merge coplanar faces.** The entry window cut left coplanar
   fragments on the channel walls, doubling the face count and making later
   picks ambiguous. The draft uses `push t.start by: 1mm` as a trick to
   merge them. This is a workaround for the absence of an "unify same
   domain" operation.
8. **Slow turn-around.** Each `makeshift measure` or `cargo run` incurs an
   OCCT evaluation of the whole file (both bodies, all helpers); the
   `corpus` test took more than two minutes to compile and run on top of
   other builds. For fillet-order experiments a body-level `--only clamp`
   or caching would help.
9. **Tool confusion in the probes themselves.** `an.cpp` printed "whole" and
   "solid1" so counts were doubled (noted in `stp_analysis.md`: "real counts
   = half"); bboxes from `BRepBndLib::Add` are fat while `AddOptimal` on a
   triangulation is tight (`an` vs `bb`: 35.134 vs 35.131); the rotation
   was hard-coded in `an.cpp` and passed as an argument in `bb.cpp` and
   `sec.cpp`.

## 3. Tooling wishes

Priority: P1 = would have saved the most, do first; effort S/M/L is a rough
estimate in agent-days of work (S < 1, M 1-3, L > 3).

### In makeshift

| # | Wish | Saves | Prio | Effort |
|---|---|---|---|---|
| 1 | **`makeshift compare REF.step FILE.shift [--body NAME] [--pose rotate=...]`**: load a STEP via OCCT, optionally align it (same `rotate`/`move` as the body, or a best-fit by principal axes), and print volume, area, bbox, face-count deltas, plus the *common* and *symmetric-difference volumes* (`BRepAlgoAPI_Common/Cut`) and a Hausdorff-style max deviation. One command replaces `bb`, hand-computed rotations, and the table above. | the acceptance check; catches a misplaced pocket that volume alone can't (0.5 mm3 of 11000) | P1 | M |
| 2 | **Deviation report**: sample points on the model's surface, measure distance to the reference, print a histogram and the worst 10 points as coordinates (and emit a labelled list of "faces of the model more than 0.1 mm away", by reference to `edge`/`face` ids). Drives where to look next. | most of the "where is it wrong?" time | P1 | M |
| 3 | **`makeshift step-info FILE.stp`** (the `faces` probe, with symmetry): header, bodies, per-face table (type, area, normal+offset, radius, axis, concave/convex), grouped: faces with the same normal/offset or radius/axis are one row with a count; mirror pairs marked; suggested frame (dominant cylinder axis, `--frame auto`). | step 3-4 of the process, by hand today; the frame guess alone saved the first big iteration | P1 | M |
| 4 | **`makeshift section FILE (--step\|--shift) --plane xz --at 3mm [--svg\|--json\|--shift]`**: planar section of either side as SVG (overlay of both in two colours when given both) or as a ready-to-paste `sketch` of `line`/`arc` entities with computed points. Section-to-sketch is exactly what the `section` probe does by hand, minus the transcription. | sketches transcribed from 5-decimal numbers; overlay shows deviations at a glance | P1 | M |
| 5 | **Fillet diagnostics**: when BRepCheck fails after a fillet, say which input edges are involved and offer a retry list: "same fillet with r 0.9mm is valid", "fillet before line 213 is valid", "edges X and Y fillet separately". The existing `makeshift remedies` ("verified rewrites") is the right shape: a `remedies` entry for a failed feature. | the biggest iteration loop (§2.1) | P1 | M-L |
| 6 | **STEP as a reference overlay**: a `reference "x.step" at: ... rotate: ...` statement (or `--reference` flag on `render`/the app) that shows the STEP as a ghost in the viewport and exports a combined 3MF with the reference as a second, non-printed object. Needs: not part of the geometry, not exported by default, aligned with the same transform as the body. | all frame confusion; makes "compare" visual in the app | P2 | L |
| 7 | **`measure --against REF.step`** : the cheap half of #1 inside the existing `measure`: add reference columns and deltas. | table by hand | P1 | S |
| 8 | **`measure --json` with per-face breakdown / `--faces`**: type, area, normal, radius of each face (same schema as #3's), so a model and a reference can be diffed face-by-face (match by normal+offset+type) and report "ref has 4 faces of R1 axis ±y here; model has 2". | face-count differences are only "explained" by reading both dumps | P2 | M |
| 9 | **Explain a selection**: `makeshift select FILE.shift 'c.side(top)'` or `--explain-line N` prints the faces/edges an expression picks, with ids, type, centre; and `--svg` highlights them. Same machinery as `fmt --suggest-refs`. | reference-pick iterations (§2.6) | P2 | M |
| 10 | **Silence a deliberate disjoint warning**: `body sockets` with a marker (`disjoint: true` label or the `helper` convention) or only warn for bodies that are exported/`make`d. Today helper bodies that are subtracted away still warn. | noise in every check run | P2 | S |
| 11 | **Unify coplanar faces** as an explicit operation (`merge faces` / `clean`) rather than the `push by 1mm` trick; or `Kernel` runs `ShapeUpgrade_UnifySameDomain` after booleans by default, behind a flag. | surprise doubled face counts | P2 | S-M |
| 12 | **Frame helpers**: `frame f = rotate (0,-30deg,0)` / `in f: ...` so one tilted frame is declared once and used for sketches and helper bodies, instead of repeating `rotate`+`move` on a helper and doing the inverse in the pose. Also `rotate ... about: point`. (Language, so needs the spec; listed as a gap, not done.) | frame confusion | P3 | L |
| 13 | **`makeshift render --only BODY`** / evaluation of one body; plus a persistent server mode (`makeshift watch`) that keeps the `MemoKernel` between runs. | turn-around on fillet-order experiments | P2 | M |
| 14 | **Print-pose helper**: `pose lay_flat face: c.side(rear)` which computes the rotate/move from a face, rather than `rotate by: (0, 90deg + tube_angle, 0)` plus a hand-derived `move by`. Probably the same as the existing `make … rotate:`. | pose arithmetic | P3 | M |
| 15 | **STEP import** as a body (`import "x.step"`) for use as a cutting tool or as a reference to measure against, with the same alignment parameters. ADR needed (it brings in unnamed geometry: references into it, §8, can't be stable). | the fallback when a model just can't be re-parametrised | P3 | L |
| 16 | **Suggest parameters from a STEP**: after #3, propose a skeleton `.shift` with params for repeated values (radii, widths, offsets) and sketch outlines for the largest planar face group. Even a template of "extrude this section" gets 70 % of 2.5D parts. | the first hour | P3 | L |

### In the ad-hoc scripts

- One binary with sub-commands and a common `--rot-y`/`--frame`
  argument; a hard-coded rotation (`an.cpp`) is the single worst
  wart. All outputs also as `--json`.
- Always print the tight bbox (triangulate, `AddOptimal`) *and* label which
  is which.
- Print counts once (the `whole` and `solid1` double listing).
- `faces`: group identical faces (same type, radius, axis) and flag mirrors;
  print normals in the chosen frame and as angles from the frame's axes
  (the `cap_tilt` of 1.274 deg was decoded by hand from `n = (0.022 0 -1)`).
- `section`: emit chained loops (ordered edges with continuity) instead of an
  unordered edge soup, and optional `.shift` sketch output; take the plane
  in the chosen frame, not only world axes.
- `gap`: has `+-` nudge tables for x and z only; make it any direction.

## 4. What was kept

`tools/step-probe/` has the five probes (`faces`, `faces_rot30`, `bbox`,
`gap`, `section`), `build.sh` and a README. They are throwaway-quality but
sufficient to redo this job on another model. The right next step is to
move their logic behind `makeshift step-info` / `compare` / `section`
(#1, #3, #4 above), where `makeshift-kernel` already has OCCT.

## 5. Language and evaluator gaps hit (not changed)

- No operation to select/explain what an expression picked (§3 #9).
- No unify-same-domain; `push` as a workaround (§3 #11).
- No frames/local coordinate systems, only `rotate`+`move` on bodies and
  offset planes (§3 #12).
- Fillet failures give no hint about cause or alternatives (§3 #5).
- Helper bodies (never exported) that are deliberately disjoint warn (§3 #10).
- The slot's T-section is an *undercut* with entry window, and every
  dimension comes from the reference model (`clip_*`) rather than from the
  light's datasheet: nothing in the language marks a parameter as
  "measured from reference, verify" other than a doc comment.
