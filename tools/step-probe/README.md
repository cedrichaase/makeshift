# step-probe

Small OCCT command-line probes for reading a STEP file when re-modelling it
as `.shift`. They were written for `examples/25_rear_light_clamp.shift`.

**This is a stopgap.** makeshift cannot load or inspect STEP yet; these
probes exist until it can (`makeshift step-info`, `compare`, `section` and
the other items in `docs/research/reverse-engineering-step.md`, section 4).
They use no makeshift code and are not part of the workspace build or its
tests. Each probe is one self-contained C++ file.

## Build

```sh
tools/step-probe/build.sh                                         # Linux: OCCT under /usr (Arch's opencascade)
OCCT_DIR=/opt/homebrew/opt/opencascade tools/step-probe/build.sh  # macOS: Homebrew's opencascade
```

`build.sh` compiles each probe with `${CXX:-c++} -std=c++17` against
`$OCCT_DIR/include/opencascade` and `$OCCT_DIR/lib` (OCCT 7.9; tested on
Linux). The binaries go to `tools/step-probe/bin/`, which git ignores.

## Probes

The probes only parse the STEP file; they execute nothing in it. Read STEP
files you didn't write as data anyway. Rotations are about world Y, in
degrees, right-handed about +Y (OCCT's `gp_Ax1`). makeshift's
`rotate by: (0, a, 0)` turns the same way, so a body rotated by `a` in
`.shift` compares with a probe run at the same angle plus the rotation
that took the STEP into the model's frame.

| Probe | Usage | What it prints |
|---|---|---|
| `faces` | `faces FILE.stp [ROT_Y_DEG [x]]` | For the whole shape, then each solid: tight bbox, volume, area, solid/shell/face/edge counts, validity, centre of mass. Then one line per face: type, area, plane normal and offset `d = n·p`, cylinder radius / axis / location / CONVEX or CONCAVE / sweep, cone, torus, and the face's bbox. With exactly two solids, also their minimum distance and common volume. A third argument (any text) skips the per-solid dumps, which repeat the whole shape's faces for a one-solid file |
| `bbox` | `bbox FILE.stp ROT_Y_DEG` | The tight bbox (fine mesh, `BRepBndLib::AddOptimal`), size, volume, area and face count after the rotation. Use it to get a reference's extents in a print pose and compare them with `makeshift measure` |
| `section` | `section FILE.stp ROT_Y_DEG x\|y\|z OFFSET` | A planar section through the rotated shape, as 2D lines (`L`, start, end, length) and circular arcs (`C`, start, end, centre, radius, mid point); other curves as `T<type>` with end and mid points. Coordinates are the plane's other two world axes. Edges come unordered. Sketch profiles were transcribed from this |
| `gap` | `gap FILE.stp [ROT_Y_DEG]` | For a file with two solids: the closest point pairs, then the common volume when the second solid is nudged by ±0.04 to 1 mm along x and along z of the rotated frame (how much clearance there is, and which way it closes) |

Reading a face dump: concave cylinders are bores and inside-corner fillets,
convex ones are rounds; a plane with the same `n` and `d` on two bodies is
a shared envelope face; the same radius and axis on several faces is a
pattern or a mirror image. Normals decode into angles by hand: `n = (0.022
0 -1.000)` is a face tilted by atan(0.022) = 1.27° from square.
