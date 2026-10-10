// Sources for the example picker. The stub renderer (src-tauri/src/stub.rs)
// only understands `box size:`, `extrude … by:` and `# stub:` directives;
// everything else is there to exercise the highlighter.

export const EXAMPLES: Record<string, string> = {
  "Box (drag top/right/back face)": `makeshift 0.1

# UI spike. Drag the top, right (+x) or back (+y) face of the box in the
# viewport; releasing rewrites the matching size: number below.
# The stub renderer only reads \`box size:\`; the rest is for highlighting.

## Wall thickness of the tray
param wall = 2mm min: 1.2mm
param label = "tray {wall}"

body tray
  b = box size: (40, 30, 20)
  fillet b.edges.parallel(z) r: 3
  shell thickness: wall open: b.top

export tray
`,
  "Extrude (drag the cap → by:)": `makeshift 0.1

sketch profile on: xy
  rect at: (0, 0) size: (40, 30) round: 2

body slab
  l = extrude profile by: 12mm
  # dragging l.end rewrites the by: value above (spec §13)

export slab
`,
  "Kernel spike STL: enclosure": `makeshift 0.1

# Loads target/kernel/spike/enclosure.stl (from the OCCT kernel spike).
# Faces are recovered from the triangles, so only planar faces are whole.
# stub: stl enclosure
`,
  "Kernel spike STL: spacer": `makeshift 0.1

# stub: stl spacer
`,
  "Dense torus, 100k triangles": `makeshift 0.1

# Performance test mesh.
# stub: dense 100000
`,
  "Dense torus, 1M triangles": `makeshift 0.1

# stub: dense 1000000
`,
};

export const DEFAULT_EXAMPLE = Object.keys(EXAMPLES)[0];
