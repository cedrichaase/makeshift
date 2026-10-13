# 0003 — Intent suggestions: verified, ranked rewrites of viewport literals

- Status: accepted
- Date: 2026-10-13

## Context

The viewport writes literals, never relationships (design doc principle 1,
§5.3): a rect drawn flush with the plate gets coordinates, an octagon
drawn on the grid gets eight lines. That keeps the GUI simple and
predictable, but the text it leaves behind is "what you see" rather than
"what you mean": change the plate and the rect doesn't follow; the
octagon is not regular, and nothing says it should be.

The literals still carry the intent. They coincide in ways chance rarely
produces: a side of one rect lies exactly on a side of another, end to
end; eight corners sit within a grid step of a regular octagon. Typing
the relationship is cheap on a desktop and expensive on an iPad (design
doc §1.2), so the app should offer it as one tap, and an LLM or a script
should be able to ask for the same list.

## Decision

**`makeshift_eval::intent` finds likely intents and proposes each as a
verified rewrite of the source; `makeshift intents` and the app's
Simplify panel show the same ranked list.**

- **Detectors** each look for one kind of coincidence in an evaluated
  model and write the source that states it. First set:
  - `flush-rect` / `corner-rect`: a rect whose side lies on a side of an
    earlier rect (same or parallel sketch plane), end to end → `rect at:
    other.bottom.mid size: (other.w, h) anchor: bottom`; only a shared
    corner → `at: other.corners[i] anchor: …`. An unnamed rect gets a lazy
    binding (`rect1 = `, spec §13).
  - `regular-polygon`: a closed chain of `line`s drawn end to end whose
    corners are close to a regular polygon → `polygon sides: n at: … d: …
    across: flats angle: …`.
  - `closed-polyline`: the same chain as one `polyline … closed: true`
    (the exact alternative).
- **Only literals are rewritten.** A detector skips statements whose
  values are expressions or params (they are relationships already),
  sketches that are solved (constraints) or evaluated more than once
  (loops, macros), and chains whose names are used elsewhere or that
  contain comments.
- **Every candidate is verified** by applying it, formatting the touched
  statements and evaluating the result:
  - **exact** intents must give the same bodies with identical meshes
    (same names, volumes and bounding boxes within 1e-6, and the same
    sorted triangles at 1e-6 mm). Accepting one never changes the model.
    A candidate that fails this is dropped.
  - **near misses** (the drawing made exact) must evaluate. They report
    how far the furthest drawn point moves and the volume change (none
    when no body uses the sketch yet). Their size and centre are snapped
    to half the step of the grid the corners were drawn on (2026-10-13).
- **Near misses are opt-in on the command line** (`--near`), because they
  change the shape; the app always shows them, labelled "changes shape"
  with the distance and volume, and previews the new shape on hover.
- **Ranking: score = evidence × payoff,** hand-tuned, in (0, 1]:
  - `flush-rect` 0.9 (a side and its length: three coordinates coincide),
    `corner-rect` 0.6 (two coordinates);
  - `regular-polygon` 0.9 × (1 − 0.5 · deviation / tolerance) × min(1,
    0.6 + 0.05 · corners) × (0.9 if the rotation is the drawing's own),
    where the tolerance is 6 % of the size (at least ¾ of the drawing's
    grid step), clamped to 0.25–1.25 mm. Fewer corners are less evidence,
    and a rotation taken from the drawing is one more fitted value
    (2026-10-14);
  - `closed-polyline` 0.4 (shorter, but states no new relationship).
  Ties go in source order, so the list is deterministic.
- **Fitting drawn polygons:** centre, size and rotation are snapped to
  values people mean (half a step of the grid the corners lie on, so
  0.5 mm for a 1 mm grid; multiples of 15° and of half a
  sector, or the drawing's own rotation to the nearest degree when it is
  more than 2° from all of those), even polygons are measured across flats and odd ones across
  corners. Drawing on a grid scatters each corner by up to half a step,
  so all fits whose RMS deviation is within a noise band of the best are
  treated as equally likely, and the one with the roundest numbers wins
  (multiples of 10, then 5, then whole millimetres).
- **Alternatives** for the same source share a `group`; the panel folds
  them under the best one, and accepting one makes the rest stale.
- **Edits are whole lines.** The result is a line diff of the formatted
  source, so clients apply them without re-formatting and the untouched
  lines keep their positions.
- **In the app** the list is computed after each successful document
  render, as the lowest-priority job on the engine: a pending render skips
  it and a new render cancels it (`stale`). With no candidate it costs one
  cached evaluation; the base model is meshed only when there is
  something to verify. Accepting applies the edit as one undoable,
  formatted, flashed edit (design doc principle 5).

## Consequences

- Design doc principle 1 gets a fourth exception: the GUI writes a
  relationship when the user **accepts a verified intent**. It still
  never invents one on its own.
- The detectors are the place to grow this: equal lengths, horizontal and
  vertical lines, centring on a face, repeated literals → `param`,
  symmetric shapes. Each must keep the contract above (literals only,
  verified, deterministic).
- Verification costs one evaluation per candidate (at most 24), on the
  memo kernel in the app; most of it is answered from the cache.
- The scores are not probabilities. A labelled corpus of viewport-drawn
  parts (the tests in `crates/makeshift-eval/tests/intents.rs` are the
  start) is how to tune them, or to replace the hand-tuned formula.
- Spec §8 references and the solver are untouched; intents only write
  source that the language already has.
