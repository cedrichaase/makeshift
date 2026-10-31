// The viewport's Bodies menu (design doc §4.5): a checkbox per body plus the
// presets Exported / All / Solo. Visibility is view state, never text.

import type { MeshMeta } from "./mesh";
import { bodyList, type BodyVisibility } from "./visibility";

export interface BodiesMenuDeps {
  container: HTMLElement;
  visibility: BodyVisibility;
  meta: () => MeshMeta | null;
  /** Visibility changed: re-apply it. */
  changed(): void;
  /** The reference ghost per body (concept §3.13): view state, like visibility. */
  references?: {
    /** Bodies that have a `reference` statement. */
    bodies(): string[];
    ghostOn(name: string): boolean;
    toggle(name: string): void;
  };
  /** Pointer over a row: ghost that body if it is hidden (null: none). */
  hover(name: string | null): void;
}

export class BodiesMenu {
  private readonly button: HTMLButtonElement;
  private readonly panel: HTMLElement;

  constructor(private readonly d: BodiesMenuDeps) {
    const wrap = document.createElement("div");
    wrap.className = "bodies-menu";
    this.button = document.createElement("button");
    this.button.type = "button";
    this.button.title = "Show or hide bodies (only exported bodies are shown by default)";
    this.panel = document.createElement("div");
    this.panel.className = "bodies-panel";
    this.panel.hidden = true;
    wrap.append(this.button, this.panel);
    d.container.append(wrap);
    this.button.addEventListener("click", () => {
      this.panel.hidden = !this.panel.hidden;
      this.refresh();
    });
    // Keep viewport gestures from starting under the menu.
    wrap.addEventListener("pointerdown", (e) => e.stopPropagation());
    document.addEventListener("pointerdown", (e) => {
      if (!this.panel.hidden && !wrap.contains(e.target as Node)) this.close();
    });
    window.addEventListener("keydown", (e) => {
      if (e.key === "Escape" && !this.panel.hidden) this.close();
    });
    this.refresh();
  }

  private close(): void {
    this.panel.hidden = true;
    this.d.hover(null);
  }

  /** Redraw from the current render and visibility. */
  refresh(): void {
    const meta = this.d.meta();
    const bodies = meta ? bodyList(meta) : [];
    const shown = meta ? bodies.filter((b) => this.d.visibility.visible(b.name, meta)).length : 0;
    this.button.textContent = `Bodies ${shown}/${bodies.length}`;
    this.button.classList.toggle("overridden", !this.d.visibility.isDefault);
    this.wrapHidden(bodies.length < 2 && this.d.visibility.isDefault);
    if (this.panel.hidden || !meta) return;
    this.panel.replaceChildren();
    for (const b of bodies) {
      const row = document.createElement("label");
      row.className = "bodies-row";
      const box = document.createElement("input");
      box.type = "checkbox";
      box.checked = this.d.visibility.visible(b.name, meta);
      box.addEventListener("change", () => this.update(() => this.d.visibility.set(b.name, box.checked, meta)));
      const name = document.createElement("span");
      name.textContent = b.name;
      const tag = document.createElement("span");
      tag.className = "bodies-tag";
      tag.textContent = b.exported ? "exported" : "";
      const solo = document.createElement("button");
      solo.type = "button";
      solo.className = "bodies-solo";
      solo.textContent = "solo";
      solo.title = `Show only ${b.name}`;
      solo.addEventListener("click", (e) => {
        e.preventDefault();
        this.update(() => this.d.visibility.preset({ solo: b.name }, meta));
      });
      row.append(box, name, tag);
      if (this.d.references?.bodies().includes(b.name)) {
        const ghost = document.createElement("button");
        ghost.type = "button";
        ghost.className = "bodies-solo";
        ghost.textContent = this.d.references.ghostOn(b.name) ? "ref ✓" : "ref";
        ghost.title = `Show the reference of ${b.name} as a ghost`;
        ghost.addEventListener("click", (e) => {
          e.preventDefault();
          this.d.references?.toggle(b.name);
        });
        row.append(ghost);
      }
      row.append(solo);
      row.addEventListener("pointerenter", () => this.d.hover(b.name));
      row.addEventListener("pointerleave", () => this.d.hover(null));
      this.panel.append(row);
    }
    const presets = document.createElement("div");
    presets.className = "bodies-presets";
    for (const [label, which] of [
      ["Exported", "exported"],
      ["All", "all"],
    ] as const) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.textContent = label;
      btn.addEventListener("click", () => this.update(() => this.d.visibility.preset(which, meta)));
      presets.append(btn);
    }
    this.panel.append(presets);
  }

  private update(f: () => void): void {
    f();
    this.d.changed();
  }

  /** A single body that is shown anyway needs no menu. */
  private wrapHidden(hidden: boolean): void {
    this.button.parentElement!.hidden = hidden;
  }
}
