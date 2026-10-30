# Example corpus

Real maker parts written against [spec v0.1](../docs/language/spec.md).
They stress-test the language design, they are the golden tests for the
parser, formatter and evaluator, and they all render
(`makeshift render examples/01_spacer.shift -o spacer.3mf`).

All files parse, check and are fmt-clean:

```
makeshift check examples
makeshift fmt --check examples
```

(`tools/shiftcheck.py` is superseded and doesn't know the §16 units.)

| File | Part | Language features exercised |
|---|---|---|
| `01_spacer` | M3 spacer | the minimum: param, primitive, fastener hole |
| `02_calibration_cube` | calibration cube | sketches on primitive faces, face frames, text, blind cuts |
| `03_shelf_bracket` | L bracket with gusset | union of overlapping rects, generator-named faces, fillet on a shared edge, slots, countersinks, continuation lines |
| `04_enclosure` | PCB enclosure and lid | derived values, `def` macro, `for` over `grid()`, shell, heat-set inserts, two bodies |
| `05_name_tag` | two-colour keyring | string params, text, containment holes, offset plane, `assert` on sketch bounds, multi-body 3MF |
| `06_knob` | D-shaft knob | `polar()`, through-cuts on a datum plane, region arithmetic (`intersect`), mirrored bottom-face frame |
| `07_gridfinity_bin` | gridfinity bin | macro with its own sketch, **extruding faces directly with draft**, `grid()` centred on a face, `if` blocks |
| `08_cable_clip` | snap-on cable clip | region arithmetic (`ring + tab - bore - mouth`), faces of partially consumed entities |
| `09_phone_stand` | phone stand | **constrained sketch with `~` hints**, fully constrained (12 unknowns, 12 constraints) |
| `10_hex_bit_holder` | 1/4" bit holder | inch units, polygon across flats, broadcasting `at:`, `edge()` on sets |
| `11_funnel` | funnel | `revolve`, multi-line lists, export orientation |
| `12_wall_hook` | single or double hook | `if … then … else`, `mirror`, placing primitives at a face centre |
| `13_gridfinity_baseplate` | gridfinity baseplate | a helper body subtracted from another, a macro with `if`/`else` and a nested `for`, drafted extrusions that overshoot on purpose, region arithmetic on list elements, filleting edges between two generator-named face sets |
| `14_coaster` | coaster and plaque with an emblem | `svg` import (`emblem.svg`) in sketches on faces, scaled with `w:`, engraved with `cut` and raised with `extrude` |
| `15_bearing_block` | 608 bearing block | manufacturing intent (§16): requirements, `require`, `for:` links before and after their requirement, an `fdm` target's values in geometry, `make` with a print orientation from `makeshift remedies` |
| `16_tool_rack` | laser-cut screwdriver rack | a `laser` target (§16.3): stock, the plate thickness from `cutter.thickness`, `for:` on a value binding, a kerf-aware press fit; `make` writes SVG and DXF |
| `17_bag_hook` | bag hook for a table edge | a machine profile (`fdm via: "creality/k1"`, bundled, §16.7): the materials, bed and `printer.hole_fit` / `printer.min_wall` come from the profile; a closed `polyline` side profile printed lying flat; `make` writes a 3MF with the slicer settings |
| `18_keycap` | 1u MX keycap in resin | a `resin` target with a bundled profile (`resin via: "elegoo/saturn-4-ultra-16k"`, §16.8), `finish smooth` for a finer layer, a shelled cap with `min: printer.min_wall`, a cross socket widened by `printer.hole_fit`; `make` writes an STL |
| `19_tool_tray` | chisel tray milled from plywood | a `cnc_router` target (§16.8) with stock, the plate thickness from `router.thickness`, pockets at a depth with corners rounded to `router.tool_r`, a through hole; `make` writes SVG, DXF with depth layers, and STEP |
| `20_strap_clip` | strap keeper ordered in SLS nylon | a service profile (`service via: "generic/sls-pa12"`, §16.8): the wall's `min:` and the clearance come from the service, `quantity`, `make … finish: dyed_black`; `make` writes the service's uploads and an order sheet |
| `21_motor_mount` | NEMA 17 motor bracket | the features remedies write (§6.3, §7.1): `gusset` in the inner corner, a `teardrop` boss hole that prints on its side, hex `pocket`s lightening the base, each linked with `for:` |
| `22_carabiner` | carabiner for 5 kN, in nylon, gate printed in place | a part sized by its strength estimate (§16.9): `load 5kN … held:` on two segments of a rounded `polyline`; `bear` joints where the gate's knuckle and notch take the load; the frame an `offset` of the opening; arcs about the hinge from `intersect` of regions; fillets linked to the load with `for:`; `make … infill: 100` |
| `23_spring_carabiner` | carabiner for 1 kN whose gate is a printed spring | a leaf that is both hinge and spring, with a `flex … kind: spring` requirement; a `bear` joint at the keylock nose so the leaf shares the pull (§16.9); fillets linked to the spring and to the load |
| `24_climbing_hold` | bolt-on climbing jug, 100 x 90 x 58mm, in PETG | a drafted extrusion with its top rim filleted; a blind `cut` of a circle sketched on an offset `yz` plane makes the scoop, whose lip overhangs; a helper body `subtract`ed for the M10 hole and head recess (explicit sizes, M10 is not in §10.2); `load 1kN … held:` on the scoop wall and the back (§16.9) with `for:` on the height |

## What writing the corpus changed in the spec

- **Region arithmetic** (§6.4). The containment rule can't express a
  D-shaft hole or a C-clip.
- **Profiles can be planar faces** (§7). The gridfinity foot is three
  stacked face extrusions. This is also the text form of Shapr3D's
  push/pull.
- **Cut direction on datum planes** (§7). Ambiguous without a rule.
- **vec members, face `.center`, `.bounds`** (§4).
- **`angle()` is undirected** (§6.5). Otherwise the phone stand's constraint
  depends on which way a line was drawn.
- **List line-breaking rule** (§12.6), from the funnel.
- New open questions §15.11–13.
