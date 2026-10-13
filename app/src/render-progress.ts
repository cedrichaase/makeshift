// The render progress bar: a thin line along the bottom of the window while
// a render runs. Only the newest render drives it (a newer one supersedes
// the rest), and it only appears once a render has taken a moment, so quick
// renders don't flash it.

/** Wait this long before showing the bar. */
export const SHOW_AFTER_MS = 150;
/** How long the full bar stays before it fades out. */
export const HIDE_AFTER_MS = 200;

export interface ProgressView {
  show(): void;
  /** Fraction done, 0–1. `instant`: jump there without animating (a reset). */
  set(fraction: number, instant?: boolean): void;
  hide(): void;
}

export class RenderProgress {
  private latest = 0;
  private value = 0;
  private visible = false;
  private showTimer: ReturnType<typeof setTimeout> | undefined;
  private hideTimer: ReturnType<typeof setTimeout> | undefined;

  constructor(private readonly view: ProgressView) {}

  /** A render starts; returns its token for `update` and `done`. */
  start(): number {
    const token = ++this.latest;
    this.value = 0;
    clearTimeout(this.hideTimer);
    this.view.set(0, true);
    // the bar is already up (a render superseded another): keep it up
    if (!this.visible && this.showTimer === undefined) {
      this.showTimer = setTimeout(() => {
        this.showTimer = undefined;
        this.visible = true;
        this.view.show();
      }, SHOW_AFTER_MS);
    }
    return token;
  }

  /** How far render `token` has got (0–1). Ignored unless it is the newest. */
  update(token: number, fraction: number): void {
    if (token !== this.latest || fraction <= this.value) return;
    this.value = Math.min(1, fraction);
    this.view.set(this.value);
  }

  /** Render `token` finished (or failed, or was superseded). */
  done(token: number): void {
    if (token !== this.latest) return;
    clearTimeout(this.showTimer);
    this.showTimer = undefined;
    if (!this.visible) return;
    this.view.set(1);
    this.hideTimer = setTimeout(() => {
      this.visible = false;
      this.view.hide();
    }, HIDE_AFTER_MS);
  }

  /** Runs `render` with the bar following it. */
  async track<T>(render: (onProgress: (fraction: number) => void) => Promise<T>): Promise<T> {
    const token = this.start();
    try {
      return await render((f) => this.update(token, f));
    } finally {
      this.done(token);
    }
  }
}

/** The bar's DOM: `el` is a full-width strip; its width shows the fraction. */
export function barView(el: HTMLElement): ProgressView {
  return {
    show() {
      el.classList.add("active");
    },
    set(fraction, instant = false) {
      el.classList.toggle("instant", instant);
      el.style.transform = `scaleX(${fraction})`;
      el.setAttribute("aria-valuenow", String(Math.round(fraction * 100)));
      // commit the jump now, so the next `set` animates from here
      if (instant) void el.offsetWidth;
    },
    hide() {
      el.classList.remove("active");
    },
  };
}
