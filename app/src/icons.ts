// Small stroke icons for the context bar's chips (24×24 grid, drawn in
// `currentColor`). Inline so they follow the button's colour and need no
// asset pipeline; they carry no text, so a button's `textContent` stays its label.

const SVG = "http://www.w3.org/2000/svg";

const PATHS = {
  /** Sketch on a face: a pencil. */
  sketch: "M4 20l4-1 11-11-3-3L5 16l-1 4z M14 7l3 3",
  /** Fillet: a corner rounded off. */
  fillet: "M5 20v-3A12 12 0 0 1 17 5h3",
  /** Chamfer: a corner cut straight. */
  chamfer: "M5 20v-4L16 5h4",
  /** Loop: the edges round one face. */
  loop: "M9 5h10v14H5V9 M2.5 11.5L5 9l2.5 2.5",
  /** Parallel: lines with the same direction. */
  parallel: "M4 19L10 5 M9 19L15 5 M14 19L20 5",
  /** Whole feature: a block. */
  feature: "M12 3l8 4.5v9L12 21l-8-4.5v-9L12 3z M12 12l8-4.5 M12 12v9 M12 12L4 7.5",
  /** Edges between: two faces meeting at one edge. */
  shared: "M12 4v16 M12 4L4 8v12l8-4 M12 4l8 4v12l-8-4",
  /** All edges: a face outlined, corner to corner. */
  edges: "M6 6h12v12H6z M4 6a2 2 0 1 0 4 0a2 2 0 1 0-4 0 M16 6a2 2 0 1 0 4 0a2 2 0 1 0-4 0 M16 18a2 2 0 1 0 4 0a2 2 0 1 0-4 0 M4 18a2 2 0 1 0 4 0a2 2 0 1 0-4 0",
  /** Show in code. */
  code: "M9 7l-5 5 5 5 M15 7l5 5-5 5",
  /** Teardrop (sketch tool): a circle drawn out to a point at the top. */
  teardrop: "M12 5.5L16.24 9.76A6 6 0 1 1 7.76 9.76Z",
  /** Delete: a bin. */
  trash: "M4 7h16 M10 7V4h4v3 M6 7l1 13h10l1-13 M10 11v6 M14 11v6",
} as const;

export type IconName = keyof typeof PATHS;

export function icon(name: IconName): SVGSVGElement {
  const svg = document.createElementNS(SVG, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  svg.classList.add("icon");
  const path = document.createElementNS(SVG, "path");
  path.setAttribute("d", PATHS[name]);
  svg.append(path);
  return svg;
}
