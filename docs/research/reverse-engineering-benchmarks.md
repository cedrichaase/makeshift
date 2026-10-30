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
