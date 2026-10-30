# 0008 — Reference models: STEP reading in the kernel, a `reference` statement

- Status: Accepted (2026-10-30). The user accepted decisions 1–3 as
  proposed (the reverse-engineering concept,
  `docs/design/reverse-engineering.md` §8.1, D1–D3): D1 = C (a `reference`
  statement in the body), D2 STEP reading lives in the `Kernel` trait, D3
  a reference never becomes geometry. The CLI-flags form ships first
  (phase 1) and stays as overrides. Implementation follows the concept's
  roadmap (§7); the spec edit for `reference` lands with phase 2.
- Date: 2026-10-30

## Context

Re-modelling a STEP file as `.shift` (`examples/25_rear_light_clamp.shift`,
`docs/research/reverse-engineering-step.md`) took three agent sessions,
most of them spent reading the reference with throw-away OCCT probes
(`tools/step-probe/`) and comparing the model with it by hand. The
reverse-engineering concept proposes a tool suite (`inspect`, `section`,
`compare`, `align`, …). Two of its foundations are hard to reverse:

1. **Where STEP reading lives.** makeshift writes STEP (`write_step`) but
   cannot read it. Reading needs OCCT, and the `Kernel` trait is the only
   place OCCT may be used (ADR 0001): kernel types never leak past it,
   and every operation returns `Result` plus a history map.
2. **How a model names its reference.** Every comparison needs the file,
   which solid in it, the transform from the file's frame to the model's
   frame, and a tolerance. Given as command-line flags on every call,
   they are repeated, easy to get wrong (the log's frame and sign hunts,
   §2.7), and invisible to the app. Written in the text, they become part
   of the language, which spec §1 keeps small, pure and self-contained.
3. **Whether a reference can be geometry.** Once a STEP can be read, the
   step to `subtract reference` (or editing imported solids) is short,
   and would make a `.shift` depend on a binary file to make its part.

## Decision

### 1. STEP reading is a read-only `Kernel` operation

- `Kernel::read_step(&mut self, bytes: &[u8]) -> KResult<StepImport>`:
  one `OpResult` per solid in file order (empty `History`, as for a
  primitive; no named faces), the header (schema, originating system,
  units as written), product names, whether a placement was applied, and
  warnings (sewing, invalid solids: reported, not refused). Lengths are
  converted to millimetres.
- Query methods for analysis, all returning plain data:
  `surfaces` (plane, cylinder, cone, sphere, torus parameters with
  convexity and sweep), `curves`, `section` (a planar section as chained
  `Seg` loops), `min_distance`, `nearest` (batch point distances),
  `inertia`.
- Bytes in, not paths: callers resolve files relative to
  `Options::base_dir` as for `svg` (ADR 0004). `MemoKernel` keys
  `read_step` by a hash of the bytes. Other kernels return
  `unsupported: STEP import`.
- The reader parses only, has a size cap and honours `Cancel`.

### 2. A `reference` statement in a body, with no geometric effect

```
body clamp
  …
  reference "light_mount.step" solid: 1 rotate: (0, -30deg, 0) tol: 0.02mm
  rotate by: (0, 120deg, 0)    # print pose; the reference follows for display
```

- Labels: the file (relative to the `.shift` file); `solid:` (1-based)
  or `product:`; `rotate:` (x, y, z angles, as `rotate by:`) and `move:`
  taking the file's frame to the modelling frame; `tol:` (default
  0.05 mm); `except:` (model faces whose deviation is expected).
- **Evaluation records the statement and never reads the file.** Bodies,
  references (§8), and every file `render`, `export` and `make` write
  are identical with or without the statement and with or without the
  file. A `.shift` with a reference evaluates on iOS and in CI without
  the STEP.
- **Tools compare at the statement's position** in the body (the body's
  state there, in the modelling frame). Rigid `rotate`/`move` features
  after it carry the reference along for display; the print pose can
  then move to `export … rotate:` / `make … rotate:`.
- `check --references` compares every reference whose file is present
  and fails on `tol:`. A missing file is a warning there and an error
  in `compare`, silent elsewhere.
- Spec changes it implies: a row in §7.1 (or a short §7.2), §1.7 amended
  to "… and the reference files tools compare against, which never
  affect geometry", the signature table and formatter.

### 3. A reference is never geometry

No feature takes a reference as an operand, and nothing reads the file
during evaluation. Importing solids as modelling input, if ever wanted,
is a separate feature with its own ADR.

## Alternatives

For item 2:
- **CLI flags only** (`--ref FILE --solid N --ref-frame rx,ry,rz`). No
  language change, trivially reversible. But every call repeats them,
  agents carry them in context, the app needs a dialog and per-session
  state for the ghost, and the comparison can only use the body's final
  shape, so print poses get in the way. The concept ships this first
  (phase 1) and keeps it as overrides either way.
- **Sidecar file** (`model.shift.ref.toml`). No language change, but the
  truth about the model is split across two files that can drift, and
  agents and reviewers must know to look for the second one.
- **A top-level statement** (`reference clamp_ref "x.step" …` with
  `compare clamp with: clamp_ref`): two statements for one fact, and no
  natural place in the body's timeline to compare at.
- **A comment directive** (`# reference: …`): comments would carry
  semantics, which nothing else in the language does.

For item 1:
- **A separate crate linking OCCT outside the trait**: two doors to
  OCCT, shapes that the evaluator's kernel can't use (no deviation
  between a reference and a body without converting), against ADR 0001.
- **A pure-Rust STEP reader** (B-rep): none is mature enough for AP214
  B-reps with B-spline faces; a mesh-only reader would lose the face
  parameters the analysis needs.

## Consequences

- `tools/step-probe/` can be retired once `inspect`, `section` and
  `compare` reproduce its numbers. (Done 2026-10-30, phase 1.)
- Removing the `reference` statement later would break files that use
  it; that is why it needs the user. Because it has no geometric
  effect, it could at worst be made a no-op with a deprecation warning.
- On iOS, reading STEP needs OCCT 8 for iOS (ADR 0001) and links OCCT's
  data-exchange libraries, which touches the open OCCT LGPL / App Store
  question; until then, references are desktop- and CLI-only, while
  files containing them still evaluate on the iPad.
- Golden tests for re-modelled examples can state their reference in
  the source (`check --references`) instead of hard-coding numbers,
  where the reference file may be distributed.
