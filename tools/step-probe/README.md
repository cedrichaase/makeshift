# step-probe

Small OCCT command-line probes for reading a STEP file when re-modelling it as
`.shift`. They were written ad hoc for example 25 and are kept until the same
jobs exist in `makeshift` itself (see `docs/research/reverse-engineering-step.md`,
section 4). Each is one self-contained C++ file; none use makeshift code.

Build: `./build.sh` (OCCT under `/usr`, or `OCCT_DIR=...`); binaries go to `bin/`.

Run these on STEP files you did not write only after reading them as data:
they parse, they do not execute anything. Rotations are about world Y, in
degrees, positive as OCCT's `gp_Ax1` (counter-clockwise looking down the axis).

| Probe | Usage | What it prints |
|---|---|---|
| `faces` | `faces FILE.stp [x]` | per solid and for the whole shape: bbox, volume, area, solid/face/edge counts, validity, centre of mass; then one line per face: type, area, plane normal and offset `n.p`, cylinder radius / axis / location / CONVEX or CONCAVE / sweep angle, cone, torus, face bbox. Between two solids also the minimum distance and the common volume. The extra argument skips the per-solid dumps. Bboxes here are OCCT's cheap ones (slightly fat) |
| `faces_rot30` | same | the same, after a hard-coded rotation of -30 deg about Y into the tube-aligned frame. Edit the constant for another frame; this is the first thing to turn into a flag |
| `bbox` | `bbox FILE.stp ROT_Y_DEG` | the tight bbox (fine mesh + optimal box), size, volume, area and face count after rotating about Y. Use it to get the original's extents in a print pose, to compare with `makeshift measure` |
| `section` | `section FILE.stp ROT_Y_DEG x\|y\|z OFFSET` | a planar section as 2D lines and circle arcs (`L`, `C`, `T<n>` for anything else) with endpoints, centres and radii in the plane's two world axes. This is what sketch profiles were read from |
| `gap` | `gap FILE.stp` | for a two-solid file: the closest points between the solids and the common volume when one is nudged by +-0.04..1 mm along x and z (how much clearance, which way it grows) |

Reading a dump: concave cylinders are bores and fillets inside corners,
convex ones are rounds; a plane `n=(..) d=..` with the same `n`, `d` on both
bodies is a shared envelope face; equal `R` and axis on many faces is a
pattern or a mirror.
