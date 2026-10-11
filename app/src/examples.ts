// Sources for the example picker: two small push/pull demos, then the
// corpus in `examples/` (bundled at build time, so edits there show up on
// the next dev reload).

const corpus = import.meta.glob("../../examples/*.shift", { query: "?raw", import: "default", eager: true }) as Record<
  string,
  string
>;

const DEMOS: Record<string, string> = {
  "Demo: drag the extrude cap (by:)": `makeshift 0.1

# Drag the top face (l.end) in the viewport: releasing rewrites by: below.
# Cmd+Z undoes it like any other edit (spec §13).

sketch profile on: xy
  r = rect at: (0, 0) size: (40, 30) round: 2

body slab
  l = extrude profile by: 12mm
`,
  "Demo: drag a box face (size: + at:)": `makeshift 0.1

# Every face of the box is draggable: the matching size: component changes,
# and at: moves so the opposite face stays put (spec §13).

body tray
  b = box size: (40, 30, 20)
`,
  "Demo: fillet and chamfer edges": `makeshift 0.1

# Click an edge (Shift-click or tap for more), then drag the orange handle
# into the material. Fillet | Chamfer switches the kind; Loop and Parallel
# widen the selection to one stable reference (design doc §4.2).

body block
  b = box size: (40, 30, 20)
`,
};

export const EXAMPLES: Record<string, string> = { ...DEMOS };
for (const [path, src] of Object.entries(corpus).sort(([a], [b]) => a.localeCompare(b))) {
  EXAMPLES[path.split("/").pop()!.replace(/\.shift$/, "")] = src;
}

export const DEFAULT_EXAMPLE = "04_enclosure" in EXAMPLES ? "04_enclosure" : Object.keys(EXAMPLES)[0];
export const EXTRUDE_DEMO = Object.keys(DEMOS)[0];
export const FILLET_DEMO = Object.keys(DEMOS)[2];
