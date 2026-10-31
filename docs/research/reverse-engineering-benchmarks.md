# Reverse-engineering suite: benchmarks

Status: research note, started 2026-10-30. Each phase of
`docs/design/reverse-engineering.md` (§7) is measured on a synthetic
benchmark (corpus examples exported to STEP by `render`, possibly turned)
and, locally, on the light mount's STEP that example 25 was re-modelled
from. That file is not in the repository (decision D5); only numbers from
it are quoted here, and they are the ones the work log
(`reverse-engineering-step.md`) already quotes.

Commands ran from the repository root with a debug build
(`target/debug/makeshift`); temporary files went to `/tmp/re1`.

## Phase 1 benchmark (2026-10-30)

### a) Synthetic: example 25, exported and turned

```sh
makeshift render examples/25_rear_light_clamp.shift -o /tmp/re1/25.step
# a temporary copy of the example with `rotate by: (10deg, -30deg, 20deg)`
# appended to the clamp and the cap
makeshift render /tmp/re1/25_rotated.shift -o /tmp/re1/25_rot.step
makeshift inspect /tmp/re1/25_rot.step --frame auto --group
```

`render -o` writes every exported body (here `clamp` and `cap`, the
`export [clamp, cap]` statement) into one STEP file, one product per body.
`inspect --frame auto` (1.1 s):

```
/tmp/re1/25_rot.step: STEP, schema AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }, units mm, 2 solids, no placements
  system "makeshift"  file name "makeshift"  date "1970-01-01T00:00:00"
  products: solid 1 "clamp", solid 2 "cap"
frame auto: rotate (30.642deg, -54.469deg, 43.948deg)  [concave cylinder R6.750, 180deg on solid 2 face 17; axis (0.814, 0.296, 0.500) -> z; 40 of 65 planes square after it; score 0.736]
  candidate: rotate (80.469deg, 24.734deg, 26.363deg)  [convex cylinder R2.000, 22deg on solid 1 face 16; …; score 0.736]
  …
solid 1 (product "clamp")    in frame (30.642deg, -54.469deg, 43.948deg)
  volume 11030.941 mm3  area 4335.596 mm2  valid
  bbox (-12.751, -39.835, -11.915) .. (9.249, -9.929, 20.213)  size 22.000 x 29.906 x 32.129
  solids 1  shells 1  faces 78 (plane 34, cylinder 34, torus 6, other 4)  edges 204
  planes (grouped)
    n (-1.000,  0.000,  0.000)  d  12.751  x1  524.640 mm2  faces 0  on -x
    n ( 0.000,  0.143,  0.990)  d  16.417  x1  166.621 mm2  faces 20  8.214deg from +z about x
    n ( 0.000, -0.120, -0.993)  d  13.083  x1  375.882 mm2  faces 15  6.883deg from -z about x
    …
solid 2 (product "cap")    …
  solids 1  shells 1  faces 50 (plane 31, cylinder 15, other 4), 46 with coplanar splits merged  edges 134
  mirror plane: n (1.000, 0.000, 0.000)  d 30.249
    n ( 0.000, -0.022,  1.000)  d  18.537  x1  110.030 mm2  faces 16  1.274deg from +z about x
```

The proposed frame squares both parts (the bores run along z, the side
faces are ±x) and the tilts the example states as `foot_tilt = 6.883deg`
and `cap_tilt = 1.274deg` show up as plane angles. The frame is not the
example's own: any of the 24 axis permutations squares it equally, and the
score picks by area first. Volumes and areas equal the `.shift` bodies'.

```sh
makeshift compare examples/25_rear_light_clamp.shift --body clamp --ref /tmp/re1/25.step --solid 1
```

```
clamp  vs  /tmp/re1/25.step solid 1
                             reference                     model              delta
  volume mm3                 11030.941                 11030.942   +0.002 (0.000 %)
  area mm2                    4335.596                  4335.596    0.000 (0.000 %)
  size mm     32.128 x 22.000 x 29.906  32.128 x 22.000 x 29.906  0.000 0.000 0.000
  faces         78 (34 P 34 C 6 T 4 O)    78 (34 P 34 C 6 T 4 O)                  0
  validity                       valid                     valid
  shells                             1                         1
  common 11030.942  model-ref 0.000  ref-model 0.000 mm3
```

The cap gives `+0.006` mm³, `common 4208.044  model-ref 0.000  ref-model
0.000`. The 0.002–0.006 mm³ are the STEP round trip (write and read).

Sections: `makeshift section /tmp/re1/25.step --solid 2 --plane yz --at 0`
cuts the cap across its bore: one outer loop of 20 lines and arcs. In the
turned file's auto frame, which is rounded to 0.001°, the same cut meets
the bore and fillets slightly obliquely, so they come out as sampled
ellipses, and the loop is reported `NOT CLOSED gap 0.783`: OCCT's section
returned no edge for one 0.78 mm piece of a B-spline blend. The loop is
reported as open, not hidden; turning by exact frames avoids it.

### b) The light mount's STEP (local only)

```sh
R=~/Downloads/Rücklichthalter.stp        # 2 solids, 224 KB, Inventor 2025
makeshift inspect "$R" --nudge
makeshift inspect "$R" --solid 1 --frame 0,90,0
makeshift inspect "$R" --solid 2 --frame 0,-120,0
makeshift compare examples/25_rear_light_clamp.shift --body clamp --ref "$R" --solid 1 --ref-frame 0,90,0 --ref-move 12.2,0,0
makeshift compare examples/25_rear_light_clamp.shift --body cap --ref "$R" --solid 2 --ref-frame 0,-120,0 --ref-move -22.892,-32,26
```

The log's frames are rotations about world Y in degrees, right-handed
(the probes used `gp_Ax1(origin, +Y)`), which is `rotate by: (0, a, 0)`:
`--frame 0,90,0` for the clamp, `0,-120,0` for the cap.

```
…Rücklichthalter.stp: STEP, schema AUTOMOTIVE_DESIGN { 1 0 10303 214 3 1 1 }, units mm, 2 solids, no placements
  system "Autodesk Inventor 2025"  file name "Rcklichthalter.stp"  date "2026-10-30T21:08:39+01:00"
solid 1 (product "Rücklichthalter")    in frame (0, 90deg, 0)
  volume 11028.268 mm3  area 4329.129 mm2  valid
  bbox (-29.936, -11.000, 0.000) .. (2.192, 11.000, 29.906)  size 32.128 x 22.000 x 29.906
  solids 1  shells 1  faces 83 (plane 34, cylinder 37, torus 4, other 8)  edges 215
solid 2 (product "Rücklichthalter")    in frame (0, -120deg, 0)
  volume 4207.923 mm3  area 2540.938 mm2  valid
  bbox (6.095, -11.000, -26.000) .. (35.370, 11.000, -5.250)  size 29.274 x 22.000 x 20.750
  solids 1  shells 1  faces 46 (plane 27, cylinder 15, other 4)  edges 118
relations                                    (world frame)
  shared planes: n (0.000, 1.000, 0.000) d 11.000 (solid 1 face 3, solid 2 face 33)
  shared planes: n (0.143, 0.000, 0.990) d 0.000 (solid 1 face 7, solid 2 face 31)
  …
  min distance 0.039 mm  ((-20.295, -9.400, -14.451) , (-20.261, -9.400, -14.471))   interference 0.000 mm3
  nudge x -0.04: common volume 0.000 mm3
  nudge x -0.1: common volume 0.340 mm3
  …
```

| log "Result" | log value | phase 1 command | result |
|---|---|---|---|
| clamp volume / area | 11028.27 / 4329.13 | `inspect --solid 1 --frame 0,90,0` | 11028.268 / 4329.129 |
| clamp faces | 83 (34 P, 37 C, 4 T, 8 B-spline) | same | 83 (34, 37, 4, 8), 215 edges |
| clamp size | 32.130 × 22.006 × 29.911 | same | 32.128 × 22.000 × 29.906 |
| cap volume / area | 4207.92 / 2540.94 | `inspect --solid 2 --frame 0,-120,0` | 4207.923 / 2540.938 |
| cap faces | 46 (27 P, 15 C, 4 B-spline) | same | 46 (27, 15, 4), 118 edges |
| cap size | 29.277 × 22.006 × 20.753 | same | 29.274 × 22.000 × 20.750 |
| min distance (log 1.1.6) | 0.0394 | `inspect --nudge` | 0.039 (points 0.034 apart in x, 0.020 in z: 0.0394) |
| split faces 1 mm apart | x = −15.25 / −14.25 (tube frame) | `inspect --frame 0,-30,0` relations | `solid 1 face 0 x = -14.250 / solid 2 face 26 x = -15.250, 1.000 apart (opposed)`; min distance there 0.039 between (-10.350, 9.400, -22.663) and (-10.311, 9.400, -22.663) |
| shared top plane | n (0.143, 0, 0.990), d 0 | `inspect` relations | same, solid 1 face 7 / solid 2 face 31 |
| model side | 11030.94 / 4335.60; 4208.04 / 2540.98; 78 and 50 faces | `inspect examples/25…shift` | 11030.942 / 4335.596; 4208.044 / 2540.982; 78 and 50 (46 merged) |

The sizes are the one row that does not reproduce: the probe's `bbox`
took its box from a 0.001 mm triangulation (`BRepBndLib::AddOptimal` with
`useTriangulation`), which encloses the faces with a margin of up to
0.003 mm per side. Re-running the retired probe confirms it (y from
−11.003 to 11.003 on faces that lie at ±11.000). `inspect` uses the exact
B-rep box, so the reference's sizes now equal the model's to 0.001 mm,
and the log's "width 22.006 vs 22.000: export noise" was a measuring
artefact.

`compare --summary` in the model's print poses (the `--ref-move` values
put the reference's bbox on the model's; the bore axes then coincide):

```
clamp  vs  …Rücklichthalter.stp solid 1
                             reference                     model              delta
  volume mm3                 11028.268                 11030.942  +2.675 (+0.024 %)
  area mm2                    4329.129                  4335.596  +6.468 (+0.149 %)
  size mm     32.128 x 22.000 x 29.906  32.128 x 22.000 x 29.906  0.000 0.000 0.000
  faces         83 (34 P 37 C 4 T 8 O)    78 (34 P 34 C 6 T 4 O)                 -5
  common 11012.201  model-ref 18.741  ref-model 16.067 mm3

cap  vs  …Rücklichthalter.stp solid 2
  volume mm3                  4207.923                  4208.044  +0.121 (+0.003 %)
  area mm2                    2540.938                  2540.982  +0.044 (+0.002 %)
  size mm     29.274 x 22.000 x 20.750  29.274 x 22.000 x 20.750  0.000 0.000 0.000
  faces             46 (27 P 15 C 4 O)        46 (27 P 15 C 4 O)                  0
  common 4208.014  model-ref 0.031  ref-model 0.000 mm3
```

The percentages are the log's (+0.024 %, +0.15 %, +0.003 %). The cap's
face counts agree once the model's three coplanar side faces are merged
(the log's "4 faces more"). New: the symmetric difference. The clamp's
volumes differ by 2.7 mm³ but 18.7 + 16.1 mm³ of material is in different
places (the fillet blends the log describes); the cap matches to 0.03 mm³.

`inspect "$R" --frame auto` ranks the file's own frame first (score
0.636: the rear face and the sides are square in it) and the tube frame
`(0, -30deg, 0)` second (0.603; 47 of 61 planes square against 21),
from the concave R6.750 bore of solid 1. The concept scores by area, so
this is as specified; see the open question in the concept's §7 status.

Speed (debug build): `inspect "$R" --nudge` with 20 nudged booleans 1.5 s,
each `compare` 1.7 s. `Kernel::nearest` (for phase 2's deviation) on
10 000 points against the clamp's 83 faces: 0.26 s in release.
Determinism: two runs of `inspect --frame auto --group --nudge --json` and
of `section --svg --png` gave byte-identical output.

## Phase 2 benchmark (2026-10-31)

T4 (`compare --deviation`, `--faces`, `--heatmap`) and T5 (the
`reference` statement, `check --references`). Debug build; the synthetic
cases are the CLI tests in `crates/makeshift-cli/tests/references.rs`.

### a) Example 25 against its own export, compared at the statements

A copy of example 25, exported with `render -o x.step` (the print poses),
gets a `reference` per body **before** its print pose. The export is in
the print pose, so each statement turns it back by the inverse pose (one
rotation about y, so one `rotate:` and a `move:`); `pose_z` is the
example's move, given a name:

```
  reference "x.step"
      solid: 1
      rotate: (0, -90deg - tube_angle, 0)
      move: (pose_z * sin(90deg + tube_angle), 0, -pose_z * cos(90deg + tube_angle))
      tol: 0.02mm
  ...
  reference "x.step"
      product: "cap"
      rotate: (0, 90deg, 0)
      move: (-cap_x, width + 10mm, 0)
      tol: 0.02mm
```

```
$ makeshift check --references clamp.shift
clamp.shift:240: `clamp` vs x.step solid 1: volume 11030.942 (+0.002), max deviation 0.000 (tol 0.020mm): PASS
clamp.shift:263: `cap` vs x.step solid 2: volume 4208.044 (+0.006), max deviation 0.002 (tol 0.020mm): PASS
ok (1 file)
```

11.6 s for both bodies. With `x.step` removed: two warnings
(`reference file "x.step" not found; body `clamp` not compared`), exit 0;
`compare` exits 2 with `clamp.shift:240: reference file "x.step" not
found (…/x.step)`. `render` gives byte-identical `.3mf` and `.step` with
and without the statements (the file need not exist). `inspect x.step
--frame ref --ref-of clamp.shift --ref-body clamp` and `inspect
clamp.shift --body clamp --frame ref` print the same bbox
(`(1.000, -11.000, -12.239) .. (30.035, 11.000, 22.767)`).

### b) The log's 2.8 case: the socket pockets 0.1 mm off

The same copy with the pocket of `def socket` at `(gap + flange_len +
0.1mm, latch_z)`, against the original's export:

```
$ makeshift compare shifted.shift --body clamp --deviation --tol 0.02mm
  common 11027.422  model-ref 0.000  ref-model 3.518 mm3
  (reference statement, line 240: reference turned by (0, -120deg, 0) then moved by (21.350, 0.000, 12.326); compared with the body at line 240)
  meshes: linear deflection 0.002mm; worst samples re-measured on the B-rep
deviation (tol 0.020mm, 50000 samples model->ref, 50000 ref->model)
  model->ref  p50 0.000  p95 0.000  p99 0.022  max 0.100  (outside +0.001, inside -0.100)
  ref->model  p50 0.000  p95 0.000  p99 0.017  max 0.100  (outside +0.100, inside 0.000)
  ...
  over tol:
  1. 11.022 mm2  max -0.100  mean -0.099  at (11.100, 10.250, -1.200)  model->ref
     model: face 8, made by `subtract sockets_pos` (line 236)
     ref:   solid 1 face 8, plane n (-1.000000, 0.000000, 0.000000) d -11.000
     the model has less material here: reference face 8 is the same plane offset by +0.100mm along its normal?
  2. 11.022 mm2  max -0.100  mean -0.097  at (11.100, -10.509, -1.252)  model->ref
     model: face 66, made by `subtract sockets_neg` (line 237)
  ...
  14. 0.856 mm2  max +0.100  mean +0.070  at (11.000, 11.000, 5.730)  ref->model
     model: `c.start`, made by `c = extrude clamp_side by: width symmetric: true` (line 227)
     ref:   solid 1 face 0, plane n (0.000000, 1.000000, 0.000000) d 11.000
  ...
FAIL  16 regions over 0.020mm (max 0.100)
```

Every region is on the pockets (their ends, R2 corners and the slot
faces, from `subtract sockets_pos` / `sockets_neg`) or on the clamp's
sides (`c.start`, `c.end`) where the pockets open. The pocket faces have no
generator name in the clamp (they come from a helper body), so they print
as `face N` with the statement that brought them in. Excepting the
regions' faces (`--except N`, repeated) passes. 8 s per run; two runs of
`--deviation --faces --json` are byte-identical, and so are two heatmaps.

### c) A turned reference

Example 3 exported with `export bracket rotate: (0, -30deg, 0) on_bed:
false`, and the original with `reference "turned.step" rotate: (0, 30deg,
0) tol: 0.02mm` at the end of the body:

```
$ makeshift compare bracket.shift --deviation --faces
  (reference statement, line 37: reference turned by (0, 30deg, 0) then moved by (0.000, 0.000, 0.000); compared with the body at line 37)
  model->ref  p50 0.000  p95 0.000  p99 0.000  max 0.000  (outside 0.000, inside 0.000)
  ref->model  p50 0.000  p95 0.000  p99 0.000  max 0.000  (outside 0.000, inside 0.000)
PASS  max 0.000 <= 0.020mm
faces  reference 22  model 22  matched 22 (0 with area off by more than 0.1 %)
```

`--ref-frame 0,0,0` (overriding the statement) fails. A general turn
`(rx, ry, rz)` is not undone by one `rotate:` (the inverse turns z, then
y, then x), so the test turns about one axis; `align` (e) finds the
statement's pose for a general turn.

### d) The light mount's STEP (local only)

The phase 1 frames compose into one statement for both solids: the
clamp's `--ref-frame 0,90,0 --ref-move 12.2,0,0` followed by the inverse
of its print pose, and the cap's `0,-120,0` / `-22.892,-32,26` followed by
the inverse of its pose, both give `rotate: (0, -30deg, 0) move: (15.250,
0, 22.892)`, which is `(rail_x, 0, rail_z)`: the file is in the tube's
frame turned by 30° about y, with its origin at the rear face's top
corner.

```
  reference "light.stp" solid: 1 rotate: (0, -30deg, 0) move: (rail_x, 0, rail_z) tol: 0.02mm   # clamp, before its pose
  reference "light.stp" solid: 2 rotate: (0, -30deg, 0) move: (rail_x, 0, rail_z) tol: 0.02mm   # cap, before its pose
```

```
$ makeshift compare clamp.shift --deviation --faces
clamp  vs  light.stp solid 1
  volume mm3                 11028.268                 11030.942  +2.675 (+0.024 %)
  area mm2                    4329.129                  4335.596  +6.468 (+0.149 %)
  faces         83 (34 P 37 C 4 T 8 O)    78 (34 P 34 C 6 T 4 O)                 -5
deviation (tol 0.020mm, 50000 samples model->ref, 50000 ref->model)
  model->ref  p50 0.000  p95 0.003  p99 0.441  max 0.999  (outside +0.999, inside -0.999)
  ref->model  p50 0.000  p95 0.003  p99 0.439  max 0.999  (outside +0.999, inside -0.999)
  over tol:
  1. 11.769 mm2  max +0.414  mean +0.157  at (14.781, -8.000, 22.705)  model->ref
     model: `c.side(top)`, made by `c = extrude clamp_side by: width symmetric: true` (line 226)
     ref:   solid 1 face 43, cylinder R 1.000 convex axis (0.928571, 0.000000, 0.371154) through (-5.418, -9.000, 13.554)
  2. 8.131 mm2  max +0.999  mean +0.440  at (5.899, 9.400, -0.770)  model->ref
     model: face 18, made by `subtract sockets_pos` (line 235)
     ref:   solid 1 face 11, cylinder R 1.000 concave axis (0.000000, 1.000000, 0.000000) through (5.900, 0.000, -0.771)
  3. 8.003 mm2  max +0.999  mean +0.435  at (7.900, -9.400, 5.229)  ref->model
     model: face 59, made by `subtract sockets_neg` (line 236)
     ref:   solid 1 face 5, plane n (0.000000, -1.000000, 0.000000) d 9.400
  ...
FAIL  54 regions over 0.020mm (max 0.999)
faces  reference 83  model 78  matched 34 (7 with area off by more than 0.1 %)

cap  vs  light.stp solid 2
  volume mm3                  4207.923                  4208.044  +0.121 (+0.003 %)
  model->ref  p50 0.000  p95 0.004  p99 0.006  max 0.008  (outside +0.008, inside -0.001)
  ref->model  p50 0.000  p95 0.001  p99 0.003  max 0.008  (outside +0.001, inside -0.008)
PASS  max 0.008 <= 0.020mm
faces  reference 46  model 46  matched 26 (2 with area off by more than 0.1 %)
```

The same comparison in the print pose (`compare examples/25… --body clamp
--ref light.stp --solid 1 --ref-frame 0,90,0 --ref-move 12.2,0,0
--deviation`) gives the same histogram, so the statement's frame is right.
The clamp's summary misses the common volume at the statement
(`warning: common volume: boolean produced an invalid solid`); in the
print pose it is 11012.201.

The cap passes at 0.02 mm. The clamp's regions, by the statement that
made the model face (54 regions on 29 faces): the rear-face blends the
log describes (`c.side(top)` up to 0.41 mm, four faces of `fillet
c.side(rear).edges r: 0.5mm`, three of `subtract channel`, one more side
face of the extrude), **and** 40 regions on 20 faces of `subtract
sockets_pos` / `sockets_neg` with deviations up to 0.999 mm: the hook
slots in the pocket floors (faces at y = ±9.4 and ±8.4). The model's
slots span x = 5.9 … 8.9 in the modelling frame, the reference's x =
4.9 … 7.9 (its faces at x = 4.9 and 7.9): the model's slot is 1 mm
(`gap`) further from the tube, which matches the `+ gap` in the slot's
`at:` in `def socket`. Volume and the
summary did not show it (the slots are the same size). Whether the
example or the reference is right is a design question for the example
(not changed here; phase 3 (a) moved the slots to the reference).

Runs: 13 s for both bodies with `--faces` (debug); two runs gave
identical output.

### e) `align` (T6), synthetic

Example 3 with `move by: (-5, 3, -2)` then the inverse of `rotate by:
(10deg, 20deg, 35deg)` (z, then y, then x) appended to the body and
exported with `on_bed: false`; the original gets `reference
"turned.step" tol: 0.02mm` at the end of the body (the CLI tests in
`crates/makeshift-cli/tests/phase2.rs`). Release build, 2.4 s:

```
$ makeshift align model.shift
model.shift: `bracket` vs turned.step solid 1 (reference statement, line 37)
  current  rotate: (0, 0, 0)  move: (0, 0, 0)
  fit      rotate: (10deg, 20deg, 35deg)  move: (5, -3, 2)  rms 0.000mm  median 0.000mm  max 0.000mm  (4000 points, from guess 49)
  snapped  rotate: (10deg, 20deg, 35deg)  move: (5, -3, 2)  median 0.000mm  (snapped to 1deg and 0.5mm steps, within the noise: …)
  deviation max (both ways, outside except:, tol 0.02mm): 0.000mm with the new pose, 29.049mm with the current one
  [align@37] place the reference by rotate: (10deg, 20deg, 35deg) move: (5, -3, 2)
      │ reference "turned.step" rotate: (10deg, 20deg, 35deg) move: (5, -3, 2) tol: 0.02mm
model.shift: 1 alignment(s); apply one with `makeshift align model.shift --apply align@37`
```

`--apply align@37` writes that line (fmt-clean), after which `compare
--deviation` passes (max 0.000) and `align` says the statement's pose is
already the best fit. A one-axis turn `(0, 30deg, 0)` with `move (4, 0,
6)` over a long statement with the wrong pose `(0, 25deg, 0)` / `(1, 2,
3)` is rewritten in place and snaps at 15° steps. Without a statement:

```
$ makeshift align plain.shift --ref turned.step
  flags:     --ref-frame 10,20,35 --ref-move 5,-3,2
  statement: reference "turned.step" rotate: (10deg, 20deg, 35deg) move: (5, -3, 2)
```

A chiral variant (one countersunk hole instead of two, so no mirror
plane) exported with `mirror plane: yz keep: false` and turned 30° about
z:

```
$ makeshift align chiral.shift
chiral.shift: `bracket` vs mirrored.step solid 1 (reference statement, line 37)
  MIRRORED: the reference is a mirror image of the body (the best map has determinant -1: rms 0.000mm mirrored vs 0.252mm for the best rotation); not applied
```

(exit 1; `--apply` refuses with exit 2.)

### f) `explain` (T7), on the corpus

```
$ makeshift explain examples/25_rear_light_clamp.shift --line 247
examples/25_rear_light_clamp.shift:247: `ends.edges.except(edge(ends, k.side(cap_split)))` (body `cap`, evaluated before line 247)
  10 edges
    edge 0    line           length 9.000mm  centre (-10.750, 0.000, 12.500)  `edge(k.side(cap_top), k.side(outer))`
    edge 1    curve          length 10.606mm  centre (-8.846, 9.096, 13.261)  `cap.edge_near((-8.85, 9.1, 13.26))`
    …
  most stable name: `edge(k.side(cap_top), k.end + k.start + k.side(outer) + fillet1.faces) + edge(k.side(cap_bottom), k.end + k.start + k.side(outer) + fillet1.faces)` (generator)
    (name it: `fillet1 =` at line 245)
  a selector: a query on the current shape, which names these only as long as nothing else matches; the generator name `…` names the same
```

`--line 233` (`fillet c.side(rear).edges r: 0.5mm`) lists 18 edges (10
lines, 4 arcs R2, 4 other curves) and says the selector is the most stable name, as
written; `--png` draws the clamp with the 18 edges as orange tubes (1.3
s, byte-identical across runs). On example 3, `--ref
'bracket.faces.where(normal: z).max(z)' --at 27` resolves to one plane
of 96 mm² whose generator name is `l.side(upright.top)`.

### g) Failure notes (T8)

Example 3-sized: a box whose front edges have `r: 0.5`, then `fillet
edge(p.top, p.left + p.right + p.back) r: 2`:

```
error: fillet r: 2 is too large for these edges (max ≈ 0.4mm)
  = note: 3 edges; filleting them one at a time, 2 of them fail:
      `edge(p.top, p.left)` at (-20.000, 0.250, 20.000), meets the faces of the `fillet` at line 5 (r: 0.5)
      `edge(p.top, p.right)` at (20.000, 0.250, 20.000), meets the faces of the `fillet` at line 5 (r: 0.5)
  = help: try a smaller size, or round these edges before the fillet they meet
```

Example 25 with its top fillet moved after `fillet c.side(rear).edges r:
0.5mm` (the log's order) names both top edges, `edge(c.start,
c.side(top))` and `edge(c.end, c.side(top))`, as meeting that fillet's
faces. The log's BRepCheck case (the first draft, `1aa9fa9`, and a
23-line reduction of it in `crates/makeshift-eval/tests/diagnostics.rs`)
works edge by edge and with any one edge left out: `12 edges; each works
on its own, and leaving out any one still fails: they fail only
together`.

### h) `align` on the light mount's STEP (local only)

A copy of example 25 with `reference "light.stp" solid: 1` (no pose)
after `subtract tube` in the clamp. Release build, 21 s:

```
$ makeshift align clamp.shift
warning: common volume: boolean produced an invalid solid (BRepCheck failed)
clamp.shift: `clamp` vs light.stp solid 1 (reference statement, line 239)
  current  rotate: (0, 0, 0)  move: (0, 0, 0)
  fit      rotate: (-0.004deg, -29.996deg, 0.002deg)  move: (15.252, 0.001, 22.892)  rms 0.003mm  median 0.001mm  max 0.047mm  (4000 points, refined on the 18852 samples near the body, from guess 2)
  snapped  rotate: (0, -30deg, 0)  move: (15.25, 0, 22.89)  median 0.001mm  (snapped to 15deg and 0.01mm steps, within the noise: …)
  deviation max (both ways, outside except:, tol 0.05mm): 0.999mm with the new pose, 32.826mm with the current one
  [align@239] place the reference by rotate: (0, -30deg, 0) move: (15.25, 0, 22.89)
```

So `align` finds `(0, -30deg, 0)` with `move (rail_x, 0, rail_z)` =
`(15.25, 0, 22.892)` to 0.01 mm in one call. Before the trimmed refit
and the median rule, the plain least-squares fit gave `(0.006, -30.043,
0.002)` / `(15.267, -0.003, 22.889)` (rms 0.098 mm, pulled by the real
departures: the sockets' hook slots 1 mm off, the rear-face blends), and
snapping on the RMS accepted `move (15.3, 0, 22.9)` (max 0.949 mm, p50
0.012 mm against p50 0.000 at the true pose).

## Phase 3 benchmark (2026-10-31)

T10 (`inspect --decode`), T11 (`inspect --features`), T12 (`section
--sketch`), T16 (`render --png`), and the example 25 fix that phase 2 (d)
found. Release build (`target/release/makeshift`); temporary files in
`/tmp/re3`.

### a) Example 25's hook slots, fixed against the reference

The part's STEP is the ground truth (coordinator's decision). The model's
slots in the pocket floors began at `hook_catch - snap_play + gap`, 1 mm
(`gap`) further from the tube than the reference's. Removing the `+ gap`
puts them at x = 4.9 … 7.9 in the modelling frame, the reference's faces.
A `/tmp` copy of the example with the phase 2 (d) statements (`reference
"light.stp" solid: 1|2 rotate: (0, -30deg, 0) move: (rail_x, 0, rail_z)
tol: 0.02mm`, before each print pose):

```
$ makeshift compare before.shift --deviation --tol 0.02mm     # the slots as they were
clamp  vs  light.stp solid 1
  model->ref  p50 0.000  p95 0.003  p99 0.441  max 0.999  (outside +0.999, inside -0.999)
  ref->model  p50 0.000  p95 0.003  p99 0.439  max 0.999  (outside +0.999, inside -0.999)
FAIL  54 regions over 0.020mm (max 0.999)          # 40 of them on `subtract sockets_pos` / `sockets_neg`

$ makeshift compare after.shift --deviation --tol 0.02mm      # without `+ gap`
clamp  vs  light.stp solid 1
  volume mm3                 11028.268                 11030.942  +2.675 (+0.024 %)
  model->ref  p50 0.000  p95 0.002  p99 0.004  max 0.414  (outside +0.414, inside -0.003)
  ref->model  p50 0.000  p95 0.002  p99 0.046  max 0.291  (outside +0.003, inside -0.291)
FAIL  14 regions over 0.020mm (max 0.414)
cap  vs  light.stp solid 2
PASS  max 0.008 <= 0.020mm
```

The 14 remaining regions are all the rear-face blends the log describes
(expected; the reference's blends there are a different construction):

| regions | model face, made by | max mm |
|---|---|---|
| 2 | `c.side(top)`, `c = extrude clamp_side …` (line 226) | +0.414 / -0.291 |
| 5 | three faces of `subtract channel` (line 231) | +0.408 / -0.288 |
| 6 | three faces of `fillet c.side(rear).edges r: 0.5mm` (line 233) | +0.409 / -0.269 |
| 1 | face 13 of the extrude, 0.000 mm2 | +0.042 |

The reference faces they meet are the R 1 blends along the top edge
(faces 43, 45), the R 0.5 blend (44), and two B-spline faces (55, 58).
Volume, area, extents and the face counts are unchanged by the fix (the
slots only moved), so the corpus test's numbers stay. The same commit
makes `sockets_pos`/`sockets_neg` one tool body `sockets` (T9b allows a
disjoint tool body): the rendered 3MF of the merged version is
byte-identical to the two-body one, and its compare output is the same
up to face and line numbers.

### b) `--frame auto` scoring

Phase 1 scored a frame by the share of planar area it squares. On the
light mount that ranked the file's frame first (0.636: the big rear face
and the sides are square in it) and the tube frame `(0, -30deg, 0)`
second (0.603), though the tube frame squares 47 of 61 planes against
21. The score is now `0.4 × planar area share + 0.4 × planar count share
+ 0.2 × axial area share` (cylinders, cones and tori whose axis lands on
a frame axis; without axial faces the first two share the weight):

```
$ makeshift inspect light.stp --frame auto
frame auto: rotate (0deg, -30deg, 0deg)  [concave cylinder R6.750, 163deg on solid 1 face 8; axis (0.500, 0.000, 0.866) -> z; 47 of 61 planes square after it; score 0.722]
  candidate: rotate (90deg, 0deg, -30deg)  [convex cylinder R2.000, 22deg on solid 1 face 40; …; 47 of 61 planes square after it; score 0.722]
  candidate: rotate (0deg, 0deg, 0deg)  [convex cylinder R0.500, 90deg on solid 1 face 48; …; 21 of 61 planes square after it; score 0.412]
$ makeshift inspect light.stp --solid 1 --frame auto      # the clamp alone
frame auto: rotate (0deg, -30deg, 0deg)  [… 26 of 34 planes square after it; score 0.665]
  candidate: rotate (0deg, 0deg, 0deg)  [… 15 of 34 planes square after it; score 0.503]
$ makeshift inspect light.stp --solid 2 --frame auto      # the cap alone
frame auto: rotate (0deg, -30deg, 0deg)  [concave cylinder R6.750, 180deg on face 30; …; 21 of 27 planes square after it; score 0.817]
```

The synthetic cases are unchanged: the turned boxes still score 1.0 in
the frame that squares them (the unit tests), and example 25 turned by
`(10deg, -30deg, 20deg)` (phase 1 (a)) still gets `rotate (30.642deg,
-54.469deg, 43.948deg)`, 40 of 65 planes, now score 0.667. A unit test
(`many_small_square_faces_beat_one_big_one`) models the light mount's
case.

### c) `inspect --decode --features` (T10, T11)

Synthetic (the CLI tests in `crates/makeshift-cli/tests/phase3.rs`): the
spacer's export decodes to 9 values, all round (R 1.7 at the 0.1 mm step,
R 3.5 at 0.5 mm, the 5 mm width), and its features are a prism along z
(5 mm), a revolve, three mirrors and a through hole D 3.4; the `.shift`
body gives the same. Example 03's side profile is a prism along y, 24 mm.

The light mount in the tube frame (0.6 s):

```
$ makeshift inspect light.stp --frame 0,-30,0 --decode --features
solid 1 (product "Rücklichthalter")    in frame (0, -30deg, 0)
  …
  features: 7 candidates
     1. round    0.800  R 1.000 round on 8 faces, between faces 3/7, 3/10, 3/52, 7/50, 7/56, 7/59, 10/50, 50/52
     2. round    0.800  R 2.000 round on 3 faces, between faces 10/52, 65/77, 68/75
     3. round    0.800  R 0.500 round on 15 faces, between faces 3/60, 7/54, 7/57, 7/60, 50/54, …
     4. fillet   0.800  R 1.000 fillet on 8 faces, between faces 12/18, 12/27, 16/18, 16/27, …
     5. fillet   0.800  R 2.000 fillet on 6 faces, between faces 4/36, 6/36, 30/37, 33/37, 56/82, 59/81
     6. bore     0.700  bore R 6.750, sweep 162.961deg, through, depth 31.734, axis z at (x, y) = (-15.250, 0.000)
     7. prism    0.697  extrude along y, 22.000 mm, symmetric about y = 0.000; profile = section at y = 0.000; caps faces 50 / 3, 42 side faces
  plain faces: 5, 14, 24, 32, 39, 47, 51, 53, 55, 56, 58, 59, 61, 65, 68, 74
solid 2 (product "Rücklichthalter")    in frame (0, -30deg, 0)
  features: 5 candidates
     1. mirror   0.950  mirror about y = 0.000 (frame axis)
     2. round    0.800  R 2.000 round on 4 faces, between faces 16/23, 16/25, 19/22, 19/24
     3. round    0.800  R 1.000 round on 6 faces, between faces 29/33, 29/43, 29/45, 31/33, 31/43, 31/45
     4. fillet   0.800  R 1.000 fillet on 2 faces, between faces 11/27, 13/26
     5. bore     0.700  bore R 6.750, sweep 180.000deg, through, depth 29.208, axis z at (x, y) = (-15.250, 0.000)

decode: 146 values (91 round, 29 derived, 9 relation, 0 noise, 17 unround)
  #35           6.750  round     R 6.750 concave cylinder (solid 1 face 8)  -- round: 6.750 (step 0.05 mm)
  #44           8.500  round     gap along y between y = -4.250 and y = 4.250 (solid 1 faces 65, 68)  -- round: 8.500 (step 0.5 mm)
  #47          16.800  round     width along y between y = -8.400 and y = 8.400 (solid 1 faces 14, 24)  -- round: 16.800 (step 0.1 mm)
  #55          -4.250  derived   plane x = -4.250 (solid 1 faces 36, 37)  -- 6.750 - 2.500 (#35 - #34)
  #70         -15.250  derived   R 6.750 cylinder axis along z: x = -15.250 (solid 1 face 8)  -- 1.000 + 14.250 (#14 + #52)
  #87        1.274deg  unround   plane normal 1.274deg from z about y (solid 1 face 10)  -- measured
  #88       21.787deg  unround   plane normal 21.787deg from z about y (solid 1 face 7)  -- measured
  #89       23.117deg  unround   plane normal 23.117deg from z about y (solid 1 face 52)  -- measured
  #103          6.750  relation  R 6.750 concave cylinder (solid 2 face 30)  -- equal to #35 (6.750)
  #104          4.939  unround   gap along x between x = -15.250 and x = -10.311 (solid 2 faces 2, 8, 26, 27)  -- measured
  #105          1.500  round     width along y between y = 9.500 and y = 11.000 (solid 2 faces 11, 33)  -- round: 1.500 (step 0.5 mm)
  #143       1.274deg  relation  plane normal 1.274deg from z about y (solid 2 face 29)  -- equal to #87 (1.274deg)
```

Against the concept's expectation (§6): R 6.75 round, its pair on the
cap a relation; the clamp's prism along y (22 mm, symmetric) and the
R 0.5 / 1 / 2 families are found. The cap's two R 6.5 rounds decode as
round (`#101`, `#102`, axes at x = −19.5, y = ±4.5) but are no round
family: features takes a blend only up to a quarter of the solid's
smallest extent (20.75 mm / 4 = 5.19 mm, `FILLET_REL`), so they stay
plain faces. The cap gets no prism (its flanges and blends leave the
side and cap area under the 0.5 threshold).
`cap_tilt` 1.274° is unround on both parts (a relation on the second).
`foot_tilt` 6.883° shows as 23.117° (= 30° − 6.883°): decode measures a
tilt from the nearest axis of the chosen frame, and the foot is tilted
from the rear face, not from the tube. The positions are relative to
the STEP's origin (the rear face's top corner), so the tube axis at
x = −15.250 (rail_x) decodes as the first sum that reproduces it,
`1 + 14.25`, not as the meant `6.75 + 8.5`; the derived search takes the
first pair of earlier values (concept: hints only, never applied).

### d) `section --sketch` (T12)

Synthetic (the CLI tests): example 25's cap, exported and cut by
`--plane xz --at 32` in its print pose, gives a sketch of four lines and
two arcs, verified within 0.003 mm; pasted with `--into` into a fresh file
(`sketch@5`, before the first body and its comment) it is fmt-clean, and
extruded it gives the same section (loop areas within 0.05 mm²). An
oblique cut of a cylinder (an ellipse, sampled) is refused:

```
$ makeshift section rod.shift --plane xy --at 0 --sketch cut
error: rod.shift: unsupported: loop 1 has a sampled curve (B-spline) from (-5.000, 0.069) to (-5.000, 0.069); it is not fitted (model it, for example as a fillet, and section again)
(exit 1)
```

The light mount in the tube frame (0.15 s each):

```
$ makeshift section light.stp --solid 1 --frame 0,-30,0 --plane xz --at 0 --sketch clamp_side
note: the sketch is in frame (0, -30deg, 0) (the section's): place it in a body turned the same way
sketch clamp_side on: xz
  line from: (-8.5, -35) to: (-6.39, -34.96)
  arc from: (-6.39, -34.96) to: (-5.65, -34.8) through: (-6.01, -34.91)
  line from: (-5.65, -34.8) to: (10.65, -27.84)
  line from: (10.65, -27.84) to: (-4.19, -2.14)
  arc from: (-4.19, -2.14) to: (-4.81, -1.92) through: (-4.46, -1.92)
  line from: (-4.81, -1.92) to: (-8.5, -3.4)
  line from: (-8.5, -3.4) to: (-8.5, -35)
light.stp: sketch `clamp_side` verified: its section is within 0.004 mm of the original (tol 0.010 mm)
$ makeshift section light.stp --solid 2 --frame 0,-30,0 --plane xy --at -20 --sketch x
  …
  arc r: 6.5mm at: (-19.5, 4.5) start: 90deg end: 180deg
  line from: (-26, 4.5) to: (-26, -4.5)
light.stp: sketch `x` verified: its section is within 0.001 mm of the original (tol 0.010 mm)
```

The R 1 blends of the clamp's side profile come out as `arc from: to:
through:` with 0.01 mm points: the tangent points of a blend between two
unround tilted lines are unround, so the rounded centre and radius don't
put both rounded ends on the arc within 1e-4 mm (`AT_FORM_TOL`). The
cap's R 6.5 round, between square lines, keeps the `at:` form.

### e) `render --png` (T16)

A `/tmp` copy of example 25 with the phase 2 (d) statements, 1.2 s for
`--ghost`, 2.5 s for `--heatmap` (release); two runs give identical
bytes:

```
$ makeshift render clamp_ref.shift --png r1.png --body clamp --ghost --heatmap
wrote r1.png (clamp; 800x600, iso view, ghost, heatmap +-0.020mm)
$ makeshift render clamp_ref.shift --png hl.png --body clamp --highlight "c.side(rear).edges"
wrote hl.png (clamp; 800x600, iso view, highlight `c.side(rear).edges`: 0 faces, 18 edges)
```

The ghost lies on the body everywhere (the statement places it, the
print pose's `rotate` and `move` carry it). With `--heatmap --view
bottom` (the rear face on the bed in the print pose) the body is white
except a red band along the rear face's top edge and its corners: the
blends of phase 3 (a)'s remaining regions (`c.side(top)`, `subtract
channel`, `fillet c.side(rear).edges`). The first heatmap, with values
on the kernel's mesh vertices only, coloured whole planar faces by their
corners (a box 0.5 mm off came out red on faces that coincide); long
edges are now split to 1/150 of the body's diagonal first.


## Phase 3b benchmark (2026-10-31)

T13 (`propose`) and T14 (failure remedies). Debug build
(`makeshift` from `cargo build -p makeshift-cli`), temporary files in
`/tmp/p3b`; times are wall clock on the 12-core Linux machine, one run
at a time.

### a) `remedies` finds the log 2.1 fix

On example 25's first draft (`git show 1aa9fa9:examples/25_rear_light_clamp.shift`,
the 250-line file whose fillet at line 220 failed), 4.3 s:

```
$ makeshift remedies ex25_first.shift
error: fillet r: 1mm failed: the result is not a valid solid (BRepCheck failed)
    --> ex25_first.shift:220:3
    = note: 12 edges; each works on its own, and leaving out any one still fails: they fail only together
    = help: split the fillet into statements for fewer edges at a time, or round some of them earlier; `makeshift remedies FILE` tries other orders and sizes

 1. evaluation  fillet before `subtract channel`  [fillet-earlier@220]  line 220
      moves the `fillet` before `subtract channel` (line 215) with `sides`, so it rounds the edges before the `subtract` cuts them; verified: the file evaluates (same geometry)
      │ sides = clamp.faces.where(normal: y) + clamp.faces.where(normal: -y)
      │ fillet edge(c.side(top), sides) + edge(c.side(foot) + c.side(base) + bend.faces, c.start + c.end)
      │     r: 1mm
```

That is the log's fix (round the top before `subtract channel`), found
in one call instead of six trial files. `fillet-split` (the two `+` terms
as two statements) and `fillet-smaller` (bisection in 0.1 mm steps) were
tried and did not verify on this file. On the 23-line reduction of the
T8 tests, `remedies` offers `fillet-earlier@23` and `fillet-smaller@23`
(`r: 0.2mm`) in 0.3 s; on `fillet p.front.edges r: 0.5` followed by
`fillet edge(p.top, p.left + p.right + p.back) r: 2`, `fillet-smaller`
gives the largest 0.1 mm step that evaluates (tests in
`crates/makeshift-eval/tests/diagnostics.rs`).

### b) `propose` on the synthetic benchmark

Every corpus example exported with `render -o NAME.step`, then `propose
NAME.step -o NAME.draft.shift --json` (frame `auto`). "Turned": a copy of
the example with `rotate by: (17deg, 31deg, 9deg)` as the last statement
of every body, exported and drafted the same way (the frame is found
again; positions are then unround, since the part turned about the
origin). Volume delta is draft minus reference over reference; max dev
is the largest deviation both ways (`compare --deviation`, tol 0.05 mm).

**2.5D set** (a body that is extrudes, boxes or cylinders along one axis,
with holes, cuts, fillets, chamfers or a shell; no text, SVG, revolve,
sphere or loft): 

| Example | Body | Draft | Volume Δ | Max dev | Turned: volume Δ | Turned: max dev |
|---|---|---|---|---|---|---|
| 01_spacer | spacer | 1 slab along z | +0.000 % | 0.000 | −0.010 % | 0.006 |
| 03_shelf_bracket | bracket | 5 slabs along y, 2 holes, 6 TODO | +0.808 % | 1.577 | +0.808 % | 1.575 |
| 04_enclosure | base | 6 slabs along z, 1 fillet | +0.000 % | 0.000 | −0.010 % | 0.436 |
| 04_enclosure | lid | 2 slabs along z | +0.000 % | 0.005 | +0.000 % | 0.006 |
| 06_knob | knob | 3 slabs along z, 19 TODO | +0.743 % | 0.995 | +0.759 % | 0.996 |
| 08_cable_clip | cable_clip | 2 slabs along z, 1 TODO | −0.226 % | 1.481 | −0.226 % | 1.482 |
| 09_phone_stand | stand | 3 slabs along x, 3 TODO | −0.010 % | 0.826 | −0.039 % | 0.808 |
| 10_hex_bit_holder | holder | 2 slabs along z, 2 TODO | +0.142 % | 0.354 | +0.159 % | 0.356 |
| 15_bearing_block | block | 2 slabs along z, 2 holes | −0.017 % | 0.006 | +0.000 % | 2.093 |
| 16_tool_rack | rack | 1 slab along z | +0.000 % | 0.000 | +0.000 % | 0.006 |
| 17_bag_hook | hook | 1 slab along z | +0.000 % | 0.000 | +0.000 % | 0.006 |
| 18_keycap | cap | 3 slabs along z | −0.020 % | 0.007 | +0.000 % | 0.007 |
| 19_tool_tray | tray | 2 slabs along z | +0.000 % | 0.003 | +0.000 % | 0.006 |
| 20_strap_clip | keeper | 1 slab along z | +0.000 % | 0.000 | +0.000 % | 0.005 |
| 22_carabiner | frame | 1 slab along z | −0.009 % | 0.006 | +0.011 % | 0.006 |
| 22_carabiner | frame_2 | 1 slab along z | +0.005 % | 0.005 | +0.000 % | 0.007 |

All within 1 % volume, as the phase 3 acceptance asks (largest: the
shelf bracket, +0.808 %, whose adjustment slot runs across the prism and
whose countersinks stay TODO). A small volume delta does not mean the
draft is the part: where the max deviation is large, a feature across the
axis is missing or approximated (the knob's chamfers and grooves, the
phone stand's cable notch, the cable clip's screw hole). The turned
bearing block's 2.093 mm is one region at the floor of each blind screw
hole, where the hole's tool cylinder ends on the reference's floor
(volume and common volume agree to 0.000 %); not investigated further.
Two runs of `propose 04_enclosure.step --json` give identical bytes.

**Outside the 2.5D set**, for the record (unturned):

| Example | Why not 2.5D | Volume Δ (worst body) |
|---|---|---|
| 02_calibration_cube | letters engraved on three faces | −0.023 % (max dev 9.5: the letters' B-splines drafted as lines) |
| 05_name_tag | text letters (B-spline outlines) as separate solids | +6.993 % (`letters`), the tag 0.000 % |
| 07_gridfinity_bin | chamfered stacking lip along two directions, magnet holes | −0.584 % |
| 11_funnel | revolve | +47.470 % |
| 12_wall_hook | pegs and spheres across the plate | −4.491 % |
| 13_gridfinity_baseplate | chamfered profile in two directions, 16 magnet holes | −8.267 % |
| 14_coaster | SVG emblem engraved / in relief, chamfer | −11.968 % (`plaque`) |
| 21_motor_mount | hex pocket pattern, gussets, teardrop across | −0.540 % (max dev 4.2) |
| 23_spring_carabiner | (no axis-aligned planes across the prism) | +0.030 % |
| 24_climbing_hold | hull | +0.575 % (max dev 12.0) |
| 25_rear_light_clamp | tilted parts, clip slot, snap joint | −1.031 % (`clamp`), +0.810 % (`cap`) |

Times: 1–3 s per single-body example, 6–13 s for the multi-body and
pattern-heavy ones (05, 13, 25), debug build.

What changed during the benchmark (all in this phase):
- the axis is the one whose slabs come closest to the solid's volume (the
  best prism candidate first on ties), not the best prism candidate:
  the enclosure lid's best candidate ran along y (−6.7 %), its z slabs
  are exact;
- the auto frame is rounded to 0.001° when written, which tilts a turned
  part's cylinders by up to 1e-5 rad and makes their sections B-splines;
  `propose` squares the frame exactly on the solid's near-axis faces
  first (the statement then carries four decimals);
- `sketchfit`'s `AT_FORM_TOL` was 1e-4 mm while the evaluator chains at
  1e-6 mm: example 19's R 3.175 corners failed as "open outline" (fixed,
  1e-7 mm);
- through holes whose "floor" is a plate's far face (or no face) are
  cut through, and countersink cones wider than the hole make it through.

### c) The light mount's STEP (local only)

`makeshift propose Rücklichthalter.stp --frame auto -o draft.shift`, 8.4 s:

```
draft `r_cklichthalter` vs solid 1: 9 slabs along y, 22 mm; 0 fillet(s), 0 hole(s), 19 TODO(s); volume 10917.574 vs 11028.268 mm3 (-1.004%), common 10728.716 mm3, max deviation 1.739 mm (tol 0.050 mm): over tol
draft `r_cklichthalter_2` vs solid 2: 2 slabs along x, 20.75 mm; 0 fillet(s), 0 hole(s), 20 TODO(s); volume 4242.129 vs 4207.923 mm3 (+0.813%), common 3171.962 mm3, max deviation 4.079 mm (tol 0.050 mm): over tol
```

Both solids get the tube frame `(0, -30deg, 0)` (each its own `--frame
auto`). Against concept §3.12's expectation:
- **side profiles and extrudes: yes.** The clamp is 9 slabs along y (the
  side profile, the flanges at y = ±8.4 / ±9.4 / ±11, the socket depth at
  ±4.25 and ±8), each a verified sketch; the S-curve window's B-spline
  runs are drafted as straight lines (6 TODOs naming their ends). The cap
  is 2 slabs along x (10.75 + 10 mm), its own profile 4 B-spline runs as
  lines.
- **the bore: no.** The R 6.75 tube bore runs along z, across the
  slabs (y for the clamp, x for the cap), and is a partial cylinder
  (163° / 180°), which `propose` does not cut: `# TODO bore R 6.750 …` in
  both bodies; the slabs' sections carry its outline along the slab.
- **the R 6.5 / 2 / 1 rounds: no.** The R 2 and R 1 round and fillet
  families are found, but their edges on the draft (between slab
  extrudes) have no stable name for the writer: 7 `# TODO … its edges have
  no stable name on the draft`; the cap's R 6.5 is not a blend candidate
  (T11 takes blends up to a quarter of the smallest extent).
- **clip slot and snap joint: TODO**, as expected (plus 13 faces "not
  covered by any feature").
- The cap's common volume (3171.962 of 4207.923 mm³) is low although
  its volume is within 0.8 %: material is in the wrong places (a bore
  across the slabs, see above); not investigated further.
- The params are 18 round values that recur (`p1 = 14.25mm` … `p18`); no
  role names, since there is more than one extrude per body and no
  `hole` or `fillet` was drafted.

## Phase 4 benchmark (2026-10-31)

T17 (`intents --reference`) and T18 (`flex`). Release build
(`cargo build --release -p makeshift-cli`), temporary files in `/tmp/p4`,
one run at a time on the 12-core Linux machine.

### a) Acceptance: params recovered by value

For each 2.5D example of the phase 3b table: `render NAME.shift -o
NAME.step`, `propose NAME.step -o NAME.draft.shift` (frame `auto`,
unturned), then a copy `NAME.clean.shift` cleaned with `intents --reference
NAME.clean.shift --apply all` (apply the best verified candidate, detect
again, at most 60 rounds; deterministic). The metric is
`tools/re-bench/params_recovered.py`: the share of the original's params
whose **values** are among the cleaned file's params, within 1e-3 mm or
degrees, names ignored. Counted are params with a length or angle unit
(47 in the 14 files); counts (`grips = 18`), tuples (`pcb = (70, 50)`) and
fastener names (`screw = m4`) are left out.

```sh
python3 -I tools/re-bench/params_recovered.py examples /tmp/p4 01_spacer 03_shelf_bracket ...
```

| Example | Params | Recovered | Missed | Draft params | Cleaned params | Applied | Time | Max dev draft → clean (mm) |
|---|---|---|---|---|---|---|---|---|
| 01_spacer | 2 | 2 | — | 0 | 3 | 5 | 1 s | 0.000 → 0.000 |
| 03_shelf_bracket | 3 | 2 | width | 7 | 15 | 13 | 6 s | 1.577 → 1.577 |
| 04_enclosure | 7 | 5 | clearance, fit | 12 | 25 | 49 | 64 s | 0.000 / 0.005 → 0.000 / 0.027 |
| 06_knob | 6 | 1 | d, h, shaft_d, flat, shaft_fit | 14 | 18 | 6 | 22 s | 0.995 → 0.995 |
| 08_cable_clip | 3 | 2 | cable_d | 1 | 7 | 9 | 3 s | 1.481 → 1.481 |
| 09_phone_stand | 4 | 0 | lean, phone_t, depth, width | 7 | 8 | 2 | 1 s | 0.826 → 0.826 |
| 10_hex_bit_holder | 4 | 1 | pitch, bit_af, fit | 5 | 6 | 2 | 3 s | 0.354 → 0.354 |
| 15_bearing_block | 2 | 1 | wall | 10 | 14 | 9 | 5 s | 0.006 → 0.001 |
| 16_tool_rack | 1 | 1 | — | 1 | 7 | 16 | 6 s | 0.000 → 0.000 |
| 17_bag_hook | 3 | 1 | table, wall | 1 | 2 | 1 | 0 s | 0.000 → 0.000 |
| 18_keycap | 3 | 2 | height | 5 | 12 | 17 | 12 s | 0.007 → 0.021 |
| 19_tool_tray | 3 | 1 | slot_w, slot_l | 4 | 9 | 16 | 15 s | 0.003 → 0.029 |
| 20_strap_clip | 4 | 2 | strap, strap_t | 0 | 6 | 8 | 2 s | 0.000 → 0.000 |
| 22_carabiner | 2 | 1 | bar | 8 | 16 | 38 | 47 s | 0.006 / 0.005 → 0.023 / 0.024 |
| **all** | **47** | **22 (47 %)** | | | | | | |

**The target (≥ 80 %) is not met: 47 %.** The drafts alone (propose's
params) recover 10 of 47 (21 %); the cleanup adds 12. Every cleaned file
is fmt-clean and passes `check --references` where its draft did (the max
deviations above; a body over its `tol:` before stays as it was, since
only exact rewrites are offered there).

Why the rest is out of reach of a cleanup of these drafts: only 25 of the
47 values occur as a literal anywhere in the drafts (the ceiling of any
literal-to-param rewrite), and the cleanup finds 22 of them. The other 22
are not in the text:
- **sums and clearances**: `clearance`, `fit`, `shaft_fit`, `strap`
  (the opening is `strap + 2 * shop.clearance` = 26), `bit_af + fit`;
- **extents across slabs**: the bracket's `width` (24 = 9.75 + 0.25 + 4 +
  0.25 + 9.75), the knob's `h`, the keycap's `height`, the phone stand's
  `width` are the sum of a body's extrudes;
- **features `propose` does not draft** (phase 3b): the knob's `d` (the
  outline is 18 grooves, not a circle), its shaft (a D-hole across the
  slabs), the phone stand's `lean` and `phone_t` (a tilted slot drafted
  as an outline), the hex holder's `pitch` (a pattern of cells), the tray's
  slots (stadiums: two lines and two half arcs);
- coordinates that happen to be a param (`table`, `wall` of the bag hook
  are corners of the outline).
Reaching 80 % needs `propose` to recognise more features (cylinders and
their diameters, patterns with pitch, slots, a body's extent as one
extrude with cuts) rather than more cleanup detectors; this is listed as
follow-up in concept §7.

What changed during the benchmark:
- **outlines** (`rect`, `circle`): propose writes a rounded rect as four
  lines and four arcs and a circle as two half arcs, so their size never
  appears as a literal; recognising them as `rect at: size: round:` and
  `circle at: d:` added 3 recovered values (spacer `od`, keycap `size`,
  strap clip `wall`) and makes the drafts much shorter (22 entities in the
  enclosure, 8 in the tool rack);
- **feature-size**: a round value used once as a feature's size (`extrude
  by:`, `cylinder d:`, a radius as a diameter `d1 / 2`, `rect size:` and
  `round:`, `fillet r:`) becomes a param; this found the spacer's `h`, the
  tool rack's `shank` (circle `d:`), the cable clip's `t`;
- literals inside an expression (`d1 / 2`) are left alone: the first run
  made `d1 / 2` → `d2 / 2` … for 60 rounds;
- an unround coordinate repeated in several slab sketches is not made a
  param (it repeats because the profile does); `measured` takes only
  sizes. Before, the knob got 54 params, 36 of them groove coordinates
  marked "measured";
- the OCCT kernel under the memo kernel must not keep meshes
  (`set_keep_meshes(false)`): a comparison's fine mesh stayed on a cached
  shape and made the next signature differ, so exact rewrites showed as
  within-reference.

Where `symmetric` applies: the bracket's slabs are mirror pairs about xz
(`symmetric` is found), but the body is over its tolerance (1.577 mm, the
countersinks are TODOs), so the change can't be verified and is not
offered. Determinism: two `--apply all` runs on the keycap draft give the
same bytes.

### b) `flex` on the corpus

`makeshift flex examples/NAME.shift --json` for every example (each
numeric param ×0.9 and ×1.1, one at a time). Bodies are checked against
the unchanged file's solid count (the name tag's `letters` are 9 solids,
the carabiner's `frame` 2, by design). "Refs changed" counts the §8.1
stability warnings of a run (references whose face or edge count
changed). Nothing was fixed in the examples.

| Example | Params | Runs | Breaks | What breaks | Refs changed | Time (s) |
|---|---|---|---|---|---|---|
| 01_spacer | 2 | 4 | 0 | — | — | 0.0 |
| 02_calibration_cube | 3 | 6 | 0 | — | — | 0.6 |
| 03_shelf_bracket | 3 | 6 | 0 | — | — | 0.2 |
| 04_enclosure | 7 | 14 | 0 | — | — | 1.4 |
| 05_name_tag | 3 | 6 | 1 | `text_size` = 5.5mm (line 20: assertion failed: name is too long for the tag; lower text_size) | — | 0.5 |
| 06_knob | 7 | 14 | 1 | `grips` = 20 (line 33: chamfer d: 0.4 is too large for these edges (max ≈ 0.1mm)) | `grips` = 16 (2) | 4.9 |
| 07_gridfinity_bin | 5 | 9 | 0 | — | — | 2.4 |
| 08_cable_clip | 3 | 6 | 0 | — | — | 0.1 |
| 09_phone_stand | 4 | 8 | 0 | — | — | 0.2 |
| 10_hex_bit_holder | 6 | 12 | 0 | — | `cols` = 5 (1), `cols` = 7 (1), `rows` = 1 (1), `rows` = 3 (1) | 2.6 |
| 11_funnel | 5 | 10 | 0 | — | — | 0.0 |
| 12_wall_hook | 1 | 2 | 0 | — | — | 0.1 |
| 13_gridfinity_baseplate | 8 | 16 | 0 | — | — | 23.7 |
| 14_coaster | 2 | 4 | 0 | — | — | 1.1 |
| 15_bearing_block | 2 | 4 | 0 | — | — | 0.4 |
| 16_tool_rack | 2 | 4 | 0 | — | — | 0.2 |
| 17_bag_hook | 3 | 6 | 0 | — | — | 0.2 |
| 18_keycap | 3 | 6 | 0 | — | — | 0.3 |
| 19_tool_tray | 4 | 8 | 0 | — | — | 0.7 |
| 20_strap_clip | 4 | 8 | 0 | — | — | 0.1 |
| 21_motor_mount | 2 | 4 | 0 | — | — | 0.8 |
| 22_carabiner | 2 | 4 | 0 | — | — | 0.9 |
| 23_spring_carabiner | 2 | 4 | 0 | — | — | 1.4 |
| 24_climbing_hold | 9 | 18 | 2 | `floor_h` = 24.2mm (line 82: fillet r: 1.5mm is too large for these edges (max ≈ 1.2mm)); `scoop_w` = 50.6mm (line 82: fillet r: 1.5mm is too large for these edges (max ≈ 0.1mm)) | `width` = 90mm (1), `length` = 81mm (1), `scoop_r` = 26.4mm (1) | 9.5 |
| 25_rear_light_clamp | 22 | 44 | 1 | `rail_h` = 27mm (line 227: fillet r: 2mm is too large for these edges (max ≈ 1.2mm)) | — | 26.3 |

Totals: 114 params, 227 runs, 5 breaks in 5 examples. All five are real
limits of the design, not of `flex`:
- the knob's chamfer `d: 0.4` on the groove edges (line 33) has no room
  with 20 grips; with 16, `k.side` and `g.sides` name 2 faces fewer, as
  expected;
- the climbing hold's R 1.5 fillet (line 82) fails at `floor_h` = 24.2 mm
  and `scoop_w` = 50.6 mm, so its doc comments could say where it stops
  working;
- example 25's R 2 fillet (line 227) fails with `rail_h` = 27 mm;
- the name tag's `assert` (line 20) rejects a 5.5 mm text height: the
  file's own check, reported like any failing statement.

`flex` costs one evaluation per run through the memo kernel: under 1 s
for most examples, 24 s for the gridfinity baseplate (16 runs) and 26 s
for example 25 (44 runs).

## D4 measurement (2026-10-31)

Decision D4 (concept §8.1): should booleans merge coplanar faces and
collinear edges (`Kernel::unify`) by default? The user's decision was to
measure first and not change the default. The evaluator has an
**experimental** switch for it, `Options::unify` (`makeshift_eval::Unify`,
default `Off`; nothing in the CLI or the app sets it):
- `BodyBooleans`: unify after `join`, `subtract` and `intersect` (the D4
  option as written);
- `AllBooleans`: unify after every boolean a feature makes (a body's
  extrudes and primitives fused together, `cut`, `hole`, `pocket` …).

The measurement is an ignored test that evaluates every example with the
switch off and on, each on a fresh kernel:

```sh
cargo test -p makeshift-eval --release --test d4_unify -- --ignored --nocapture
```

Columns: "Booleans" counts the `join`/`subtract`/`intersect` statements;
"Faces" is the sum over the bodies with material; "Refs at end" are the
source's face and edge references resolved in their body's final shape
(`Outcome::refs`), changed when the set differs by geometry (each face's
area and centroid, each edge's length and midpoint, at 1e-3); "Refs at
use" are the §8.1 counts (`Outcome::ref_counts`: how many faces or edges
each reference, fillet and chamfer subjects included, named where it was
used), changed when the count differs; "Max volume Δ" is the largest
change of a body's volume. 10 s / 21 s for the two runs (release).

**`BodyBooleans`** (D4 as written):

| Example | Booleans | Faces (off → on) | Bodies changed | Refs at end changed | Refs at use changed | Failing statements | Max volume Δ (mm³) |
|---|---|---|---|---|---|---|---|
| 01_spacer | 0 | 4 → 4 | 0 / 1 | 0 / 1 | 0 / 1 | 0 | 0.000 |
| 02_calibration_cube | 0 | 62 → 62 | 0 / 1 | 0 / 3 | 0 / 3 | 0 | 0.000 |
| 03_shelf_bracket | 0 | 22 → 22 | 0 / 1 | 0 / 4 | 0 / 5 | 0 | 0.000 |
| 04_enclosure | 0 | 95 → 95 | 0 / 2 | 0 / 7 | 0 / 12 | 0 | 0.000 |
| 05_name_tag | 0 | 167 → 167 | 0 / 2 | 0 / 0 | 0 / 0 | 0 | 0.000 |
| 06_knob | 0 | 93 → 93 | 0 / 1 | 0 / 7 | 0 / 9 | 0 | 0.000 |
| 07_gridfinity_bin | 0 | 93 → 93 | 0 / 1 | 0 / 6 | 0 / 14 | 0 | 0.000 |
| 08_cable_clip | 0 | 14 → 14 | 0 / 1 | 0 / 1 | 0 / 1 | 0 | 0.000 |
| 09_phone_stand | 0 | 19 → 19 | 0 / 1 | 0 / 3 | 0 / 4 | 0 | 0.000 |
| 10_hex_bit_holder | 0 | 166 → 166 | 0 / 1 | 0 / 4 | 0 / 6 | 0 | 0.000 |
| 11_funnel | 0 | 6 → 6 | 0 / 1 | 0 / 0 | 0 / 0 | 0 | 0.000 |
| 12_wall_hook | 0 | 22 → 22 | 0 / 1 | 0 / 2 | 0 / 3 | 0 | 0.000 |
| 13_gridfinity_baseplate | 1 | 442 → 442 | 0 / 2 | 0 / 9 | 0 / 50 | 0 | 0.000 |
| 14_coaster | 0 | 144 → 144 | 0 / 2 | 0 / 4 | 0 / 5 | 0 | 0.000 |
| 15_bearing_block | 0 | 27 → 27 | 0 / 1 | 0 / 11 | 0 / 14 | 0 | 0.000 |
| 16_tool_rack | 0 | 23 → 23 | 0 / 1 | 0 / 2 | 0 / 3 | 0 | 0.000 |
| 17_bag_hook | 0 | 30 → 30 | 0 / 1 | 0 / 0 | 0 / 0 | 0 | 0.000 |
| 18_keycap | 0 | 38 → 38 | 0 / 1 | 0 / 4 | 0 / 5 | 0 | 0.000 |
| 19_tool_tray | 0 | 43 → 43 | 0 / 1 | 0 / 2 | 0 / 2 | 0 | 0.000 |
| 20_strap_clip | 0 | 18 → 18 | 0 / 1 | 0 / 0 | 0 / 0 | 0 | 0.000 |
| 21_motor_mount | 0 | 58 → 58 | 0 / 1 | 0 / 8 | 0 / 8 | 0 | 0.000 |
| 22_carabiner | 0 | 57 → 57 | 0 / 1 | 0 / 28 | 0 / 42 | 0 | 0.000 |
| 23_spring_carabiner | 0 | 55 → 55 | 0 / 1 | 0 / 33 | 0 / 53 | 0 | 0.000 |
| 24_climbing_hold | 1 | 54 → 53 | 1 / 2 | 2 / 8 | 1 / 11 | 0 | 0.004 |
| 25_rear_light_clamp | 4 | 189 → 189 | 0 / 5 | 0 / 32 | 0 / 39 | 0 | 0.000 |
| **all** | 6 | 1941 → 1940 | 1 / 34 | 2 / 179 | 1 / 290 | 0 | 0.004 |

**`AllBooleans`**:

| Example | Booleans | Faces (off → on) | Bodies changed | Refs at end changed | Refs at use changed | Failing statements | Max volume Δ (mm³) |
|---|---|---|---|---|---|---|---|
| 01_spacer | 0 | 4 → 4 | 0 / 1 | 0 / 1 | 0 / 1 | 0 | 0.000 |
| 02_calibration_cube | 0 | 62 → 62 | 0 / 1 | 0 / 3 | 0 / 3 | 0 | 0.000 |
| 03_shelf_bracket | 0 | 22 → 22 | 0 / 1 | 0 / 4 | 0 / 5 | 0 | 0.000 |
| 04_enclosure | 0 | 95 → 95 | 0 / 2 | 0 / 7 | 0 / 12 | 0 | 0.000 |
| 05_name_tag | 0 | 167 → 167 | 0 / 2 | 0 / 0 | 0 / 0 | 0 | 0.000 |
| 06_knob | 0 | 93 → 83 | 1 / 1 | 2 / 7 | 3 / 9 | 0 | 0.000 |
| 07_gridfinity_bin | 0 | 93 → 93 | 0 / 1 | 0 / 6 | 0 / 14 | 0 | 0.000 |
| 08_cable_clip | 0 | 14 → 14 | 0 / 1 | 0 / 1 | 0 / 1 | 0 | 0.000 |
| 09_phone_stand | 0 | 19 → 19 | 0 / 1 | 0 / 3 | 0 / 4 | 0 | 0.000 |
| 10_hex_bit_holder | 0 | 166 → 166 | 0 / 1 | 0 / 4 | 0 / 6 | 0 | 0.000 |
| 11_funnel | 0 | 6 → 6 | 0 / 1 | 0 / 0 | 0 / 0 | 0 | 0.000 |
| 12_wall_hook | 0 | 22 → 22 | 0 / 1 | 0 / 2 | 0 / 3 | 0 | 0.000 |
| 13_gridfinity_baseplate | 1 | — | — | — | — | line 62: extrude by: 1 failed: the result is not a valid solid (BRepCheck failed) | — |
| 14_coaster | 0 | 144 → 144 | 0 / 2 | 0 / 4 | 0 / 5 | 0 | 0.000 |
| 15_bearing_block | 0 | 27 → 19 | 1 / 1 | 2 / 11 | 2 / 14 | 0 | 0.000 |
| 16_tool_rack | 0 | 23 → 23 | 0 / 1 | 0 / 2 | 0 / 3 | 0 | 0.000 |
| 17_bag_hook | 0 | 30 → 30 | 0 / 1 | 0 / 0 | 0 / 0 | 0 | 0.000 |
| 18_keycap | 0 | 38 → 34 | 1 / 1 | 0 / 4 | 0 / 5 | 0 | 0.000 |
| 19_tool_tray | 0 | 43 → 43 | 0 / 1 | 0 / 2 | 0 / 2 | 0 | 0.000 |
| 20_strap_clip | 0 | 18 → 18 | 0 / 1 | 0 / 0 | 0 / 0 | 0 | 0.000 |
| 21_motor_mount | 0 | 58 → 58 | 0 / 1 | 0 / 8 | 1 / 8 | 0 | 0.000 |
| 22_carabiner | 0 | 57 → 57 | 0 / 1 | 0 / 28 | 0 / 42 | 0 | 0.000 |
| 23_spring_carabiner | 0 | 55 → 55 | 0 / 1 | 0 / 33 | 0 / 53 | 0 | 0.000 |
| 24_climbing_hold | 1 | 54 → 53 | 1 / 2 | 2 / 8 | 2 / 11 | 0 | 0.004 |
| 25_rear_light_clamp | 4 | 189 → 185 | 1 / 5 | 3 / 32 | 1 / 39 | 0 | 0.000 |
| **all** | 6 | 1499 → 1472 | 5 / 32 | 9 / 170 | 9 / 240 | 1 | 0.004 |

(The `AllBooleans` totals leave out example 13, which fails: the
gridfinity baseplate's last drafted extrude, line 62, is not a valid solid
after the faces before it were unified.)

What it says:
- The corpus barely uses body booleans: 6 statements in 3 examples.
  Unifying after them changes one body (the climbing hold, 54 → 53 faces),
  2 of 179 references at the end and 1 of 290 counts at use; nothing fails
  and volumes stay within 0.004 mm³ (the hold's sphere caps). The splits
  the light mount's log met came from a `subtract` of a helper body, a
  pattern the corpus has only in example 25 (where unify finds nothing to
  merge: 189 → 189).
- Unifying after **every** boolean reaches further (27 faces fewer in 5
  bodies: the knob's grooves, the bearing block's bores, the keycap's
  slabs, example 25), changes 9 of 170 references at the end and 9 of 240
  counts at use, and breaks one example (13: an extrude of a face after
  unify is not a valid solid).
- In both, references change only where faces were merged, which is the
  point; but a reference written against the split faces (an `edge(…)`
  between two of them, a face count) would silently name something else.
The default is unchanged; the decision is the user's.
