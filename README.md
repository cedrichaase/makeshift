# makeshift

A CAD tool for makers and 3D printing:
- **a text language** for geometry and constraints, with one canonical
  format (like gofmt)
- **a viewport** with Shapr3D-style direct editing (push/pull faces, sketch
  on faces). Every gesture becomes an edit to the text.

Targets macOS, Linux and iPadOS (pen-first), and maybe other tablets and the
web. The text format is meant to be easy for LLMs to read and write.

Status: **early prototype**.
- `makeshift render` turns all 21 corpus examples into watertight
  3MF/STL files, or STEP from the B-rep.
- The macOS app evaluates as you type. In the viewport you can push/pull
  faces, fillet and chamfer edges, sketch rectangles, circles and line
  chains on faces, the bed or a datum plane (with locks), and move and
  rotate bodies; every gesture is a text edit. The editor has rename (F2),
  delete with "delete dependants", and a Parameters drawer.

See [`CHANGELOG.md`](CHANGELOG.md) for what works and what is missing.

## Build and run the app (macOS, Linux)

You need:
- Node 20+
- Rust, via rustup
- OpenCASCADE 7.9: on macOS `brew install opencascade` (the build expects it
  at `/opt/homebrew/opt/opencascade`); on Arch Linux `pacman -S opencascade`
  (expected under `/usr`), plus Tauri's Linux dependencies (`webkit2gtk-4.1`,
  `gtk3`, `librsvg`). Set `OCCT_DIR` if yours is elsewhere.

```sh
export PATH=/opt/homebrew/opt/rustup/bin:$PATH   # macOS: Homebrew's rustup isn't on PATH by default
export CARGO_BUILD_JOBS=4                        # keeps an 8 GB machine usable while building
cd app
npm install                                      # first time only
```

**Development:** hot reload, the quickest way to try things.

```sh
npm run tauri dev
```

This starts the Vite dev server and opens the app window. Frontend edits
reload at once, and Rust edits trigger a rebuild. It is a debug build, so
evaluation is slower than in release.

**Release:** a standalone `.app` with realistic performance.

```sh
npx tauri build --bundles app
open src-tauri/target/release/bundle/macos/makeshift.app
```

The first release build takes about 10 minutes on an M1 MacBook Air, most of
it link-time optimisation. Later builds are faster when only app code
changes.

**In the app:**
- It opens on `04_enclosure`. Pick other examples in the toolbar, or use
  Open… / Save / Export… (⌘O, ⌘S, ⇧⌘E).
- Edits re-render 150 ms after you stop typing.
- Drag a flat face to push/pull it: it edits the literal or `param` that
  drives it, or appends a `push`. Hover a face to see its reference, and
  why it isn't draggable if it isn't (a face driven by an expression).
- Clicking a face highlights the feature that made it.

**Checks:**

```sh
npm test                          # frontend unit tests
(cd src-tauri && cargo test)      # app Rust side (needs OCCT)
MAKESHIFT_BENCH=selftest src-tauri/target/release/bundle/macos/makeshift.app/Contents/MacOS/makeshift-app
```

The last command launches the release app and drags the extrude demo's cap.
It checks that `by:` is rewritten and that Cmd+Z undoes it, then logs a
`SELFTEST …` line and quits.

More detail, including iPadOS simulator builds, benchmarks and input
handling, is in [`app/README.md`](app/README.md).

## Command line

From the repository root:

```sh
cargo test --workspace                                         # needs OCCT
cargo run -p makeshift-cli -- fmt --check examples
cargo run -p makeshift-cli -- check examples
cargo run --release -p makeshift-cli -- render examples/01_spacer.shift -o /tmp/spacer.3mf
```

## Layout

| Path | What |
|---|---|
| [`docs/language/spec.md`](docs/language/spec.md) | language specification v0.1 (draft) |
| [`crates/`](crates/) | Rust workspace: syntax, formatter, evaluator, OCCT kernel, `makeshift` CLI |
| [`app/`](app/) | desktop/iPad app: Tauri 2, CodeMirror 6, three.js |
| [`examples/`](examples/) | corpus of real maker parts written in the language |
| [`docs/decisions/`](docs/decisions/) | architecture decision records |
| [`docs/research/`](docs/research/) | background research (kernel comparison, …) |
| [`tools/shiftcheck.py`](tools/shiftcheck.py) | original Python syntax checker, superseded by `makeshift check` |

## Decisions so far

- **Geometry kernel:** OpenCascade 8, behind a Rust `Kernel` trait
  ([ADR 0001](docs/decisions/0001-geometry-kernel-occt.md)).
- **Source of truth:** the text. The GUI edits the text, never the geometry
  (spec §1, §13).

## Next steps

1. Review the spec's open questions (§15).
2. The rest of the interaction concept: arc and slot tools, region
   picking, the iPad layout (`docs/design/interaction.md` §12).
3. OCCT 8 built for iOS, so the iPad app can evaluate.
4. Linux (WebKitGTK) and real iPad/Pencil testing.

The full list of gaps is under **Known gaps** in
[`CHANGELOG.md`](CHANGELOG.md).
