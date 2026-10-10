# makeshift — notes for Claude

Text-first CAD for makers and 3D printing. The text (`.shift` files) is the
source of truth, and the GUI only ever edits the text. Read `README.md`, then
`docs/language/spec.md`, before changing language behaviour.

## Layout

The Rust workspace is `crates/*`:
- `makeshift-syntax`: lexer, lossless syntax tree (rowan), parser
- `makeshift-fmt`: the canonical formatter (spec §12)
- `makeshift-eval`: the evaluator (syntax tree → values, units, sketches,
  features, references → `Kernel` calls). It is kernel-independent.
- `makeshift-cli`: the `makeshift` binary (`fmt`, `check`, `render`)
- `makeshift-kernel`: the `Kernel` trait plus the OCCT backend (C++ facade in
  `cpp/`, bridged with `cxx`)

Other paths:
- `examples/*.shift`: the corpus. It doubles as the golden tests and must
  always parse and be fmt-clean.
- `docs/decisions/`: ADRs. Add one for any decision that's hard to reverse.
- `tools/shiftcheck.py`: the original Python syntax checker, superseded once
  `makeshift check` exists.

## Toolchain

- cargo is installed through Homebrew rustup:
  `export PATH=/opt/homebrew/opt/rustup/bin:$PATH`
- OCCT on macOS: Homebrew `opencascade` 7.9.3 at `/opt/homebrew/opt/opencascade`.
  The ADR targets 8.0.x; 7.9 is fine for the macOS spike.

## Conventions

- The spec is normative. If code and spec disagree, fix one of them in the
  same change and say which.
- The language decisions are fixed (2026-10-10): extension `.shift`, and the
  formatter reorders labels into signature order.
- Kernel types never leak past the `Kernel` trait. Every operation returns
  `Result` plus a history map (spec §8, ADR 0001).
- Tests: `cargo test --workspace`. The corpus tests run every file in
  `examples/`.
