# 0001 — Geometry kernel: OpenCascade (OCCT)

- Status: accepted
- Date: 2026-10-10

## Context

makeshift needs a B-rep kernel: Shapr3D-style editing (push/pull faces, sketch
on a face, fillets, shells, embossed text) can't be built on a mesh-only CSG
kernel like the one OpenSCAD uses. We compared OCCT and truck (pure-Rust B-rep);
the full write-up is in [../research/kernel-comparison.md](../research/kernel-comparison.md).

truck is active and well designed, but as of 2026-10 it lacks things that
everyday maker parts need:
- booleans on coplanar or tangent faces
- fillets on more than one edge
- chamfer, shell and text
- any stable face identity across re-evaluation

## Decision

Use **OCCT 8.0.x** as the first kernel.

- Rust core talks to OCCT through a **small purpose-built C++ facade**
  (about 50 functions) exposed via `cxx`, not through all of `opencascade-rs`.
- The rest of the core only sees a `Kernel` trait:
  - shapes are opaque handles
  - every operation returns `Result<_, KernelError>`
  - every operation also returns a **history map** (input sub-shape →
    generated/modified/deleted sub-shapes)
- makeshift's persistent naming (see the language spec, §References) is built
  on that history map. OCAF/TNaming must not leak into language semantics.

## Consequences

- iOS/iPadOS needs static OCCT builds (XCFrameworks built in CI). The web
  build would use an OCCT-8 WASM build (e.g. `occt-wasm`).
- **LGPL-2.1 + static linking on the App Store needs legal review**, or
  makeshift is open source. Open question.
- truck (or another kernel) can be added later as a second backend behind the
  same trait.
- Manifold may be used later as a fast mesh preview / boolean fallback.
