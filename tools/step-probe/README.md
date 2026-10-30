# step-probe (retired)

Four stand-alone OCCT programs (`faces`, `bbox`, `section`, `gap`) were used
to read a STEP reference while `examples/25_rear_light_clamp.shift` was
re-modelled (`docs/research/reverse-engineering-step.md`). They were retired
on 2026-10-30, when phase 1 of the reverse-engineering suite
(`docs/design/reverse-engineering.md` §7) made `makeshift` read STEP itself.
The sources are in git history (before the commit that retired them).

| Probe | Use instead |
|---|---|
| `faces FILE.stp [ROT_Y]` | `makeshift inspect FILE.stp [--frame 0,ROT_Y,0] --faces` (one line per face), or `--group` (grouped by type and parameters, coplanar splits merged); totals, validity and centre of mass are always printed, and with two solids the relations (shared planes, parallel faces, min distance, interference) |
| `bbox FILE.stp ROT_Y` | `makeshift inspect FILE.stp --solid N --frame 0,ROT_Y,0` (exact optimal bbox and size; `--frame auto` proposes the frame) |
| `section FILE.stp ROT_Y x\|y\|z OFFSET` | `makeshift section FILE.stp --frame 0,ROT_Y,0 --plane yz\|xz\|xy --at OFFSET` (closed loops of lines and arcs in the plane's sketch coordinates; `--svg`, `--png`, `--against`) |
| `gap FILE.stp [ROT_Y]` | `makeshift inspect FILE.stp --frame 0,ROT_Y,0 --nudge` (min distance with its points, common volume under ±0.04…1 mm moves along x and z) |
| comparing by hand | `makeshift compare MODEL.shift --body NAME --ref FILE.stp --solid N --ref-frame rx,ry,rz --ref-move x,y,z` |

Frames: the probes rotated about world Y by `ROT_Y` degrees (right-handed);
`--frame 0,ROT_Y,0` turns the same way (as `rotate by: (0, ROT_Y, 0)`).
A `--plane` is a sketch plane of spec §6.2 offset along its normal, so
the probe's `y OFFSET` (a cut normal to y) is `--plane xz --at -OFFSET`
(the `xz` normal is −y), `x OFFSET` is `--plane yz --at OFFSET` and
`z OFFSET` is `--plane xy --at OFFSET`.

One difference: `bbox` took its box from a triangulation
(`BRepBndLib::AddOptimal` with `useTriangulation`), which encloses the faces
with a margin of up to 0.003 mm per side: 22.006 mm across the light
mount's side faces, which lie exactly at y = ±11.000. `inspect` and
`measure` use the exact B-rep box (22.000).
