# Manufacturing intent: requirements, processes, and traceable changes

Date: 2026-10-14. Status: **proposal**, not implemented. Nothing here is
normative until it moves into `docs/language/spec.md`. ADR 0006 records the
direction; this note is the detailed design and the strawman syntax.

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
(ASCII, the same way the language spells `deg`; `°C` could be an alias
but is not canonical).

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
- `param target = fdm options: [fdm, resin, laser]` works for variants.
  `if target.process == laser` gives explicit per-process geometry. This
  would need a target value to be a `param` option, which is TBD.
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

- **Format (recommendation): TOML**, one file per profile, so a makerspace
  can publish its set in a git repo and members can vendor it. A `.shift`
  subset would also work, but profiles have no geometry and gain nothing
  from it. *Open.*
- **Lookup:** `profiles/` next to the source first, then the user config
  directory. A user-level profile makes the file depend on the machine,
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
  explicitly (`fit: target.hole_fit`), not by a global setting.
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
2. **FDM rules and remedies + the laser process** (plate check, stock,
   kerf, SVG/DXF output). Proves the process interface early.
3. **Profiles:** machine/service files, 3MF slicer-config embedding,
   order sheet, `make --pin`.
4. **Resin, CNC router, services** (SLS/MJF, sheet cutting).
5. **New features remedies want:** `pocket … pattern:`, library
   `gusset` / `dogbone` / `teardrop` (after `use`).

## 11. Open questions (for the user)

1. **Profile format:** TOML (recommended) or a `.shift` subset?
2. **Fits:** do fastener print-fit variants (spec §10.2 [open]) become
   `target.hole_fit` and friends from profiles, so the fastener table
   stays ISO? (Recommended: yes.)
3. **Temperature spelling:** `degC`, or allow `°C` as canonical?
4. **`make` vs. `export`:** two statements (recommended), or `export …
   with: target`?
5. **Material table:** a bundled generic table plus per-profile
   overrides (recommended), or profiles only?
6. **Can a target be a `param` option** (`-D target=laser`), and does
   `if` on the process belong in v1?
