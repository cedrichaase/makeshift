# 0006 — Manufacturing intent: requirements, process targets, `for:` links

- Status: accepted. Phase 1 (language core and `fdm` derivation),
  phase 2 (design rules, remedies, the `laser` process, `make` outputs),
  phase 3 (machine profiles, 3MF slicer settings, order sheets,
  `make --pin`) and phase 4 (the `resin`, `cnc_router`, `sls` and `mjf`
  processes, service profiles) are implemented and specified in spec §16
  (2026-10-14), and phase 5 (`teardrop`, `pocket`, `dogbone`, `gusset`
  as built-in features, spec §6.3, §7.1, and the remedies that write
  them) too (2026-10-14). Item 6 is amended by ADR 0007 (2026-10-16):
  a load with `held:` gets a strength estimate.
- Date: 2026-10-14

## Context

A `.shift` file describes shape, but not what the part has to withstand
or how it will be made. Those decide the material, the print or cut
settings, and often the geometry: a thicker wall, a gusset, a fillet sized
to a router bit, honeycomb pockets to save material. Today that knowledge
lives in the maker's head or in comments that drift.

Makers also use more than FDM: the makerspace has resin printers, laser
cutters and CNC routers, and services take SLS/MJF, sheet cutting and CNC
milling orders. The design has to stay open to all of them.

The user wants intent to be formulated and choices derived from it, while
staying configurable. Every geometry change must be explicit in the code,
with its reason visible there.

## Decision

Details, strawman syntax and a worked example with profiles (§7.1) are in
`docs/research/manufacturing-intent.md`.

0. **All of it is optional.** A file without requirements, `for:`,
   targets or `make` is a plain geometry file. It behaves exactly as
   before (the same output bytes, no new diagnostics) and is never nudged
   to add intent. Process rules, including the planned §14 print lints,
   run only for bodies that have a `make`.
1. **Requirements are values** from a closed, spec-level vocabulary
   (`environment`, `temperature`, `chemical`, `contact`, `load`, `flex`,
   `accuracy`, `finish`, `weight`, `cost`, `quantity`). Hard ones filter,
   soft ones rank in the order they are written. A body adopts them in its
   block, or with `require <value>` for shared ones.
2. **`for: <requirement>` is a label on any statement.** It is checked,
   renamed with the requirement, and resolved after the whole file
   evaluates, so it is metadata and never a value. It is how the code says
   why a statement exists.
3. **Process targets are values** (`target = fdm via: "…"`), bound before
   the bodies so geometry can use target values explicitly (`fit:
   target.hole_fit`, `min: target.min_wall`). `make <body> with: target`
   derives, checks and writes the process's outputs, and takes overrides.
   Process names and their labels come from process modules, not from the
   core grammar.
4. **Geometry never changes implicitly.** Processes may derive non-geometric
   choices (material, settings), with explanations, overridable and
   pinnable. Geometry changes are **remedies**: verified rewrites, using
   ADR 0003's machinery, that carry `for:`.
5. **Machine and service profiles are declared data inputs** (TOML),
   found next to the source first. No network access from the
   evaluator.
6. **Honest statuses:** each requirement is met, violated or unverified.
   Strength is unverified in v1 unless a rule can decide it. *(ADR 0007,
   2026-10-16: a load with `held:` is estimated, and the estimate's
   status is `estimated`, not met.)*
7. FDM and the laser cutter are built first, together, to prove the
   process interface on two very different processes.

## Consequences

- Answers spec §15.4 (printer compensation) with explicit target values,
  and gives the §14 print lints a source for their thresholds.
- New units (`N`, `degC`, `g`) and a new crate for process modules.
- `for:` is the one name that can be used before it is bound. That
  exception is limited to a label that carries no value.
- Derivation results depend on versioned tables and profiles, so outputs
  record the profile hash, and `make --pin` exists for files that must not
  drift.

## Settled by the user (2026-10-14)

- Profiles are TOML. Quantities follow the language's unit rules: a bare
  number is mm or deg, and any other unit is a string with its suffix.
- Print allowances come from the profile and are used explicitly
  (`fit: target.hole_fit`). The fastener table stays nominal ISO, which
  replaces the §10.2 print-fit variants.
- Temperatures are written `degC`, with no `°C` alias.
- `make` and `export` stay separate statements.
- A generic material table is bundled with makeshift, and profiles add
  availability and overrides.
- A target can be a `param` option (`-D target=cutter`), and geometry
  can branch on `target.process`.

Everything else (exact labels, the process module interface, the profile
schema, remedy ranking) is settled phase by phase as it moves into the
spec.
