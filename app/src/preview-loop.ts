// The "preview while dragging, commit the last value that evaluated" loop
// (design doc principle 6). One candidate render in flight at a time; the
// newest wanted value goes next. Results are remembered per value.

import type { SketchRow } from "./mesh";

export interface PreviewResult {
  ok: boolean;
  /** The candidate's sketches, when it evaluated (constrained sketches: solved hints). */
  sketches?: SketchRow[];
  /** Superseded by a newer render: says nothing about the value. */
  stale?: boolean;
  message?: string;
}

export class PreviewLoop<V> {
  private readonly known = new Map<string, boolean>();
  private inflight: Promise<void> | null = null;
  private want: V;
  lastGood: V;
  lastMessage = "";

  constructor(
    start: V,
    private readonly key: (v: V) => string,
    /** The candidate source for a value; null = nothing to render. */
    private readonly source: (v: V) => string | null,
    private readonly preview: (source: string, v: V) => Promise<PreviewResult>,
  ) {
    this.want = start;
    this.lastGood = start;
    this.known.set(key(start), true);
  }

  /** Ask for a value; renders it when the previous candidate is done. */
  request(v: V): void {
    this.want = v;
    this.pump();
  }

  /** true = evaluates, false = the kernel rejects it, undefined = not known yet. */
  status(v: V): boolean | undefined {
    return this.known.get(this.key(v));
  }

  /** Wait for the wanted value's result: it if it evaluates, else the last one that did. */
  async settle(): Promise<V> {
    while (this.inflight) await this.inflight;
    if (!this.known.has(this.key(this.want))) {
      this.pump();
      while (this.inflight) await this.inflight;
    }
    return this.known.get(this.key(this.want)) ? this.want : this.lastGood;
  }

  private pump(): void {
    const v = this.want;
    const k = this.key(v);
    if (this.inflight || this.known.has(k)) return;
    const src = this.source(v);
    if (src === null) return;
    this.inflight = this.preview(src, v).then((res) => {
      this.inflight = null;
      if (!res.stale) this.known.set(k, res.ok);
      if (res.ok) this.lastGood = v;
      else if (!res.stale) this.lastMessage = res.message ?? "does not evaluate";
      this.pump();
    });
  }
}
