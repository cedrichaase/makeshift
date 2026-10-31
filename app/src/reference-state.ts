// What the reference layer shows (concept §3.13): per body, whether its
// reference is drawn as a ghost and whether the body is coloured by deviation,
// plus the section plane. View state, never text (design doc §4.5): nothing
// here is written to the document, and loading another document resets it.

import type { MeshMeta } from "./mesh";
import type { Axis } from "./section-outline";

/** The reference colour of the ghost (distinct from the part and the hidden-body ghost). */
export const REFERENCE_COLOR = 0xe0a040;

export interface SectionState {
  on: boolean;
  axis: Axis;
  /** mm along the axis. */
  offset: number;
  flip: boolean;
}

export class ReferenceState {
  private readonly ghosts = new Set<string>();
  private heat: string | null = null;
  section: SectionState = { on: false, axis: "x", offset: 0, flip: false };

  ghostOn(body: string): boolean {
    return this.ghosts.has(body);
  }

  setGhost(body: string, on: boolean): void {
    if (on) this.ghosts.add(body);
    else this.ghosts.delete(body);
    // the heatmap needs the reference too, but not its ghost: it stays as chosen
  }

  toggleGhost(body: string): boolean {
    this.setGhost(body, !this.ghosts.has(body));
    return this.ghosts.has(body);
  }

  /** The body coloured by deviation, if any (one at a time). */
  get heatBody(): string | null {
    return this.heat;
  }

  setHeat(body: string | null): void {
    this.heat = body;
  }

  toggleHeat(body: string): boolean {
    this.heat = this.heat === body ? null : body;
    return this.heat === body;
  }

  /** The bodies the layer has to ask the backend about (ghost or heat), in a stable order. */
  wanted(): { body: string; heat: boolean }[] {
    const names = new Set([...this.ghosts, ...(this.heat ? [this.heat] : [])]);
    return [...names].sort().map((body) => ({ body, heat: body === this.heat }));
  }

  /** Forget bodies that no longer have a reference (the text changed). */
  retain(bodies: string[]): void {
    for (const g of [...this.ghosts]) if (!bodies.includes(g)) this.ghosts.delete(g);
    if (this.heat !== null && !bodies.includes(this.heat)) this.heat = null;
  }

  reset(): void {
    this.ghosts.clear();
    this.heat = null;
    this.section = { on: false, axis: "x", offset: 0, flip: false };
  }

  get isDefault(): boolean {
    return this.ghosts.size === 0 && this.heat === null && !this.section.on;
  }
}

/**
 * The bodies with a `reference` statement, from the body blocks of the last
 * render and the source it was rendered from (spans are UTF-16 offsets into
 * it). A comment mentioning "reference" does not count. Pure, for testing.
 */
export function bodiesWithReference(source: string, meta: MeshMeta): string[] {
  const out: string[] = [];
  for (const b of meta.bodies ?? []) {
    const text = source.slice(b.span.from, b.span.to);
    if (/^[ \t]*reference[ \t]+"/m.test(text)) out.push(b.name);
  }
  return out;
}

/** How the ghost is drawn: translucent and unpickable, pickable (for the inspect row) only with Alt held. */
export interface GhostLook {
  opacity: number;
  /** Whether a pointer ray may hit it. */
  pickable: boolean;
  /** Draw the surface outlines (edges) of the ghost. */
  outline: boolean;
}

export function ghostLook(altHeld: boolean, heatOn: boolean): GhostLook {
  // behind a heatmap the ghost is lighter, so the colours read
  return { opacity: altHeld ? 0.5 : heatOn ? 0.18 : 0.3, pickable: altHeld, outline: true };
}
