---
name: reverse-engineering
description: Use when re-modelling a STEP file (or another reference solid) as a parametric makeshift .shift model — reading the reference, drafting, comparing after every edit, repairing failures and cleaning the result into params.
---

# Reverse engineering a STEP file into a `.shift`

The concept is `docs/design/reverse-engineering.md` (§2 is the loop, §3 the
tools); `makeshift help` and each command's usage list every flag. Build
once with `cargo build --release -p makeshift-cli` and call
`target/release/makeshift` (or set `CARGO_TARGET_DIR` and use that).

## The loop

1. **Read the reference.** Find a frame in which the part is square, and
   what its values are:
   `makeshift inspect REF.step --frame auto --group --decode --features`
   (`--solid N` for one solid; `--faces` for the face table).
2. **Draft.** `makeshift propose REF.step --frame auto -o model.shift`
   writes sketches, extrudes, holes, fillets, `# TODO`s and a
   `reference "REF.step" solid: N rotate: … tol: …` statement per body.
   For one profile: `makeshift section REF.step --plane xz --at 0 --sketch
   side --into model.shift`.
3. **Compare after every edit.**
   `makeshift compare model.shift --deviation --faces` compares every
   body at its `reference` statement and names the regions over `tol:` as
   the model's own faces (`--heatmap out.3mf`, or
   `makeshift render model.shift --png v.png --body B --ghost --heatmap`
   to look at it).
4. **Repair.** A failing statement: `makeshift explain model.shift --line
   N` (what its references resolve to), then `makeshift remedies
   model.shift` (verified rewrites; `--apply ID`). A fillet subject
   written with picks: `makeshift check model.shift` lints it.
5. **Align** a statement written by hand: `makeshift align model.shift`
   fits its `rotate:`/`move:` (`--apply align@LINE`).
6. **Clean into intent.** `makeshift intents --reference model.shift`
   lists params for repeated values and feature sizes, derived
   expressions, rounding within `tol:`, "Measured from the reference."
   params, `rect`/`circle` outlines and mirrored extrudes, each verified
   against the reference (`--apply ID`, or `--apply all`). Then
   `makeshift flex model.shift` checks the model survives ×0.9 / ×1.1 of
   each param (`--param NAME=LO..HI --steps N` for a sweep).
7. **Golden test.** `makeshift check --references model.shift` fails
   when a body leaves its `tol:`.

Edit, compare, repeat: steps 2–6 interleave.

## For agents

- `--json` on `inspect`, `section`, `propose`, `compare`, `align`,
  `explain`, `intents --reference` and `flex` gives one object with
  `"schema": "makeshift.<tool>/N"`; arrays have a stable order and the
  same input gives the same bytes.
- Exit codes: 0 fine, 1 a check failed (deviation over `tol:`, a `flex`
  run breaks, the file does not evaluate), 2 usage or I/O error.
- Verified rewrites (`intents`, `remedies`, `align`) have ids
  `kind@line`; re-list after applying one, the lines move.

## Pitfalls

- Frames turn about x, then y, then z (degrees, about the origin);
  `move:` comes after `rotate:`. `inspect --frame ref --ref-of
  model.shift` shows the reference in the statement's frame.
- `compare` compares the body **at the statement**: features after the
  `reference` statement (print poses, exports' `rotate:`) are not
  compared; put the statement after the last feature that shapes the
  part.
- `intents --reference` offers only exact rewrites for a body already
  over its `tol:`; fix the deviation first.
- Reference files in the repository are synthetic only: our own exports
  of corpus examples (`makeshift render ex.shift -o ex.step`), possibly
  turned. **Never commit a third-party STEP file** (decision D5); keep it
  outside the repository and quote only numbers.
- A reference never becomes geometry (D3): the `.shift` must make the
  part without the STEP file.
