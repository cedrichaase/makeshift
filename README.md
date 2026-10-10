# makeshift

A CAD tool for makers and 3D printing:
- **a text language** for geometry and constraints, with one canonical
  format (like gofmt)
- **a viewport** with Shapr3D-style direct editing (push/pull faces, sketch
  on faces). Every gesture becomes an edit to the text.

Targets macOS, Linux and iPadOS (pen-first), and maybe other tablets and the
web. The text format is meant to be easy for LLMs to read and write.

Status: **language design**. Nothing renders yet.

## Layout

| Path | What |
|---|---|
| [`docs/language/spec.md`](docs/language/spec.md) | language specification v0.1 (draft) |
| [`examples/`](examples/) | corpus of real maker parts written in the language |
| [`docs/decisions/`](docs/decisions/) | architecture decision records |
| [`docs/research/`](docs/research/) | background research (kernel comparison, …) |
| [`tools/shiftcheck.py`](tools/shiftcheck.py) | throwaway syntax and layout checker for the draft grammar |

## Decisions so far

- **Geometry kernel:** OpenCascade 8, behind a Rust `Kernel` trait
  ([ADR 0001](docs/decisions/0001-geometry-kernel-occt.md)).
- **Source of truth:** the text. The GUI edits the text, never the geometry
  (spec §1, §13).

## Next steps

1. Review the spec's open questions (§15).
2. Kernel spike: OCCT 8 built for macOS, Linux and iOS, with a small C++
   facade and Rust via `cxx`. Test case: box → fillet → hole → emboss text →
   3MF.
3. Rust workspace:
   - lossless parser (rowan-style syntax tree)
   - `makeshift fmt`
   - `makeshift check`
   - the corpus as golden tests
4. Evaluator → kernel → `makeshift render part.shift -o part.3mf`.
5. UI framework spike (leaning Tauri 2 + CodeMirror 6 + three.js/WebGPU).
