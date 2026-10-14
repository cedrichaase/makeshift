# 0005 — Freehand shapes: a drawn stroke becomes the shape it looks like

- Status: accepted
- Date: 2026-10-14

## Context

The shape tools (rect, circle, line chain) each take a precise gesture:
corner to corner, centre outwards, a tap per point. That suits a mouse.
With a Pencil, the natural gesture is to draw the shape: a rough triangle,
a box, a ring. Note apps answer that by recognising the shape (draw and
hold, and the stroke snaps to a clean one). The design doc had this on its
list as "Pencil shape recognition (draw a rough box, get a `rect`)".

The text stays the source of truth (design doc principle 1). A stroke is a
few hundred points of noise. Written as is, it would fill the file with a
`polyline` nobody can edit, and its intent (a right angle, a square)
would be lost. Written as a recognised shape, it is the same source the
shape tools write, and everything that works on those works on it.

## Decision

**A stroke drawn with the Freehand tool is recognised as the sketch
entities it most likely means; the app offers them ranked, and writes only
the one picked. The stroke itself is never written.**

- **Where:** a kernel-free, dependency-free crate, `makeshift-freehand`.
  The evaluator doesn't build for iOS yet (it needs OCCT 8, ADR 0001), and
  the iPad is where freehand matters most, so recognition cannot live in
  `makeshift-eval`. The app calls it through the `freehand` command on
  every target, and `makeshift freehand STROKE.json` replays a recorded
  stroke from the command line (for tests, scripts and LLMs).
- **What it can write** (only what the shape tools and locks already
  write, spec §13):
  - an open stroke: one `line`, or chained `line`s through its corners;
  - a closed one: a `circle`; a `rect` or a square `rect`, with `angle:`
    when drawn at a tilt; a right triangle as three chained lines with
    `constrain perpendicular(a, b)` on its right corner and `~` hints, the
    form the GUI's corner lock writes; an equilateral triangle or a regular
    polygon as `polygon sides: n`; any triangle or polygon as chained
    lines;
  - always, last: "keep freehand", a simplified `polyline`.
- **How it ranks:** a hand distorts what it draws (a circle comes out as
  an ellipse, a hexagon squashed), so each class is fitted up to that: an
  ellipse for round shapes (the least-squares conic, so jitter across the
  stroke averages out), a polygon with free corners for k corners
  (corners from Douglas–Peucker, refitted where the lines through each
  side meet, so a rounded or cut-off corner is still found). The class
  scores exp(−(e/σ)²), with e the symmetric RMS distance between stroke and
  fit relative to the stroke's size, σ = 1.5 %. Each special shape then
  scores its class times how close the fit is to it: within ~12° of a right
  angle, ~20 % of equal sides, ~15 % of square. Plain polygons get a lower
  prior (0.55 for a triangle, falling with more corners), and keep freehand
  a fixed 0.2, so a smooth blob stays freehand. The numbers are hand-tuned
  on synthetic hand-drawn strokes (`tests/synthetic.rs`: off scale and
  angle by a few per cent, wobbly, corners rounded, ends overshooting or
  stopping short), where every intended shape comes first in at least
  38 of 40 hands, and in the top four in all of them.
- **Values:** what people mean, not what the hand drew. Sizes, centres and
  corners snap to the roundest number within 3.5 % of the stroke's size
  (half that for the corners of plain polygons): multiples of 10, then 5,
  1, 0.5, 0.1 mm; directions to multiples of 90° within 8°, of 45°, 15° or
  half a polygon's sector within 5°, else to 5°. Never finer than half the
  zoom grid.
- **In the app:** the Freehand tool (F, ✎) works with any pointer while we
  test it; a Pencil still keeps fingers from drawing (design doc §8).
  Lifting the pointer shows a chip with the best four shapes and keep
  freehand, the first selected and previewed. A click, 1–5 or Enter writes
  one, like a shape tool, into the open sketch on the stroke's plane or a
  new sketch; hovering or ←/→ previews another; Esc, ✕, another stroke or
  another tool drops the stroke. Holding still for 0.5 s at the end of the
  stroke writes the best shape at once. ⧉ copies the stroke as
  `makeshift freehand` reads it, so a miss can be reported and become a
  test.

## Consequences

- No new exception to design doc principle 1: picking a shape writes what
  a shape tool would. The right triangle's lock is one the GUI already
  writes. Flush and centring relationships come afterwards from the
  Simplify panel (ADR 0003), which sees the recognised shape like any
  other.
- No spec change beyond one row in §13: the language already has every
  entity written.
- Isosceles triangles, slots, arcs and ellipses are not offered.
  Isosceles needs an `equal(a, b)` lock, which the GUI doesn't write yet
  (spec §13); `slot` and `arc` are later detectors; the language has no
  ellipse.
- The thresholds are guesses until real strokes come in. Each reported
  miss becomes a stroke in `crates/makeshift-freehand/tests/strokes/`
  with the shape it should be.
