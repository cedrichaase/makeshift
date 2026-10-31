# makeshift language — specification v0.1 (draft)

Status: **draft**. The v0 evaluator (`makeshift render`) implements most of
it; **Known gaps** in `CHANGELOG.md` lists what is missing, and
`docs/research/evaluator-notes.md` has the evaluator's judgement calls.
Places marked **[open]** are undecided; see §15.

File extension: `.shift`. Encoding: UTF-8.

---

## 0. A taste

```
makeshift 0.1

## Wall thickness of the bracket
param wall = 4mm min: 2mm max: 8mm
param screw = m4

sketch profile on: xz
  foot = rect at: (0, 0) size: (40, wall) anchor: bottom_left
  upright = rect at: (0, 0) size: (wall, 30) anchor: bottom_left

body bracket
  l = extrude profile by: 20 symmetric: true
  fillet edge(l.side(foot.top), l.side(upright.right)) r: 3
  hole screw at: [(25, -5), (25, 5)] on: l.side(foot.top) style: countersink
  hole screw at: [(-5, 20), (5, 20)] on: l.side(upright.left) style: countersink

export bracket
```

The two overlapping rectangles merge into an L (§6.4). The fillet and both
hole patterns refer to faces by the sketch edge that generated them (§8), so
changing `wall` or the leg lengths keeps every reference valid. The sections
below define each piece.

---

## 1. Design principles

1. **Text is the source of truth.** The GUI never edits geometry directly.
   Every gesture becomes an edit to the text, and the text is re-evaluated.
   Undo is text undo.
2. **One canonical form.** `makeshift fmt` gives every program exactly one
   layout (§12). GUI edits, LLM output and hand edits converge on it, so
   diffs stay small.
3. **Few brackets.** Blocks are set by indentation. Commands take labelled
   arguments without parentheses or commas. Brackets only appear for
   tuples, lists and function calls inside expressions.
4. **History-based and named.** A body is an ordered list of features. Faces
   and edges are referenced through the feature that made them
   (`plate.end`, `boss.side(c)`), not by index. That is how references
   survive edits (§8).
5. **Maker defaults.** Millimetres, Z up, parts sit on the build plate,
   fastener presets (`m3`), heat-set insert holes, 3MF/STL export.
6. **Readable by LLMs.** The grammar is regular, there is one way to write
   each thing, labels say what they mean, and errors carry source spans and
   suggestions.
7. **Pure and deterministic.** No I/O beyond declared exports, fonts and
   the drawings `svg` imports (§6.3, 2026-10-14), and the reference files
   tools compare against (§7.2, 2026-10-30), which never affect geometry.
   The same text and files give the same geometry.

---

## 2. Lexical structure

**Comments.** `#` to end of line. `##` comments directly above a `param`,
`def` or `body` are *doc comments*. Customizer UIs and the language server
show them.

**Indentation.** Spaces only; a tab in indentation is a syntax error.
Indentation is significant, as in Python: the lexer emits `INDENT`/`DEDENT`
tokens. Blank lines and comment-only lines are ignored for indentation.
Inside `()` and `[]` newlines and indentation are ignored (implicit line
joining).

**Identifiers.** `[A-Za-z_][A-Za-z0-9_]*`. Convention: `snake_case`.

**Keywords** (reserved, cannot be identifiers):
`makeshift param sketch body def for in if else then constrain assert
export and or not true false none through`. A keyword followed by `:` is
a label name, so `arc … through: m` works; a `def` parameter can't be
named after one (2026-10-12).

**Numbers.** Decimal: `12`, `0.4`, `1e-3`. An optional unit suffix follows
with no space:

| Kind | Suffixes | Default for a bare number |
|---|---|---|
| length | `mm` `cm` `m` `in` | `mm` |
| angle | `deg` `rad` `turn` | `deg` |
| force, torque | `N` `kN`, `Nm` | none (2026-10-14, §16.1) |
| mass | `g` `kg` | none |
| temperature | `degC` | none |

`2mm`, `0.5in`, `45deg`, `0.25turn`. A leading `.` (`.5`) is not allowed;
write `0.5`.

**Strings.** Double-quoted, with `\"`, `\\`, `\n`, `\t` and `\u{hex}`
escapes. `{expr}`
interpolates; `{{` and `}}` are literal braces. Lengths interpolate as their
value in mm with no unit: `"{w}x{d}"` → `"60x40"`.

**Operators and punctuation.**
`+ - * / % ^ == != < <= > >= .. ..= = : , . ~ ( ) [ ]`

---

## 3. Syntax

### 3.1 Statements

A file is a sequence of statements. One statement per line, except where a
statement continues onto later lines (§3.3) or opens a block.

| Form | Example |
|---|---|
| version header | `makeshift 0.1` (optional; first statement if present) |
| parameter | `param wall = 2mm min: 1mm max: 4mm` |
| binding | `gap = wall / 2` · `c = circle at: (0, 0) d: 5` |
| command | `fillet plate.end.edges r: 1` |
| sketch block | `sketch base on: xy` + indented block |
| body block | `body bracket` + indented block |
| definition | `def standoff h: 6mm screw: m3` + indented block |
| loop | `for i in 0..4` + indented block |
| conditional | `if lid` + block, then optional `else if cond` / `else` blocks |
| constraint | `constrain a.length == 40` |
| assertion | `assert wall >= 1.2mm message: "too thin to print"` |
| export | `export bracket file: "bracket.3mf"` |

### 3.2 Commands

```
command  := IDENT [subject] {label}
subject  := expr      -- must start with IDENT, NUMBER, STRING, true/false/none/through
label    := (IDENT | keyword) ":" expr   -- e.g. `through:` (§2)
```

- **At most one positional argument**, the *subject*. It comes first:
  `extrude base`, `hole m3`, `text "hi"`.
- Everything else is labelled. Labels can be given in any order; the
  formatter sorts them (§12).
- **The subject cannot start with `(`, `[`, `-`, `+` or `~`.** This keeps
  parsing unambiguous: `a - b` is always an expression, never the command
  `a` with subject `-b`. Wrap such values in a label instead
  (`move by: (-5, 0, 0)`).
- A label's expression runs until the next `IDENT :` or the end of the
  line. That needs no commas, because `:` is never an operator.
- Commands are statement-level only. In expressions, use call syntax with
  parentheses and commas: `grid(count: (3, 2), pitch: 20)`.
  The labels are the same in both forms.
- On the right of `=`, a single identifier such as `x = foo` is resolved
  semantically. If `foo` names a command or `def`, it is invoked with no
  arguments; otherwise it is a value. Followed by continuation lines
  (`x = foo` + `    at: …`), it is always a command.

### 3.3 Continuation lines

When a command is too long, its labels continue on following lines indented
**4 spaces deeper**. A continuation line is recognised by starting with
`IDENT :`, which no statement can start with:

```
hole m3
    at: [(-20, 15), (20, 15), (-20, -15), (20, -15)]
    on: plate.end
    style: insert
```

After any continuation lines, an indented **block** may follow, 2 spaces
deeper than the command.

### 3.4 Expressions

Precedence, from lowest to highest:

| Level | Operators | Associativity |
|---|---|---|
| 1 | `if c then a else b` | — |
| 2 | `or` | left |
| 3 | `and` | left |
| 4 | `not` | prefix |
| 5 | `== != < <= > >=` | none (no chaining) |
| 6 | `..` `..=` (ranges) | none |
| 7 | `+ -` | left |
| 8 | `* / %` | left |
| 9 | unary `-` `+` `~` | prefix |
| 10 | `^` | right |
| 11 | call `f(…)`, member `.name`, index `[i]` | postfix |

Atoms:
- number (with optional unit), string, `true` `false` `none` `through`
- identifier
- tuple `(a, b[, c])`, a parenthesised expression `(a)`
- list `[a, b, …]` (a trailing comma is allowed)

`~expr` marks a **solver hint** (§6.5). It is only meaningful inside a
sketch.

### 3.5 Grammar (EBNF)

```ebnf
file        = { NEWLINE } [ "makeshift" version NEWLINE ] { statement } ;
statement   = ( simple | compound ) ;
simple      = ( param | binding | command | constrain | assert | export ) NEWLINE ;
compound    = sketch | body | def | for | if ;

param       = "param" IDENT "=" expr { label } ;
binding     = IDENT "=" ( command | expr [ for_label ] ) ;
for_label   = "for" ":" expr ;                         (* §16.2; 2026-10-14 *)
command     = IDENT [ subject ] { label } [ continuation ] ;
constrain   = "constrain" expr ;
assert      = "assert" expr { label } ;
export      = "export" expr { label } ;

sketch      = "sketch" [ IDENT ] { label } NEWLINE block ;
body        = "body" IDENT { label } NEWLINE block ;
def         = "def" IDENT { param_decl } ( NEWLINE block | "=" expr NEWLINE ) ;
param_decl  = IDENT ":" ( type | expr ) ;              (* `h: length` required, `h: 6mm` default *)
for         = "for" IDENT "in" expr NEWLINE block ;
if          = "if" expr NEWLINE block
              { "else" "if" expr NEWLINE block } [ "else" NEWLINE block ] ;

block       = INDENT statement { statement } DEDENT ;
continuation= NEWLINE CONT_INDENT label { label } { NEWLINE label { label } } DEDENT ;
label       = ( IDENT | KEYWORD ) ":" expr ;   (* `through:` is a label (§2) *)
subject     = expr ;            (* first token ∈ IDENT NUMBER STRING true false none through *)
```

The grammar lets a command line open a block (`command NEWLINE block`), but
in v0 no command takes one: a `def` macro is called with labels only (§9),
and a command followed by a block is an error. (2026-10-12: this sentence
used to give "a call to a block-taking `def`" as an example, but §9 defines
no block arguments.) Command and `def` heads are bare identifiers, never
dotted paths.

---

## 4. Types and units

| Type | Literals and examples |
|---|---|
| `number` | `3`, `0.5` (unitless) |
| `length` | `2mm`, `1in`; a bare number in a length slot means mm |
| `angle` | `45deg`; a bare number in an angle slot means degrees |
| `bool` | `true`, `false` |
| `string` | `"PLA"` |
| `vec2` / `vec3` | `(10, 5)` / `(10, 5, 2)`; components are lengths |
| `list` | `[1, 2, 3]` |
| `range` | `0..4` (half-open), `0..=4` (inclusive) |
| `dir` | built-ins `x` `y` `z` (unit axes), with `-z` and so on; any `vec3` |
| `plane` | `xy`, `xz`, `yz`, `xy.offset(10)`, a planar face |
| `fastener` | `m2` `m2_5` `m3` `m4` `m5` `m6` (§10.2) |
| `sketch`, `entity` | sketch results (§6) |
| `body`, `feature` | body results (§7) |
| `face`, `edge`, `faces`, `edges` | topology references (§8) |
| `force`, `torque`, `mass`, `temperature` | `80N`, `2Nm`, `40g`, `60degC` (§16.1) |
| `requirement`, `target` | manufacturing intent (§16) |

**Unit rules:**
- Arithmetic is dimension-checked. `length ± length` → length.
  `length * number` → length. `length / length` → number.
  `length * length` is allowed only as an intermediate value; it is an error
  if it reaches a length slot.
- A bare number combined with a length (`wall + 2`) takes the unit `mm`.
  The same applies to angles and `deg`.
- `sin`, `cos` and `tan` take angles. `asin` and similar return angles.

**Members:**
- `vec2` and `vec3` expose `.x .y .z`.
- A face exposes `.center` (a vec3, the centroid) and `.normal` (a dir).
  Planar faces (and sets of coplanar faces) also expose `.bounds`, in the
  face's sketch frame (§6.2): `.w` and `.h` along u and v, `.min` and
  `.max` as vec2 (2026-10-12).
- `bounds` exposes `.w .h .min .max`. Sketch entities expose `.bounds` in
  their sketch frame.

**Comparisons** of lengths use exact values. Kernel tolerances only apply
inside the kernel. `==` and `!=` compare tuples, points and lists
component-wise, and directions after normalising (`(0, 0, 2) == z`);
values of different kinds are unequal (2026-10-12).

---

## 5. Program structure and evaluation

- Evaluation runs **top to bottom**. A name must be bound before it is used,
  except `def`s, which are hoisted within their file.
- Bindings are **immutable** in their scope. Re-binding a name in the same
  scope is an error. Inner scopes (blocks, loop bodies) may shadow outer
  names and built-ins, which earns a lint warning.
- Top level may contain `param`s, value bindings, `def`s, `sketch`es,
  `body`s, `assert`s and `export`s.
- **Parameters** (`param`) are top-level values a UI can override (the
  customizer, the CLI `-D wall=3mm`, an LLM). They take optional labels
  `min:` `max:` `step:` `options: [...]`, which the default and every
  override must satisfy. `options:` lists the allowed values (any values
  bound before the param, such as targets, §16.3, 2026-10-14). `step:`
  requires a whole number of steps from `min:` (from zero without `min:`),
  to within 1e-6 of a step. Any other label earns a warning (2026-10-12).
- **Exports** say what gets written out (§11). Without any `export`, the
  CLI exports every top-level body. The viewport shows the exported bodies
  and hides the others; hiding and showing bodies there is view state, not
  part of the source (2026-10-12, design doc §4.5).
- A `for` loop over a list or range runs its block once per element. Names
  bound inside a loop become **lists** outside it: `h` bound in a 4-pass
  loop is visible afterwards as `h[0]` … `h[3]`.
- An `if` block runs at most one of its branches. Names bound in only some
  branches are not visible after the `if`.

---

## 6. Sketches

### 6.1 Sketch blocks

```
sketch base on: xy
  r = rect at: (0, 0) size: (60, 40) round: 4
  holes = circle at: r.inset(5).corners d: 3.4
```

- `on:` takes a plane or a planar face. The default is `xy`.
- `sketch` can be used at top level (a shared sketch) or inside a body.
- A sketch block may be **anonymous** (`sketch on: plate.end`).
- **Entity names are visible after the sketch, in its enclosing scope.**
  They can be used unqualified (`foot.top`), and for a named sketch also
  qualified (`profile.foot.top`). If two sketches in scope bind the same
  entity name, the unqualified use is an error ("ambiguous: `foot` is bound
  by sketches `a` and `b`") and must be qualified. Decided 2026-10-10; this
  matches the corpus usage in examples 03, 08 and 09.
- The value of a sketch is its **profile**: the closed regions of its
  non-construction entities (§6.4).

### 6.2 Sketch frame

Every sketch has a 2D frame (u, v) and a normal n:

| `on:` | u | v | n |
|---|---|---|---|
| `xy` | +x | +y | +z |
| `xz` | +x | +z | −y (seen from the front) |
| `yz` | +y | +z | +x (seen from the right) |
| planar face | `v × n` | world +z projected onto the plane (world +y if the face is horizontal) | outward normal |

The origin is the world origin projected onto the plane. For a face this is
deterministic and does not depend on the face's shape. Use `face.center`
for centre-relative placement. Sketches see the face as from outside, so
`(10, 0)` on a top face is +x, and on a front face it is +x seen from the
front.

3D points used inside a sketch (such as `plate.end.center`) are projected
into the sketch frame automatically.

### 6.3 Entities (v0)

Placement always uses `at:`. Sizes use `size:` for two-dimensional extent,
and `d:` / `r:` / `w:` for single dimensions.

| Command | Labels | Exposes |
|---|---|---|
| `point` | `at:` | `.x` `.y` |
| `line` | `from:` `to:` | `.start` `.end` `.mid` `.length` `.angle` |
| `arc` | `from:` `to:` and one of `through:` / `r:`; or `at:` `r:` `start:` `end:` (angles) | `.start` `.end` `.center` `.r` |
| `circle` | `at:` and `d:` or `r:` | `.center` `.d` `.r` |
| `teardrop` | `at:` and `d:` or `r:`; `tip:` (default 90deg) `angle:` (default 45deg) `cap:` | `.center` `.d` `.r` |
| `rect` | `at:` `size:` `anchor:` (default `center`) `round:` `angle:` | `.left` `.right` `.top` `.bottom` (edges, each with `.start` `.end` `.mid` `.length` `.angle`), `.corners` (bl, br, tr, tl), `.center` `.w` `.h`, `.inset(d)` |
| `slot` | `from:` `to:` `w:` | `.start` `.end` |
| `polygon` | `sides:` `at:` `d:` `across:` (`corners` default, or `flats`) `angle:` | `.corners` `.edges` |
| `polyline` | `points:` `closed:` `round:` | `.segments` `.points` |
| `text` | subject string; `at:` `size:` `font:` `align:` (`left` / `center` / `right`) `valign:` (`baseline` / `center` / `top` / `bottom`) | `.bounds` |
| `offset` | subject entity; `by:` (negative goes inward) | — |
| `svg` | subject file name; `at:` `w:` or `h:` `anchor:` (default `center`) `angle:` | `.bounds` |

Entity edges (rect sides, polygon `.edges`, polyline `.segments`) read like
a `line`: `.start` `.end` `.mid` `.length` `.angle`, in sketch coordinates
like `.corners`, running counter-clockwise round a rect (`.bottom` goes from
bottom left to bottom right). A rect side runs corner to corner and a
polyline segment point to point, ignoring `round:` (added 2026-10-13).

Every entity accepts `construction: true`, which makes it reference geometry
only. `anchor:` takes the 9 compass points of the entity's bounds:
`center top bottom left right top_left top_right bottom_left bottom_right`.

**Text** (decided 2026-10-11). `text "hi" at: p size: 5mm` lays out one
line of text with its anchor at `p`:

- `size:` is required. It is the **cap height**, the height of "H", so
  `size: 8mm` makes capitals 8 mm tall. Round letters overshoot it slightly.
- `align:` (default `left`) places `at:` at the start, middle or end of the
  advance width. `valign:` (default `baseline`) uses font metrics, not the
  ink: `top` is the cap height, `center` half of it, and `bottom` the
  descender. So the text doesn't move when the string changes.
- `font:` names a font **bundled with makeshift**. System fonts are never
  used, so the same text gives the same geometry everywhere (§1.7). The
  bundled fonts are `"Inter"` (the default) and `"Inter Bold"`, Inter 4.1;
  and, added 2026-10-14, `"IBM Plex Mono"`, `"Zilla Slab"`, `"Varela
  Round"`, `"Bebas Neue"`, `"Allerta Stencil"` and `"Pacifico"`, all under
  the SIL Open Font License. Names ignore case, and `"Inter Regular"`
  means `"Inter"`.
- Kerning and ligatures are applied. A line break is `unsupported`.
- Each glyph contour joins the containment classification as a separate
  loop (§6.4). As a region-arithmetic operand, text is its ink: `r - t`
  removes the letters' strokes, so counters stay as islands.
- `.bounds` is the box around the ink.

**Offset** (decided 2026-10-12). `offset r by: d` is a new closed entity:
the outline of `r` moved outward by `d`, or inward when `d` is negative.
- The subject must be a closed entity (circle, rect, slot, polygon, closed
  polyline, another offset); an open one is an error, and text is
  `unsupported`. A list subject gives one offset per element.
- Lines move along their normal; arcs and circles keep their centre.
  **Joins are round:** where the moved outline would leave a gap (convex
  corners going outward, concave corners going inward), it is closed by an
  arc of radius |d| around the corner, so every point of the result is
  exactly |d| from the subject. Where the moved pieces overlap (concave
  corners going outward, convex corners going inward), they are cut back
  to their intersection, so those corners stay sharp. This matches draft
  (§7.1), where sharp convex corners also round over.
- Pieces that vanish (a short edge, an arc smaller than an inward offset)
  are dropped. An inward offset that leaves nothing is an error; one that
  would split the outline into several, or make it touch itself, is
  `unsupported`.
- The subject is not consumed: both are in the profile unless one is
  `construction`, so `offset r by: -2` inside `r` makes a 2 mm wall
  (§6.4).

**SVG import** (decided 2026-10-14, ADR 0004). `svg "logo.svg" at: p
w: 30mm` adds the filled shapes of an SVG file to the sketch:

- The file name is a string, relative to the directory of the `.shift`
  file (an absolute path also works). Unsaved text can only use absolute
  paths.
- The drawing keeps the file's own size, at 96 SVG user units per inch
  (`width="30mm"` is 30 mm wide). `w:` or `h:` (not both) scale it
  uniformly to that width or height of its bounds. `anchor:` is the point
  of those bounds placed at `at:` (default `(0, 0)`), and `angle:` turns
  it about `at:`. The file's y axis points down; the sketch's v points up,
  so the drawing reads as it does on screen.
- Every **filled** path (and shape element) is one shape. A shape's
  subpaths are classified by containment among themselves (§6.4), and the
  shapes are unioned: overlapping layers merge, they don't cut holes in
  each other. Paths with no fill are left out; one drawn only with a
  stroke earns a warning (convert strokes to paths). A file with no
  filled shape is an error.
- Text and raster images in the file are `unsupported`; clip paths and
  masks are ignored with a warning.
- As a whole, the drawing joins its sketch's containment classification
  as one piece, so inside a `rect` it becomes a hole (with its own holes
  as islands). As a region-arithmetic operand it is its area.
  `.bounds` is the box around the placed shapes. `offset` of an `svg` is
  `unsupported`.

**Teardrop** (decided 2026-10-14, phase 5 of ADR 0006). `teardrop at: p
d: 8` is a circle drawn out to a point, the shape a printer makes a
horizontal hole in without support: its two sides are tangent to the
circle and meet at `angle:` from the point's axis (45deg, a printer's
overhang limit), `r / sin(angle)` from the centre. `tip:` is the
direction of the point in sketch coordinates (90deg is +v, which on a
face of a body printed upright is up). `cap:`, a distance from the
centre of at least `r`, cuts the point off flat there (a flat bridges a
short way instead of coming to a point). `.d` and `.r` are the
circle's, so the hole keeps its size; its swept faces are `.side(t)`
like a circle's, `.side(t.left)` / `.right` / `.cap` for the point.

**Rounded polylines** (decided 2026-10-12). `round: r` fillets every
corner with radius `r`: every point of a closed polyline, the interior
points of an open one. A segment too short for the fillets at both its
ends is an error at `round:` that says the largest radius that fits.

**Broadcasting.** When a placement label such as `at:` receives a list of
points, the entity is created once per point, and the binding is a list:
`holes = circle at: r.corners d: 3` creates four circles.

### 6.4 Profiles (which regions are material)

The closed loops of non-construction entities are classified by
**containment depth**. A loop's depth is the number of other loops that
fully contain it.

- Depth 0, 2, 4, … loops are **material**. Depth 1, 3, … loops are **holes**.
- Loops at the same depth that overlap are **unioned**.

So circles inside a plate are holes, two overlapping rectangles make an L,
and letter counters (the inside of "O") stay solid when text sits inside a
rectangle. `s.only(a, b)` restricts a profile to some entities, and
`s.region_near(p)` picks one region (the GUI uses this when the user clicks
a region). Both return a region, usable wherever a profile or a
region-arithmetic operand is (decided 2026-10-12):
- `s.only(a, b, …)` takes entities, region-arithmetic results or lists of
  them, all from `s`, and classifies their loops by containment among
  themselves only. Construction entities are an error. It consumes nothing.
- `s.region_near(p)` returns one **material region** of the profile: a
  group of overlapping material loops at one depth, minus the holes
  directly inside them (islands in those holes are regions of their own).
  It is the region containing `p`, or else the one whose boundary is
  nearest to `p`; ties go to the region drawn first.

**Region arithmetic.** When containment isn't enough (a D-shaped hole, a
C-clip), combine entities explicitly. `a + b` is union, `a - b` is
difference, and `intersect(a, b)` is intersection:

```
d_hole = intersect(c, r)
shape = ring + tab - bore - mouth
```

Entities used as operands are **consumed**: they no longer contribute to
the profile themselves, only through the result. Edges of the result keep
their generator, so `extrude`'s `.side(tab.top)` still names the face swept
from whatever part of `tab.top` survived.

### 6.5 Constraints and solver hints

Plain values in a sketch are **fixed**. A value written with `~` is a
**hint**: an unknown the solver may move, starting from that value.

```
sketch clip on: xz
  a = line from: (0, 0) to: ~(30, 0.4)
  b = line from: a.end to: ~(31, 12)
  c = arc from: b.end to: ~(10, 14) r: ~8
  constrain horizontal(a)
  constrain a.length == 30
  constrain perpendicular(a, b)
  constrain tangent(b, c)
  constrain c.r == 8
```

- `constrain` takes either a **relation** `expr == expr` on lengths, angles
  or points, or a **predicate**:
  - `horizontal(l)`, `vertical(l)`
  - `parallel(a, b)`, `perpendicular(a, b)`, `tangent(a, b)`
  - `coincident(p, q)`, `on(p, curve)`, `equal(a, b)`, `concentric(a, b)`
  - `midpoint(p, l)`, `symmetric(a, b, about: l)`: `a` and `b` mirror
    each other about the line `l`. They are two points, or two lines, whose
    start points and end points are mirrored pairwise (decided
    2026-10-12).
  - Arguments may be labelled with their names as written here
    (`parallel(a: l1, b: l2)`); positional ones come first.
  - `distance(p, q) == 10`, `angle(a, b) == 30deg`. `angle` is the
    unsigned angle between the undirected lines, in [0°, 90°]. Hints
    decide which of the mirror-image solutions is chosen.
  - `corner(a, b) == 120deg`: the inside angle at the end point two lines
    share, in [0°, 180°], measured between the directions from that point
    along each line. It is an error if the lines share no end point. Use it
    for corners of a drawn outline, where `angle` would have to say `60deg`
    for a 120° corner. Added 2026-10-11.
- **Determinism:** the solver satisfies all constraints and, among the
  solutions, picks the one closest to the hints (least squares on hinted
  unknowns). An under-constrained sketch is therefore still deterministic.
  The editor shows the remaining degrees of freedom.
- A constraint that would move a fixed value is **over-constrained** and is
  an error that names every conflicting constraint. When the GUI adds a
  constraint (a lock, §13), it turns the values that constraint drives into
  hints.
- When you drag a point in the GUI, the editor rewrites the corresponding
  hint (§13).
- Solver choice is [open]: PlaneGCS (LGPL), SolveSpace (GPL), or our own.

---

## 7. Bodies and features

```
body tray
  outer = box size: (80, 60, 40)
  shell thickness: 2 open: outer.top
```

- A body block is an ordered list of **features**, each applied to the
  body's current state. The first additive feature creates the solid.
  A subtractive feature before any material is an error.
- Bind a feature (`plate = extrude …`) to refer to its faces and edges
  later. The GUI introduces names only when it needs one (§13).
- A body may end up as several disjoint solids. That is allowed, with a
  warning, unless `bear` joints join them all into one (parts printed in
  place, §16.9; added 2026-10-16), or the body is a tool: used as the
  operand of `join`, `subtract` or `intersect`, and neither exported (an
  `export` names other bodies) nor made (added 2026-10-31).
- Inside its own block, the body's name means **the current state**:
  `bracket.faces`.

### 7.1 Feature reference (v0)

| Feature | Subject | Labels | Generated references |
|---|---|---|---|
| `extrude` | profile | `by:` (signed length along the sketch normal) `symmetric:` `draft:` | `.start` `.end` `.side(edge_or_entity)` `.sides` |
| `cut` | profile | `depth:` (length or `through`, into the material, against the sketch normal) `draft:` | `.end` (floor; blind cuts only), `.side(e)` `.sides` |
| `revolve` | profile | `axis:` (sketch line or `u` / `v`) `angle:` (default 360deg) | `.start` `.end` `.side(e)` |
| `box` | — | `size:` `at:` `anchor:` (default `bottom`) | `.top` `.bottom` `.left` `.right` `.front` `.back` |
| `cylinder` | — | `d:`/`r:` `h:` `at:` `axis:` (default `z`) `anchor:` (default `bottom`) | `.top` `.bottom` `.side` |
| `sphere` | — | `d:`/`r:` `at:` | `.surface` |
| `fillet` | edges | `r:` | `.faces` |
| `chamfer` | edges | `d:` | `.faces` |
| `shell` | — | `thickness:` `open:` (faces to remove; none: a closed hollow) | `.inner` |
| `hole` | fastener or diameter | `at:` (point or list) `on:` (planar face) `depth:` (default `through`) `style:` `fit:` `tip:` | `.walls` `.floors` |
| `push` | planar face(s) | `by:` | `.end` (the moved faces) |
| `pocket` | planar face(s) | `pattern:` (`hex` default, `grid`, `tri`) `cell:` `rib:` `depth:` (length or `through`) `margin:` (default `rib:`) `round:` `angle:` | `.walls` `.floors` |
| `dogbone` | edges | `d:` | `.walls` |
| `gusset` | edges | `size:` (length or `(a, b)`) `thickness:` `count:` (default 1) | `.slope` `.sides` |
| `mirror` | — | `plane:` `keep:` (default `true`, union with the original) | — (earlier references cover both halves, §8) |
| `join` / `subtract` / `intersect` | body | — | — |
| `move` | — | `by:` (vec3) | — |
| `rotate` | — | `by:` (vec3 of angles, applied x then y then z) or `axis:` `angle:` | — |
| `scale` | — | `by:` (a number, or a tuple of three numbers along x, y and z) | — |

- **Profiles.** A *profile* subject may be:
  - a sketch
  - an entity, or a list of entities
  - a region (§6.4)
  - **a planar face or face set**

  Extruding a face directly (`extrude a.end by: 1.8`) is the text form of
  Shapr3D's "pull a face". The new material follows the face's outline, and
  the extrude direction is the face's outward normal.
  *(2026-10-12)* A face profile works in `extrude` (also `symmetric:`, the
  same prism moved back by half its height), `cut` (against the outward
  normal, into the material; `.end` is the floor) and `revolve`, where
  `axis: u` / `v` are the axes of the face's sketch frame (§6.2) through
  its origin, and a sketch line is taken in its own sketch's frame.
- **Directions:**
  - `extrude` goes along the sketch normal; a negative `by:` reverses it.
  - `cut` goes *against* the sketch normal, which for a sketch on a face
    means into the material.
  - On a datum plane (`xy`, `xz`, `yz`, `….offset(d)`), `cut … depth:
    through` cuts through everything in **both** directions. A blind cut
    there still goes against the normal. *(2026-10-12)* With `draft:`, each
    direction tapers from the plane, so the profile is the widest section.
- **Draft:** positive `draft:` tapers inward as the extrusion grows;
  negative flares outward. `by:` stays the height along the normal, not
  the length of the slanted side. The sides are an offset of the outline,
  so sharp convex corners round over as they flare. *(2026-10-12)* The same
  holds for a negative `by:` and for `cut`, which tapers inward as it goes
  deeper. A drafted `through` cut stops 1 mm past the body's bounding box
  (an undrafted one overshoots further), so the far opening is the profile
  shrunk over the body's depth.
- **Anchors** for primitives: `bottom` means centred in x and y and
  resting on `at:`, which is what you want for parts on a print bed. Other
  anchors are `center` and the box's face and corner names
  (`bottom_left_front` and so on). *(2026-10-12)* A cylinder's anchor is a
  point of its bounding box in its own frame: `bottom` / `top` along the
  axis, `left` / `right` and `front` / `back` along u and v of a sketch
  frame with the axis as its normal (§6.2). For the default axis `z` these
  are world x and y, so `bottom_left_front` puts the box corner at `at:`.
- *(2026-10-15)* **`shell` without `open:`** hollows the body into a
  closed cavity: the solid minus its inward offset by `thickness`.
  `.inner` is the cavity's faces. (Before, it left the body unchanged.)
- *(2026-10-15)* **`hole … tip:`** makes a `clearance` or `tap` hole a
  45deg teardrop, its point in direction `tip:` in the `on:` face's frame
  (§6.2), like the `teardrop` entity (§6.3): a hole printed on its side
  then needs no support. Other styles with `tip:` are `unsupported`.
- **`hole` placement:** `at:` coordinates are 2D, in the frame of the
  `on:` face (§6.2). The hole is drilled along the face's inward normal.
- **`hole` styles:**
  - `clearance` (default)
  - `tap` (a tap drill, for screws threading into plastic)
  - `insert` (a heat-set insert pocket)
  - `counterbore`, `countersink`
  - `nut` (a hex nut trap on the far side)

  `fit:` adds diametral clearance (for example `fit: 0.2mm`).
- **`hole` sizes** come from the fastener (§10.2): `clearance` and `tap`
  use those diameters; `insert` uses `insert_d`; `counterbore` adds a
  `head_d` × `head_h` bore and `countersink` a 90° cone from `csk_d`, both
  over the clearance hole. `depth:` defaults to `through`, except for
  `insert`, which defaults to the fastener's `insert_depth` (a blind
  pocket). A plain diameter subject (`hole 6.5mm`) is a plain hole.
- *(2026-10-12)* **`style: nut`** adds a hex pocket over the clearance hole
  at the far side: where the drill leaves the body, or at `depth:` if one
  is given. It is `nut_af + fit` across flats (no hidden allowance) and
  `nut_h` deep, and two of its flats are parallel to the `on:` face's u
  axis. Its six flats are among `.walls`; the ledge the nut sits against
  is in `.floors`.
- *(2026-10-12)* **`push`** (decided, §15.3) sweeps each planar face along
  its own outward normal, like `extrude <face>`: a positive `by:` joins the
  prism, a negative one cuts it. The body's coplanar faces are merged then, so
  the neighbouring faces grow or shrink rather than gaining a seam, and each
  pushed face's references follow it to its moved position (`b.top` after
  `push b.top by: 5` is the new top). Curved faces are `unsupported: push
  on a non-planar face`.
- *(2026-10-12)* **`move`** and **`rotate`** change the model (§15.8).
  `rotate` turns about world axes through the origin, not about the body's
  centre, for `axis:` and `by:` alike.
- *(2026-10-14)* **`scale`** scales the body about the world origin, like
  `rotate`: `scale by: 2`, or `scale by: (1, 1, 0.1)` to flatten a sphere
  into a dome. Factors are unitless and must be positive (`mirror`
  reflects). Unequal factors may turn curved faces into B-splines, so a
  flattened sphere is no longer `type: sphere`. Earlier references follow the
  scaled faces; the normal and surface-type check of the history guard
  does not apply across a `scale`.
- *(2026-10-14, phase 5 of ADR 0006)* **`pocket`** lightens a plate. It
  lays a pattern of cells over the face, centred on its outline's
  bounds and turned by `angle:`: `hex` cells are hexagons `cell` across
  their flats with points at top and bottom, `grid` cells squares of side
  `cell`, `tri` cells triangles of side `cell`; neighbours are `rib`
  apart everywhere. Only whole cells are cut: each keeps at least
  `margin` from every edge of the face, its holes included, so a cell is
  never clipped into a sliver. `round:` rounds the cells' corners (a
  router's `tool_r`). The cells are cut `depth` into the material along
  the face's inward normal, or `through`. A face where no cell fits is an
  error that gives the face's size; more than 5000 cells is an error (a
  size in the wrong unit).
- *(2026-10-14)* **`dogbone`** relieves inner corners for a router: at
  each straight edge where two flat faces meet in an inner corner, a
  cylinder of diameter `d:` (usually `target.tool`) along the edge, its
  centre `d / 2` from the corner on the bisector, so its rim passes
  through the corner and a square part fits the pocket. An outer edge, a
  curved edge or a curved face beside it is an error.
- *(2026-10-14)* **`gusset`** fills an inner corner with a triangular
  rib: at each straight edge between two flat faces that meet in an
  inner corner, legs of `size:` along both faces (`(a, b)`: `a` along the
  first face of the edge reference, `b` along the second), `thickness:`
  across, centred on the edge; `count:` spreads several evenly along it
  (the `i`th centred at `(i + 0.5) / count` of the edge). The rib is
  joined. Outer edges, and gussets that don't fit along the edge, are
  errors. `.slope` is the hypotenuse, `.sides` the triangular faces.
- These three and `teardrop` were proposed as standard-library `def`s
  once `use` exists (§15.5); they are built in instead, so remedies can
  write them without deciding `use`. Their names stay if a library comes.
- `loft` and `sweep` come later (v0.2).

### 7.2 References to a model (`reference`) (2026-10-30, ADR 0008)

```
body bracket
  base = extrude outline by: 6mm
  reference "bracket.step" solid: 1 rotate: (90deg, 0, 0) move: (0, 0, 12) tol: 0.05mm
```

`reference "<file>"` records that a body is meant to reproduce a solid of
a model file made elsewhere (a STEP file), for tools to compare against
(`compare`, `align`, the viewport ghost). It is a statement inside a body
block and has **no geometric effect**. Evaluation records it and never
reads the file, so the same text gives the same geometry whether or not
the file exists (§1.7). Outside a body block it is an error, reported by
the evaluator (the parser accepts it as any command).

| Label | Meaning |
|---|---|
| subject | the file, relative to the document, as for `svg` (§6.3) |
| `solid:` | which solid of the file, counted from 1 in the file's own order |
| `product:` | the solid by the product name in the file; instead of `solid:`, not with it |
| `rotate:` | `(rx, ry, rz)` angles; the reference is turned about the origin, x then y then z, as `rotate by:` (§7.1) |
| `move:` | `(x, y, z)` offset, applied after `rotate:` |
| `tol:` | length within which body and reference count as the same; default `0.05mm` |
| `except:` | faces of the body (§8) that are known to differ, which tools leave out of their verdict |

- Without `solid:` and `product:`, `solid: 1` is meant.
- Tools compare the body's state **at the statement** (§7), in the
  modelling frame: the reference is first turned into that frame by
  `rotate:` then `move:`. A rigid `rotate` / `move` of the body after the
  statement carries the reference along for display (it is not compared
  again in a different frame).
- A body may hold several `reference` statements (several solids of one
  file, or several files); each is compared with the state at its own
  line.
- A missing file is silent in evaluation, a warning in
  `check --references`, and an error in `compare`.
- Labels are sorted into the order `solid:` `product:` `rotate:` `move:`
  `tol:` `except:` (§12.5). Rename follows the face references in
  `except:`.

---

## 8. References: faces and edges

GUI round-tripping depends on this section. There are three kinds of
reference, from most to least stable. The GUI always writes the most stable
reference it can.

**1. Generator names (stable).** These are faces named by the feature that
created them and the sketch element that generated them: `plate.end`,
`plate.side(r.left)`, `post.side`, `lid.top`. They are resolved through the
kernel's history map **at the point of use**:
- If later features split the face, the reference means all of its
  descendants (a face set).
- If a later feature modifies the face (a fillet trims it), the reference
  follows the modified face.
- If a later feature consumes it completely, the reference is an **error**
  that names the consuming feature and line, for example: `plate.end no
  longer exists: removed by 'cut' at line 14`.

**2. Selectors (semi-stable).** These are queries on the current state:

```
bracket.faces.where(normal: z).max(z)     # highest upward-facing face
plate.edges.parallel(z)                   # vertical edges of a feature
edge(plate.end, plate.side(r.left))       # edges shared by two faces
plate.end.edges + boss.side.edges         # union of sets
plate.edges.except(plate.start.edges)
```

Collections (`faces`, `edges`) support:
- `.where(normal: dir)` and `.where(type: plane | cylinder | …)`
- `.parallel(dir)`, on edges: the straight edges along `dir` (for faces
  use `.where(normal: dir)`)
- `.max(dir)` / `.min(dir)`, the extreme element by centroid; elements
  tied with it (within 1e-6 mm) are kept, so a split face stays whole
- `.near(point)`, the nearest element, by the distance to its nearest
  point; ties (within 1e-6 mm) go to the closer centroid, then the lower
  index (2026-10-12)
- `.except(set)`
- `+` (union)
- `[i]`, by index, which earns a lint warning because it is unstable

**3. Picks (fragile).** `bracket.face_near((x, y, z))` and
`bracket.edge_near(…)` are the last resort, used by the GUI when nothing
better resolves to the clicked element. They pick the face or edge nearest
to the point, with the same tie rule as `.near`. The linter flags them, and
`makeshift fmt --suggest-refs` proposes replacements: the most stable
reference that names the same geometry where the pick is used.

**Edge naming** follows the same scheme: a feature's `.edges` are all edges
of its generated faces (and its `.faces` are those faces, 2026-10-12),
`face.edges` are a face's boundary edges, and `edge(f, g)` gives the
edges two faces share. Either argument may be a set, so
`edge(blk.top, pockets.sides)` gives every pocket's entry edge. Edges have
no history of their own; they are always derived from resolved faces.

*(2026-10-12)* **Mirrored copies.** `mirror keep: true` maps every face (and
edge) to itself *and* its mirror image, so a reference made before the
mirror means a face set covering both halves afterwards (`b.top` is both
tops). The normal check of the history guard does not apply across a
mirror, whose images have reflected normals.

### 8.1 Resolution rules

These rules are informed by the kernel spike, `docs/research/kernel-spike.md`.

- **Sets are deduplicated.** Two different references may resolve to the
  same face.
- **Single-face slots** (`hole on:`, `sketch on:`) accept a face set only
  if every face in it is coplanar. Otherwise it is an error. A face split by
  a slot is still a valid sketch plane.
- **Empty is an error where it would be a silent no-op.** A `fillet` or
  `chamfer` whose edge set resolves to nothing is an error, not an empty
  operation. Upstream edits can change topology (for example a slot moved
  onto a corner), and this is how they surface.
- **Two distinct failure messages:**
  - `… was never created`: the generator produced no face. For example,
    a tool face that lay outside the body.
  - `… no longer exists: removed by '<feature>' at line N`.
- **The open face of a `shell`** keeps its name and afterwards means the
  **rim** (the face's remaining ring). This is what OCCT reports, and it is
  useful: `outer.top` after `shell open: outer.top` is the rim a lid sits
  on.
- **Primitive face names** are fixed world axes at creation:
  - `left` / `right` = −X / +X
  - `front` / `back` = −Y / +Y
  - `bottom` / `top` = −Z / +Z
- **Stability warning:** the evaluator warns when a reference's face or edge
  count changes between two evaluations of the same program, since that
  usually means an edit changed topology under it. References are matched
  by their text, occurrence and enclosing statements (binding name, or kind
  and ordinal), so edits elsewhere don't disturb the comparison. The
  editor compares consecutive renders of the document (2026-10-12).

---

## 9. Definitions (`def`)

Definitions are reusable, parameterised pieces. Parameters use the same
`label: default` syntax as calls. A type name instead of a value makes the
parameter required.

```
def standoff at: vec2 h: 6mm od: 7mm screw: m3
  post = cylinder at: (at.x, at.y, 0) d: od h: h
  hole screw at: at on: post.top depth: screw.insert_depth style: insert
```

- A `def` with a block is a **macro**. Calling it inlines its statements at
  the call site, so it must be called in a matching context: features in a
  body, entities in a sketch.
- Names bound inside it are reachable through the call's binding:
  `s = standoff at: (10, 10)` makes `s.post.top` available.
- A `def` with `= expr` is a **function**, called in expressions:
  `def lerp a: number b: number t: number = a + (b - a) * t`, then
  `lerp(a: 0, b: 10, t: 0.25)`.
- Recursion is allowed for functions, with a depth limit. Macros cannot
  recurse.
- Modules and imports (`use "lib/fasteners.shift"`) come later [open].

---

## 10. Standard library (v0)

### 10.1 Functions

- Arithmetic: `abs min max floor ceil round clamp sqrt`
- Trigonometry: `sin cos tan asin acos atan2`
- Lists: `len sum range`
- `grid(count: (cols, rows), pitch: len | (px, py), at: (0, 0))` returns
  the points of a centred grid. With a vec3 `at:` (such as a face's
  `.center`) the points are vec3s, offset in world x and y; a sketch or
  `hole` projects them into its frame (§6.2).
- `polar(count: n, r: len, start: angle)` returns points on a circle.
- `lerp`
- `str(x, digits: n)`

### 10.2 Fastener presets

Values in mm, verified 2026-10-10. Sources and the alternatives considered
are in [docs/research/fasteners.md](../research/fasteners.md).

| Preset | clearance | tap | head_d (socket) | head_h | csk_d (90°) | nut_af | nut_h | insert_d | insert_len | insert_depth |
|---|---|---|---|---|---|---|---|---|---|---|
| `m2` | 2.4 | 1.6 | 3.8 | 2 | 4.7 | 4 | 1.6 | 3.2 | 4 | 5 |
| `m2_5` | 2.9 | 2.05 | 4.5 | 2.5 | 5.88 | 5 | 2 | 4.0 | 5.7 | 6.7 |
| `m3` | 3.4 | 2.5 | 5.5 | 3 | 6.72 | 5.5 | 2.4 | 4.0 | 5.7 | 6.7 |
| `m4` | 4.5 | 3.3 | 7 | 4 | 8.96 | 7 | 3.2 | 5.6 | 8.1 | 9.1 |
| `m5` | 5.5 | 4.2 | 8.5 | 5 | 11.2 | 8 | 4.7 | 6.4 | 9.5 | 10.5 |
| `m6` | 6.6 | 5 | 10 | 6 | 13.44 | 10 | 5.2 | 8 | 12.7 | 13.7 |

What each column is based on:
- clearance: ISO 273, medium series
- tap: the metal tap drill for coarse thread
- head_d, head_h: ISO 4762 socket head
- csk_d: ISO 10642, theoretical maximum (not the smaller DIN 7991 values)
- nut_af, nut_h: ISO 4032
- insert columns: Ruthex. The hole depth is `insert_len + 1`, which is what
  both Ruthex and CNC Kitchen recommend.

Fields are reached as `m3.clearance`, `m3.insert_depth` and so on.
**[open]** Print-fit variants (self-tapping holes at about 0.9·d, the coarse
clearance series, nut pocket +0.3 mm) and the extra fields proposed in the
research note (`washer_d`, `nut_e`, `pitch`, …). Until then `style: nut`
is exactly `nut_af + fit` across flats (user decision 2026-10-12, §7.1).
*(2026-10-14)* Print allowances will not be table variants. They will
come from process profiles and be used explicitly (`fit:
target.hole_fit`, ADR 0006), so this table stays nominal ISO. The extra
fields are still open.

---

## 11. Export

```
export bracket                                    # bracket.3mf next to the source
export lid file: "lid.stl" rotate: (180, 0, 0)    # flip for printing
export [base, lid] file: "set.3mf"                # several bodies, one plate
```

- Formats come from the extension: `.3mf` (the default), `.stl`, `.step`.
  *(2026-10-12)* `.step` is written from the B-rep (AP214, millimetres),
  one product per body named after it. Its header has fixed values instead
  of a time stamp or user, so the same model gives the same bytes.
- `rotate:` / `move:` change only the exported orientation, not the model.
- Exports are resting on z = 0 by default (`on_bed: true`).

---

## 12. Canonical formatting (`makeshift fmt`)

The formatter works on the lossless syntax tree, so comments survive. Its
output is a fixed point: formatting twice gives the same result.

1. **Indentation:** 2 spaces per block level, and continuation lines are
   indented +4 from their command. No tabs and no trailing whitespace. The
   file ends with exactly one newline.
2. **Header:** `makeshift <version>` is the first line, followed by one
   blank line. The formatter adds it if missing, using the toolchain's
   language version. Comments above the header move below it. The version
   is kept as written.
3. **Blank lines:**
   - exactly one blank line before and after top-level `sketch`, `body` and
     `def` blocks (not `def … = expr` one-liners); the blank line goes
     before the block's leading comments
   - inside blocks, runs of blank lines collapse to one
   - no blank line right after a block opener
4. **Spacing:**
   - one space around binary operators and `=`
   - none around `^`, `..` and `..=`
   - none after unary `-` `+` `~`, or inside brackets
   - `label: value`, with no space before the colon and one after
   - `, ` between elements
   - no space before `(` in calls
5. **Label order:** labels of known commands and `def`s are sorted into
   their **signature order**, the order listed in §6–§11 (for example `at:`
   before `size:` before `anchor:`). Unknown labels keep their relative
   order after the known ones. `for:` goes last, after those (§16.2,
   2026-10-14).
6. **Line width 100.** A command longer than that puts each label on its
   own continuation line (+4). A list or tuple that is still too long breaks
   one element per line, indented +2 from the line holding the opening
   bracket, with a trailing comma. The closing bracket goes on its own line
   at that line's indent. Example: `examples/11_funnel.shift`. Trailing
   comments do not count towards the width. Call arguments do not break
   for width, only when a comment inside them forces it.
7. **Numbers:**
   - written in the shortest form that preserves the value (`2.50mm` →
     `2.5mm`, `1.0` → `1`)
   - leading `0` required (`0.5`)
   - exponent form only when the plain form would need more than 6
     leading or trailing zeros
   - **units are kept as written:** the formatter never converts `1in` to
     `25.4mm`

   Rounding GUI-written values is the editor's job, not the formatter's
   (§13).
8. **Comments:** `# text`, with one space after `#` (`#text` becomes
   `# text`; deeper spacing inside the comment is kept). Trailing comments
   are separated from code by two spaces. Comments stay attached to the
   following statement, or to their line if trailing. A comment on a
   continuation line moves with its label. A comment between the elements
   of a list, tuple or call forces it to break; one in the middle of an
   expression moves to the end of its line.
9. **Strings:** double quotes, with escapes normalised to minimal form:
   only `"`, `\` and control characters are escaped, and `\u{…}` of a
   printable character becomes the character.

The formatter never changes meaning. It may only reorder labels (which are
order-independent) and re-layout.

---

## 13. GUI ↔ text edit mapping

Every gesture is a text edit followed by re-evaluation. The rules below are
normative for the editor and are what makes "text is the source of truth"
work.

| Gesture | Text edit |
|---|---|
| Draw a shape on a plane, outside any body | Append a top-level `sketch sketchN on: <plane>` (or add an entity to the open sketch on that plane), with plain values snapped and rounded |
| Draw a shape on a face | Add an anonymous or named `sketch on: <ref>` inside that face's body, using the most stable reference (§8) |
| File → Import SVG… | An `svg "<file>"` entity, relative to the document when the file is beside it: added to the sketch on the face in sketch mode, otherwise as a new top-level `sketch sketchN on: <plane>`. A drawing whose longer side is under 5 mm or over 200 mm gets `w:` / `h:` of 50 mm (added 2026-10-14) |
| Drag a sketch region out of nothing | Wrap it in a new `body bodyN` with `extrude <profile> by: <d>` |
| Place a text with the Text tool (click, or drag its height) | Add `text "Text" at: (x, y) size: <cap height>` as for a shape (`font:` when the last font picked isn't the default), then select the string so typing replaces it (added 2026-10-14) |
| Edit a text's string, font or size in its bar | Rewrite that literal: the string (escaped, braces doubled), `font:` (inserted when missing), `size:`. A computed one is read-only (added 2026-10-14) |
| Scale a text by a corner of its ink box | Rewrite `size:` and `at:` together, scaling about the opposite corner (about the anchor when `at:` is computed); insert a missing `at:` (added 2026-10-14) |
| Drag a region **out of** a face | `extrude` (join) in the face's body |
| Drag a region **into** a solid | `cut … depth: <d>`; passing all material snaps to `depth: through` |
| Drag an `extrude` cap (`.end` / `.start`) | Edit that feature's `by:` |
| Drag a blind `cut`'s floor (`.end`) | Edit that feature's `depth:` (added 2026-10-11) |
| Drag a primitive's face | Edit the matching `size:` component, and `at:` so the opposite face stays put |
| Drag a side face driven by a single sketch dimension | Edit that dimension (`size:`, `d:`, a `line` endpoint), keeping the opposite side fixed (2026-10-12: a sketch with constraints, or an entity statement that makes several entities, gets a `push` instead) |
| Drag any other face | Append `push <ref> by: <d>`. Repeated drags of the same face edit the same `push` line (2026-10-12: the latest `push` of that face; its `by:` may cross zero, and dragging it to 0 removes the line). A face driven by an expression stays read-only |
| Drag a face whose value is a bare `param` name | Edit the `param`'s default (added 2026-10-11) |
| Select edges, drag the edge handle | Append `fillet <edges> r: <r>` at the end of the body. Further dragging edits that line's value; dragging to 0 removes the line. Re-selecting the same edges or the fillet's `.faces` edits the existing line (extended 2026-10-11) |
| Toggle Fillet / Chamfer | Rewrite the command and its label, keeping the value: `fillet … r: 2` ↔ `chamfer … d: 2` (added 2026-10-11) |
| Widen a selection (Loop, Parallel, Whole feature, Edges between) | Write the matching selector (§8): `f.edges`, `feat.edges.parallel(d)`, `feat.sides`, `edge(a, b)` (added 2026-10-11; Same feature writes `feat.faces` for a cap or a primitive's face, 2026-10-12; Same feature / Shared renamed Whole feature / Edges between, 2026-10-13) |
| Draw a freehand stroke and pick a shape | Write the picked shape as the tools above would: a `circle`, a `rect` (with `angle:` when tilted), a `polygon`, chained `line`s (a right triangle also gets `perpendicular(a, b)` on its right corner and `~` hints, as a lock does), or a `polyline` to keep it freehand. The stroke itself is never written (added 2026-10-14, ADR 0005) |
| Draw connected lines | One `line` per segment, chained by reference: `l2 = line from: l1.end to: (…)`; closing writes `to: l1.start` (added 2026-10-11) |
| Rotate a sketch line, or the corner between two chained lines | Rewrite the moved end point, keeping the line's length. A rect rotates through `angle:`, a slot through its end points (added 2026-10-11) |
| Lock a sketch dimension | Append one `constrain` of a fixed form at the end of the sketch: `l.length == v`, `horizontal(l)`, `vertical(l)`, `l.angle == v`, `perpendicular(a, b)`, `corner(a, b) == v`. Turn the free end points of the line chain into `~` hints; the chain's first point stays plain. Typing a value into a lockable label sets it and locks it (added 2026-10-11) |
| Unlock a sketch dimension | Remove that `constrain` line. A sketch with no `constrain` left gets plain values for its hints back (added 2026-10-11) |
| Drag a sketch point | Rewrite the hint (or plain value) that controls it. In a sketch with constraints, then rewrite every hint of the chain to its solved position, rounded |
| Drag a whole sketch on its plane | Shift every point literal of its entities (`at:`, `from:`, `to:`, `through:`) by the same amount, and write `at:` where it was left at the origin. Snapping it to a centre writes the resulting literals, not a relationship. A sketch with constraints or computed positions is moved in code (added 2026-10-11) |
| Turn or scale a whole sketch by its frame | Rewrite every literal of its entities: points turn and scale about the pivot; `angle:` and an arc's `start:` / `end:` turn; `size:`, `d:`, `r:`, `w:`, `h:`, `round:` and an `offset`'s `by:` scale; insert a missing `at:`, `angle:`, or an `svg`'s `w:`. Points are rounded to 0.01 mm, angles to 0.1°. Whatever refuses a move refuses both; a computed length refuses scaling, and `text` (no `angle:`) refuses turning (added 2026-10-14) |
| Drag a body | Append `move by: (…)` at the end of the body; repeated moves edit that line (added 2026-10-11), and moving back to zero removes it (2026-10-12) |
| Drag a body's rotation ring | Append `rotate axis: <a> angle: <v>` at the end of the body; rotating again about the same axis edits that line (added 2026-10-11). The rotation is about the world axis through the origin, as for any `rotate` (§7.1, 2026-10-12) |
| Rename in the GUI | Rename the binding and every reference (a language-server rename). A new name that is a keyword or built in, already bound in that scope, or would change what another name refers to is refused (2026-10-12) |
| Delete a feature | Remove its line. References to it become errors shown in place, which the user can fix or accept with "delete dependants" (every statement that uses it, transitively). Its block and `##` doc comment go with it; the only statement of a block takes the block's owner along, since a block cannot be empty (added 2026-10-12) |

The interaction design behind this table, including what has no viewport
UI at all, is in `docs/design/interaction.md` (not normative).

Editor rules:
- **What the GUI writes** (added 2026-10-11): literals, `~` hints, command
  names, appended and deleted statements, and three kinds of relationship:
  references (§8), chained line end points, and the lock constraints
  above. It never writes `param`, `def`, `for`, `if`, other constraints,
  or arithmetic expressions.
- **Driven values are read-only** (added 2026-10-11). A value given by an
  expression (anything but a literal or a bare `param` name) has no drag
  handle; the viewport shows the expression instead.
- **No broken commits** (added 2026-10-11). If a dragged value fails to
  evaluate (a fillet too large for its edge), the GUI commits the last value
  that did evaluate and shows the kernel's reason.
- **Rounding:** the GUI writes values snapped to the active grid, or
  rounded to 0.01 mm and 0.1°. It never writes `12.48291`.
- **Minimal edits:** change only the tokens that need to change, then run
  the formatter on the touched statements only.
- **Lazy naming:** when a gesture needs to refer to an unnamed feature, the
  GUI first adds a binding (`cut1 = cut …`), choosing a name from the
  feature kind. *(2026-10-12)* The same goes for an unnamed sketch entity
  whose swept side a reference needs (`rect1 = rect …`, then
  `edge(l.end, l.side(rect1.left))`), if a bare entity statement directly
  in a sketch block (at top level or directly in the body) made exactly
  that one entity. One reference may need several such bindings.
- **Errors do not blank the viewport.** It shows the last good model,
  dimmed, with the error located in both the text and the 3D view.

---

## 14. Diagnostics

Every error has a primary source span, a message in plain terms, and, where
possible, a fix. Evaluation goes on after an error in a top-level
statement; the names that statement would have bound are unavailable, and
their uses are not reported again, so each error is reported once
(2026-10-12):

```
error: reference `plate.end` no longer exists
  --> enclosure.shift:18:13
   |
18 |   hole m3 at: (0, 0) on: plate.end
   |                          ^^^^^^^^^ removed by `shell` at line 12 (open: plate.end)
help: use the inner floor instead: `walls.inner.min(z)`
```

Classes of error:
- syntax errors
- name errors (with "did you mean")
- unit errors (`expected length, found angle`)
- reference errors (§8), with what to use instead: the shell's `.inner`
  faces, the faces of the feature that removed the face, or "did you mean"
  for a misspelt generated name (`.tpo` → `.top`)
- solver errors (over- or under-constrained, with the constraints listed)
- kernel errors: the feature and its line, plus the kernel's reason, for
  example `fillet r: 3 is too large for edge (max ≈ 2.4mm)`
- print lints (warnings, not implemented yet): a wall thinner than
  `min_wall`, overhangs over 45°. *(2026-10-14)* These will be FDM process
  rules. They run only for a body with an `fdm` target, never for plain
  geometry files (ADR 0006).

---

## 15. Open questions

1. ~~File extension~~ **Decided 2026-10-10:** `.shift`.
2. ~~Label reordering by the formatter~~ **Decided 2026-10-10:** the
   formatter reorders labels into signature order (§12.5).
3. ~~The `push` direct-modeling feature in v0~~ **Decided 2026-10-12:** a
   prism along the face's outward normal, planar faces only; a positive
   `by:` joins the swept outline, a negative one cuts it; several faces
   are each pushed along their own normal (§7.1).
4. ~~Printer compensation~~ **Direction decided 2026-10-14:** no global
   setting. Values come from a process target's TOML profile and are used
   explicitly where the code asks (`fit: target.hole_fit`, item 14).
5. **Modules and imports:** `use` syntax, a package story, and a standard
   parts library (gridfinity, threads).
6. **Threads:** real helical geometry or modelled clearance? Probably a
   `thread` feature that is cosmetic by default.
7. ~~Default font~~ **Decided 2026-10-11:** Inter (OFL), bundled as
   `"Inter"` and `"Inter Bold"`. Fonts are referenced by name from the
   bundled set only (§6.3); six more OFL fonts joined it on 2026-10-14 for
   the app's font picker. Loading font files from the project is still
   open.
8. **Assemblies / multi-part placement** for display (`place lid at: …`)
   versus export-only orientation.
9. **Constraint solver** choice and licence (§6.5). The v0 evaluator uses
   its own: Levenberg–Marquardt over the `~` hints, started at the hints,
   by re-evaluating the sketch block.
10. **Selector tolerance:** how close to `z` a normal must be for
    `.where(normal: z)` (proposed: 0.01 rad).
11. **`intersect` means two things:** region intersection in sketches
    (an expression) and body intersection (a feature). Keep the
    overloading, or rename one (`common`)?
12. **Origin for sketches on side faces:** the projected world origin puts
    (0, 0) on the bottom edge of a front face (see
    `examples/02_calibration_cube.shift`, which needs `size / 2`). Should
    there be an `origin: center` label on `sketch`?
13. **Faces of a full `revolve`:** a 360° revolve has no `.start` / `.end`,
    only `.side(e)`. Is that enough?
14. **Manufacturing intent.** **Direction decided 2026-10-14** (ADR 0006,
    `docs/research/manufacturing-intent.md`). Phases 1–4 are specified
    in §16 and implemented (2026-10-14): requirements, `for:`, `fdm` and
    `laser` targets, design rules, remedies, machine profiles, slicer
    settings in the 3MF, order sheets, `make --pin`, and (phase 4) the
    `resin`, `cnc_router`, `sls` and `mjf` targets and service profiles
    (§16.8). The features remedies want (phase 5) follow. Requirements
    (`load`, `environment`, `cost`, …) are values.
    `for:` links any statement to the requirement it serves. Process
    targets (`fdm`, `laser`, `cnc_router`, services) with TOML profiles
    derive materials and settings, but never change geometry implicitly.
    All of it is **optional**: a file without it behaves exactly as
    before. *(2026-10-16)* Strength is estimated for a `load` with
    `held:` (§16.9, ADR 0007): a beam estimate with a duty's safety
    factor, never presented as a guarantee. Temperatures are written `degC`. Targets can be `param`
    options. The exact syntax is settled phase by phase.

---

## 16. Manufacturing intent (2026-10-14, phases 1–4)

What a part has to do and how it is made, written next to its geometry
(ADR 0006, `docs/research/manufacturing-intent.md`). Phase 1 covers
requirements, `require`, `for:` links, the `fdm` target with the bundled
material table, and `make`'s derivation. Phase 2 adds the processes'
design rules (§16.5), remedies (§16.6), the `laser` process, and the
files `make` writes. Phase 3 adds machine profiles (`via:`), slicer
settings in the 3MF, order sheets and `makeshift make --pin` (§16.7).
Phase 4 adds the `resin`, `cnc_router`, `sls` and `mjf` processes and
service profiles (§16.8). *(2026-10-16)* Loads that say where the body
is held are estimated (§16.9, ADR 0007).

**Everything here is optional.** A file without requirements, targets,
`make` or `for:` is a plain geometry file: it evaluates, renders and
exports exactly as before, with the same output bytes and no new
diagnostics, and `makeshift check` doesn't evaluate it. **Nothing here
changes geometry**: a value that shapes a body is always written in the
text (`d: bearing_d + printer.press_fit`).

### 16.1 Requirements

A requirement command makes a value of type `requirement`. Written in a
body block, it applies to that body, bound or not. Written at top level it
is only a value, and a body adopts it with `require <name>` (or a list).
Requirements made by a macro called in a body apply to that body, so a
`def` can supply a standard set. An unbound requirement command at top
level is a warning (it applies to nothing).

| Command | Subject / labels | Kind |
|---|---|---|
| `environment` | `indoor` `outdoor` `wet` `submerged` | hard |
| `temperature` | `min:` `max:` (temperatures, at least one) | hard |
| `chemical` | `oil` `fuel` `ipa` `acetone` `water` `cleaner` | hard |
| `contact` | `food` `skin` `potable_water` | hard |
| `accuracy` | `on:` faces, `tol:` length | hard |
| `weight` | `max:` mass | hard |
| `load` | force; `on:` faces, `dir:` dir, `held:` faces, `duty:` `static` (default) `cyclic` `impact` | soft; estimated with `held:` (§16.9), else unverified |
| `flex` | `on:` faces, `kind:` `snap` `hinge` `spring` | soft, unverified |
| `finish` | `visible` `smooth`; `on:` faces | soft |
| `cost` | `low` `any` | soft |
| `quantity` | count | soft |

The words in this table stand for themselves only in their own position
(`environment outdoor`, `duty: cyclic`), and only while no binding of that
name is visible. Elsewhere they are ordinary names. A requirement with
`on:` points at faces, so it must be written in their body block.

**Hard** requirements filter materials and processes. **Soft** ones rank,
in the order they are written: the first one written is the most
important. `temperature` takes labels because a subject can't start with
`-` (§3.2).

**Units** (§2): force `N` `kN`, torque `Nm`, mass `g` `kg`, temperature
`degC`. These have no default unit, so a bare number is an error
(`load 80` → "write the unit: `80N`"). `N * mm` is a torque. Temperatures
compare and subtract like any quantity.

### 16.2 `for:` links

Every statement accepts the label `for:`: commands and features, bindings,
`param`, `sketch`, `body`, `export`, macro calls and `make`. A value
binding takes `for:` as its only label, after the expression: `t =
cutter.thickness for: cutter` (2026-10-14, phase 2; before, only bindings
of commands could carry it). Its value is a
requirement or target name, `body.name` for a requirement bound in a body,
or a list of them. A link is metadata, never an argument: it is not passed
to a `def`, and it doesn't change what the statement does.

- **Resolution:** at once if the name is bound, else at the end of the
  body the statement is in, else at the end of the file. This is the one
  exception to "bound before use" (§5), so `param wall = 5mm for:
  block.radial` can come before the body that writes `radial`.
- **Errors:** a link to an unknown name, or to something that isn't a
  requirement or target (`for: wall` where `wall` is a length).
- The formatter puts `for:` last (§12.5). Rename follows links, including
  the forward ones and `body.name`.
- `makeshift check` lists the statements that link to each requirement as
  "addressed by". A load or flex that nothing links to says so.

### 16.3 Targets and `make`

A process command makes a `target`, a top-level value bound before the
bodies that use it. The processes are `fdm` and `laser` (2026-10-14,
phase 2), and `resin`, `cnc_router`, `sls` and `mjf` (phase 4, §16.8);
`service` makes a target from a service profile (§16.8). **`fdm`**:

```
printer = fdm nozzle: 0.4 enclosure: false materials: [pla, petg]
```

| Label | Default | |
|---|---|---|
| `nozzle:` | 0.4mm | |
| `enclosure:` | false | ASA, ABS, PA and PC need one |
| `hardened_nozzle:` | false | |
| `materials:` | every bundled FDM material | what the machine has |
| `hole_fit:` | 0.2mm | diametral hole allowance |
| `press_fit:` | 0.05mm | press-fit allowance |
| `xy_tolerance:` | 0.1mm | what it holds, ± |
| `bed:` | not checked | build volume, `(250, 210, 220)` |
| `max_bridge:` | 10mm | the longest bridge it prints without support |
| `via:` | | a machine profile, `"creality/k1"` (§16.7); the other labels win over it |

Its values are members: `printer.nozzle`, `.layer` (half the nozzle),
`.min_wall` (three nozzle widths), `.hole_fit`, `.press_fit`,
`.xy_tolerance`, `.max_overhang` (45deg), `.max_bridge`, `.enclosure`,
`.hardened_nozzle`, and `.process`, the process name as a symbol.

**`laser`** cuts **stock**, a sheet material at one thickness, from the
bundled table (`plywood_3mm` `plywood_4mm` `plywood_6mm` `mdf_3mm`
`mdf_6mm` `acrylic_3mm` `acrylic_5mm`; nominal thicknesses, typical CO₂
kerfs):

```
cutter = laser stock: plywood_6mm
```

| Label | Default | |
|---|---|---|
| `stock:` | every bundled stock | one id, or a list: what the machine has |
| `kerf:` | the stock's | the width the beam removes |
| `xy_tolerance:` | 0.1mm | what it holds, ± |
| `bed:` | not checked | the bed, `(600, 300)` |
| `via:` | | a machine profile (§16.7); the other labels win over it |

Its values: `.thickness`, `.kerf` and `.min_web` (the narrowest web
between cuts the stock keeps sound) of its stock, which need a target
with one stock (else an error says so); `.xy_tolerance`; `.process`.

For every process: in an
expression a process name is that symbol, so `if target.process == fdm`
works. Targets compare by identity, so they can be `param` options:

```
small = fdm nozzle: 0.25
big = fdm nozzle: 0.6
param target = small options: [small, big]
```

and `-D target=big` picks one.

`make <body> with: <target>` asks for derivation, checks and the
process's files, at top level, after the body. One `make` per body. Its
overrides win over derivation. For `fdm`: `material:` (a material id the
target has), `perimeters:` (1–50), `infill:` (percent), `layer:` (length)
and `rotate:` (the print orientation, angles about x, then y, then z, as
`export … rotate:`; it changes no geometry). For `laser`: `stock:`. The
phase 4 processes' labels are in §16.8, and a service's `make` also takes
`finish:`. A `make` label the target's process doesn't take is an error.

`makeshift render` writes, next to the source or into `--out-dir`, for
an `fdm` make `<body>.3mf`, turned by `rotate:` and resting on the bed,
with the made settings per object (§16.7);
for a `laser` make `<body>.svg` and `<body>.dxf` (R12, mm), the outline of
the plate seen from its normal, inner contours first, with a comment
naming the stock (and the profile with its hash) and that the kerf is not
compensated; for a `resin` make `<body>.stl`; for a `cnc_router` make
`<body>.svg`, `<body>.dxf` and `<body>.step`; for an `sls` or `mjf`
make `<body>.3mf`, without slicer settings; for a service the formats of
its `upload` (§16.8). Meshes and STEP are turned by `rotate:` and rest on
the bed. A target whose profile asks for one (a service's by default)
also gets `<body>.order.md` (§16.7). Without any
`export`, a body that has a `make` isn't also exported by default; an
`export` and a `make` that write the same file are an error. With `-o`,
`render` writes the exports as before and writes no `make` files. Since
2026-10-16 any 3MF with a body that has an fdm `make` carries that
make's slicer settings and presets (§16.7), and with `-o` and no
`export` such a body lies as its `make` turns it; the bodies of an
`export` keep the export's orientation.

### 16.4 Derivation and statuses

For each `make`:

1. The target's materials, minus those it can't print (no enclosure, no
   hardened nozzle), are filtered by the hard material requirements
   (`environment`, `temperature`, `chemical`, `contact`). `outdoor` needs
   UV and moisture resistance of at least `fair`; `wet` needs good
   moisture and fair water resistance, `submerged` good for both.
2. The rest are ranked by the soft requirements in written order: `cost
   low` prefers cheaper, a static `load` stiffer, a cyclic or impact
   `load` tougher, `flex` tough (and for `snap` and `spring`, stiff). Each
   one only breaks the ties left by those before it. The table order
   breaks the remaining ties.
3. Settings: layer height half the nozzle (`finish visible` 0.4 ×,
   `smooth` 0.3 ×); perimeters 2, or 3 with a static `load`, 4 with a
   cyclic or impact one; infill 15 % grid, 25 % gyroid with a load, 40 %
   with an impact load.
4. Overrides replace the derived values, and the report shows what would
   have been derived.

Each requirement then gets a status: **met**, **violated**, *(2026-10-16)*
**estimated** (a `load` whose strength estimate holds, §16.9: an
estimate, not a check), **unverified** (nothing can decide it: strength
without `held:`, deflection, the print orientation),
**traded off** (a soft one that a requirement written before it, or an
override, outranked) or **not checked** (the body has no `make`). A
violated requirement is a warning at its statement, not an error: the
geometry is still valid. `accuracy` is met if the target holds the
tolerance. `weight` is met if the body would be light enough printed
solid, else unverified.

The bundled material table (`crates/makeshift-make/materials.toml`) is
versioned with the `makeshift 0.1` header. Its mechanical values are
relative 1–5 scores for ranking, never engineering values.

For `laser`, step 1 also keeps only the stock as thick as the plate (within
0.05mm), and the report's row is `stock`. A laser part's mass is known
(it is solid), so `weight` is met or violated.

`makeshift check` evaluates a file that uses any of this and prints, per
body with requirements or a `make`, the target, the material (or stock)
with the reasons it was chosen, the settings, the design rules (§16.5)
and each requirement's status with its notes. With a profile, the
material or stock row adds its details: `spool:`, a price estimate (an
upper bound, printed solid, multiplied by `quantity`) or the sheet size
and price, and the laser `cut` settings (2026-10-14, phase 3).

### 16.5 Design rules (2026-10-14, phase 2)

A `make` runs its process's rules on the body as it is made: its mesh,
turned by `rotate:` and resting on z = 0. Each rule passes, fails with
**findings**, or is not checked (no geometry, or a bed size the target
doesn't have). A finding is a warning, at the statement that made the
first face it is about, naming faces by their generator references
(`` `b.side(seat)` (line 34) ``). Rules run only for bodies with a
`make`, so a file without one gets no new diagnostics.

| Rule | Checks |
|---|---|
| `fdm/min_wall` | every wall at least `min_wall`: from points on every face, a ray straight into the material measures the thickness (less 0.05mm for the mesh) |
| `fdm/overhang` | no face points down more than 45deg from vertical, except on the bed, under 1mm², or bridged: a hole's ceiling up to `max_bridge` across, or a flat ceiling whose every point has walls going down on both sides within `max_bridge` (along x or y) |
| `fdm/bed` | with `bed:`, the turned body fits (it may turn about z) |
| `laser/plate` | the body is a flat plate of constant thickness: every face parallel or perpendicular to its largest flat face, and the parallel ones at its top or bottom |
| `laser/thickness` | the plate is as thick as the stock |
| `laser/min_web` | the material between cuts is at least the stock's `min_web`, measured in the plate's plane |
| `laser/min_hole` | only for stock with a `min_hole` (sheet metal, §16.8): every inner contour of the outline is at least that wide, its width the smallest of its extents in 8 directions 22.5deg apart (less 0.02mm) |
| `laser/bed` | with `bed:`, the outline fits |
| `resin/min_wall` | every wall at least `min_wall`, ray-cast as `fdm/min_wall` |
| `resin/drain` | no closed voids: a connected part of the surface that encloses a negative volume (its normals point into a cavity) traps resin; the finding names its faces, its volume and its lowest point as printed |
| `resin/cup` | *(2026-10-15)* no hollow open upwards as made: a floor (a face pointing up, below the top) of at least 25mm² from which a ray straight up leaves the body while rays in eight horizontal directions all hit it. The film is above the layer being cured, so each peel pulls a vacuum in such a cup. At most three findings |
| `resin/bed` | with `bed:`, the turned body fits (it may turn about z) |
| `cnc_router/2.5d` | it can be milled from the top with a flat end mill: every face horizontal or vertical (else they "slant"), no down-facing face above the bottom, and nothing above an up-facing or vertical face (a ray straight up meets no material: else an undercut) |
| `cnc_router/thickness` | the plate (the body's height) is as thick as the stock, within 0.05mm |
| `cnc_router/depth` | every pocket depth (from the top to its floor) and the through cut at most the tool's `flute` |
| `cnc_router/corner` | on a horizontal slice through the middle of each band between the bottom, the floors and the top, every inner corner of the material has radius at least `tool_r` (with 3 % slack): a reflex turn above 0.9 rad is sharp (r 0), and a run of smaller turns is an arc of radius length ÷ angle. Every corner is a finding, without a cap |
| `cnc_router/slot` | no gap across air narrower than the tool (horizontal rays from points on each wall, the narrowest per pair of faces, at most 5 findings), and no round hole smaller across than the tool |
| `cnc_router/min_web` | as `laser/min_web`, in the xy plane, against the stock's `min_web` |
| `cnc_router/bed` | with `bed:`, the plate fits the work area (it may turn about z) and is no thicker than the z clearance |
| `sls/min_wall`, `mjf/min_wall` | every wall at least `min_wall`, ray-cast as `fdm/min_wall` |
| `sls/escape`, `mjf/escape` | no closed cavities, found as for `resin/drain`: their unsintered powder stays trapped |
| `sls/bed`, `mjf/bed` | with `bed:`, the body fits whichever way it is turned (its sorted sides fit the build volume's) |

The `resin`, `cnc_router`, `sls` and `mjf` rules are phase 4's (§16.8).
A rule lists at most 3 thin walls, webs, small holes or cavities;
`resin/drain` lists every void. These are checks of what the process can
make, not of strength (P4). *(2026-10-16)* A body with a `load` also
gets the rule `strength` (§16.9): it fails when a load's estimate falls
short, passes when every load with `held:` holds, and is not checked
when none has `held:`. With a `dir:`, a load's notes say how it runs to
the layers as printed (across them, along them, or at an angle).

### 16.6 Remedies (2026-10-14, phase 2)

`makeshift remedies FILE [--json] [--apply ID]` lists rewrites of the
source that fix findings, for each finding the best first. Every remedy
is applied, formatted and evaluated before it is offered: it must
evaluate, the rule it is for must then pass for that body, and no rule
that passed may fail. A remedy that changes geometry links what it
changed to the target with `for:` (added to an existing `for:`).

| Finding | Remedy |
|---|---|
| a thin wall or web | raise a length literal that measures the wall, or a `param` that drives it, by what is missing (rounded up to 0.1mm), and add `for: <target>` |
| an overhang, or too big for the bed | `make … rotate:` with a quarter or half turn; first the turns that keep each `load`'s relation to the layers, then the lower ones. No geometry change |
| the plate isn't as thick as the stock (`laser`, `cnc_router`) | each length literal equal to the plate's thickness becomes `<target>.thickness` (the stock's literal value in a `param` default, or when the target has several stocks), with `for: <target>` |
| an inner corner tighter than the router's tool (`cnc_router/corner`, phase 4) | one remedy for all the body's corners: a `fillet` literal smaller than `tool_r` that matches a measured corner radius (within 15 % + 0.05mm) is raised to `<target>.tool_r`, with `for: <target>`; and sharp corners get one `fillet <edges> r: <target>.tool_r for: <target>` after the body's last statement, on a verified edge reference (names it needs are added as for the GUI, §13). The raised literal ranks first; *(2026-10-14, phase 5)* last, `dogbone <edges> d: <target>.tool for: <target>` for corners a square part must fit |
| an overhang of a hole printed on its side (`fdm/overhang`, phase 5) | every `circle` statement whose swept face overhangs becomes a `teardrop` (one rewrite for all), with `tip:` pointing up as made (after `make … rotate:`; left out when it is the default 90deg) and `for: <target>`; *(2026-10-15)* every `hole` statement whose wall overhangs gets `tip:` (in its `on:` face's frame, whose normal is the drill axis: both ways round are tried). Circles in a horizontal plane are left alone. It ranks before the turns, which change the layers' relation to the loads |
| a closed void (`resin/drain`, `sls/escape`, `mjf/escape`, 2026-10-15) | for each void, `hole <target>.drain_d` (or `.escape_d`) `on:` the outside face that points down as made and lies under the void's centre, nearest first: two holes along the void's longer side when it is at least three diameters long (a drain and a vent), else one at its centre, `depth:` the wall plus up to 1mm into the cavity. One rewrite for all voids, after the body's last statement, with `for: <target>` |
| a violated `weight` (2026-10-15) | `pocket <face> pattern: hex cell: … rib: <target>.min_wall` (or `.min_web`) in the body's largest face pointing up as made, `depth: through` for `laser` and `cnc_router` (with `round: <target>.tool_r`), else the body's height less a floor of one rib; `for: <requirement>`. Cells from half the face's shorter side down; the first that meets the weight is offered. Verified like the others, except that the requirement must become met instead of a rule passing |

*(2026-10-16)* A load whose estimate falls short (`strength`, §16.9) at a
sharp inner corner gets `fillet <edges> r: …` (half the weak section's
thickness, then all of it), then `gusset <edges> size: … thickness: …
[count: 2]` (legs from 2 to 6 times the section's thickness, as thick as
it), each `for: <load>` after the body's last statement on a verified
edge reference; at a rounded corner, a `fillet` radius literal is raised
(to twice the radius, at least the thickness). Then a length literal
equal to the section's thickness (or a `param`) is raised towards what
the estimate needs (the section to √(wanted / factor) times, plus 10 or
30 %), and for FDM when the weak cut lies along the layers, the turns of
`make … rotate:`. Of each kind only the smallest that passes is offered.

Thin walls (`resin`, `sls`, `mjf`) and router webs are thickened; a
body too big for a resin printer, or a router body that some other
quarter turn makes millable, is turned. A body that isn't a plate gets
no remedy: a laser-cut part is a different design (plates joined with
slots), written as such. Slots, depths and powder-bed sizes have no
remedy yet; a resin cup is turned (`make … rotate:`).
Ids are `kind@line` (`orient@42`); a second remedy of the same kind on
the same line gets `-2`.

### 16.7 Machine profiles, slicer settings, order sheets and pinning (2026-10-14, phase 3)

A **profile** describes one machine in a TOML file. A target uses one
with `via:`, whose value is a quoted id: `/`-separated parts of lowercase
letters, digits, `_` `-` `.`, without `..`; a trailing `.toml` is dropped.

```
printer = fdm via: "creality/k1"
cutter = laser via: "makerspace/epilog" stock: plywood_6mm
```

**Lookup**, first match wins:

1. `profiles/<id>.toml` next to the source file;
2. the user's profile directory: `$MAKESHIFT_PROFILES`, else
   `$XDG_CONFIG_HOME/makeshift/profiles`, else `~/.config/makeshift/profiles`
   (the evaluator's `Options::profile_dir`; not searched when unset);
3. the profiles bundled with makeshift, versioned with the language like
   the material table.

A profile that isn't found is an error at the `via:` value, naming where
it looked and the bundled ids. So are a profile for another process
(``profile `creality/k1` is for fdm, not laser``), a TOML or schema error,
and a service profile on a process command or a machine profile on
`service` (§16.8; until phase 4, `kind = "service"` was unsupported). A
profile from the user directory gets a note in the report: a copy in
`profiles/` next to the file would make it reproducible.

**Precedence:** the target's labels win over the profile
(`fdm via: "creality/k1" nozzle: 0.6`). `materials:` and `stock:` narrow
what the profile has. A material or stock word may be any unbound name in
that position; the target checks it against what it has.

**Schema.** Quantities as in the language: a bare number is mm or deg,
other units are strings with a suffix. Unknown keys are errors, except
in `[values]`.

| Section | Keys |
|---|---|
| `[profile]` | `name`, `kind = "machine"` or `"service"`, `process` (`"fdm"`, `"laser"`, and in phase 4 `"resin"`, `"cnc_router"`, `"sls"`, `"mjf"`) (all required); `contact`; `order_sheet` (default false for a machine, true for a service) |
| `[machine]` | fdm: `bed = [x, y, z]`, `nozzle`, `enclosure`, `hardened_nozzle`, `xy_tolerance`, `max_bridge`. laser: `bed = [w, h]`, `xy_tolerance`, `kerf`. The phase 4 processes: §16.8 |
| `[values]` | fdm: `min_wall` (default: three nozzle widths, so it follows `nozzle:`), `hole_fit`, `press_fit`, `max_overhang`. Any other lowercase name is a value of the target's own (`snap_clearance = 0.3` → `printer.snap_clearance`): a length, an angle (`"…deg"`) or a bool. A built-in value name can't be reused |
| `[slicer]` | fdm: `printer`, `print`: OrcaSlicer's preset names; `bed`: its bed type (`curr_bed_type`, e.g. `"Textured PEI Plate"`) |
| `[[material]]` | fdm: `id`; `base` (the bundled id a new id starts from); `spool`; `price` (`"25EUR/kg"`, per `kg` `g` `cm3`); `slicer` (filament preset); `override = { … }` (the table's columns; `chemicals` is merged). Also resin, sls, mjf (§16.8): `base` and the id are bundled materials of the profile's process |
| `[[stock]]` | laser: `id` (a bundled stock, whose values are the defaults, or a new one, which then needs `material`, `thickness`, `kerf`, `min_web`); `thickness` (as measured); `kerf`; `min_web`; `min_hole` (phase 4: turns on `laser/min_hole`); `sheet = [w, h]`; `price` (`"4EUR/sheet"`); `settings = { power, speed, passes }` (any keys: numbers, words or bools). Also cnc_router (§16.8), where a new id needs no `kerf` |
| `[service]` | service profiles only (§16.8) |

Listing materials (or stock) makes them the machine's set, and their
order is the last tie-break. A bundled id with `base`, or an unknown id
without it, is an error.

**Bundled:** `creality/k1`, the original Creality K1: 0.4mm nozzle, bed
220 × 220 × 250, enclosed, `hardened_nozzle = false` (a K1 with a
hardened nozzle sets it in a project copy), `xy_tolerance` 0.1mm;
materials PLA, PETG, ABS, ASA, TPU in that order, with OrcaSlicer's
Creality presets (`Creality Generic PLA` …, for the K1 with a 0.4
nozzle; `bed = "High Temp Plate"`).

**Hash and report.** A profile is identified by the FNV-1a 64 hash of
its bytes (versions, not security), shown as 8 hex digits. The report's
target line names it: `clip → fdm (profile creality/k1: Creality K1,
bundled, a3f825a9)`, or with the file's path for a project or user
profile; a service's says `service <id>: …` (`keeper → sls (service
generic/sls-pa12: Generic SLS service (PA12), bundled, …)`).

**3MF settings.** An fdm `make`'s 3MF carries the made settings per
object, for the slicers to apply on top of the user's own presets:
`Metadata/Slic3r_PE_model.config` (PrusaSlicer: `layer_height`,
`perimeters`, `fill_density`, `fill_pattern`) and
`Metadata/model_settings.config` (OrcaSlicer, Bambu Studio:
`layer_height`, `wall_loops`, `sparse_infill_density`,
`sparse_infill_pattern`). Every 3MF with such a body carries them,
`export` and `render -o` (the app's File → Export) too (2026-10-16).

**Slicer presets** (2026-10-16). When the profile names `printer` and
`print` in `[slicer]` and the chosen material has a `slicer` filament
preset, the 3MF also selects them in OrcaSlicer:
`Metadata/project_settings.config` names the printer, the print and one
filament per distinct preset (`filament_settings_id`, with a colour per
slot), and each object's `extruder` in `model_settings.config` is its
filament (bodies without a `make` take the first). Orca fills every key
the file leaves out from the named **system** preset, so the presets
open unmodified; a name the slicer doesn't have, or a user preset, comes
up as a modified preset of defaults. `curr_bed_type` is `[slicer]
bed`, else `High Temp Plate`, Orca's own default for printers that name
none. Made bodies whose profiles name different presets get settings
only. PrusaSlicer gets **no project config**: it fills every key a
project config leaves out with its built-in default, so a partial one
would replace the user's printer preset; the preset names stay on the
order sheet.

**Order sheet.** With `order_sheet = true`, `make` also writes
`<body>.order.md`: a table of the process, the machine (name, id, hash),
contact, quantity, the material or stock with its details, each setting,
the slicer presets, `finish` requirements with their faces, and the
files; then sections for `accuracy` tolerances on their faces, the
requirements with their status, and the design rules. It says "Not
ready" when a requirement is violated or a rule fails.

**`makeshift make FILE [--pin] [--out-dir DIR] [-D name=value]…`** writes
the files of the `make` statements only. `--pin` writes each `make`'s
derived choices into it as labels it doesn't set yet (fdm `material:`
`perimeters:` `infill:` `layer:`, laser `stock:`), formats and
re-evaluates, and writes nothing unless the pinned source derives the same
material and settings. Phase 4 pins resin `material:` `layer:`,
cnc_router `stock:`, sls and mjf `material:`, and a service's `finish:`.
Pinning fixes the choices, not the machine values: `printer.min_wall`
still follows the profile.

### 16.8 Resin, routers, powder-bed printing and services (2026-10-14, phase 4)

Four more processes, and services. Their targets are built alike: from
the profile's values (`via:`) or generic ones, then each label written
on the target over them. `materials:` and `stock:` narrow, material and
stock words, `.process`, a profile's own `[values]` and `param` options
work as for `fdm` and `laser` (§16.3, §16.7). Each process has its own
catalogue of the bundled table, and a `make` label it doesn't take is
an error.

**`resin`** prints photopolymer resin (MSLA, SLA):

```
printer = resin via: "elegoo/saturn-4-ultra-16k"
```

| Label | Default | |
|---|---|---|
| `materials:` | every bundled resin | what the machine has |
| `layer:` | 0.05mm | the machine's layer height |
| `hole_fit:` | 0.2mm | diametral hole allowance |
| `press_fit:` | 0.05mm | press-fit allowance |
| `clearance:` | 0.5mm | between moving parts, per side |
| `xy_tolerance:` | 0.1mm | what it holds, ± |
| `bed:` | not checked | build volume, `(211.68, 118.37, 220)` |
| `via:` | | a machine profile; the other labels win over it |

Its values: `.layer`, `.min_wall` (0.6mm, a wall standing on its own on
a consumer MSLA printer), `.min_hole` (0.8mm), `.drain_d` (3.5mm, a drain
hole), `.hole_fit`, `.press_fit`, `.clearance`, `.xy_tolerance`,
`.process`. `min_wall`, `min_hole` and `drain_d` are set only by a
profile.

`make` takes `material:`, `layer:` and `rotate:`. The resin is filtered
and ranked as in §16.4. The layer is the machine's, at most 0.03mm with
`finish smooth`. The `exposure` setting says it comes from the resin's
own slicer profile: it depends on the resin, its colour and the printer,
so makeshift never derives it. A resin print is solid, so `weight` is
met or violated; `finish` is unverified (supports leave marks: turn
cosmetic faces away from them); a price estimate is without supports. It
writes `<body>.stl`, which every resin slicer reads; no resin slicer
reads settings embedded in a file, so they are in the report and on the
order sheet.

**`cnc_router`** mills a plate from the top (2.5D) with a flat end mill,
from stock of the plate's full height: through cuts, and pockets at
depths.

```
router = cnc_router via: "carbide3d/shapeoko-5-pro-4x4" stock: plywood_18mm
```

| Label | Default | |
|---|---|---|
| `stock:` | every bundled router stock | one id, or a list |
| `tool:` | 6.35mm | the end mill's diameter |
| `flute:` | 19mm | its cutting length: the deepest it cuts beside a wall |
| `xy_tolerance:` | 0.2mm | what it holds, ± |
| `bed:` | not checked | the work area and the z clearance, `(1237, 1237, 100)` |
| `via:` | | a machine profile; the other labels win over it |

Its values: `.thickness` and `.min_web` of its stock (one stock, else an
error, as for `laser`), `.tool`, `.tool_r` (half the tool), `.flute`,
`.xy_tolerance`, `.process`.

`make` takes `stock:` and `rotate:` (which way up it is milled). The
stock is chosen as for `laser`: as thick as the body (within 0.05mm),
then by the requirements. Settings: `tool` (`6.35mm end mill, 19mm
flute`), `depths` (`through 18mm; pocket 10mm`, deepest first) and
`cut`, the profile stock's `settings`. With a profile the report shows
the sheet and price, and aluminium gets a note (a single-flute bit,
shallow passes, lubricant). `weight` is met or violated. Toolpaths, tabs
and feeds stay in CAM, and no geometry changes for the tool: a corner
that needs its radius says `target.tool_r` (§16.6).

It writes `<body>.svg`, `<body>.dxf` and `<body>.step`. The SVG and DXF
have one layer per operation and depth: `POCKET_<d>mm` for each pocket
depth from the top, shallowest first (the boundary of its floor, seen
from above), then `PROFILE_THROUGH_<t>mm` (the outline and the through
holes, sliced just above the bottom). In the SVG each layer is a `<g
id="…">`: a pocket layer is one path filled grey by depth, as Easel reads
it (`255 × (1 − depth / thickness)`: white no cut, black through),
`fill-rule="nonzero"` with the floor's holes wound the other way; the
through layer strokes the outline and fills its holes black. The DXF is
R12 in mm, as the laser's. A comment names the body, the stock, its
thickness, the tool and the profile with its hash, and says that depths
are from the top and that toolpaths and tabs are set in CAM. The STEP is
the B-rep as made, for CAM that reads the floors from the solid
(Fusion).

**`sls`** and **`mjf`** print nylon in a powder bed, mostly at a
service. The loose powder holds the part, so nothing needs support. The
two share labels, values, rules and derivation, and differ in their
names, catalogues and profiles.

| Label | Default | |
|---|---|---|
| `materials:` | every bundled material of the process | what the machine or service has |
| `xy_tolerance:` | 0.3mm | what it holds, ± |
| `bed:` | not checked | build volume, `(340, 340, 600)` |
| `via:` | | a machine profile; the other labels win over it |

Its values: `.min_wall` (0.8mm), `.min_hole` (1.5mm), `.escape_d` (4mm,
an escape hole for the powder), `.clearance` (0.5mm, between parts
printed assembled), `.hole_fit` (0.3mm), `.xy_tolerance`, `.process`. All
but `xy_tolerance` are set only by a profile.

`make` takes `material:` and `rotate:`. The material is filtered and
ranked as in §16.4. There are no settings: the layer and the orientation
are the service's or the operator's, and a reason line says so. `weight`
is met or violated (the part is solid); `finish` is unverified (the
parts are matte and slightly grainy) unless a service's finish meets
it. It writes `<body>.3mf`, without slicer settings.

**Services.** `service via: "<id>"` makes a target from a service
profile: someone else makes the part, from the files you upload.

```
shop = service via: "generic/sls-pa12"
make keeper with: shop finish: dyed_black
```

A service profile has `kind = "service"` and the sections of a machine
profile of its process, plus `[service]`. Its `process` is
`target.process`. The service wraps a target of that process built from
the same profile, so values, materials or stock, rules, derivation,
remedies and `make` labels are that process's; one profile is one
process. `service` takes `via:` (required) and `materials:` (printing
processes) or `stock:` (laser, cnc_router), which narrow what the
profile has; the other one is an error. Also errors: a service profile
on a process command (``profile `generic/sls-pa12` is a service: someone
else makes the part, so write `service via: "generic/sls-pa12"` ``), and
a machine profile on `service` (``profile `creality/k1` is a machine,
not a service: write `fdm via: "creality/k1"` ``).

| `[service]` key | |
|---|---|
| `url` | for the order sheet; never fetched |
| `upload` | what `make` writes for it, from `3mf` `stl` `step` `svg` `dxf`, each once; `svg` and `dxf` only from a process that writes them (laser, cnc_router), else an error naming what it can write. Default: the process's own outputs |
| `finishes` | the finishes it offers, as names the language can write (`dyed_black`), each once; the first is the default |
| `kerf_compensated` | laser services only (default false): the service offsets the cut itself |
| `notes` | free text for the order sheet |

Unknown keys are errors, and so is `[service]` in a machine profile.

`make … finish: <id>` picks one of the service's `finishes`; an unknown
one is an error that names them, or says the profile lists none.
Without it the finish is derived: for `finish smooth` the first finish
whose id contains `smooth`, else the first one. It is a setting, and it
is pinned. `finish smooth` is met when the chosen finish smooths, else
its note names the one that would. A `quantity` is met: the order sheet
asks the service for it. With `kerf_compensated`, a laser service's
`target.kerf` is 0, its `kerf` setting says the service compensates it,
and the SVG/DXF comment says the files are at nominal size.

A service writes an order sheet unless its profile sets `order_sheet =
false`. Besides §16.7's rows it has `service` (for `machine`), `url`,
`finish` (with the `finish` requirements it is for), `upload` (for
`files`), with `kerf_compensated` a `size` row (the part at its nominal
size; no `kerf` setting row), and `notes`.

**Profiles** of the phase 4 processes, besides §16.7's sections:

| Process | `[machine]` | built-in `[values]` | Materials, stock |
|---|---|---|---|
| resin | `bed = [x, y, z]`, `layer`, `xy_tolerance` | `min_wall` `min_hole` `drain_d` `hole_fit` `press_fit` `clearance` | `[[material]]`, whose `slicer` names the resin's slicer profile; `[slicer]` is an error |
| cnc_router | `bed = [x, y, z]` (z: the clearance), `tool`, `flute`, `xy_tolerance` | none | `[[stock]]`; `settings` as `{ rpm, feed, pass }` |
| sls, mjf | `bed = [x, y, z]`, `xy_tolerance` | `min_wall` `min_hole` `escape_d` `clearance` `hole_fit` | `[[material]]` |

Other `[values]` keys are the target's own values, as in §16.7.

**Bundled profiles**, from the makers' pages and the services' design
guides (checked 2026-10-14, named in each file):

- `elegoo/saturn-4-ultra-16k` (resin): build volume 211.68 × 118.37 ×
  220, layer 0.05mm, `xy_tolerance` 0.1mm; any resin.
- `anycubic/photon-mono-m7-pro` (resin): 223 × 126 × 230, layer 0.05mm,
  `xy_tolerance` 0.1mm; any resin.
- `carbide3d/shapeoko-5-pro-4x4` (cnc_router): work area 1237 × 1237,
  100mm clearance, 6.35mm tool, 19mm flute, `xy_tolerance` 0.2mm; stock
  `plywood_12mm` `plywood_18mm` `mdf_12mm` `hdpe_12mm` `aluminium_6mm`
  with starting feeds (`rpm`, `feed`, `pass`).
- `sienci/longmill-mk2-48x30` (cnc_router): 1280 × 872, 114mm clearance,
  the same tool; `plywood_12mm` `plywood_18mm` `mdf_12mm` `hdpe_12mm`.
- `generic/sls-pa12` (service, sls): upload `3mf` `step`; finishes `raw`
  `dyed_black` `vapor_smoothed`; build volume 340 × 340 × 600,
  `xy_tolerance` 0.3mm, `min_wall` 0.8, `min_hole` 1.5, `escape_d` 4,
  `clearance` 0.5, `hole_fit` 0.3; `pa12` `pa11` `tpu_88a`.
- `generic/mjf-pa12` (service, mjf): as `generic/sls-pa12`, with build
  volume 370 × 274 × 370 and finishes `raw_grey` `dyed_black`
  `vapor_smoothed`.
- `generic/sheet-metal` (service, laser): upload `dxf`; finishes `raw`
  `deburred` `powder_coat`; `kerf_compensated`; bed 1100 × 750,
  `xy_tolerance` 0.13mm; stock `al5052_1_6mm` `al5052_3_2mm`
  `steel_1_5mm` `steel_3mm` `ss304_1_5mm` with `min_web` and `min_hole`
  equal to the thickness, and `acrylic_3mm` with both 3mm.

The generic services are what the guides agree on, not one company, and
carry no prices (they change): a project copy adds its service's values
and quote.

**Bundled materials and stock** (the `makeshift 0.1` table):

- Resins: `resin_standard`, `resin_tough` (ABS-like), `resin_washable`
  (water-washable; absorbs water even when cured), `resin_flexible`
  (80A), `resin_high_temp`. All UV poor and without `contact` (only
  certified products are food or skin safe); `temp_max` is a continuous
  service temperature, well below the heat deflection temperature.
- Routed: `hdpe` (UV-stabilised sheet, food and skin), `hardwood`
  (beech), `aluminium_6061` (routable with care: low ease); birch
  plywood, MDF and acrylic are routed too. Stock `plywood_6mm`
  `plywood_12mm` `plywood_18mm` `mdf_6mm` `mdf_12mm` `mdf_18mm`
  `hdpe_6mm` `hdpe_12mm` `acrylic_6mm` `hardwood_18mm` `aluminium_6mm`,
  without kerf; `min_web` max(3mm, t / 2) for wood and MDF, 3mm for HDPE
  and acrylic, 2mm for aluminium.
- Powder bed: `pa12` (nylon 12), `pa11` (tougher), `tpu_88a`; skin
  contact, food contact only by a service's `override` (it depends on
  the service's certificate).
- Sheet metal for laser services: `aluminium_5052`, `steel_mild`
  (moisture poor: it rusts unless coated), `stainless_304` (food and
  skin). There is no bundled stock of them, so a plain `laser` target
  never offers them.

Stock rows list the processes they are for, so `laser` and `cnc_router`
each offer their own; `plywood_6mm` and `mdf_6mm` are both.

### 16.9 Strength estimates (2026-10-16, ADR 0007)

`load F on: faces held: faces` says where the body is held (screwed to a
wall, clamped, resting on a shelf), so its strength can be estimated.
`held:` takes faces of the body the load is written in and needs `on:`.
Without `held:` a load stays unverified, as before.

**Joints** *(added 2026-10-16)*. `bear A on: B`, in a body block, says
that faces `A` bear on faces `B` once the load is on: a gap that closes,
such as a carabiner gate's nose in its notch or a hinge's knuckle in its
socket. Both take faces of the body it is written in. It changes no
geometry. For every load of the body, the estimate takes the pieces `A`
and `B` are on as one, as if bonded; and a body whose solids its joints
join into one (parts printed in place) gets no disjoint-solids warning
(§7). Write joints at faces that push on each other under the load: the
estimate doesn't check that a joint pushes rather than pulls, and doesn't
estimate its own bearing stress.

**The estimate.** The body as made is cut by planes that leave every
`held:` face on one side: planes normal to x, y, z and to the six
diagonals between them, 40 evenly spaced along each and two through each
sharp inner corner (just either side of it). The load is spread evenly
over its `on:` faces. Only connected material carries it *(2026-10-16)*:
the material on either side of a cut falls into pieces, joined where
`bear` says. Pieces on the held side with a `held:` face are anchored;
the other pieces, and the free side's, form groups across the cut. Each
group carries the part of the load on it, acting at that part's centroid,
through its sections into anchored pieces. A part fixed at one end only
(a gate without joints) carries nothing. Each group is then in
equilibrium with its part of the load alone, so the force and moment its
cut carries are exact for any shape. A cut that passes between the faces
of a joint isn't tried. How they spread over the cut is beam theory:

- normal stress linear across the cut, from the axial force and the
  bending moment (unsymmetric bending, centroidal second moments);
- shear: 1.5 × the mean; torsion: `T · t / J` with Saint-Venant's
  `J = A⁴ / (4π² I_p)`; combined as von Mises.
- `t`, the cut's thickness, is the short side of the rectangle with its
  area and perimeter (2 × area / perimeter when there is none).
- At a sharp inner corner (within max(0.5mm, t / 5)) the normal stress
  is multiplied by `1 + 0.25 √(t / r)` (r at least 0.2mm, capped at 3),
  scaled by how far the surface turns there (a quarter turn or more:
  fully) and by how far the corner's edge lies across the stress (a
  gusset's sides along it: not at all). A concave curved face (a fillet,
  a hole) uses its radius.
- FDM: the shell of `perimeters × 1.125 × nozzle` is solid, the core
  filled to `infill`; a cut thicker than two shells keeps
  `1 - (1 - ρ)(1 - 2s/t)` of its axial and `1 - (1 - ρ)(1 - 2s/t)³` of
  its bending strength. A cut lying in a layer (normal along the
  printing up) takes the material's `layer_strength`, one across them
  its `strength`, in between in proportion to cos² of the angle.

The weakest point of all cuts decides: its **factor** is the material's
strength there divided by the stress. The duty wants a factor of 2
(`static`), 4 (`cyclic`, for fatigue) or 5 (`impact`, for an energy the
estimate doesn't know). A load whose factor reaches it is **estimated**,
else **violated**, with a `strength` finding at the faces of the weak
spot. Its notes give the stress (MPa), where, the corner's factor, the
material's strength there, the factor and the cut's area and thickness.

The bundled materials have `strength` (MPa: tensile or flexural yield,
or where a brittle material breaks; generic, on the low side) and FDM
and powder materials `layer_strength` (across the layers); profiles can
override both (§16.7).

It is an estimate for comparing designs and catching hopeless ones (P4
of the research note): no FEA, no buckling, deflection, creep or
fatigue curve, no contact or bolt stresses, loads on one body only. A
load with no cut between its faces and `held:` (they overlap) stays
unverified, with the reason.
