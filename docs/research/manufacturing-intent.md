# Manufacturing intent: requirements, processes, and traceable changes

Date: 2026-10-14. Status: **direction accepted** (ADR 0006, user decisions
2026-10-14, §11). **Phases 1–3 are implemented** and normative in
spec §16 (2026-10-14); see §10 for what they settled and how they differ
from the strawman below. The rest is still a strawman.

## 1. What we want

A `.shift` file should be able to say what a part has to **do**
("hold a 150 N shelf, live outdoors, be cheap") and what it is **made
with** ("the makerspace's Prusa", "the laser cutter", "a sheet-cutting
service"). From that, makeshift should:

1. **Derive the choices that don't change geometry** (material, print or
   cut settings) and say why, while every one of them stays overridable in
   the text.
2. **Check the geometry against the process** (minimum wall, overhangs,
   CNC inner corner radii, laser parts having to be flat plates) and report
   each requirement as met, violated, or unverified.
3. **Offer geometry changes as remedies** (thicker walls, a gusset, a
   fillet sized to the router bit, honeycomb pockets in a large plate), but
   only as **explicit rewrites of the text**. Each one is linked to the
   requirement it serves, so the code alone shows why it is there.
4. **Stay open to other processes.** FDM is first, but resin, laser
   cutting, CNC routing and manufacturing services (SLS/MJF, sheet
   cutting, CNC milling) have to fit the same model without changing the
   language.

## 2. Principles

- **P0: Everything here is optional** (user, 2026-10-14). Someone who
  only wants to model geometry never has to write engineering intent, and
  is never nudged to. Concretely:
  - A file with no requirement, `for:`, target or `make` is a plain
    geometry file. It parses, checks, renders and exports exactly as
    before: the same output bytes, no new diagnostics, no "consider adding
    a requirement" hints. The corpus in `examples/` stays as it is and acts
    as the regression test for this.
  - Each piece can be used on its own:
    - **Requirements without a target** report only what can be decided
      without a process. Everything else is "not checked: no target", and
      that line only appears in `check` because requirements exist.
    - **A target without requirements** gets the process rules and the
      process's default material and settings. Remedies link
      `for: target`.
    - **`for:` is never required.** Remedies write it, but hand-written
      code doesn't have to. It is only an error when it names something
      unknown or something that isn't a requirement or target.
  - **Process rules run only for bodies that have a `make`.** The print
    lints spec §14 plans (min wall, overhangs) become FDM rules, so they
    switch on with an `fdm` target and stay silent otherwise. `export`
    keeps working without a `make`.
  - **In the app**, the requirements and Fix panels stay out of the way
    until a file uses them. The load gesture is a tool you pick, not a
    prompt. The customizer is unaffected.
- **P1: Geometry never changes implicitly.** A requirement or a process
  never alters a body unless the text says so. A process may *derive*
  settings and materials, because those don't move faces. Any value that
  shapes geometry is a literal or an expression in the file. This keeps
  "text is the source of truth" (spec §1.1) and means that changing
  machines can't silently move a hole.
- **P2: Every geometry change shows its reason.** Any statement can carry
  `for: <requirement>`. The link is checked, it survives renames, and an
  orphaned link (the requirement was deleted) is a warning that offers to
  delete the statements it served.
- **P3: Requirements don't depend on the process; rules do.** Requirements
  describe the part (`load`, `environment`, `cost`). Processes interpret
  them (FDM: material, perimeters, orientation; laser: stock, kerf). The
  requirement vocabulary is closed and in the spec, so an LLM knows it.
  Each process module brings its own materials, rules, settings and
  outputs.
- **P4: Be honest about what is checked.** Design rules (minimum wall,
  inner radius ≥ tool radius) are checks. Strength is mostly *not* checked
  in v1. A load is `unverified` unless a rule can actually decide it, and
  the report lists what addresses it instead of claiming it holds.
- **P5: Deterministic.** Derivation is filter-then-rank over versioned
  tables with fixed tie-breaks. Machine and service profiles are declared
  inputs (like fonts and `svg` files, spec §1.7), and outputs record which
  profile they used.

## 3. The model in three layers

```
requirements  ──►  process target  ──►  outputs
(what it must do)   (how it's made)      (files, settings, order sheet)
       ▲                 │
       │   for: links    ▼
   geometry  ◄──── remedies (explicit rewrites, verified)
```

### 3.1 Requirements are values

Requirement commands produce values of type `requirement`. A body adopts
them in one of two ways:

- **In the body block**, a requirement command applies to the body, the
  same way a feature does, whether or not it is bound. Requirements that
  point at faces (`load … on:`) can only be written here, after the
  feature that makes the face.
- **At top level**, a requirement command just makes a value. A body
  adopts it with `require <value>`, the same pattern as a top-level
  sketch that a body uses with `extrude <sketch>`. This is how several
  bodies share `outdoor`, and how a library `def` supplies a standard set.

Strawman vocabulary (closed, spec-level):

| Command | Labels | Kind | Notes |
|---|---|---|---|
| `environment` | `indoor` / `outdoor` / `wet` / `submerged` | hard | `outdoor` implies UV + moisture |
| `temperature` | range `-20degC..60degC` | hard | service temperature, not print temperature |
| `chemical` | list: `oil` `fuel` `ipa` `acetone` `water` `cleaner` … | hard | |
| `contact` | `food` / `skin` / `potable_water` | hard | reports "material permits it"; makeshift can't certify a process |
| `load` | force, `on:` face(s), `dir:`, `duty: static\|cyclic\|impact` | mostly unverified | drives orientation, settings and remedy offers |
| `flex` | `on:`, `kind: snap\|hinge\|spring` | soft | picks tougher materials, warns about brittle ones |
| `accuracy` | `on:` faces, `tol:` | hard per process | e.g. bearing seats |
| `finish` | `on:` faces, `visible` / `smooth` | soft | picks orientation and process |
| `weight` | `max:` mass | hard | needs a density from the material table |
| `cost` | `low` / `any` | soft | |
| `quantity` | number | soft | changes service ranking (one-off vs. batch) |

**Hard** requirements filter: a material or process that fails one is
excluded. **Soft** ones rank. Preferences rank in the order they are
written, first is most important, so the order in the code is the
priority.

New units: force `N` `kN`, torque `Nm`, mass `g` `kg`, temperature `degC`
(decided 2026-10-14: ASCII, the same way the language spells `deg`, with
no `°C` alias).

### 3.2 `for:` links

- `for:` is a label every statement accepts: features, `param`, bindings,
  sketch blocks, entities, `hole`, and also `make` overrides. Its value is
  one requirement or a list of them. `for` is already a keyword, and a
  keyword followed by `:` is already a label (spec §2), so the grammar
  doesn't change.
- **Resolved after the whole file is evaluated.** That is the one
  exception to "bound before use" (spec §5), and it is allowed because a
  link is metadata, never a value. It lets `param wall = 5mm for:
  bracket.shelf` sit at the top of the file while `shelf` is a load
  written inside the body. In an expression, a requirement still has to be
  bound first.
- Requirements inside a body are reached from outside as
  `bracket.shelf`, like other names bound in a body.
- The formatter puts `for:` **last**, after the signature labels.
- Name resolution (`names.rs`) treats these as ordinary references, so
  renaming a requirement updates its links. `stmt_edit.rs` "delete
  dependants" also finds the statements that only exist for a
  requirement.
- **Checks:** a link to an unknown name is an error. A link to something
  that isn't a requirement is an error. A requirement that nothing links
  to and that the process can't verify gets an *info* line. A statement
  whose only link points at a removed requirement can't happen (that's an
  unknown-name error), but the app should offer "also delete the N
  statements that exist for it" when the user deletes a requirement.

What the code alone then tells a reader:

```
param wall = 5mm min: target.min_wall max: 8mm for: bracket.shelf
```

The value is a deliberate choice for the shelf load. Its lower bound comes
from the process. Neither fact lives in a comment that can drift.

### 3.3 Process targets

A process target is a top-level value, bound **before** the bodies so that
geometry can refer to it explicitly (`target.min_wall`, `target.kerf`,
`target.tool_r`, `target.hole_fit`):

```
target = fdm via: "makerspace/prusa-mk4"
# alternatives, swappable with -D target=… if it is a param:
# target = laser via: "makerspace/epilog" stock: plywood_4mm
# target = service via: "sendcutsend" process: laser stock: al5052_3mm
```

`make <body> with: <target>` (after the body, like `export`) asks for the
derivation, the checks and the outputs. It also takes overrides, which
win over derivation and can carry `for:` too:

```
make bracket with: target material: petg perimeters: 5 for: shelf
```

- `process` names and their labels belong to the process module, not the
  core grammar. The core only knows "a target is a process name plus
  labels". Spec §15.4's printer compensation becomes `target.xy_comp` /
  `target.hole_fit`, used only where the code asks for it (P1).
- **Targets can be `param` options** (decided 2026-10-14). Bind the
  candidates first, then choose with a param:

  ```
  printer = fdm via: "makerspace/prusa-mk4"
  cutter = laser via: "makerspace/epilog" stock: plywood_6mm
  param target = printer options: [printer, cutter]
  ```

  `-D target=cutter` and the customizer pick one.
  `if target.process == laser` writes explicit per-process geometry,
  and `target.process` is the process name. This extends spec §5's
  params: a param's options may be any value bound before it, compared by
  name. Today options are literals.
- Relationship to `export`: `export` stays the raw "write this body to
  this file". `make` writes whatever its process produces (a 3MF with
  settings, SVG/DXF for the laser, STEP plus an order sheet for a
  service). An `export` and a `make` of the same body can coexist.

### 3.4 Machine and service profiles

These are data, not models. A profile describes one machine or service:
the process, the build volume or bed, which materials or stock it has
(with datasheet values that override the generic table), the nozzle or
tool list, the minimum feature size, the kerf, the accepted upload
formats, and an optional price per gram or per area for rough cost
ranking.

- **Format: TOML** (decided 2026-10-14), one file per profile, so a
  makerspace can publish its set in a repository and members can vendor
  it. Quantities follow the language's unit rules: a bare number is mm
  (or deg), and any other unit is a string with a suffix (`"80degC"`,
  `"25EUR"` for prices). Examples are in §7.1.
- **Materials:** a generic material table is bundled and versioned with
  the language, like the fastener table (decided 2026-10-14). A profile
  lists which materials or stock it has, and can override their
  properties with its own datasheet values.
- **Lookup:** `profiles/` next to the source first, then the user config
  directory, then (2026-10-14, phase 3) the profiles bundled with
  makeshift, such as `creality/k1`. A user-level profile makes the file depend on the machine,
  so `check` notes when a project-local copy would be more reproducible.
  Outputs record the profile name and a content hash.
- **No network.** Fetching a service's current capabilities or a quote is
  something the user (or the app, at their request) does. The evaluator
  stays pure (spec §1.7).

## 4. Derivation (no geometry)

For each `make`:

1. Collect the body's requirements (adopted with `require`, written in the
   body, and from `def`s).
2. **Filter** the process's materials or stock by the hard requirements
   and the profile's availability (an enclosure for ASA/ABS, a hardened
   nozzle for CF fills, the stock thicknesses the laser has).
3. **Rank** what's left by the soft requirements in order, then by a fixed
   tie-break (the table order). Report the runners-up.
4. **Settings** come from the process module's rules (FDM: perimeters and
   infill from `load`, layer height from `finish`; laser: power and speed
   from the profile's stock entry).
5. **Overrides** in `make` replace derived values. The explanation still
   shows what would have been derived, and warns if an override breaks a
   hard requirement (`material: pla` with `environment outdoor`).

`check` output, roughly:

```
bracket → fdm (makerspace/prusa-mk4, profile 3f9a…)
  material   PETG (derived)
             outdoor: PLA excluded (UV, creep); 60degC: PLA excluded (Tg ≈ 60°C)
             cost low: PETG over ASA (ASA needs an enclosure; this profile has none)
             also possible: ASA, PC
  settings   perimeters 4, infill 30 % gyroid (for shelf), layer 0.2 mm
  outdoor    met (material)
  shelf      unverified: no strength estimate for this shape
             orientation: load runs along the layers as exported ✓
             addressed by: wall (line 9), fillet (line 20), gusset (line 21)
  cheap      ≈ 38 g PETG, ≈ €0.95 at the profile's price
```

**Pinning.** `makeshift make --pin FILE` writes the derived values into the
`make` statement as explicit labels. Pin when the result must not change
with a new material table or profile. The bundled material table is
versioned with the `makeshift 0.1` header, like the fastener table.

## 5. Checks and remedies (geometry)

Process modules provide **design rules**. A rule inspects the evaluated
body (through the `Kernel` trait: thickness sampling, inner corner radii,
overhang angles, planarity and constant thickness) and produces
diagnostics with spans. A rule can attach **remedies**: rewrites of the
source, built on ADR 0003's verified-rewrite machinery.

- A remedy is **verified**: the rewritten source parses, evaluates, passes
  BRepCheck, *and the rule it was offered for now passes*.
- Every remedy writes `for: <requirement>` on what it adds or changes. If
  the rule comes from the process rather than from a named requirement
  ("CNC inner corners need r ≥ tool r"), it links to the target instead:
  `for: target`. A requirement or a target is a valid link.
- Surfaced the same ways as intents: `makeshift remedies FILE [--json]
  [--apply ID]`, and in the app as a "Fix" list next to Simplify. LLMs
  call the same thing.
- A remedy that changes a literal (`wall` 4 → 5 mm) adds `for:`. The old
  value lives in git and the undo history, not in the file.

Remedy catalogue, first candidates:

| Process | Rule | Remedy (rewrite) |
|---|---|---|
| any | wall < process minimum | raise the param or literal, or write `min: target.min_wall` |
| FDM | `load` across layers in the exported orientation | change `export`/`make` `rotate:` (not geometry); otherwise a note |
| FDM | `load` on a leg with a sharp inner corner | fillet the corner (`r: wall`); add a gusset (sketch + extrude, or a library `gusset` def) |
| FDM | horizontal hole overhang | teardrop profile for the hole (needs `hole … style: teardrop`) |
| FDM | first-layer edges with `accuracy` | chamfer 0.4–0.6 mm (elephant foot) |
| FDM/SLS | large flat plate with `cost` or `weight` | hex pockets on the face (§5.1) |
| resin | closed void | `shell` + drain holes (`hole … for: target`) |
| resin | wall < 1.5 mm on a large flat area | thicken, or ribs (warping) |
| laser / waterjet / router 2D | body isn't a constant-thickness plate | not fixable automatically: an error naming the faces that break it |
| laser | thickness ≠ stock | set the extrude `by:` to `target.stock.thickness` |
| laser | fits (slots, tabs) | `fit: target.kerf`-aware offsets, explicitly |
| CNC router | inner vertical corner r < tool r | fillet r = `target.tool_r`; or dogbones (library def) where a square corner is needed for mating |
| CNC router/mill | undercut or pocket deeper than tool reach | error with faces; no auto-fix |
| sheet metal (service, later) | bend radius / flange length | needs a `bend` feature first |

### 5.1 New features remedies want

- `pocket <face> pattern: hex|grid|tri cell: rib: depth: margin:`, for
  lightening a plate. Today it can be written as a sketch with a `for`
  loop and a `cut`, so remedies can start with that and switch to the
  feature once it exists.
- `gusset`, `dogbone`, `teardrop` as standard-library `def`s once
  `use` exists (spec §15.5). Until then, remedies inline the sketch and
  extrude.

## 6. Processes worth supporting (makerspace and service reality)

| Process | Where | Geometry class | Typical outputs | Key rules |
|---|---|---|---|---|
| FDM | makerspace, home | any solid | 3MF + embedded slicer config (Prusa/Orca/Bambu flavours), STL | min wall ≈ 2–3 × nozzle, overhang, bridges, orientation vs. load, bed size |
| Resin (MSLA) | makerspace, home | any solid | STL/3MF (Chitubox, Lychee, PreForm import) | min wall, hollowing and drain, suction cups, supports on cosmetic faces |
| Laser cutter (CO₂, diode) | makerspace | plate, constant thickness = stock | SVG or DXF, colour or layer = cut / score / engrave | stock thickness, kerf, min web between cuts, bed size |
| CNC router (2.5D) | makerspace | plate + pockets from one or two faces | DXF + depths, STEP | inner r ≥ tool r, pocket depth vs. flute, stock, tabs (CAM, not geometry) |
| Vinyl / plotter | makerspace | 2D | SVG | min feature, weeding |
| SLS / MJF (nylon) | services | any solid | STL/3MF/STEP | min wall ≈ 0.8–1 mm, escape holes for hollows, no supports |
| Sheet laser / waterjet (+ bending) | services | plate (later: sheet metal) | DXF/STEP | min hole ≈ thickness, hole-to-edge distance, bend rules |
| CNC milling | services | 2.5D / 3-axis | STEP + drawing / order notes | inner radii, threads as callouts, tolerances |

Values are typical, not normative. The process modules should get them
from profiles, with generic defaults. The services' own design guides
(JLC3DP/JLCCNC, SendCutSend, Xometry, Craftcloud, PCBWay) need checking
per profile when profiles are written. This note didn't verify them.

**Order sheet.** For services, `make` writes a short
`<body>.order.md` next to the files: process, material/stock, quantity,
finish, any `accuracy` callouts with the faces they apply to, threads, and
the requirements with their status. That is the "description to upload"
that services ask for, generated from the same requirements.

The **extensibility test** is to build FDM *and* the laser early. They
share almost nothing (solid vs. plate, slicer vs. vector file, material vs.
stock), so if one process interface carries both, resin and CNC will fit.

## 7. Worked example: the shelf bracket

`examples/03_shelf_bracket.shift` already has the gusset and the fillet.
With intent, the reason for each is in the code:

```
makeshift 0.1

target = fdm via: "makerspace/prusa-mk4"

outdoor = environment outdoor
weather = temperature -20degC..60degC

## Material thickness of both legs
param wall = 5mm min: target.min_wall max: 8mm for: bracket.shelf
param width = 24mm
param leg = 50mm
param screw = m4

sketch profile on: xz
  foot = rect at: (0, 0) size: (leg, wall) anchor: bottom_left
  upright = rect at: (0, 0) size: (wall, leg) anchor: bottom_left

sketch gusset on: xz for: bracket.shelf
  rib = polyline points: [(wall, wall), (leg * 0.6, wall), (wall, leg * 0.6)] closed: true

body bracket
  require outdoor
  require weather
  cost low

  l = extrude profile by: width symmetric: true
  shelf = load 150N on: l.side(foot.top) dir: -z duty: static
  fillet edge(l.side(foot.top), l.side(upright.right)) r: wall for: shelf
  extrude gusset by: wall symmetric: true for: shelf

  sketch adjust on: l.side(foot.top)
    slot from: (leg - 18, 0) to: (leg - 8, 0) w: screw.clearance + target.hole_fit
  cut adjust depth: through

  hole screw
      at: [(-width / 4, leg - 12), (width / 4, leg - 12)]
      on: l.side(upright.left)
      style: countersink
      fit: target.hole_fit

make bracket with: target
```

Swap the first line for `target = laser via: "makerspace/epilog" stock:
plywood_6mm` and `check` reports that `bracket` isn't a plate (the gusset
and the L), names the faces, and offers nothing automatic. That's
correct: a laser-cut bracket is a different design (two plates with
finger joints), and the file should say so explicitly.

### 7.1 A complete small part, with its profiles

A shaft support for a 608 bearing (22 × 8 × 7 mm), held by two M4 screws,
printed at the makerspace.

**Geometry only.** This is today's language. Under P0 it keeps working
exactly like this, and nobody has to add anything:

```
makeshift 0.1

# Shaft support for a 608 bearing (22 × 8 × 7 mm), two M4 screws.

## Shaft axis above the mounting face
param shaft_h = 20mm
param wall = 5mm min: 2mm max: 10mm
param screw = m4

bearing_d = 22mm
bearing_w = 7mm

body block
  base = box size: (56, 14, 6)
  tower = box size: (bearing_d + 2 * wall, 14, shaft_h + bearing_d / 2 + wall)
  fillet edge(base.top, tower.left) + edge(base.top, tower.right) r: 3

  # Front face: u = +x, v = +z (spec §15.12 on the origin).
  sketch bore on: tower.front
    seat = circle at: (0, shaft_h) d: bearing_d
  b = cut bore depth: bearing_w
  hole 12mm at: b.end.center on: b.end

  hole screw at: [(-21, 0), (21, 0)] on: base.top

export block
```

**With intent.** The added lines are the target, the requirements, the
`for:` links and the explicit profile values. Every geometry difference
from the version above has a `for:`:

```
makeshift 0.1

# Shaft support for a 608 bearing (22 × 8 × 7 mm), two M4 screws.

printer = fdm via: "makerspace/prusa-mk4"

shop = environment indoor
warm = temperature 5degC..45degC

## Shaft axis above the mounting face
param shaft_h = 20mm
param wall = 5mm min: printer.min_wall max: 10mm for: block.radial
param screw = m4

bearing_d = 22mm
bearing_w = 7mm

body block
  require shop
  require warm
  cost low

  base = box size: (56, 14, 6)
  tower = box size: (bearing_d + 2 * wall, 14, shaft_h + bearing_d / 2 + wall)
  fillet edge(base.top, tower.left) + edge(base.top, tower.right) r: 3 for: radial

  # Front face: u = +x, v = +z (spec §15.12 on the origin).
  sketch bore on: tower.front
    seat = circle at: (0, shaft_h) d: bearing_d + printer.press_fit for: fit
  b = cut bore depth: bearing_w
  hole 12mm at: b.end.center on: b.end

  fit = accuracy on: b.side(seat) tol: 0.05mm
  radial = load 80N on: b.side(seat) dir: -z duty: cyclic

  hole screw at: [(-21, 0), (21, 0)] on: base.top fit: printer.hole_fit

make block with: printer
```

`fillet … for: radial` comes before `radial` is bound. That's allowed,
because `for:` links resolve after the whole file evaluates (§3.2).

**What `check` says:**

```
$ makeshift check bearing_block.shift
block → fdm (makerspace/prusa-mk4, profile 9c1e…)
  material   PLA (derived)
             shop, 5–45degC: PLA, PETG and ASA pass
             cost low: PLA (cheapest stocked, 25EUR/kg)
             also possible: PETG
  settings   perimeters 4, infill 25 % gyroid (for radial, cyclic), layer 0.2 mm
  shop       met (material)
  warm       met (PLA: 50degC > 45degC)
  radial     unverified: no strength estimate for this shape
             orientation: load presses across the layers as exported (compression) ✓
             addressed by: wall (line 12), fillet (line 25)
  fit        violated: this profile holds ±0.1mm in xy; required ±0.05mm
             options: relax tol:, or a target that holds it
             (profiles/makerspace/form3.toml: resin, ±0.05mm)
warning[fdm/overhang]: line 29: the top of the bearing seat overhangs up to 90°
  = 2 remedies: makeshift remedies bearing_block.shift
```

**What `remedies` offers, best first:**

```
$ makeshift remedies bearing_block.shift
1  fdm/overhang   teardrop the seat (geometry, line 29)
     -    seat = circle at: (0, shaft_h) d: bearing_d + printer.press_fit for: fit
     +    seat = teardrop at: (0, shaft_h) d: bearing_d + printer.press_fit angle: 45deg for: [fit, printer]
     verified: renders, valid, overhang ≤ 45°
2  fdm/overhang   print lying on its back (no geometry change)
     -make block with: printer
     +make block with: printer rotate: (-90, 0, 0)
     verified: overhang ≤ 45°; conflicts with radial: the load would then
     shear between layers, which ranks it second
```

`--apply 1` writes the first one. `teardrop` doesn't exist yet as a sketch
entity (§5.1). Until it does, the remedy writes the shape as a polyline
and an arc.

**The machine profile** (TOML). Quantities follow the language: a bare
number is mm or deg, and any other unit is a string with its suffix.

```toml
# profiles/makerspace/prusa-mk4.toml
[profile]
name = "Prusa MK4, bay 2"
kind = "machine"
process = "fdm"
contact = "3d-printing@makerspace.example"

[machine]
bed = [250, 210, 220]
nozzle = 0.4
enclosure = false
hardened_nozzle = false
xy_tolerance = 0.1

# Values a .shift file reads as target.<name>, only where it asks for them.
[values]
min_wall = 1.2          # three perimeters at 0.4
hole_fit = 0.2          # diametral, added by `fit: target.hole_fit`
press_fit = 0.05        # bearing seats, from the space's calibration print
max_overhang = 45

[[material]]
id = "pla"              # an entry of the bundled table
spool = "Prusament PLA, black"
price = "25EUR/kg"

[[material]]
id = "petg"
spool = "Prusament PETG, orange"
price = "28EUR/kg"
override = { temp_max = "75degC" }   # this blend's datasheet
```

**A laser cutter** at the same space provides stock instead of
materials:

```toml
# profiles/makerspace/epilog.toml
[profile]
name = "Epilog Fusion Edge 24"
kind = "machine"
process = "laser"

[machine]
bed = [610, 305]

[[stock]]
id = "plywood_6mm"      # `stock: plywood_6mm` in a target
material = "birch_plywood"
thickness = 6.2         # measured; nominal 6
kerf = 0.18             # target.kerf
sheet = [600, 300]
price = "4EUR/sheet"
settings = { power = 100, speed = 12, passes = 1 }   # copied into the job notes

[[stock]]
id = "acrylic_3mm"
material = "pmma"
thickness = 3
kerf = 0.12
sheet = [600, 300]
price = "9EUR/sheet"
settings = { power = 80, speed = 8, passes = 1 }
```

**A service** says what it accepts and how it prices. Makeshift never
fetches anything from it:

```toml
# profiles/services/example-sls.toml
[profile]
name = "Example SLS service"
kind = "service"
process = "sls"
upload = ["3mf", "step"]
order_sheet = true
url = "https://example.com/upload"   # shown to the user, never fetched

[values]
min_wall = 0.8
escape_hole_d = 3.5
xy_tolerance = 0.15

[[material]]
id = "pa12"
price = "0.35EUR/cm3"
finishes = ["raw", "dyed_black", "vapor_smoothed"]
```

**The bundled material table** ships with makeshift and is versioned with
the `makeshift 0.1` header. Each entry looks like this:

```toml
[[material]]
id = "petg"
name = "PETG"
processes = ["fdm"]
density = "1.27g/cm3"
temp_max = "70degC"            # continuous service, conservative
uv = "fair"                    # none | poor | fair | good
moisture = "good"
chemicals = { oil = "good", ipa = "good", acetone = "poor", water = "good" }
contact = ["food"]             # the material permits it; the print process may not
# Relative 1–5 scores, for ranking only, never shown as engineering values.
stiffness = 3
toughness = 4
ease = 4
needs = []                     # ["enclosure"] for ASA, ["hardened_nozzle"] for CF fills
```

Mechanical properties are scores, not MPa. Pretending to know a printed
part's modulus would go against P4. Real numbers can come later, along
with anything that actually computes with them.

## 8. Fit with what exists

- **ADR 0003 (intents):** remedies reuse the rewrite → verify → rank
  pipeline and the app panel pattern. Intents find what the literals
  *mean*; remedies find what the requirements *need*.
- **`names.rs` / `stmt_edit.rs`:** rename and "delete dependants" cover
  `for:` links almost for free.
- **`provenance.rs`:** the face table can carry "this face exists for
  `shelf`", so the viewport can tint everything a requirement added.
- **Spec §14 print lints** (min wall, 45° overhang) become the first FDM
  rules, now with a source for the thresholds.
- **Spec §15.4 (printer compensation)** is answered by target values used
  explicitly (`fit: target.hole_fit`), not by a global setting. The same
  goes for the §10.2 print-fit variants: the fastener table stays nominal
  ISO, and allowances come from the profile (decided 2026-10-14).
- **GUI (design doc):** a load is a gesture: pick a face, drag an arrow,
  type the force, and it writes `load … on: … dir:`. This works with
  Apple Pencil. The requirements panel lists statuses. Selecting one
  highlights its `for:` statements in the code and their faces in the
  viewport.
- **Implementation home:** a new kernel-independent crate
  (`makeshift-make`?) with the process trait (accepts, materials, rules,
  remedies, settings, outputs). Geometry queries go through `Kernel`,
  and kernel types stay behind it.

## 9. Non-goals (v1)

- FEA or any strength number presented as a guarantee.
- Changing geometry without a rewrite in the text.
- Replacing the slicer or CAM: we hand over settings and files.
- Live quotes or network calls from the evaluator.

## 10. Phasing

1. **Language core:** requirement values, `require`, `for:` (resolved after
   evaluation, renamed with the requirement, formatted last), units `N`
   `degC` `g`, statuses in `check`. The `fdm` process with a bundled
   material table, derivation and explanation. No output changes.
   **Done 2026-10-14** (spec §16, crate `makeshift-make`). Settled on
   the way: `temperature min: max:` instead of a range subject (a subject
   can't start with `-`); one chemical per `chemical` statement; force,
   mass and temperature have no default unit; vocabulary words
   (`indoor`, `cyclic`, `petg`) are words only in their command's
   position; `via:` is unsupported until phase 3, so `fdm` takes the
   machine values as labels; a violated requirement is a warning; soft
   requirements that lose to an earlier one are "traded off". `make`
   writes no files yet, and `check` evaluates only files that use intent.
2. **FDM rules and remedies + the laser process** (plate check, stock,
   kerf, SVG/DXF output). Proves the process interface early.
   **Done 2026-10-14** (spec §16.3–§16.6). Settled on the way:
   - Rules work on the **mesh** in the made orientation, handed to
     `makeshift-make` as plain data with each face's generator reference,
     so the crate stays kernel-free. Wall thickness is ray-cast from
     points on every face (BVH); hits closer than 0.05mm are tessellation
     slivers at tangent edges and are passed through.
   - **Bridges:** a hole's ceiling is bridged up to `max_bridge` across
     its axis; a flat ceiling only where walls go down on both sides
     within `max_bridge` (a cantilever is never a bridge). The first
     try, the narrower side of the ceiling's bounding box, let a T's
     wings through.
   - The process interface carries both processes: `derive` gets the
     shape and returns `checks` with findings and a `Fix` kind;
     `outputs` / `write` name and write files; `make_labels` says which
     overrides apply. Stock is ranked by the same code as materials
     (each stock is a material of its own in the table).
   - **The laser picks stock by the plate's thickness first.** Kerf is
     never compensated in the output (P1): fits write `cutter.kerf`.
   - Remedies: thicken (literal or param, rounded up to 0.1mm),
     orient (`make … rotate:`, which phase 1 didn't have), thickness
     (`cutter.thickness`). Teardrops and chamfers wait for phase 5's
     features; the note's §7.1 remedy 1 is not offered yet (teardrops
     came with phase 5; chamfers still wait).
   - Value bindings needed `for:` for the thickness remedy
     (`t = cutter.thickness for: cutter`): a grammar fix.
   - Not yet: the app's Fix panel (the CLI and `--json` are there; it came 2026-10-14), arcs
     in SVG/DXF (circles are written as polylines at the render
     tolerance), engraving and scoring.
3. **Profiles:** machine/service files, 3MF slicer-config embedding,
   order sheet, `make --pin`.
   **Done 2026-10-14** (spec §16.7). Settled on the way:
   - Lookup: `profiles/<id>.toml` next to the source, then the user's
     directory (`$MAKESHIFT_PROFILES`, else the XDG config directory),
     then the profiles bundled with makeshift, versioned with the
     language like the material table. Ids are quoted, `/`-separated.
   - The target's labels win over its profile; `materials:` and `stock:`
     narrow what the profile has.
   - `[values]` is open: any key besides the built-in ones is a value of
     the target's own (`printer.snap_clearance`), for fits a makerspace
     has measured.
   - The 3MF carries **per-object** settings for PrusaSlicer
     (`Slic3r_PE_model.config`) and OrcaSlicer / Bambu Studio
     (`model_settings.config`), not a project config: a slicer fills every
     key a project config leaves out with its default, so a partial one
     would replace the user's printer preset. Nozzle and filament are
     preset settings, so the profile's preset names go on the order
     sheet. Checked against the slicers' 3MF readers, not by opening the
     files in the apps.
   - The order sheet is written only when the profile asks
     (`order_sheet = true`); it is for a machine someone else runs.
   - `make --pin` verifies: it writes nothing unless the pinned source
     derives the same material and settings. It pins choices, not
     machine values.
   - The content hash is FNV-1a 64, to tell versions apart, not for
     security.
   - Material and stock words accept any unbound name in their position,
     so a profile's own materials (`pla_cf`) can be named; the target
     checks them.
   - **Creality K1** is bundled at the user's request (`creality/k1`),
     from Creality's spec page and OrcaSlicer's Creality profiles
     (checked 2026-10-14). It sets `hardened_nozzle = false`: the 2023 K1
     shipped a copper-alloy nozzle, though Creality's table now says
     hardened steel. A K1 with a hardened nozzle sets it in a project copy.
   - Not yet: service profiles (phase 4), a printer preset selection or
     project config in the 3MF, ranking `cost low` by profile prices, the
     profile hash in the 3MF (the order sheet and SVG/DXF record it), the
     app searching the user's profile directory, the app's Fix panel (came 2026-10-14).
   - **2026-10-16: presets in the 3MF for OrcaSlicer.** Reading 2.4.2's
     `PresetCollection::load_external_preset` showed the claim above
     holds for PrusaSlicer but not for Orca: for a `*_settings_id` that
     names a system preset, Orca overwrites every key outside that
     slot's `different_settings_to_system` list with the system
     preset's value. So a minimal `project_settings.config` (the three
     ids, `filament_colour` as long as `filament_settings_id`, which
     sets the filament count, an empty different-settings list and
     `curr_bed_type`) selects the presets unmodified. The
     `Application` tag must not contain "PrusaSlicer" (Orca would read
     it as a Prusa 3MF and drop the config). Don't fake a Bambu/Orca
     tag either, which turns on version migrations. User presets aren't
     system presets and come up modified, and so do unknown names. The
     bundled K1 filament names were wrong (`Generic PLA @Creality`; the
     real ones are `Creality Generic PLA` …). Orca's CLI slices with
     defaults instead of loading presets, so this was checked by
     reading the source, not by opening a file in the GUI.
4. **Resin, CNC router, services** (SLS/MJF, sheet cutting).
   **Done 2026-10-14** (spec §16.8). Settled on the way:
   - The new processes share one **generic configure path**
     (`Configure`): the target starts from its profile or generic
     values, and each label is converted by its kind and set over them.
     `fdm` and `laser` keep their own label code.
   - **Services wrap a process:** a service profile is a machine profile
     of one process plus `[service]`, and `service via:` builds that
     process's target from it and wraps it, adding the upload formats,
     `finish:` and the order sheet's rows. One profile is one process;
     its `process` is `target.process`. A service profile on a process
     command, and a machine profile on `service`, are errors.
   - **Kerf is compensated by services** that say so
     (`kerf_compensated`, laser only: a router has no kerf): the files are the
     part at its nominal size and `target.kerf` is 0. A makerspace laser
     still never compensates (P1).
   - **Resin writes STL**, and its settings go in the report and the
     order sheet: no resin slicer (Chitubox, Lychee, PrusaSlicer SLA,
     UVtools) reads settings embedded in a file. **Exposure is never
     derived**: it depends on the resin, its colour and the printer, so
     it comes from the resin's own slicer profile.
   - **Router outputs:** the SVG and DXF have one layer per operation
     and depth, `POCKET_<d>mm` and `PROFILE_THROUGH_<t>mm`; the SVG fills
     pockets grey by depth as Easel reads them (no evenodd, so a floor's
     holes are wound the other way), and the STEP is for CAM that reads
     floors from the solid (Fusion). There is no universal depth
     convention: Carbide Create, VCarve and Fusion keep the layers, and
     depths are set per toolpath by hand.
   - **Corners are measured on slices** through the middle of each band
     between the bottom, the floors and the top, so a fillet's or a
     floor's edges don't count as corners. Corner findings are
     **uncapped**, so one remedy (a fillet of `tool_r` on all sharp
     corners, or a raised fillet radius) fixes them all.
   - **Generic service profiles** (`generic/sls-pa12`,
     `generic/mjf-pa12`, `generic/sheet-metal`) carry what the design
     guides of JLC3DP, Xometry, Protolabs, Shapeways, SendCutSend,
     Ponoko and OSH Cut agree on, and **no prices**: they change, and a
     project copy adds its quote. Sheet metal has no bundled stock, so a
     plain `laser` target never offers it.
   - **Voids** (resin drain, powder escape) are the connected parts of
     the surface that enclose a negative volume: their normals point
     into the cavity.
   - Not yet: resin cupping and peel suction (a hollow open toward the
     vat), remedies for drain or escape holes and for slots, floor webs
     under router pockets, tabs (CAM's job), dogbones (phase 5), several
     processes in one service profile, prices in the bundled service
     profiles, the app's Fix panel (came 2026-10-14). Laser, router and powder profiles
     ignore a `[slicer]` table, which resin's reject.
5. **New features remedies want:** `pocket … pattern:`, library
   `gusset` / `dogbone` / `teardrop` (after `use`).
   **Done 2026-10-14** (spec §6.3, §7.1, §16.6). Settled on the way:
   - **Built in, not library `def`s:** `use` is still open (spec §15.5,
     the user's to decide), and remedies need the features now. The names
     stay if a library comes.
   - `teardrop` is a sketch entity (a circle with a point, `tip:`
     `angle:` `cap:`), not a `hole` style: holes printed on their side are
     mostly drawn in sketches, and the remedy rewrites the `circle`
     statement in place, keeping its size and its name.
   - `pocket` cuts **whole cells only**, each `margin` from every edge of
     the face: no slivers to print or mill, at the cost of an uneven border.
     The pattern is centred on the face's bounds, so it doesn't jump when
     the face grows on one side only.
   - `dogbone` puts the relief on the corner's bisector (the classic
     dogbone); T-bones (relief along one face) wait.
   - `gusset` legs follow the two faces, so it works on corners that
     aren't square.
   - Remedies: the overhang of a sideways hole → `teardrop` (ranked
     before turning the part, which changes the loads' relation to the
     layers); a router's sharp corners → `dogbone` as the last
     alternative to filleting.
   - Not yet: remedies that write `pocket` (for `weight`/`cost`) or
     `gusset` (for a `load`): no rule fails for them, strength is
     unverified (P4); T-bones; `hole … style: teardrop` for fastener
     holes; teardrops in the app's sketch tools.
6. **Closing the gaps** (2026-10-15, spec §7.1, §16.5, §16.6): the app's
   Fix panel; `shell` without `open:` as a closed hollow (it was a
   no-op); `hole … tip:` (a label, not a `style:`, so a `tap` hole can be
   a teardrop too); `resin/cup` (floors walled in on every side and open
   upwards, at least 25mm²: the film is above the cured layer, so the
   suction is in hollows facing up as the slicer shows the part); remedies
   for closed voids (drain/escape holes from the face lowest as made) and
   for a violated `weight` (hex pockets, verified by the requirement
   becoming met: a remedy can now answer a requirement, not only a rule).
   Not yet: `gusset` remedies, T-bones, venting a resin cup with a hole,
   the Fix panel grouping two findings of one rule on one body apart.
7. **Strength estimates** (2026-10-16, ADR 0007, spec §16.9). This is the
   "later" of §7, with numbers that compute:
   - `load … held:` faces;
   - cuts in equilibrium with beam theory across them, corner factors,
     FDM layers and infill, and safety factors by duty;
   - MPa strengths in the material table;
   - the `estimated` status and the `strength` rule;
   - remedies: fillet, gusset, thicker section, turn.

   P4 holds in its spirit: every figure says "about", and the status
   isn't `met`. The app's Teardrop sketch tool came with it.

## 11. Decisions (user, 2026-10-14)

1. **Optional throughout:** see P0.
2. **Profile format:** TOML.
3. **Fits:** print allowances come from the profile (`target.hole_fit`
   and similar), used explicitly. The fastener table stays nominal ISO.
   This replaces the print-fit variants proposed for spec §10.2.
4. **Temperature unit:** `degC`, with no `°C` alias.
5. **`make` and `export`** stay two statements.
6. **Materials:** a bundled generic table plus per-profile availability
   and overrides.
7. **Targets as `param` options:** yes, including `if target.process == …`
   (§3.3).
8. **Bundled printer profile** (phase 3): include the Creality K1.

Still open: everything the strawman leaves loose, settled when each phase
moves into the spec. That includes exact requirement labels, the process
module interface, the profile schema, and the remedy ranking.
