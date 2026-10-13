# 0004 — SVG import: an `svg` sketch entity that reads a file

- Status: accepted
- Date: 2026-10-14

## Context

Makers bring artwork: logos, icons, lettering in a typeface makeshift
doesn't bundle, outlines traced from a photo. All of it arrives as SVG.
It has to behave like anything else drawn in a sketch: sit on a datum
plane or on a face, be extruded or cut, be moved, and combine with the
other entities of its sketch (§6.4).

Until now the language read no files except bundled fonts (spec §1.7:
"No I/O beyond declared exports and fonts"). Importing a drawing means
the geometry depends on a file next to the source, so this is a change
to that principle.

## Decision

**`svg "file.svg"` is a sketch entity, like `text`.** It reads the file
when the sketch is evaluated and adds the drawing's filled shapes to the
sketch as closed loops.

- **An entity, not a separate statement.** Because it is an entity, it
  gets everything a sketch already has without new code: `on:` planes and
  faces, profiles, `extrude` / `cut` / `revolve`, containment (inside a
  rect it becomes a hole), region arithmetic, `.bounds`, and moving the
  sketch from the viewport (its `at:` is a point literal like any other).
- **Paths are relative to the `.shift` file.** `Options::base_dir` carries
  the directory; the CLI and the app set it from the file's path, and the
  outcome keeps it for re-evaluations (the reference writer). Unsaved text
  only accepts absolute paths, with an error that says to save first.
- **Area = union of the painted shapes.** Each filled path is one shape;
  its subpaths are classified by containment among themselves (the §6.4
  rule, which matches both fill rules for well-formed artwork); the
  shapes are then unioned. So overlapping layers of a logo merge into a
  silhouette instead of punching holes in each other, and invisible
  helper boxes (`fill="none"`, common in icon sets) are left out. The
  whole drawing then joins its sketch's containment classification as one
  piece.
- **Strokes are ignored, with a warning** that says to convert them to
  paths. Stroke outlines are self-overlapping and would make unreliable
  loops for the kernel. A file with only strokes is an error.
- **Text and raster images are refused** (`unsupported`), never dropped
  silently: text would need system fonts (§1.7), images are not geometry.
  Clip paths and masks are ignored with a warning.
- **Units:** the file's own size, with CSS's 96 user units per inch
  (`width="30mm"` is 30 mm). `w:` or `h:` scale uniformly; `anchor:`
  picks the point of the drawing's bounds that lands on `at:` (default
  `center`); `angle:` rotates about `at:`.
- **Parser: `usvg`** (resvg project, MIT/Apache-2.0) without default
  features: no fonts, no system access, pure Rust. It resolves CSS, `use`,
  transforms, arcs and units into absolute paths, which a hand-written
  parser would get wrong on real exports (Illustrator styles shapes with
  CSS classes). It computes in f32; coordinates are snapped to 10 nm so
  round sizes come back exactly.

## Consequences

- The same text with the same files gives the same geometry; editing the
  SVG changes the model. The app does not watch the file yet: a change
  shows on the next render (any edit of the text).
- Parsed files are cached by content, so re-evaluation on every keystroke
  costs a file read, not a parse.
- On iPadOS, importing needs a file picker and sandbox access, which the
  app doesn't have yet (opening `.shift` files is missing there too).
- Other file imports (a DXF, a font file from the project, §15.7) can
  follow the same pattern: a relative path, `base_dir`, an entity.
