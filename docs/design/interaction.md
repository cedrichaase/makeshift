# Interaction concept: viewport, text, desktop and iPad

Status: **agreed** (2026-10-11); all decisions in §13 are settled, and the
normative parts are in the spec (§11). Implementation is tracked in
`CHANGELOG.md`; §12 is the build order and its status. The spec wins
where the two disagree. Two choices made while implementing on 2026-10-12
are **pending user confirmation**: the minimal face context bar (§3.1) and
the rotation rings on the world axes (§4.3).

Builds on: spec §1 (text is the source of truth), §8 (references), §13
(gesture → text edit), and `docs/research/ui-spike.md` (input plumbing,
pen policy).

---

## 1. What the viewport is for

The viewport is a **sketchpad that writes code**. It is good at three
things and should not try to be good at more:

1. **Rough shape:** draw a profile on a face, pull it out or push it in,
   drag a face until the part looks right.
2. **Edge treatment:** pick edges, drag a fillet or chamfer until it looks
   right.
3. **Placement by eye:** move a shape on a face, move a body on the bed.

Everything that has a *reason* behind it (this wall equals that one, this
hole is centred, this gap is the PCB plus clearance) is a relationship, and
relationships live in the text. The GUI shows them and respects them, but
it does not author them. One kind is the exception, because it is a single
tap on something already on screen: **"keep this dimension as it is"**, a
lock on a sketch length or angle (§5.6).

### 1.1 The rule

> **Drag what you judge by eye. Type a number you read off a caliper or a
> datasheet. Write code for anything you'd explain with "because" or "same
> as".**

| Kind of intent | Example | Where it is made | Why |
|---|---|---|---|
| Approximate size or position | "about this tall", "roughly here" | **drag** | Fastest on both platforms; the value is judged visually anyway |
| One exact number | "the hole is 3.4", "40 deep" | **type into the live label** during or after a drag | One number is cheap even on iPad (§6), and dragging to an exact value is slow |
| A choice from a short list | fillet vs chamfer, join vs cut vs new body | **tap** a segmented control | No typing, and the options are few |
| Keep one dimension as it is | "this side stays 30", "this corner stays square" | **tap the lock** on its label (§5.6) | The dimension is already on screen; locking it is one tap and needs no second pick |
| A relationship between things | equal, tangent, symmetric, `wall * 2`, centred on a face | **code** | Invisible in a picture, ambiguous to infer from clicks, and needs a name to survive edits |
| Repetition and logic | `for`, `grid()`, `def`, `if` | **code** | Structure, not shape |
| Parametrization | `param`, `min:`/`max:`, doc comments | **code** (tweaked in the Parameters drawer, §7.4) | Creating a parameter is naming; tweaking one is a slider |

### 1.2 What it costs to do one thing, by platform

This table drives the choices below. "Cheap" is under ~2 s and one hand.

| Action | Desktop | iPad (Pencil + fingers) |
|---|---|---|
| Tap/click a thing | cheap | cheap |
| Drag a handle | cheap | cheap (Pencil precise, finger coarse) |
| Type one number | cheap | **medium**: keypad popover (§6.2) |
| Type an identifier or expression | cheap | **expensive**: soft keyboard covers half the screen, no autocomplete muscle memory |
| Pick two entities + a relation from a menu | medium | medium, and it needs palettes that clutter |
| Edit structure (indent a block, add a loop) | cheap | **very expensive** |

So: the iPad gets drag, tap, and at most one or two numbers per operation.
The desktop gets the same viewport, plus the full editor beside it for
everything else. **The viewport UI is identical on both** (one design to
build and learn); only layout and input mapping differ (§7, §8).

---

## 2. Principles

1. **The GUI writes literals and appends features; it writes
   relationships only in four fixed forms.** A gesture may: change a
   numeric literal, change a point literal, toggle a `~` hint, change a
   command name (`fillet` ↔ `chamfer`), append a statement, delete a
   statement it can identify. It never writes `param`, `def`, `for`, `if`,
   or an arithmetic expression. The three exceptions:
   - **references** to faces and edges (principle 4, §3.4);
   - **drawn connectivity**: a line drawn from the end of another is
     written `from: l1.end` (§5.2);
   - **locks**: a small, fixed vocabulary of `constrain` lines that pin one
     dimension to its current value (§5.6).
   - **accepted intents**: a rewrite from the Simplify panel that states
     what drawn literals probably mean (a rect anchored on another's
     `.mid`, eight lines made a regular `polygon`), verified by
     re-evaluation and applied only when the user taps it (ADR 0003,
     added 2026-10-13). The GUI never writes one on its own.
2. **Respect what the code says.** If a value is driven by an expression,
   the GUI does not overwrite it. It shows why the handle is read-only
   (`driven by wall * 2`) and offers "Show in code". Dragging a sketch point
   that is constrained moves its `~` hint and lets the solver decide (spec
   §6.5), so constraints written in code keep working under the mouse.
3. **Noun, then verb.** Select something; the applicable actions appear
   next to it. There is no modal 3D tool palette. The only tools that need
   choosing first are sketch shapes, because there's nothing to select yet.
4. **References are the GUI's main authored relationship.** Every selection
   must turn into a reference in the text. The GUI always writes the most
   stable one it can find (spec §8): generator names first, then a selector
   that matches the selection exactly, picks only as a last resort.
5. **One visible line of truth.** Every gesture flashes the line it edited.
   On iPad, where the editor is usually hidden, a one-line "code peek"
   shows it (§7.2). The user should never wonder what the gesture wrote.
6. **The GUI never commits a broken model.** If a dragged value makes the
   kernel fail (fillet too large), the drag clamps to the last value that
   evaluated, and the release commits that value, with the kernel's reason
   shown (`max ≈ 2.4 mm`). Typing in the editor can still produce errors;
   that's the editor's job to show (spec §13).
7. **Few chrome elements, all contextual.** Permanently on screen: the
   sketch tool strip (6 icons), undo/redo, the view cube. Everything else
   appears with a selection and disappears with it.

---

## 3. Selection

### 3.1 What can be selected

| Level | How (mouse / Pencil) | How (finger) | Shown as | Editor |
|---|---|---|---|---|
| Face | click | tap | orange fill with a soft glowing outline; its size beside its edges | feature statement highlighted |
| Edge | click within the edge band | tap within the (wider) edge band | thick glowing orange line; its length (⌀ for a circle) in the context bar | feature statement highlighted |
| Body | double-click/tap anywhere on it | same | orange outline + tint | `body` header highlighted |
| Sketch entity | click (in a sketch) | tap | orange stroke | entity line highlighted |
| Sketch region | click inside a closed region | tap | orange hatch | `sketch` header highlighted |

**Changed 2026-10-11 (user):** one click selects and shows sizes; a
double-click on a flat face starts a sketch on it (§5.1) instead of
selecting the body. A selected face's context bar shows its extent in its
own plane (`30 mm × 20 mm`, or `⌀` for a disc), **Sketch** and **Body**.
**Changed 2026-10-11 (user):** a selected face has no context bar for now.
Its size already shows beside its edges, double-click sketches on it, and
selecting the body from it didn't help much yet.
*(2026-10-12, pending user confirmation)* A minimal face context bar is
back: a face selection shows only the expansion chips of §3.3 (Same
feature, Shared), since those have no other way in. No size, **Sketch** or
**Body** in it.
**Changed 2026-10-14 (user):** a double-click/tap anywhere on a body,
flat faces included, selects the body, as in Shapr3D. Which of two things
a double-click did depended on whether the face was flat, which nobody
could guess. Sketch mode on a face moves to a **Sketch** chip, shown
first in the bar when one flat face is selected (§5.1); it works the same
with mouse, Pencil and finger, with no keyboard needed.
The selection glows: an outline pass around the selection overlays, drawn
only while something is selected.

Vertices are not selectable in 3D. Nothing in the language references a
vertex, and they would compete with edges for taps.

**Edge vs face under the pointer.** An edge wins if the pointer is within
its screen-space band: 6 px for mouse, 10 pt for Pencil, 22 pt for a
finger. Otherwise the face wins. The band is drawn on hover (mouse, Pencil
hover) so the user learns it. On touch there is no hover, so:

- **Long-press** shows a small pick list of everything under the finger
  ("Face `plate.top`", "Edge `edge(plate.top, plate.side(r.left))`", "Body
  `lid`"). This is the disambiguation escape hatch, not the main path.

### 3.2 Multi-selection

- **Desktop:** click replaces, Shift-click (or Cmd-click) toggles.
  Click on empty space clears. Box-select is not offered: it picks hidden
  edges and makes poor references.
- **iPad:** tap **toggles** (additive). Selecting four edges for a fillet
  with Shift held is not possible on touch, and additive tapping is what
  Shapr3D users expect. Tap on empty space clears. A "Clear" chip sits in
  the context bar when more than one thing is selected.
- Mixed selections (edges + faces) are allowed but offer only the actions
  common to both (usually just Delete and Show in code).

### 3.3 Selection expansions write selectors

When edges or faces are selected, the context bar offers **expansions**.
Each one is exactly a selector from spec §8, so a broad selection becomes
one short, stable reference instead of a list of picks:

| Expansion chip | Appears when | Expands to | Writes |
|---|---|---|---|
| **Loop** | one edge selected | all edges of the face on the visible side | `plate.top.edges` |
| **Parallel** | one straight edge selected | all straight edges of that feature with the same direction | `b.edges.parallel(z)` |
| **Whole feature** | one face (or edge) selected | all faces (or edges) of the feature | `boss.sides` / `vents.sides` |
| **Edges between** | two face sets selected | the edges between them | `edge(blk.top, pockets.sides)` |
| **All edges** | faces selected | every edge around them (Loop, from a face) | `plate.top.edges` |

The vocabulary is small on purpose: these five cover the corpus' fillets
and chamfers (`fillet b.edges.parallel(z)`, `edge(k.bottom, k.side +
g.sides)`). Anything subtler is written in code.

Chips are named for what they select, not for the selector they write
(they were "Same feature" and "Shared" until 2026-10-13). Resting the
pointer on a chip previews its result before the click: the faces or edges
light up in the hover colour, and the bar says how many and which
reference they get (`4 edges · edge(blk.top, pockets.sides)`). On iPad a
hovering pencil does the same; a tap applies at once.

*(2026-10-14, user)* The context bar groups its buttons by what they do,
with a divider between groups: entering a mode (Sketch), the operation
(Fillet | Chamfer and its value), the selection chips, and the statement
(Code, Delete). Every chip has an icon; selection chips are pills with a
blue icon (the hover-preview colour), since they change the selection,
not the model.

### 3.4 How a selection becomes a reference

Given a set of edges or faces, the reference writer tries, in order:

1. **A generator name** that resolves to exactly this set (`plate.end`,
   `l.side(foot.top)`). The face table already carries these
   (`makeshift_eval::provenance`).
2. **An edge-between** for edges: `edge(f, g)` where `f`, `g` are generator
   names, merged over the selection (`edge(a, b) + edge(a, c)` →
   `edge(a, b + c)` when that resolves to the same set).
3. **A selector** from the expansions table that resolves to exactly the
   set.
4. **A union** of the above, up to three terms.
5. **Picks** (`body.edge_near(p)`), which the linter flags (spec §8.3).

The candidate is *verified* by resolving it and comparing with the
selection before it is written. If a binding is needed to name a feature,
the GUI adds one lazily (spec §13: `cut1 = cut …`), and likewise for an
unnamed sketch entity whose side the reference names (`rect1 = rect …`;
added 2026-10-12).

**"Copy reference"** puts the chosen reference on the clipboard. On desktop
that's how you go from a click to code you're writing by hand; later, it's
what an LLM gets as selection context (§10). It is ⌘C (Ctrl+C off the Mac)
with faces, edges or a body selected and the focus outside the editor
(added 2026-10-14): faces of one body get a reference naming exactly them,
edges of one body the same reference a fillet would use, a body its name.
A lazy binding the reference needs is inserted at the same time, as one
undoable edit, so the pasted text resolves. A context-menu item for touch
is still to come.

### 3.5 Code ↔ viewport highlighting (both ways)

The viewport already highlights a feature's statement when a face is
clicked. The other direction matters as much, because references are
code-only:

- Caret on a feature line → its generated faces are tinted.
- Hover (or caret) on a reference expression (`b.edges.parallel(z)`,
  `edge(l.side(foot.top), …)`) → exactly the faces or edges it resolves to
  are highlighted, with a count badge. A reference that resolves to nothing
  shows its diagnostic in place.

This makes writing references in text a "type and look" loop instead of
guesswork, and is cheap: the evaluator already resolves every reference;
the payload needs a span → face/edge id table.

---

## 4. Modifying solids

### 4.1 Face push/pull

Selecting a face shows an **arrow handle** along its normal at the point
where it was picked (not the centroid, which may lie outside an L-shaped
face).

- Dragging the arrow (any input) or dragging the face itself (mouse,
  Pencil) moves the face along its normal.
- **Fingers only drag handles, never faces.** A one-finger drag that starts
  on a face orbits. This changes current behaviour (one finger
  push/pulls an editable face) and removes the most likely accidental edit
  on iPad.
- The text edit is spec §13: `by:` of an extrude cap, `depth:` of a blind
  cut floor, a primitive's `size:` with `at:` compensation, otherwise
  a side swept from a sketch dimension edits that dimension, otherwise
  `push` (decided 2026-10-12; a face once pushed edits its `push`).
- **Preview while dragging** (principle 6): the volume the drag adds is a
  translucent ghost on the part; pushing in shows the result solid with
  the volume it removes as the ghost. The ghost is the evaluated candidate
  (a swept prism of a flat face stands in until it arrives). If a value
  doesn't evaluate, the ghost and label stay at the last one that did, and
  the release commits that.
- **A face driven by a bare `param` name** (`by: height`) is draggable and
  edits the param's default. The handle label says so: `height = 32 (used
  4×)`, so it's clear the change is global. A face driven by an expression
  is read-only, with `driven by height - wall`.
- **Crossing zero.** Pulling a cut's floor past the material snaps to
  `depth: through` (a detent with a visible "through" tick). Pushing an
  extrude below zero flips direction (`by:` goes negative) rather than
  turning the extrude into a cut; that's a different feature and needs a
  deliberate redraw.
- **Several faces at once** *(2026-10-31)*. When two or more faces are
  selected and the drag starts on one of them, they all move: the pointer's
  travel is measured along the grabbed face's normal, snapped to the grid
  (Alt: 0.01 mm), and every selected face moves by that same travel along
  its own outward normal. Selecting the two opposite sides of a block and
  pulling one thickens it on both sides. Pressing an unselected face (or
  a single selected one) drags just that face, as before.
  - Each face writes what its own drag would (its literal, its param, its
    `push`, or a new `push`), and all of it is **one text transaction**,
    one undo step. New `push` statements for one body are appended
    together, in selection order (the grabbed face first).
  - **One number, one value.** Faces driven by the same literal or the
    same `param` (a centred box's opposite sides, `by: height` on two
    caps) can't each set it: the first of them (the grabbed face if it is
    one) sets it from its own travel, and the others follow wherever that
    puts them. For a centred size that is exactly the shared travel. A
    face whose linked numbers collide with an earlier face's edit is left
    to that face too; where both would write the same text, it's written
    once.
  - **Faces that aren't draggable** (no literal, no `push`) are skipped
    and stay where they are, as long as one selected face is draggable;
    the drag may even start on such a face. If none is, the press orbits
    as usual.
  - The travel stops where the first size or depth would reach its
    minimum, so the faces keep moving together.
  - Preview: each moving face's highlight is offset, every flat one gets
    its swept-prism ghost, and the combined source renders as one
    candidate; the label reads `3 faces  +2 mm`, plus notes for a param,
    shared numbers and skipped faces. A value that doesn't evaluate falls
    back to the last one that did, and only an evaluated model is
    committed. A click (no movement) on a selected face is still a click.

### 4.2 Fillet and chamfer

Selecting one or more edges shows:

- an **edge handle**: a small pill at the midpoint of the most
  screen-facing selected edge, offset into the material along the angle
  bisector of the two faces;
- in the context bar, a **segmented control `Fillet | Chamfer`** (default
  Fillet, remembered per session) and the expansion chips (§3.3).

Dragging the pill into the material:

1. On the first movement, appends `fillet <ref> r: <value>` at the end of
   the edges' body, so it applies to the current state (spec §13).
2. Further dragging rewrites that line's `r:` literal. A live label shows
   `r 2.5`; tap it to type (§6).
3. Toggling Fillet ↔ Chamfer rewrites the command and the label (`fillet …
   r: 2.5` ↔ `chamfer … d: 2.5`), keeping the number.
4. Dragging back to 0 deletes the line. One gesture creates, edits and
   removes.

**Re-editing:** selecting the faces a fillet made (its `.faces`), or
re-selecting exactly the same edges, re-attaches the handle to the
**existing** line instead of appending a new one. A fillet whose `r:` is an
expression is read-only like any other driven value.

**Failure:** fillets often fail at large radii. During the drag the handle
stops at the largest value that evaluated, with a red tick and the kernel's
reason. The release commits that value (principle 6).

**What stays in code:** variable-radius fillets (not in the language), and
fillets on edge sets the expansions can't express.

### 4.3 Bodies

Selecting a body (double-click anywhere on it) shows a **gizmo**: three axis
arrows plus a free drag on the bed plane for moving, and three **rotation
rings** about x, y, z through the body's centre.
*(2026-10-12, pending user confirmation)* `rotate` turns about the world
axis through the origin (spec §7.1), so the rings sit on those axes
(centred on the axis, around the body) rather than at the body's centre;
the ghost shows the result.
*Implemented 2026-10-12:* arrows, bed square and rings; 0.5 mm steps (Alt
0.01 mm) and 15° detents (Alt 0.1°); the z arrow snaps onto the bed;
double-click on a ring turns 90°; moving back to zero removes the `move`.
Not yet: snapping to other bodies' faces, the stronger 90° detent, the
overflow menu.

- Moving appends `move by: (dx, dy, dz)` at the end of the body. Repeated
  moves edit that same trailing line, as spec §13 already does for `push`.
  A body whose last feature is not a `move` gets a new one.
- Dragging a ring rotates by eye, with detents every 15° and a stronger
  one at each 90° (most print rotations are quarter turns). Alt (desktop)
  or a slow Pencil drag gives 1° steps. The live label (`32°`) is an input.
- A ring writes `rotate axis: z angle: 30deg` at the end of the body.
  Further rotation about the **same axis** edits that trailing line;
  another axis appends a new line. One axis per line avoids the x-then-y-
  then-z composition of `rotate by: (…)`, which no one can read back from
  a picture.
- Double-tapping a ring adds exactly 90°, the quick "lay it on its side"
  for printing.
- Dragging a body snaps to the bed (z = 0) and to other bodies' faces
  (flush contact), which is what "placing by eye" usually means.
- Overflow menu: **Delete body**, **Duplicate** (copies the block with a
  new name), and with two bodies selected **Join / Subtract / Intersect**
  (appends `subtract other` to the first-selected body; the operand body
  stays defined but is no longer exported on its own: that change is shown
  in code peek).

**Display placement vs model placement** (spec §15.8) stays open. Until it
is decided, `move` changes the model, which is what a maker usually wants.

### 4.4 Delete

Delete (key, or the context bar's trash) removes the statement of the
selected feature, entity or body. References that break are shown in place
(spec §13). On iPad there is no "delete dependants" prompt chain; the
errors are visible in the dimmed model and in the code peek, and undo is
one tap.

### 4.5 Showing and hiding bodies

A file often has bodies that are never printed: a cutter that is only
subtracted, an alignment helper. The viewport shows what gets printed.

- **Default: exported bodies only.** Those named by an `export` statement,
  or every body with material when the file has none (spec §5, §11). A
  body that appears during the session (a sketch extruded from the
  viewport, a block just typed) is shown even if it isn't exported, so
  what you just made doesn't vanish.
- **Hidden means fully hidden:** not drawn, not pickable, not in "fit
  view". A selection on a body that becomes hidden is dropped.
- **Editor gutter:** an eye (◉ shown, ○ hidden) on each `body` header
  line; click to toggle. Its tooltip says whether the body is exported.
- **Bodies menu** (top right of the viewport, both platforms; on iPad
  also the outline's eye icons, §7.2): one row per body with its
  visibility, an "exported" tag and **solo**, plus the presets
  **Exported** (the default) and **All**. The button reads `Bodies 1/2`
  and is outlined while anything differs from the default. With a single
  body there is no menu.
- **Ghost while editing:** while the editor's caret is inside a hidden
  body's block, or the pointer is over its row in the Bodies menu, the body
  is drawn as a translucent, unpickable ghost, so a cutter can be edited
  without toggling it.
- **View state, never text:** toggles are not written to the `.shift` file
  (determinism, clean diffs, nothing for an LLM to trip over). They last
  for the session, keyed by body name, and reset when another document is
  opened. Renaming a body makes it a new body, so it is shown.

---

## 5. Sketching on faces

### 5.1 Starting a sketch

Two ways in:

- **Select a flat face and tap Sketch** in its context bar (back since
  2026-10-14; from 2026-10-11 a double-click on a flat face did this, and
  double-click now selects the body, §3.1). This enters sketch mode on that face: the
  camera turns to face it head-on and switches to an **orthographic** view,
  animated (about 0.4 s; the perspective narrows into the orthographic
  view as a dolly zoom, so the scale at the face doesn't jump). The
  Rectangle tool is picked, every shape goes on that plane whatever is
  under the pointer, and the face's fill is toned down to an outline.
  **Done** (✓ in the tool strip) or Esc leaves sketch mode and animates
  back to perspective, keeping the view direction (extruding and cutting
  happen outside sketch mode, changed 2026-10-11). So does a drag that starts off the face (any pointer): past
  the click threshold it leaves sketch mode and orbits as it would outside
  it; a click off the face does nothing. Orbiting during the animation
  stops it where it is.
- Pick a shape tool (strip on the left: Line, Rectangle, Circle, Arc,
  Slot, and Select). Start drawing on a **planar face**, the **bed**, or a
  selected datum plane; the surface under the first point is the sketch
  plane.
- With a Pencil, **touching down on a planar face with a shape tool active
  starts drawing immediately**; fingers keep navigating.

While a sketch is active, the plane is outlined, faces behind it fade, and
the grid lies on the plane. Drawing straight onto a face with a shape tool
does **not** rotate the camera (disorienting, and on iPad the user often
draws at an angle); only the deliberate double-click / **Sketch** does
(changed 2026-10-11).

The sketch ends with **Done**, Esc, or by tapping empty space twice.

### 5.2 Shapes

| Tool | Gesture | Writes |
|---|---|---|
| Rectangle | drag corner to corner | `rect at: <centre> size: …` |
| Circle | drag from centre outwards | `circle at: … d: …` |
| Teardrop | drag from centre outwards; Shift points it along the drag | `teardrop at: … d: …` (`tip:` only when not 90deg) |
| Line chain | tap points, tap the first point to close | one `line` per segment, chained: `l2 = line from: l1.end to: (30, 20)` |
| Arc | three taps (start, end, through) | `arc from: … to: … through: …` |
| Slot | drag centre line, then width | `slot from: … to: … w: …` |
| Freehand | draw the shape by hand, then pick what it becomes | the picked shape, as above; see below |

**Freehand** (added 2026-10-14, ADR 0005): draw the shape the way you
would on paper. Lifting the pointer shows a chip with what the stroke
looks like, best first (a circle, a rect or square, a right or
equilateral triangle, a regular polygon, chained lines), with the best
selected and previewed; picking one writes it like the tools above, with
round values near what was drawn. "Keep freehand" writes a simplified
`polyline`. Holding still for half a second at the end of the stroke
takes the best shape without the chip, as note apps do. The stroke itself
is never written. A right triangle comes with its corner locked
(`perpendicular`, §5.6), so dragging its corners keeps it right. Every
input method draws with it while it is being tried out; a Pencil keeps
fingers from drawing as everywhere else (§8).

**Teardrop** (added 2026-10-15, spec §6.3): the hole a printer makes on
its side without support, drawn like a circle (key D), previewed with its
point. The point is a quarter turn: by default the one nearest world up
(+z), so a hole drawn on a side face of a part printed as modelled points
up; on a plane facing up or down it is +v, the default `tip:` (90deg),
and `tip:` is then left out. Holding Shift while dragging points it the
way of the drag instead (nearest quarter turn). Other directions,
`angle:` and `cap:` are typed in code. Once drawn it is a circle to the
viewport: its ⌀ label edits `d:` (or `r:`), its centre handle moves
`at:`, and moves snap to its centre.

Not in the strip, code only: `polygon`, `offset`, `point`, construction
geometry, region arithmetic. `text` has a tool of its own since
2026-10-14 (§5.8). A rectangle's
corner gets a small round handle after it is drawn; dragging it writes
`round:`.

The line tool writes **chained `line`s, not a `polyline`**, because a
segment needs a name to carry a lock (`l2.length`, §5.6), and the chained
form is what the solver already works with (`examples/09_phone_stand`).
The chain itself (`from: l1.end`) is drawn connectivity, principle 1's
second exception. Closing the chain writes `to: l1.start`.

Each shape becomes one entity line in the sketch block. A sketch drawn on a
face lives inside that face's body (`sketch on: <ref>`, spec §13); one on
the bed or a datum plane is a top-level `sketch sketchN on: xy`. Entities
are not named unless a later gesture needs the name (lazy naming, spec
§13: `r1`, `c1`), except lines, which are named as they are chained (`l1`,
`l2`, …).

### 5.3 Snapping and values

While drawing or dragging sketch geometry, the pointer snaps to, in order:
sketch points and edge endpoints, midpoints, circle centres, the face's
centre, horizontal/vertical alignment with existing points (dashed guide),
then the grid. The grid increment adapts to zoom (0.1 / 0.5 / 1 / 5 / 10
mm) and is shown in the status bar.

**Moving a whole sketch on a face** *(2026-10-14, user)* snaps its centre,
nearest first, to a point: a centre (the face's, a hole's, another
sketch's rectangle or circle) or a **mirror position**. If there is no point
nearby, it snaps to up to two crossing lines: centre lines, **edges** and
**quarter lines**.
- **Edges:** the sketch sits flush with a straight edge of the face (or
  of a hole in it), its own side touching the edge from the material side.
- **Quarter lines** are the centre lines of the face's halves. They are
  offered only across a direction in which the sketch fits twice, which is
  the "two copies, one per half" layout.
- **Mirror:** when another sketch on the same face has the same shape
  (moved or mirrored, compared by area and second moments), the
  position mirrored across either of the face's centre lines is a snap
  point. A sketch an extrude or cut has used counts, so a boss or pocket
  can be mirrored too. A sketch's own footprint left in the face by its
  feature is ignored.
- A face's box and centre lines follow its longest straight edge; a
  round face uses the sketch's axes. While dragging, the face's centre and
  quarter lines show faintly; what snapped is drawn bright, and the HUD
  says what it is.

**Snaps write literals, not constraints** (principle 1). Snapping a
circle to a face's centre writes the current coordinates, not
`plate.top.center`. That keeps the GUI simple and predictable, and it
matches the "rough sketch" purpose. The cost: if the face changes later,
the circle doesn't follow. That is the moment to turn the value into a
relationship in code. The **Simplify panel** helps there (ADR 0003): after
each render it lists what the drawn literals probably mean (a rect flush
with another, lines that form a regular polygon), each verified by
re-evaluation, and one tap writes it. "Same shape" suggestions keep the
model identical; "changes shape" ones say how far the drawing moves and
preview the result on hover.

Every shape being drawn has **live dimension labels** (w × h, ⌀, length).
Each label is an input (§6).

### 5.4 Editing sketch geometry

With the Select tool, in an active sketch:
- Dragging an entity moves it (rewrites `at:` / `from:` / `to:`).
  **Changed 2026-10-11 (user):** for now a drag moves the whole sketch
  (only with Select: a shape tool still draws, even on a sketch). In sketch
  mode a sketch can't be extruded or cut (the handle
  is hidden); leave sketch mode for that. A selected sketch's size can be
  typed (§6.1): w and h for a rectangle, ⌀ for a circle.
- **Turning and scaling the whole sketch** *(2026-10-14, user)*: a
  selected sketch shows a frame, its box in the sketch plane. A corner
  scales it uniformly about the opposite corner (the larger side snaps to
  the grid; Alt: free). The knob above the frame turns it about the
  frame's centre, with the detents of §5.5; double-clicking the knob turns
  it a quarter turn (like the body's rings, §4.3). No double-click gesture
  on the sketch itself, and no non-uniform scale (a stretched circle is
  no longer a circle). The text gets **every literal rewritten** (option
  A): points turn and scale, `angle:` (rect, polygon, svg) and an arc's
  `start:`/`end:` turn, sizes, radii, widths, `round:` and offset
  distances scale; a missing `at:`, `angle:` or an svg's `w:` is
  inserted. What a move refuses (constraints, computed positions) refuses
  both; a computed length refuses only scaling, a `text` (no `angle:`)
  only turning. The alternative, a placement on the sketch header
  (`sketch on: f at: … angle: … scale: …`, option B), is deferred until A
  proves annoying in use: it keeps round numbers and works on constrained
  sketches, but changes spec §6.2, and a header `scale:` would silently
  scale hole diameters. The live label is not yet an input.
- Dragging a corner, endpoint or circle rim resizes (rewrites `size:`,
  `to:`, `d:`), keeping the opposite side fixed, as for faces in spec §13.
- Values marked `~` are hints: dragging rewrites the hint, the solver
  re-solves, and the geometry lands where the constraints allow (spec
  §6.5). A fully driven value is read-only, as everywhere else.
- Remaining degrees of freedom (from the solver) are drawn as small arrows
  on under-constrained points, so a code-constrained sketch shows what is
  still free to drag. The only constraint authoring in the viewport is the
  lock (§5.6); everything else is code (§9).

**Moving a 3D feature** *(2026-10-14, user)*: a selected face of an
`extrude` or `cut` of a named sketch shows that sketch's outline and a
move knob at its centre. Dragging the knob moves the sketch on its plane
with the same snaps as a drawn sketch (§5.3), and every feature made from
it follows. The features' faces show as a ghost while dragging; the
release writes the last position that evaluated. A sketch on a datum
plane (a body's base) moves with the body gizmo instead (§4.3).

### 5.5 Angles

Angles are dragged like lengths, with a rotation handle and a live label
that is an input:

| Selected | Handle | Pivot | Writes |
|---|---|---|---|
| A line | round knob at its end | the line's start | the end point (`to:`), keeping the length |
| Corner of two chained lines | arc handle between them, label `120°` | the shared point | the far end of the second line, keeping its length |
| A rectangle | rotation knob above its top edge | its centre | `angle:` |
| A slot | rotation knob at one end | its midpoint | `from:` and `to:` |
| A whole sketch | knob above its frame (§5.4) | the frame's centre | every point, `angle:`, an arc's `start:` / `end:` (2026-10-14) |
| A body | rotation rings (§4.3) | the world axis through the origin (2026-10-12, §4.3) | `rotate axis: … angle: …` |

Detents every 15°, and stronger ones at 0°/90°/180° relative to the
sketch axes and to the adjacent line (so square corners are easy to hit).
Alt (desktop) or a slow Pencil drag gives 1° steps. A line's absolute angle
is shown against the sketch's u axis; a corner's is the inside angle
between the two lines, 0–180°.

The text gets **point literals**, not angles: rotating a line rewrites its
end point. That keeps the sketch in the form it was drawn in. An angle is
only written as an angle where the entity has an `angle:` label (rect,
polygon, the body's `rotate`) or when it is locked (§5.6).

Not dragged: `revolve angle:`, `draft:`, arc start/end angles. They stay
code (§9).

### 5.6 Locks

**What gets a lock.** A lock icon sits next to a dimension label when the
dimension is **not its own literal**, i.e. when dragging *something else*
could change it:

| Dimension | Lock writes |
|---|---|
| Length of a line | `constrain l2.length == 30` |
| A line's angle to the sketch axes, at 0° or 180° | `constrain horizontal(l2)` |
| … at 90° | `constrain vertical(l2)` |
| … at any other angle | `constrain l2.angle == 30deg` |
| A corner between two chained lines, at 90° | `constrain perpendicular(l1, l2)` |
| … at any other angle | `constrain corner(l1, l2) == 120deg`, **needs a spec addition** (below) |

A rectangle's width, a circle's diameter, a slot's width, an extrude's
depth: these are their own literals (`size: (40, 25)`, `d: 6`). Nothing
but their own handle changes them, so they get **no lock**. A lock there
would either do nothing or need a redundant `constrain` that turns every
later edit of the literal into an over-constraint error. The same holds for
all 3D dimensions, so **locks exist only in sketches**.

**What locking does to the text.** Locking the first dimension in a line
chain:
1. appends the `constrain` line at the end of the sketch block, with the
   current value, rounded (spec §13);
2. turns the chain's free end points (`to:`) into `~` hints. The chain's
   first point stays a plain literal and anchors the shape, as `P0` does in
   `examples/09_phone_stand`. This is the spec §6.5 rule "when the GUI adds
   a constraint, it turns the values that constraint drives into hints".

```
sketch on: plate.top
  l1 = line from: (0, 0) to: ~(30, 0)
  l2 = line from: l1.end to: ~(30, 20)
  l3 = line from: l2.end to: ~(0, 20)
  l4 = line from: l3.end to: l1.start
  constrain l1.length == 30
  constrain perpendicular(l1, l2)
```

**Dragging with locks.** Dragging a point rewrites its hint; the solver
keeps every lock and moves the rest as little as possible, so the shape
rubber-bands around the locked dimensions. After the drag, every hint in
the chain is rewritten to its solved position (rounded), so the text says
what the picture shows and hints don't drift away from the geometry.

**Unlocking** (tap the lock) removes that `constrain` line. When a sketch
has no `constrain` lines left, its hints become plain literals again; hints
without constraints have no effect, and the tildes would only be noise.

**Typed values lock** (§6.1): typing `30` into a line's length label sets
it and locks it in one step.

**Conflicts.** A lock is only offered while the dimension is still free:
the solver's remaining degrees of freedom (§5.4) decide. If locking would
over-constrain the sketch (the last free dimension of a closed triangle,
say), the icon is greyed out, and tapping it names the locks it would
conflict with.

**Round trip with code.** Constraints written by hand in exactly these
forms (`constrain l.length == 30`, `horizontal(l)`, `perpendicular(a, b)`,
…) show as locks too, and can be unlocked. The same forms with an
expression on the right (`constrain base.length == depth`) show a lock
with a `{}` badge: the label is read-only, and the lock can't be removed
from the viewport. Every other `constrain` (tangent, equal, symmetric,
distance, `on`) shows no icon; it is visible through the remaining
degrees of freedom and code ↔ viewport highlighting (§3.5).

**Clutter.** Labels and locks show for the selected or hovered entity
only. A "Dimensions" toggle in the context bar shows them for the whole
sketch.

**Spec gap: obtuse corners.** `angle(a, b)` is the unsigned angle between
undirected lines, 0–90° (spec §6.5). A 120° corner can only be written as
`angle(l1, l2) == 60deg`, with the hints choosing the branch, which reads
wrong next to a label showing `120°`. Proposal: a measure
`corner(a, b)`, the inside angle at the shared end point of two connected
lines, 0–180°. Added to spec §6.5 on 2026-10-11.

### 5.7 Extrude and cut from a sketch

Closed regions of the sketch are shaded. Selecting a region (tap inside it)
shows the same **arrow handle** as a face, along the sketch normal, both
ways:

| Drag direction | Sketch on a face of a body | Sketch on the bed / a datum plane |
|---|---|---|
| out of the material | `extrude <profile> by: d` (join) | new `body bodyN` with `extrude … by: d` |
| into the material | `cut <profile> depth: d`; past all material snaps to `through` | `cut …` in the body it intersects; disabled if none |

This is spec §13 unchanged. A segmented control in the context bar
overrides the default when it's wrong: **`Join | Cut | New body`**.

Which profile is written:
- the whole sketch when every region is selected (`extrude usb by: 2`);
- one entity's region when the region comes from one entity (`extrude
  r1 by: 2`, naming `r1` lazily);
- otherwise `s.region_near(p)` (spec §6.4; in the language since
  2026-10-12, but the viewport doesn't pick single regions yet, so until
  then the GUI offers only the first two).

After the drag, the sketch closes and the new feature's cap is selected,
so a second drag adjusts depth straight away.

### 5.8 Text

*(2026-10-14, user: "add text in the UI; it should behave mostly like a
sketch; pick fonts, set the font size, scale it with click and drag".)*

The **Text** tool (T) in the strip places a `text` entity like a shape
tool places a rectangle: on the face under the pointer, the face being
sketched on, or the datum plane, into the open sketch on that plane or a
new one. So a text is moved, extruded, cut and deleted as a sketch.

- **Click** places `text "Text" at: (x, y) size: s`, `s` a round cap
  height that reads well at the zoom (about 36 px). **Drag** sets the
  size: the drag's height is the cap height, on the grid, and its lower
  left the anchor (the default `left` / `baseline` alignment, so no
  `align:` is written).
- The tool returns to Select with the new text picked and its string
  selected in the text bar, so typing replaces "Text".
- **Picking:** a click anywhere in a text's ink box picks it (the gaps
  between letters too); a double click puts the keyboard in its string.
  The picked text is outlined in white and has its **ink box** with a
  handle on each corner, in place of the sketch's frame (§5.4: a text
  can't be turned, so the frame's knob would only refuse).
- **The text bar**, below the text (above when there is no room):
  - the string, previewed as it is typed; Enter or leaving the field
    writes it, Esc puts it back. Quotes, backslashes and braces are
    escaped (`{{` so nothing interpolates); a line break becomes a space
    (multi-line text is unsupported);
  - the **font**: a list of the bundled fonts, each name in its own face;
    hovering one previews it, a click writes `font: "…"` (inserted when
    there is none). New texts get the last font picked;
  - the **size** (cap height, "H … mm"), written on Enter; `+1`, `2mm`,
    `0.2in` work as in the other value fields (§6.1).
- **Scaling:** dragging a corner scales the text about the opposite
  corner, uniformly. `size:` and `at:` are rewritten together (the layout
  is linear in both, so the opposite corner stays put); the cap height
  snaps to the grid, Alt for 0.01 mm. The glyphs follow the pointer, the
  release writes it after a preview render.
- A value written as an expression (`text name`, `size: text_size`,
  `font: f`) is read-only: its field is disabled and says why, as for
  every driven value (spec §13). A text whose `at:` is computed still
  scales, about its anchor.

---

## 6. Typing the one or two numbers

### 6.1 Live labels are inputs

Every value the viewport shows next to a handle (`r 2.5`, `by 12`, `40 ×
25`, `⌀ 6`) is an input:

- **During a drag** (desktop), just start typing: the digits go to the
  label of the dimension being dragged, Enter commits, Tab moves to the next
  label (w → h). This is the SketchUp/Shapr3D pattern and needs no click.
- **After a drag**, click or tap the label to edit it.
- The field accepts a number with an optional unit (`12`, `0.5in`, `30deg`)
  and simple arithmetic (`40/2`, `+3` relative to the current value). It
  writes the **result** as a literal, rounded per spec §13. Expressions
  that should stay expressions belong in code.
- A label on a driven value is read-only and shows the driving expression.
- Typing into a lockable sketch label (§5.6) also **locks** it: a typed
  number is a measured, exact intent. The lock shows, and one tap undoes
  it. Dragging never locks.

### 6.2 On iPad

Tapping a label opens a **numeric keypad popover** anchored to the label:
digits, `.`, `−`, `⌫`, unit toggle (mm/in, or deg), and ✓. It does not
summon the system keyboard, so the viewport stays visible and CodeMirror
never takes focus.

The field should also accept **Scribble** (writing digits with the Pencil
straight into the label), which suits the "one number" case best. Whether
Scribble works in a WKWebView input that suppresses the soft keyboard
(`inputmode="none"`) needs the real-device session (`ui-spike.md` §5.4).

---

## 7. Layout

### 7.1 Desktop / laptop

```
┌───────────────────────────────────────────────────────────────────────┐
│ [Open][Save][Export]  bracket.shift •                ⟲ ⟳     ▣ view  │
├──────────────────────────┬────────────────────────────────────────────┤
│ makeshift 0.1            │ ┌──┐                                 ┌───┐ │
│                          │ │↖ │                                 │cube│ │
│ param wall = 4mm …       │ │╱ │          ╱╲                     └───┘ │
│                          │ │▭ │        ╱    ╲   r 2.5                 │
│ body bracket             │ │◯ │       │  ●━━━━━━  ◂ pill handle      │
│   l = extrude profile …  │ │◠ │       │      │                       │
│ ▌ fillet edge(…) r: 2.5  │ │⊂⊃│       └──────┘                        │
│   …                      │ └──┘   ┌──────────────────────────────┐     │
│                          │        │ Fillet|Chamfer  Loop Parallel │     │
│                          │        │ ⋯  🗑                          │     │
│                          │        └──────────────────────────────┘     │
├──────────────────────────┴────────────────────────────────────────────┤
│ 2 edges · edge(l.side(foot.top), …)   grid 1 mm   ● 42 ms             │
└───────────────────────────────────────────────────────────────────────┘
```

- Split view as today. The editor is a peer, not a panel.
- Tool strip on the viewport's left edge. Context bar floats near the
  selection, placed so it never covers the selection or its handle.
- Status bar: what is selected and its reference, grid increment, eval time.
- Right-click opens the same actions as the context bar plus "Copy
  reference" and "Show in code".
- Shortcuts: `V` select, `L` line, `R` rectangle, `C` circle, `A` arc, `S`
  slot, `F` toggle Fillet/Chamfer, `Esc` cancel/finish sketch, `Del`
  delete, `Space` hold for orbit with the mouse, numeric keys during drag
  (§6.1).

### 7.2 iPad, landscape (primary)

```
┌──────────────────────────────────────────────────────────────────────┐
│ ☰  bracket.shift •                                   ⟲  ⟳   {} code │
├──────────────────────────────────────────────────────────────────────┤
│┌──┐                                                            ┌───┐ │
││↖ │                                                            │cube│ │
││╱ │                    (viewport, full width)                  └───┘ │
││▭ │                                                                  │
││◯ │                         ●━━ r 2.5                                │
││◠ │                ┌────────────────────────────┐                    │
││⊂⊃│                │ Fillet|Chamfer   Loop  ⋯  🗑 │                   │
│└──┘                └────────────────────────────┘                    │
├──────────────────────────────────────────────────────────────────────┤
│ ▸ 18  fillet edge(l.side(foot.top), l.side(upright.right)) r: 2.5    │  ← code peek
└──────────────────────────────────────────────────────────────────────┘
```

- **Viewport first.** The editor is a slide-over from the right (`{}
  code`), half width, closed by default.
- **Code peek:** a one-line, read-only strip showing the statement the last
  gesture edited (or the selection's statement), with its line number and
  the edit flashed. Tap it to open the editor at that line. This keeps
  "text is the source of truth" visible without the keyboard.
- **Outline** (in the ☰ sheet): bodies → features → sketches, derived from
  the syntax tree. Tap to select in the viewport; swipe to delete; eye icon
  to hide a body (§4.5). Hiding is **view state**: it is not written to the
  `.shift` file (determinism, clean diffs) and lasts for the session. The
  outline is a navigation aid for when the editor is closed; the desktop
  doesn't need it (the editor and folding do the job).
- Tool strip on the side of the non-dominant hand (left for right-handed
  Pencil users; a setting flips it). Large targets (44 pt).
- Undo/redo: buttons in the toolbar, plus **two-finger tap = undo,
  three-finger tap = redo** (the Procreate convention iPad users know).
  Both are CodeMirror history, i.e. text undo.

### 7.3 iPad, portrait and split screen

Viewport on top, the editor as a bottom sheet with three detents: closed
(code peek only), one third, full. Below ~700 pt of width (split screen,
Stage Manager windows), the same layout as portrait.

### 7.4 Parameters drawer (both platforms)

A drawer listing every top-level `param` with its doc comment (spec §2,
§5): a slider when it has `min:`/`max:`, a stepper with `step:`, a picker
for `options:` and fastener presets, a number label (§6) otherwise.
Changing one rewrites the param's default literal.

This is the **one** place parametrization surfaces in the UI, and only for
*tweaking*: it never creates, renames or deletes a param. It is how an iPad
user changes a wall thickness without the keyboard, and it is the
"customizer" the spec already anticipates. Closed by default.

### 7.5 Fix panel (both platforms) *(2026-10-14)*

The design rules of a file's `make`s (spec §16) find things: a wall too
thin to print, an overhang, a plate that isn't the stock's thickness.
`makeshift remedies` offers verified rewrites for them (§16.6), and the
**Fix** panel shows the same list. It sits next to Simplify, in the same
corner and the same look, and works the same way:
- It **stays out of the way**: the Fix button appears only while a
  finding has a remedy (a file without a `make` never asks for them). A
  badge counts the findings.
- The list is computed after each document render, as the lowest-priority
  job (a render cancels it), so typing is never blocked.
- One entry per finding (`fdm/min_wall · plate`), its remedies best first
  in the order the evaluator gives: the title, a chip ("changes shape" when
  it moves geometry, which it then links with `for:`; "same shape" for a
  turn in `make … rotate:`), the rewritten code and what the check now
  says. Hover (or tap) highlights what it is about in the text.
- **Apply** writes it as one undoable, formatted edit; the next render
  then refreshes the list. Nothing is written otherwise (principle 1:
  geometry never changes implicitly).

Opening Fix, Simplify or Parameters closes the others.

---

## 8. Input mapping

| | Mouse | Trackpad | Finger | Pencil |
|---|---|---|---|---|
| Orbit | left-drag on empty space or a face* | click-drag | one-finger drag | — (fingers navigate) |
| Pan | right/middle-drag, Shift+left | Shift + scroll | two-finger drag | — |
| Zoom | wheel (to cursor) | two-finger scroll, pinch | pinch | — |
| Select | click | click | tap | tap |
| Add to selection | Shift/Cmd-click | Shift-click | tap (additive) | tap (additive) |
| Sketch on a face | select it, **Sketch** chip | same | tap, **Sketch** chip | tap, **Sketch** chip |
| Body select | double-click anywhere on it | same | double-tap | double-tap |
| Drag handle | drag | drag | drag (handles only) | drag |
| Drag face directly | drag on selected face | same | **no** (orbits) | drag on selected face |
| Draw | with a shape tool (Freehand included) | same | with a shape tool, when no Pencil has been seen | with a shape tool |
| Context menu | right-click | two-finger click | long-press | long-press |
| Disambiguate pick | hover shows band | same | long-press list | hover shows band |
| Cancel | Esc | Esc | tap empty space | tap empty space |
| Undo / redo | ⌘Z / ⇧⌘Z | same | 2- / 3-finger tap | — |
| Copy reference | ⌘C | same | ⌘C (keyboard) | ⌘C (keyboard) |

\* Left-drag on a *selected, draggable* face moves it; elsewhere it orbits.
On one face of a multi-face selection it moves all of them (§4.1).
Hover tells which one will happen (cursor changes to ↕ over a draggable
face).

**Pen policy** (from `ui-spike.md` §5.3, made stricter): once a Pencil
event has been seen, finger touches never draw and never drag faces; they
navigate, select (tap) and drag handles. Palm contacts are ignored while
the Pencil is down. Pressure and tilt are not used for geometry (rough
CAD has no use for stroke width); hover drives preselection and the snap
preview.

---

## 9. What stays in code, explicitly

These have **no viewport UI**. The viewport shows their effect, highlights
what they reference (§3.5), and makes values they drive read-only
(principle 2).

| Stays in code | Reason |
|---|---|
| `constrain` beyond locks (§5.6): equal, tangent, parallel, symmetric, concentric, distance, `on`, and anything with an expression | Relationships between things (§1.1). Authoring them through pick-two-then-menu is the clutter this design avoids. Dragging hints *does* work, and locks cover "keep this one as it is". |
| `param`, `def`, `for`, `if`, `assert` | Structure and naming. Params are *tweaked* in the drawer (§7.4). |
| Expressions anywhere (`wall * 2`, `pcb.x + 2 * clearance`) | Relationships. The label field evaluates arithmetic but writes the result. |
| `hole` with fasteners and styles | Holes need exact positions (a PCB, a hinge) and the fastener table; a circle + cut covers the by-eye case. Candidate for v2: "tap to place, pick m3/insert" is list choice, not typing. |
| `text` | Its content is typing. |
| `revolve` (and its angle), `mirror`, `shell`, `draft:`, `symmetric:` | Less common in quick prototypes; each needs an axis, a plane or a flag that is clearer in text. `shell` is the first candidate to promote (one face + one number). |
| `polygon`, `offset`, construction geometry, region arithmetic | Precision sketching. |
| References beyond the four expansions (§3.3) | Selector logic. "Copy reference" helps write them. |
| `export` statements and their options | File → Export covers the one-off case. |
| Renaming | A language-server rename in the editor (spec §13), not a viewport action. |
| Comments and doc comments | Text. |

**Promotion rule** for later: something moves from code into the viewport
only if (a) it is common in quick prototypes, (b) it needs at most one
number and one pick or list choice, and (c) it fits the existing context
bar without a new panel. `shell` and `hole` are the likely next ones.

---

## 10. Hooks for the LLM iteration (later)

Not designed here, but the concept keeps these cheap:

- **Everything is text**, so a SKILL.md plus the CLI (`makeshift check`,
  `fmt`, `render`) is enough for an LLM to edit models.
- **Seeing the model:** an LLM needs renders from named angles. That is a
  CLI addition (`makeshift render --png --view iso|front|top|…`), sharing
  the viewport's camera presets and the face/edge highlight overlay.
- **Selection as context:** "Copy reference" (§3.4) is exactly what a user
  would hand an LLM: "fillet `edge(l.side(foot.top), …)` so it matches the
  other one". A later "Ask" action can attach the selection's references and
  a render with the selection highlighted.
- **The division of labour fits:** the viewport does rough shape; an LLM is
  good at turning "make these equal and centre the hole" into `constrain`
  lines and expressions, which is the part iPad users can't type.

---

## 11. Changes to the spec (applied 2026-10-11)

| Change | Kind |
|---|---|
| Replace the row "Add a sketch constraint → append `constrain …`" with "Lock a sketch dimension → append one of the lock forms (§5.6) and turn the chain's free end points into hints; unlocking removes the line, and a sketch with no constraints left gets plain literals back". Other constraints are authored in text only. | narrow |
| "Drawing a line from the end of another writes `from: <prev>.end`." | new |
| "Rotating a sketch line or corner rewrites its end point; rect/slot rotation writes `angle:` / the end points." | new |
| §6.5: add `corner(a, b)`, the inside angle 0–180° at the shared end point of two connected lines (§5.6). Implemented in the evaluator. | new |
| Fillet/chamfer: "Toggle Fillet/Chamfer rewrites the command and keeps the value; dragging the radius to 0 removes the line; re-selecting the same edges or the fillet's faces edits the existing line." | extend |
| "A value that is a bare `param` name is edited at the `param`'s default." | new |
| "A value driven by any other expression is not draggable." (Current behaviour; make it normative.) | new |
| "Select a body, drag → append or edit a trailing `move by:`; drag a rotation ring → append, or edit if it's about the same axis, a trailing `rotate axis: … angle: …`." | new |
| "Selection expansions write selectors (§8): `.edges`, `.edges.parallel(d)`, `.sides`, `edge(a, b)`." | new |
| Editor rule: "The GUI never commits a value that fails to evaluate; it commits the last value that did." | new |
| Editor rule: "The GUI writes only literals, command names and appended statements, plus references." | new |

---

## 12. Build order

Each step is usable on its own and keeps the corpus green.

**Status (2026-10-12):**
- **Done:** steps 1–4, 7 and 8, and code to viewport (§3.5).
- **Step 5:** finger rule, typed values in labels, and param-name
  dragging are done. Typing during a drag is open.
- **Step 6:** rectangle, circle and the line tool (chained lines, closing,
  snapping to the grid and the sketch's points), region display,
  extrude/cut/through drags, moving a whole sketch with centre, edge,
  quarter-line and mirror snaps, point drags with hints, and datum planes
  (xy / xz / yz) are done. Arcs, slots, snapping points to edges and
  midpoints while drawing, region picking within a sketch,
  the corner `round:` handle, and Join | Cut | New body are open.
- **Step 7:** rotation knobs for lines, slots and rectangles, locks (length,
  horizontal / vertical / angle, perpendicular, corner) with `{}` for
  expression locks, typed values that lock, hint settling after drags, and
  the DOF display are done. Angle hints aren't settled yet; greyed-out
  conflicting locks and the "Dimensions" toggle are open.
- **Step 8:** body move and rotation rings are done (§4.3; ring placement
  pending user confirmation). Snapping to other bodies' faces and the
  overflow menu are open.
- **Also done:** push for faces without a literal, sketch-dimension side
  drags, Whole feature / Edges between with hover preview (§3.3), delete with "delete dependants"
  (§4.4), the Parameters drawer (§7.4), F2 rename, errors located in the
  model, body visibility (§4.5), and Copy reference as ⌘C (§3.4).
- **Not started:** step 9 (the iPad layout; the Parameters drawer from it
  is done), step 10, the long-press pick list and a Copy reference menu
  item for touch.

See `CHANGELOG.md`.

1. **Edges in the payload.** The kernel sends B-rep edges (polyline + id +
   the two adjacent face references) instead of the frontend computing
   `EdgesGeometry` (also a perf fix, `ui-spike.md` §6). Edge picking with
   screen-space bands, the edge highlight, BVH or GPU picking.
2. **Selection model and context bar.** Multi-select per platform, body
   select, long-press pick list, code ↔ viewport highlighting both ways
   (needs a span → face/edge table from the evaluator).
3. **Reference writer** (§3.4), with verification, tested against every
   fillet/chamfer reference in the corpus (it should rediscover them or
   something equivalent).
4. **Fillet/chamfer handle**, toggle, clamp-on-failure.
5. **Live labels as inputs** (desktop typing during drag), param-name
   dragging, the finger-only-handles rule.
6. **Sketch on face:** rectangle and circle first, snapping, region
   selection, extrude/cut drag. Then line chains, arc, slot, and editing
   with hints.
7. **Angles and locks:** rotation handles for lines, corners, rects and
   slots; locks for line lengths, directions and right angles; typed values
   lock; hint settling after drags; DOF display. `corner()` locks once the
   spec has it.
8. **Body move/rotate** with rotation rings.
9. **iPad layout:** code peek, slide-over editor, outline, keypad popover,
   gesture undo, Parameters drawer. Real-device session for Pencil, Scribble
   and gestures. (iPad evaluation also needs the OCCT 8 build.)
10. Later: `shell` and `hole` in the viewport, the LLM hooks (§10).
    Pencil shape recognition is the Freehand tool (§5.2, ADR 0005, built
    2026-10-14).

---

## 13. Decisions for the user

**Agreed 2026-10-11** (by the user, on the first draft): all seven below.

1. **Snaps write literals** (§5.3), not references like `plate.top.center`.
2. **Dragging a face driven by a bare param edits the param** (§4.1),
   with a "used N×" warning.
3. **Taps are additive on iPad, clicks replace on desktop** (§3.2).
4. **Fingers never drag faces, only handles** (§4.1, §8): a change from
   the current one-finger push/pull.
5. **The Parameters drawer** is the one place params appear in the UI
   (§7.4).
6. **`hole` stays code-only for v1** (§9).
7. **`move` changes the model** until spec §15.8 is decided (§4.3).

**Agreed 2026-10-11, from the second draft:**

8. **Typing a value into a lockable label locks it** (§6.1, §5.6).
   Recommended: yes, since a typed number is an exact intent.
9. **`corner(a, b)`** as a spec addition for obtuse corner locks (§5.6).
   Now in spec §6.5 and the evaluator.
10. **The line tool writes chained `line`s** instead of a `polyline`
    (§5.2), so segments can carry locks.
