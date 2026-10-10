# OCCT vs truck as the makeshift kernel

Research date: 2026-10-10. Method: cloned truck at HEAD `88ed005`; read its
source, tests and issue tracker; read OCCT release notes and the state of its
bindings. **Nothing was compiled** (there was no Rust toolchain at the time).
Claims about OCCT capabilities come from its long-documented API, not from
running it.

## Verdict

OCCT, behind our own Rust `Kernel` trait. truck is an active, cleanly designed
codebase built for code-driven CAE geometry, but today it lacks the features a
direct-editing maker CAD needs. Its gaps are missing features and robustness
on common cases, not age or code quality.

## truck — verified facts

- **Activity:** 254 commits in the past 12 months.
- **Maintainers:** bus factor 1. One maintainer wrote about 2,836 of the
  2,860 commits.
- **Releases:** the last crates.io release was 2024-09-20 (truck-modeling
  0.6.0, truck-shapeops 0.4.0). About 90 changelog entries are unreleased. A
  breaking move from cgmath to nalgebra is planned (#126).
- **Backing:** Apache-2.0. Used in production by RICOS for CAE, whose
  priorities differ from interactive CAD (#121).
- **Downstream:** CADmium, a hobbyist browser CAD built on truck, is
  archived. Fornjot (another Rust kernel) has shut down.
- **Booleans:** the crate docs say they are supported only for faces that
  intersect transversally; tangent and coplanar cases are not.
  - #57: union of two boxes sharing a face returns `None`.
  - #114: difference of such boxes panics.
  - #68: box minus cylinder takes about 1.3 s in a release build.
- **Fillet:** one edge at a time, through a low-level API where you pass the
  faces and the edge by hand. Not released yet. No chamfer (#53).
- **Shell:** none. There is an `Offset` surface type, but no thicken or
  hollow operation.
- **Text:** none.
- **3MF:** none.
- **Face identity:** `Face::id()` is a pointer address, so it changes on
  every re-evaluation. There is no history API.
- **Platforms:** pure Rust, and has WASM bindings. Easy on iOS and the web.

## OCCT — facts

- **Releases:** 8.0.0 shipped 2026-05 and 8.0.1 on 2026-07-30.
  Commercially backed by Open Cascade SAS.
- **Proven by:** CadQuery, build123d, FreeCAD and KiCad.
- **Capabilities:**
  - booleans with a fuzzy option for coincident geometry
  - fillets on many edges, chamfers
  - shell (`MakeThickSolid`), loft, sweep
  - healing (`ShapeFix`), meshing, STEP
  - text to B-rep (`Font_BRepTextBuilder`)
  - per-operation history (`Generated` / `Modified` / `IsDeleted`)
- **iOS:** static builds work but take effort.
- **WASM:** opencascade.js is stale (last push 2023-08); occt-wasm targets
  OCCT 8.
- **Rust bindings:** `opencascade-rs` has a single maintainer and covers only
  part of OCCT, so we write our own facade.

## Bar for "mature enough" (makeshift-specific)

1. Booleans succeed on everyday parts, including flush holes, coplanar
   stacking and tangent cylinders.
2. Fillets and chamfers on chains of edges, including on boolean results.
3. Shell with a wall thickness.
4. Text emboss and engrave.
5. Per-operation history of which faces were created or modified.
6. Failures come back as errors, not panics.
7. Interactive speed: under 100 ms per operation on typical parts.
8. Released and versioned, with more than one maintainer.

Result: truck fails 1–5 and 8, partially meets 6, and has a known performance
problem on 7. OCCT meets all eight, with known failures on hard cases (fillet
and shell).
