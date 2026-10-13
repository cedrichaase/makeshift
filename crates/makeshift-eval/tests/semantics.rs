//! Evaluator semantics: picks and `.near` (§8), face `.bounds` (§4),
//! equality (§4), the shadowing lint and `param` labels (§5), reference
//! help lines (§14), evaluation past errors, `--suggest-refs` (§8) and the
//! §8.1 stability warning.

use makeshift_eval::suggest::{apply, suggest_refs};
use makeshift_eval::{
    Diagnostic, Options, Outcome, Probe, ProbeValue, Session, evaluate, evaluate_probe,
};
use makeshift_kernel::OcctKernel;

fn opts() -> Options {
    Options::default()
}

fn ok(src: &str) -> Outcome {
    let mut k = OcctKernel::new();
    evaluate(&mut k, src, &opts()).unwrap_or_else(|f| panic!("{f}\n{:?}", f.diagnostics))
}

fn errors(src: &str) -> Vec<Diagnostic> {
    errors_with(src, &[])
}

fn errors_with(src: &str, defs: &[(&str, &str)]) -> Vec<Diagnostic> {
    let mut k = OcctKernel::new();
    let o = Options {
        overrides: defs
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect(),
        ..Default::default()
    };
    match evaluate(&mut k, src, &o) {
        Ok(_) => panic!("expected an error"),
        Err(f) => f.diagnostics.into_iter().filter(|d| d.is_error()).collect(),
    }
}

/// Evaluates `exprs` at the end of body `b`.
fn probe(src: &str, exprs: &[&str]) -> Vec<ProbeValue> {
    let mut k = OcctKernel::new();
    let p = Probe {
        body: "b".into(),
        bindings: Vec::new(),
        exprs: exprs.iter().map(|s| s.to_string()).collect(),
    };
    let (_, r) = evaluate_probe(&mut k, src, &opts(), p).unwrap();
    r.into_iter()
        .zip(exprs)
        .map(|(r, e)| r.unwrap_or_else(|m| panic!("{e}: {m}")))
        .collect()
}

const BOX: &str = "makeshift 0.1\n\nbody b\n  blk = box size: (40, 30, 20)\n";

// ------------------------------------------------------------- picks --

#[test]
fn face_near_picks_the_nearest_face_and_warns() {
    let src = format!("{BOX}  t = b.face_near((1, 2, 20.5))\n  assert t.normal == z\n");
    let o = ok(&src);
    assert!(
        o.warnings
            .iter()
            .any(|w| w.message == "picking a face by position is fragile"),
        "{:?}",
        o.warnings
    );
    let r = probe(
        &src,
        &[
            "b.face_near((1, 2, 20.5))",
            "blk.top",
            "b.face_near((0, -15, 3))",
            "blk.front",
        ],
    );
    assert_eq!(r[0], r[1]);
    assert_eq!(r[2], r[3]);
}

#[test]
fn face_near_measures_to_curved_faces_exactly() {
    let src = "makeshift 0.1\n\nbody b\n  c = cylinder d: 10 h: 10\n";
    let r = probe(
        src,
        &[
            "b.face_near((5.2, 0, 5))",
            "c.side",
            "b.face_near((1, 1, 10.3))",
            "c.top",
        ],
    );
    assert_eq!(r[0], r[1]);
    assert_eq!(r[2], r[3]);
}

#[test]
fn near_uses_the_nearest_point_not_the_centroid() {
    // a long bar: (45, 4, 10.5) is 0.5 above the top face, but the right
    // face's centroid is closer than the top's
    let src = "makeshift 0.1\n\nbody b\n  blk = box size: (100, 10, 10)\n";
    let r = probe(
        src,
        &[
            "b.faces.near((45, 4, 10.5))",
            "blk.top",
            "b.edges.near((45, 4, 10.5))",
            "edge(blk.top, blk.back)",
        ],
    );
    assert_eq!(r[0], r[1]);
    assert_eq!(r[2], r[3]);
}

#[test]
fn near_ties_go_to_the_closer_centroid() {
    // on the edge between top and back: both faces are at distance 0; the
    // back face (40 x 20) has the closer centroid
    let src = format!("{BOX}");
    let r = probe(&src, &["b.faces.near((0, 15, 20))", "blk.back"]);
    assert_eq!(r[0], r[1]);
}

// ------------------------------------------------------------ bounds --

#[test]
fn planar_faces_have_bounds_in_their_sketch_frame() {
    let src = format!(
        "{BOX}  assert blk.top.bounds.w == 40 and blk.top.bounds.h == 30\n  \
         assert blk.front.bounds.min == (-20, 0) and blk.front.bounds.max == (20, 20)\n  \
         assert blk.right.bounds.w == 30\n"
    );
    ok(&src);
    let e = errors("makeshift 0.1\n\nbody b\n  c = cylinder d: 10 h: 10\n  x = c.side.bounds\n");
    assert!(e[0].message.contains("needs a planar face"), "{:?}", e[0]);
}

// ---------------------------------------------------------- equality --

#[test]
fn equality_on_tuples_points_lists_and_dirs() {
    ok("makeshift 0.1\n\
        assert (1, 2) == (1mm, 2mm)\n\
        assert (1, 2) != (1, 3)\n\
        assert (1, 2) != (1, 2, 0)\n\
        assert z == (0, 0, 2)\n\
        assert -z != z\n\
        assert [1, 2] == [1, 2] and [1, 2] != [1, 2, 3]\n\
        assert m3 == m3 and m3 != m4\n\
        assert 1cm == 10mm\n");
    let e = errors("makeshift 0.1\nassert (1mm, 2deg) == (1mm, 2mm)\n");
    assert!(e[0].message.contains("unit error"), "{:?}", e[0]);
}

// --------------------------------------------------------- shadowing --

#[test]
fn inner_scopes_shadowing_outer_names_or_builtins_warn() {
    let o = ok("makeshift 0.1\n\
                w = 3\n\
                param floor = 1mm\n\n\
                body b\n  \
                  w = 4\n  \
                  for x in [1, 2]\n    \
                    blk = box size: (10, 10, w * x)\n");
    let msgs: Vec<&str> = o.warnings.iter().map(|w| w.message.as_str()).collect();
    assert!(msgs.contains(&"`w` shadows an outer binding"), "{msgs:?}");
    assert!(msgs.contains(&"`x` shadows the built-in `x`"), "{msgs:?}");
    // top-level names are not inner scopes (07's `param floor`)
    assert!(!msgs.iter().any(|m| m.contains("floor")), "{msgs:?}");
    // the loop body runs twice but warns once
    assert_eq!(msgs.iter().filter(|m| m.contains("`x`")).count(), 1);
}

#[test]
fn def_parameters_do_not_count_as_shadowing() {
    let o = ok("makeshift 0.1\n\
                h = 2\n\
                def twice h: number = h * 2\n\
                y2 = twice(h: 3)\n");
    assert!(o.warnings.is_empty(), "{:?}", o.warnings);
}

// ------------------------------------------------------- param labels --

#[test]
fn param_options_and_step_are_enforced() {
    ok("makeshift 0.1\n\
        param n = 2 options: [1, 2, 4]\n\
        param s = 2.5mm min: 1mm step: 0.5mm\n\
        param t = 0.3 step: 0.1\n\
        param style = countersink options: [countersink, counterbore]\n");
    let e = errors("makeshift 0.1\nparam n = 3 options: [1, 2, 4]\n");
    assert!(
        e[0].message.contains("not one of its options"),
        "{:?}",
        e[0]
    );
    let e = errors("makeshift 0.1\nparam s = 2.6mm min: 1mm step: 0.5mm\n");
    assert!(
        e[0].message
            .contains("not a whole number of steps from `min:`"),
        "{:?}",
        e[0]
    );
    let src = "makeshift 0.1\nparam s = 2.5mm min: 1mm step: 0.5mm\nparam n = 2 options: [1, 2]\n";
    let e = errors_with(src, &[("s", "1.2mm")]);
    assert!(e[0].message.contains("(from -D s=1.2mm)"), "{:?}", e[0]);
    let e = errors_with(src, &[("n", "3")]);
    assert!(e[0].message.contains("options"), "{:?}", e[0]);
}

#[test]
fn unknown_param_labels_warn() {
    let o = ok("makeshift 0.1\nparam s = 2mm stpe: 1mm\n");
    let w = &o.warnings[0];
    assert!(w.message.contains("unknown label `stpe:`"), "{w:?}");
    assert_eq!(w.help.as_deref(), Some("did you mean `step:`?"));
}

// ------------------------------------------------------- help lines --

#[test]
fn removed_faces_suggest_what_to_use_instead() {
    let e = errors(&format!(
        "{BOX}  sketch s on: blk.top\n    rect size: (50, 40)\n  \
         cut1 = cut s depth: 5\n  hole m3 at: (0, 0) on: blk.top\n"
    ));
    assert_eq!(e[0].message, "reference `blk.top` no longer exists");
    assert_eq!(
        e[0].help.as_deref(),
        Some("refer to the faces the `cut` made instead: `cut1.end`, `cut1.sides`")
    );
}

#[test]
fn misspelt_generated_names_get_did_you_mean() {
    let e = errors(&format!("{BOX}  x = blk.tpo\n"));
    let h = e[0].help.as_deref().unwrap();
    assert!(h.starts_with("did you mean `.top`?"), "{h}");
}

// --------------------------------------------------- past the errors --

#[test]
fn independent_errors_are_all_reported_once() {
    let src = "makeshift 0.1\n\
               a = undefined_one\n\
               b2 = a + 1\n\
               assert 1 == 2\n\n\
               body c\n  \
                 blk = box size: (1, 2)\n\n\
               body d\n  \
                 n = c.faces.count\n\n\
               body e\n  \
                 blk = box size: (10, 10, 10)\n  \
                 x = e.edges[0]\n\
               export e\n";
    let mut k = OcctKernel::new();
    let f = evaluate(&mut k, src, &opts()).unwrap_err();
    let errs: Vec<&Diagnostic> = f.diagnostics.iter().filter(|d| d.is_error()).collect();
    let msgs: Vec<&str> = errs.iter().map(|d| d.message.as_str()).collect();
    // `b2` and `d` use poisoned names: not reported again
    assert_eq!(errs.len(), 3, "{msgs:?}");
    assert!(msgs[0].contains("undefined name `undefined_one`"));
    assert!(msgs[1].contains("assertion failed"));
    assert!(msgs[2].contains("vec3"), "{msgs:?}");
    // the independent body `e` after them was still evaluated
    assert!(
        f.diagnostics
            .iter()
            .any(|d| d.message == "selecting an edge by index is unstable"),
        "{:?}",
        f.diagnostics
    );
    // source order
    assert!(
        f.diagnostics
            .windows(2)
            .all(|w| w[0].range.start() <= w[1].range.start())
    );
}

// ------------------------------------------------------ suggest-refs --

#[test]
fn suggest_refs_replaces_picks_at_their_point_of_use() {
    let src = format!(
        "{BOX}  fillet b.edge_near((20, 0, 20)) r: 2\n  \
         hole m3 at: (0, 0) on: b.face_near((0, 0, 20))\n  \
         t = b.face_near((0, 0, 0))\n"
    );
    let mut k = OcctKernel::new();
    let s = suggest_refs(&mut k, &src, &opts()).unwrap();
    let refs: Vec<&str> = s
        .iter()
        .map(|s| s.replacement.as_ref().unwrap().reference.as_str())
        .collect();
    // the fillet consumes the picked edge: it is named before the fillet
    assert_eq!(refs, ["edge(blk.top, blk.right)", "blk.top", "blk.bottom"]);
    let out = apply(&src, &s);
    assert!(
        out.contains("fillet edge(blk.top, blk.right) r: 2"),
        "{out}"
    );
    assert!(!out.contains("_near"), "{out}");
    ok(&out);
}

#[test]
fn suggest_refs_adds_lazy_bindings() {
    let src = "makeshift 0.1\n\nsketch base on: xy\n  r = rect size: (40, 30)\n\n\
               body b\n  extrude base by: 10\n  t = b.face_near((0, 0, 10))\n";
    let mut k = OcctKernel::new();
    let s = suggest_refs(&mut k, src, &opts()).unwrap();
    let r = s[0].replacement.as_ref().unwrap();
    assert_eq!(r.reference, "extrude1.end");
    assert_eq!(r.bindings[0].text, "extrude1 = ");
    let out = apply(src, &s);
    assert!(
        out.contains("  extrude1 = extrude base by: 10\n  t = extrude1.end\n"),
        "{out}"
    );
    ok(&out);
}

// --------------------------------------------------------- stability --

#[test]
fn session_warns_when_a_reference_count_changes() {
    let before = format!("{BOX}  t = blk.top\n");
    // a slot across the whole top splits it in two, before `t`
    let after = format!(
        "{BOX}  sketch s on: blk.top\n    rect size: (4, 40)\n  cut s depth: 5\n  t = blk.top\n"
    );
    let mut k = OcctKernel::new();
    let mut session = Session::new();
    let o = session.evaluate(&mut k, &before, &opts()).unwrap();
    assert!(o.warnings.is_empty(), "{:?}", o.warnings);
    let o = session.evaluate(&mut k, &before, &opts()).unwrap();
    assert!(o.warnings.is_empty(), "unchanged: {:?}", o.warnings);
    let o = session.evaluate(&mut k, &after, &opts()).unwrap();
    let w: Vec<&Diagnostic> = o
        .warnings
        .iter()
        .filter(|w| w.message.contains("now resolves"))
        .collect();
    assert_eq!(w.len(), 1, "{:?}", o.warnings);
    assert_eq!(
        w[0].message,
        "this reference now resolves to 2 faces (it was 1 face)"
    );
    assert_eq!(&after[w[0].range], "blk.top");
    assert!(after[..usize::from(w[0].range.start())].ends_with("t = "));
    // the new state is the baseline now
    let o = session.evaluate(&mut k, &after, &opts()).unwrap();
    assert!(
        !o.warnings
            .iter()
            .any(|w| w.message.contains("now resolves"))
    );
    // a failed evaluation keeps the baseline; a reset forgets it
    session.reset();
    let o = session.evaluate(&mut k, &before, &opts()).unwrap();
    assert!(o.warnings.is_empty(), "{:?}", o.warnings);
}

/// `Options::progress` hears how far through the source evaluation is: it
/// only grows (a loop or a macro re-running earlier text holds it), stays
/// within 0–1, and reaches the last statement.
#[test]
fn progress_follows_the_source() {
    use std::sync::{Arc, Mutex};
    let src = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/04_enclosure.shift"
    ))
    .unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    let o = Options {
        progress: Some(Arc::new(move |p| sink.lock().unwrap().push(p))),
        ..Default::default()
    };
    let mut k = OcctKernel::new();
    evaluate(&mut k, &src, &o).unwrap_or_else(|f| panic!("{f}"));
    let seen = seen.lock().unwrap();
    assert!(seen.len() > 3, "{seen:?}");
    assert!(seen.windows(2).all(|w| w[0] < w[1]), "{seen:?}");
    assert!(seen.iter().all(|&p| (0.0..=1.0).contains(&p)), "{seen:?}");
    assert!(*seen.last().unwrap() > 0.5, "{seen:?}");
}
