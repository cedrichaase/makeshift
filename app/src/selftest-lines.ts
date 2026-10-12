// `MAKESHIFT_BENCH=selftest-lines`: the line tool, locks, point drags,
// rotation and datum planes end to end, through the real UI and evaluator
// (design doc §5.2, §5.4–§5.6, spec §13). Logs one `SELFTEST-LINES {…}`
// line with what was written at each step.

import { Vector3 } from "three/webgpu";
import type { Rendered } from "./edge-tool";
import type { SketchTool } from "./sketch-tool";
import type { Viewport } from "./viewport";

export interface SelftestLinesDeps {
  viewport: Viewport;
  sketchTool: SketchTool;
  doc(): string;
  setText(text: string): void;
  current(): Rendered | null;
  log(line: string): void;
}

export async function selftestLines(d: SelftestLinesDeps, start: string): Promise<void> {
  const settle = async (pred: () => boolean, ms = 10000) => {
    const end = Date.now() + ms;
    while (Date.now() < end && !pred()) await new Promise((r) => setTimeout(r, 50));
    return pred();
  };
  // not requestAnimationFrame: it stops while the window is hidden
  const frame = () => new Promise((r) => setTimeout(r, 120));
  const step = (what: string) => d.log(`SELFTEST-LINES step ${what}`);
  const canvas = d.viewport.renderer.domElement;
  const fire = (target: Element, type: string, p: { x: number; y: number }) =>
    target.dispatchEvent(
      new PointerEvent(type, { pointerId: 13, pointerType: "mouse", button: 0, buttons: type === "pointerup" ? 0 : 1, clientX: p.x, clientY: p.y, bubbles: true }),
    );
  const click = async (p: { x: number; y: number }) => {
    fire(canvas, "pointerdown", p);
    fire(canvas, "pointerup", p);
    await frame();
  };
  const drag = async (target: Element, from: { x: number; y: number }, to: { x: number; y: number }) => {
    fire(target, "pointerdown", from);
    for (let i = 1; i <= 8; i++) {
      fire(target, "pointermove", { x: from.x + ((to.x - from.x) * i) / 8, y: from.y + ((to.y - from.y) * i) / 8 });
      await new Promise((r) => setTimeout(r, 80));
    }
    fire(target, "pointerup", to);
  };
  const center = (el: Element) => {
    const r = el.getBoundingClientRect();
    return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
  };
  const P = (x: number, y: number, z: number) => d.viewport.toClient(new Vector3(x, y, z));
  const lines = () => d.doc().split("\n").map((l) => l.trim()).filter((l) => /^l\d+ = line|^constrain|^sketch/.test(l));
  const rendered = () => d.current()?.source === d.doc();
  const row = (name: string) => d.current()?.data.meta.sketches?.find((s) => s.name === name);
  const out: Record<string, unknown> = {};
  step("start");
  d.setText(start);
  await settle(() => !!d.current()?.source.includes("body block"));
  step(`loaded ${d.current()?.source.length}`);
  await frame();

  // 1. a closed triangle on the bed beside the block, one click per point
  d.sketchTool.setTool("line");
  for (const p of [P(30, 0, 0), P(60, 0, 0), P(60, 20, 0), P(30, 0, 0)]) await click(p);
  out.closed = await settle(() => /l3 = line from: l2\.end to: l1\.start/.test(d.doc()) && rendered());
  out.drawn = lines();
  out.region = row("sketch1")?.regions.length ?? 0;

  step("drawn " + JSON.stringify(out));

  // 2. pick l1 and lock its length
  d.sketchTool.setTool("select");
  await click(P(45, 0, 0));
  await frame();
  const label = (i: number) => document.querySelectorAll<HTMLElement>(".line-dim")[i];
  out.length_label = label(0)?.hidden === false ? label(0).querySelector(".val")?.textContent : null;
  label(0)?.querySelector<HTMLButtonElement>(".lock")?.click();
  out.locked = await settle(() => /constrain l1\.length == 30/.test(d.doc()) && rendered());
  out.after_lock = lines();
  await frame();
  out.dof = document.querySelector(".tool-strip .dof")?.textContent ?? null;
  out.free_dots = document.querySelectorAll(".dof-pt").length;

  step("locked " + JSON.stringify(out));

  // 3. drag l1's end away: the hint moves, the solver keeps the length, the hints settle
  const before = d.doc();
  const handle = () => [...document.querySelectorAll<HTMLElement>(".sketch-pt")].filter((h) => !h.hidden);
  if (handle().length >= 2) await drag(handle()[1], center(handle()[1]), P(70, 5, 0));
  out.dragged = await settle(() => d.doc() !== before && rendered());
  out.after_drag = lines();
  const l1 = row("sketch1")?.entities?.find((e) => e.name === "l1");
  out.l1_length = l1 ? Math.round(Math.hypot(l1.ends[1][0] - l1.ends[0][0], l1.ends[1][1] - l1.ends[0][1]) * 100) / 100 : null;

  step("dragged " + JSON.stringify(out));

  // 4. rotate l2 about its start with the knob (keeps its length)
  await click(P(60, 10, 0));
  const pick2 = row("sketch1")?.entities?.find((e) => e.name === "l2");
  await frame();
  const knob = document.querySelector<HTMLElement>(".sketch-rot");
  const before2 = d.doc();
  if (knob && !knob.hidden && pick2) {
    const [a] = pick2.ends;
    await drag(knob, center(knob), P(a[0] - 10, a[1] + 15, 0));
  }
  out.rotated = await settle(() => d.doc() !== before2 && rendered());
  out.after_rotate = lines();

  step("rotated " + JSON.stringify(out));

  // 5. unlock: the last lock goes, and the hints become plain values
  await click(P(45 + 0.1, 0, 0));
  const lineOf = (name: string) => row("sketch1")?.entities?.find((e) => e.name === name);
  const m = lineOf("l1");
  if (m) await click(P((m.ends[0][0] + m.ends[1][0]) / 2, (m.ends[0][1] + m.ends[1][1]) / 2, 0));
  await frame();
  label(0)?.querySelector<HTMLButtonElement>(".lock")?.click();
  out.unlocked = await settle(() => !/constrain/.test(d.doc()) && rendered());
  out.after_unlock = lines();

  step("unlocked " + JSON.stringify(out));

  // 6. a rectangle on the xz plane, off the model
  d.sketchTool.setPlane("xz");
  d.sketchTool.setTool("rect");
  fire(canvas, "pointerdown", P(-80, 0, 10));
  fire(canvas, "pointermove", P(-60, 0, 20));
  fire(canvas, "pointerup", P(-60, 0, 20));
  out.xz = (await settle(() => / on: xz/.test(d.doc()))) ? d.doc().split("\n").filter((l) => / on: xz|rect at:/.test(l)).map((l) => l.trim()) : null;
  d.sketchTool.setPlane("xy");
  d.sketchTool.setTool("select");
  d.log(`SELFTEST-LINES ${JSON.stringify(out)}`);
}
