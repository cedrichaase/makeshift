// `MAKESHIFT_BENCH=selftest-text`: the Text tool and the picked text's box
// and bar end to end, through the real UI and evaluator (design doc §5.8,
// spec §13). Logs one `SELFTEST-TEXT {…}` line with what was written at
// each step.

import { Vector3 } from "three/webgpu";
import type { SelftestLinesDeps } from "./selftest-lines";

export async function selftestText(d: SelftestLinesDeps, start: string): Promise<void> {
  const settle = async (pred: () => boolean, ms = 10000) => {
    const end = Date.now() + ms;
    while (Date.now() < end && !pred()) await new Promise((r) => setTimeout(r, 50));
    return pred();
  };
  const frame = () => new Promise((r) => setTimeout(r, 150));
  const canvas = d.viewport.renderer.domElement;
  const fire = (target: Element, type: string, p: { x: number; y: number }) =>
    target.dispatchEvent(
      new PointerEvent(type, { pointerId: 13, pointerType: "mouse", button: 0, buttons: type === "pointerup" ? 0 : 1, clientX: p.x, clientY: p.y, bubbles: true }),
    );
  const drag = async (target: Element, from: { x: number; y: number }, to: { x: number; y: number }) => {
    fire(target, "pointerdown", from);
    for (let i = 1; i <= 8; i++) {
      fire(target, "pointermove", { x: from.x + ((to.x - from.x) * i) / 8, y: from.y + ((to.y - from.y) * i) / 8 });
      await new Promise((r) => setTimeout(r, 60));
    }
    const hud = document.getElementById("hud")?.textContent;
    fire(target, "pointerup", to);
    return hud;
  };
  const center = (el: Element) => {
    const r = el.getBoundingClientRect();
    return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
  };
  const key = (el: Element, k: string) => el.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true }));
  const P = (x: number, y: number, z: number) => d.viewport.toClient(new Vector3(x, y, z));
  const line = () => d.doc().split("\n").find((l) => /^\s*text /.test(l))?.trim();
  const written = async (before: string) => {
    await settle(() => d.doc() !== before && d.current()?.source === d.doc());
    await frame();
    d.log(`SELFTEST-TEXT step ${line()}`);
    return line();
  };
  d.log("SELFTEST-TEXT step start");
  const bar = document.querySelector<HTMLElement>(".text-bar")!;
  const input = bar.querySelector<HTMLInputElement>("input.text-string")!;
  const size = bar.querySelector<HTMLInputElement>(".text-size input")!;
  const out: Record<string, unknown> = {};
  d.setText(start);
  await settle(() => d.current()?.source === d.doc());
  await frame();

  // a drag up on the bed: its height is the cap height
  d.sketchTool.setTool("text");
  let before = d.doc();
  out.place_hud = await drag(canvas, P(-30, -40, 0), P(-24, -32, 0));
  out.placed = await written(before);
  await settle(() => !bar.hidden && document.activeElement === input);
  out.bar_shown = !bar.hidden;
  out.string_focused = document.activeElement === input;
  out.string_selected = input.selectionStart === 0 && input.selectionEnd === input.value.length;

  // typing previews; Enter writes, quoting what needs it
  before = d.doc();
  input.value = 'Hi "{x}"';
  input.dispatchEvent(new Event("input", { bubbles: true }));
  await new Promise((r) => setTimeout(r, 400));
  out.typing_unwritten = d.doc() === before;
  key(input, "Enter");
  out.typed = await written(before);

  // the font list: each name in its own face; a click writes it
  bar.querySelector<HTMLButtonElement>("button.text-font")!.click();
  await settle(() => !!bar.querySelector(".font-list:not([hidden]) button[data-font='Bebas Neue']"));
  const fonts = [...bar.querySelectorAll<HTMLButtonElement>(".font-list button")];
  out.fonts = fonts.map((b) => b.dataset.font);
  await settle(() => fonts.every((b) => !!b.style.fontFamily), 5000);
  out.fonts_in_own_face = fonts.filter((b) => b.style.fontFamily.includes("makeshift-font")).length;  before = d.doc();
  fonts.find((b) => b.dataset.font === "Bebas Neue")!.click();
  out.font = await written(before);

  // typing the size
  before = d.doc();
  size.focus();
  size.value = "12";
  key(size, "Enter");
  out.sized = await written(before);

  // the upper right corner, outward: about the lower left corner
  const shown = () => [...document.querySelectorAll<HTMLElement>(".sketch-frame-corner")].filter((c) => !c.hidden);
  await settle(() => shown().length === 4);
  const corners = shown();
  out.corners = corners.length;
  const ur = corners[2];
  const from = center(ur);
  const ll = center(corners[0]);
  before = d.doc();
  out.scale_hud = await drag(ur, from, { x: ll.x + (from.x - ll.x) * 1.5, y: ll.y + (from.y - ll.y) * 1.5 });
  out.scaled = await written(before);
  const t = d.current()?.data.meta.sketches?.flatMap((s) => s.entities ?? []).find((e) => e.text)?.text;
  out.text_row = t && { string: t.string, font: t.font, size: t.size, at: t.at };

  // a double click on the text puts the keyboard in its string
  (document.activeElement as HTMLElement | null)?.blur();
  if (t) {
    const c = P((t.bounds[0][0] + t.bounds[1][0]) / 2, (t.bounds[0][1] + t.bounds[1][1]) / 2, 0);
    for (let i = 0; i < 2; i++) {
      fire(canvas, "pointerdown", c);
      fire(canvas, "pointerup", c);
      await new Promise((r) => setTimeout(r, 80));
    }
    await frame();
  }
  out.dblclick_focuses = document.activeElement === input;
  d.log(`SELFTEST-TEXT ${JSON.stringify(out)}`);
}
