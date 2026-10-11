//! Face provenance (`makeshift_eval::provenance`): which feature and
//! generator name each final face has, and the text edit a push/pull of it
//! becomes (spec §8, §13).

use std::collections::BTreeSet;

use makeshift_eval::provenance::{FaceSource, face_sources};
use makeshift_eval::{Options, Outcome, evaluate};
use makeshift_kernel::naming::KeyError;
use makeshift_kernel::{Kernel, OcctKernel};

fn eval(src: &str) -> (OcctKernel, Outcome) {
    let mut k = OcctKernel::new();
    let out =
        evaluate(&mut k, src, &Options { overrides: vec![] }).unwrap_or_else(|f| panic!("{f}"));
    (k, out)
}

fn sources(src: &str) -> Vec<FaceSource> {
    let (k, out) = eval(src);
    face_sources(&k, &out, 0)
        .unwrap()
        .into_iter()
        .map(|s| s.expect("every face has a source"))
        .collect()
}

fn by_ref<'a>(s: &'a [FaceSource], r: &str) -> &'a FaceSource {
    let found: Vec<&FaceSource> = s.iter().filter(|f| f.reference == r).collect();
    assert_eq!(
        found.len(),
        1,
        "{r}: {:?}",
        s.iter().map(|f| &f.reference).collect::<Vec<_>>()
    );
    found[0]
}

/// The literal text a term points at.
fn text(src: &str, r: makeshift_syntax::TextRange) -> &str {
    &src[r]
}

/// `face_origins` is the inverse of `resolve_keys`: for every name every
/// step generated, the faces it resolves to at the end of the body are
/// exactly the faces whose origins list it. Checked on the whole corpus.
#[test]
fn origins_invert_resolution_on_the_corpus() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut checked = 0;
    for name in [
        "01_spacer",
        "03_shelf_bracket",
        "04_enclosure",
        "07_gridfinity_bin",
        "08_cable_clip",
        "09_phone_stand",
        "10_hex_bit_holder",
        "11_funnel",
        "12_wall_hook",
    ] {
        let src = std::fs::read_to_string(dir.join(format!("{name}.shift"))).unwrap();
        let (k, out) = eval(&src);
        for b in &out.bodies {
            let Some(shape) = b.shape else { continue };
            let origins = b.timeline.face_origins(&k).unwrap();
            assert_eq!(
                origins.len(),
                k.faces(shape).unwrap().len(),
                "{name}/{}",
                b.name
            );
            let last = b.timeline.steps.len() - 1;
            for (si, st) in b.timeline.steps.iter().enumerate() {
                for (key, _, _) in &st.named {
                    let want: BTreeSet<u32> =
                        match b.timeline.resolve_keys(&k, si, &[key.as_str()], last) {
                            Ok(r) => r.faces.into_iter().collect(),
                            Err(KeyError::Consumed { .. } | KeyError::NothingGenerated) => {
                                BTreeSet::new()
                            }
                            Err(e) => panic!("{name}: {e:?}"),
                        };
                    let got: BTreeSet<u32> = origins
                        .iter()
                        .enumerate()
                        .filter(|(_, o)| o.iter().any(|x| x.step == si && &x.key == key))
                        .map(|(f, _)| f as u32)
                        .collect();
                    assert_eq!(got, want, "{name}/{} step {si} `{key}`", b.name);
                    checked += 1;
                }
            }
        }
    }
    assert!(checked > 100, "{checked}");
}

#[test]
fn extrude_cap_is_driven_by_its_by_literal() {
    let src = "makeshift 0.1\n\nsketch profile on: xy\n  r = rect at: (0, 0) size: (40, 30)\n\nbody slab\n  l = extrude profile by: 12mm\n";
    let s = sources(src);
    assert_eq!(s.len(), 6);
    let end = by_ref(&s, "l.end");
    let d = end.driver.as_ref().unwrap();
    assert_eq!(d.terms.len(), 1);
    let t = &d.terms[0];
    assert_eq!(text(src, t.range), "12");
    assert_eq!((t.value, t.unit_mm, t.scale), (12.0, 1.0, 1.0));
    assert_eq!(text(src, end.feature), "extrude profile by: 12mm");
    // .start edits the same literal
    let start = by_ref(&s, "l.start");
    assert_eq!(start.driver.as_ref().unwrap().terms[0].range, t.range);
    // sides are named by the generating sketch entity, and not draggable yet
    let side = by_ref(&s, "l.side(r.left)");
    assert!(side.driver.is_none());
    assert!(
        side.why_not.as_ref().unwrap().contains("not supported"),
        "{:?}",
        side.why_not
    );
}

#[test]
fn extrude_units_sign_and_symmetry() {
    let src =
        "sketch p on: xy\n  circle d: 10\n\nbody a\n  e = extrude p by: -2cm symmetric: true\n";
    let s = sources(src);
    let t = &by_ref(&s, "e.end").driver.as_ref().unwrap().terms[0];
    assert_eq!(text(src, t.range), "-2");
    assert_eq!((t.value, t.unit_mm), (-20.0, 10.0));
    // a negative extrude grows when by: gets more negative; symmetric doubles
    assert_eq!(t.scale, -2.0);
    // an unbound circle entity prints by its feature and line
    let src = "sketch p on: xy\n  c = circle d: 10\n\nbody a\n  extrude p by: 5\n";
    let s = sources(src);
    assert!(
        s.iter().any(|f| f.reference == "extrude@5.side(c)"),
        "{:?}",
        s.iter().map(|f| &f.reference).collect::<Vec<_>>()
    );
}

#[test]
fn expressions_and_names_are_not_draggable() {
    for by in ["h - 1", "2 * 3", "(2, 3).x", "w"] {
        let src = format!(
            "param h = 12mm\nw = 3mm\nsketch p on: xy\n  circle d: 10\n\nbody a\n  e = extrude p by: {by}\n"
        );
        let s = sources(&src);
        for r in ["e.end", "e.start"] {
            let f = by_ref(&s, r);
            assert!(f.driver.is_none(), "{by}");
            assert_eq!(
                f.why_not.as_deref(),
                Some("`by:` is not a single number"),
                "{by}"
            );
        }
    }
}

/// §13: a face driven by a bare `param` name edits the param's default.
#[test]
fn bare_param_names_drive_their_default() {
    let src = "param h = 12mm\nsketch p on: xy\n  circle d: 10\n\nbody a\n  e = extrude p by: h\n";
    let s = sources(src);
    let t = &by_ref(&s, "e.end")
        .driver
        .as_ref()
        .expect("draggable")
        .terms;
    assert_eq!(t.len(), 1);
    assert_eq!(text(src, t[0].range), "12");
    assert_eq!(t[0].param.as_deref(), Some("h"));
    assert_eq!((t[0].value, t[0].unit_mm, t[0].scale), (12.0, 1.0, 1.0));

    // a box size component; the linked `at:` stays a plain literal
    let src = "param w = 4cm\nbody t\n  b = box size: (w, 30, 20)\n";
    let s = sources(src);
    let right = by_ref(&s, "b.right").driver.as_ref().unwrap();
    assert_eq!(text(src, right.terms[0].range), "4");
    assert_eq!(right.terms[0].param.as_deref(), Some("w"));
    assert_eq!(right.terms[0].unit_mm, 10.0);
    assert!(right.terms[1].insert.is_some() && right.terms[1].param.is_none());

    // the linked `at:` is the same param: refused
    let src = "param w = 4\nbody t\n  b = box size: (w, 30, 20) at: (w, 0, 0)\n";
    let s = sources(src);
    assert!(by_ref(&s, "b.top").driver.is_some());
    let right = by_ref(&s, "b.right");
    assert!(right.driver.is_none());
    assert!(right.why_not.as_deref().unwrap().contains("parameter `w`"));

    // shadowed by a loop variable, or a param with an expression default
    let src = "param h = 2\nparam g = h * 2\nbody t\n  b = box size: (1, 1, g)\n  for h in 3..=3\n    c = cylinder d: 1 h: h at: (10, 0, 0)\n";
    let s = sources(src);
    assert!(by_ref(&s, "b.top").driver.is_none());
    assert_eq!(
        by_ref(&s, "c.top").why_not.as_deref(),
        Some("`h:` is not a single number")
    );
    // overridden by -D: the default literal no longer drives the face
    let mut k = OcctKernel::new();
    let src = "param h = 12mm\nbody t\n  b = box size: (1, 1, h)\n";
    let out = evaluate(
        &mut k,
        src,
        &Options {
            overrides: vec![("h".into(), "5mm".into())],
        },
    )
    .unwrap();
    let s = face_sources(&k, &out, 0).unwrap();
    let top = s.iter().flatten().find(|f| f.reference == "b.top").unwrap();
    assert!(top.driver.is_none());
}

#[test]
fn box_faces_edit_size_and_keep_the_opposite_face() {
    // anchor: bottom (default) at the origin; `at:` missing
    let src = "body t\n  b = box size: (40, 30mm, 2cm)\n";
    let s = sources(src);
    assert_eq!(s.len(), 6);
    // top: only size z, the bottom stays on at.z
    let top = by_ref(&s, "b.top").driver.as_ref().unwrap();
    assert_eq!(top.terms.len(), 1);
    assert_eq!(text(src, top.terms[0].range), "2");
    assert_eq!(
        (top.terms[0].value, top.terms[0].unit_mm, top.terms[0].scale),
        (20.0, 10.0, 1.0)
    );
    // right: size x grows by t, the centred box must move by t/2 → insert `at:`
    let right = by_ref(&s, "b.right").driver.as_ref().unwrap();
    assert_eq!(text(src, right.terms[0].range), "40");
    let at = &right.terms[1];
    assert!(at.range.is_empty());
    assert_eq!(usize::from(at.range.start()), src.find(")\n").unwrap() + 1);
    assert_eq!(at.insert, Some((" at: (".into(), ", 0, 0)".into())));
    assert_eq!((at.value, at.scale), (0.0, 0.5));
    // bottom: size z grows, at.z moves down with the face
    let bottom = by_ref(&s, "b.bottom").driver.as_ref().unwrap();
    assert_eq!(
        bottom.terms[1].insert,
        Some((" at: (0, 0, ".into(), ")".into()))
    );
    assert_eq!(bottom.terms[1].scale, -1.0);

    // with literal at: components and a corner anchor
    let src = "body t\n  b = box size: (10, 20, 30) at: (1, -2, 3) anchor: bottom_left_front\n";
    let s = sources(src);
    let left = by_ref(&s, "b.left").driver.as_ref().unwrap();
    assert_eq!(text(src, left.terms[1].range), "1");
    assert_eq!(left.terms[1].scale, -1.0);
    let right = by_ref(&s, "b.right").driver.as_ref().unwrap();
    assert_eq!(
        right.terms.len(),
        1,
        "anchored on the left: only size x changes"
    );
    let front = by_ref(&s, "b.front").driver.as_ref().unwrap();
    assert_eq!(text(src, front.terms[1].range), "-2");

    // at: given but not a literal → not draggable where it would have to move
    let src = "o = (1, 2, 3)\nbody t\n  b = box size: (10, 20, 30) at: o\n";
    let s = sources(src);
    assert!(by_ref(&s, "b.top").driver.is_some());
    assert_eq!(
        by_ref(&s, "b.right").why_not.as_deref(),
        Some("`at:` x is not a single number")
    );
}

#[test]
fn cylinder_and_sphere() {
    let src = "body c\n  p = cylinder d: 10 h: 5 anchor: center\n";
    let s = sources(src);
    let side = by_ref(&s, "p.side").driver.as_ref().unwrap();
    assert_eq!(
        (text(src, side.terms[0].range), side.terms[0].scale),
        ("10", 2.0)
    );
    let top = by_ref(&s, "p.top").driver.as_ref().unwrap();
    assert_eq!(text(src, top.terms[0].range), "5");
    assert_eq!(
        top.terms[1].insert,
        Some((" at: (0, 0, ".into(), ")".into()))
    );
    assert_eq!(top.terms[1].scale, 0.5);
    let src = "body c\n  s = sphere r: 4\n";
    let s = sources(src);
    let t = &by_ref(&s, "s.surface").driver.as_ref().unwrap().terms[0];
    assert_eq!((t.value, t.scale), (4.0, 1.0));
}

#[test]
fn faces_survive_later_features_with_their_names() {
    // the lid of 04_enclosure, reduced: the plate's top is cut by vents and
    // grown by the lip, and keeps its name; the lip cap is draggable.
    let src = "body lid
  plate = box size: (60, 40, 2)
  sketch vents on: plate.top
    for i in -1..=1
      slot from: (i * 6, -8) to: (i * 6, 8) w: 2
  cut vents depth: through
  sketch lip on: plate.top
    rect at: (0, 0) size: (50, 30)
    rect at: (0, 0) size: (46, 26)
  extrude lip by: 4
";
    let s = sources(src);
    let lip = by_ref(&s, "extrude@10.end");
    let t = &lip.driver.as_ref().unwrap().terms[0];
    assert_eq!(text(src, t.range), "4");
    assert_eq!(text(src, lip.feature), "extrude lip by: 4");
    // the lip splits the plate's top into the ring outside it and the
    // floor inside it; both keep the name and the box as their feature
    let tops: Vec<&FaceSource> = s.iter().filter(|f| f.reference == "plate.top").collect();
    assert_eq!(tops.len(), 2);
    for t in tops {
        assert_eq!(text(src, t.feature), "box size: (60, 40, 2)");
        assert_eq!(text(src, t.driver.as_ref().unwrap().terms[0].range), "2");
    }
    // the vent walls come from a feature that ran once but has no driver
    assert!(
        s.iter()
            .any(|f| f.reference.starts_with("cut@6.side(") && f.driver.is_none())
    );
}

#[test]
fn features_in_loops_are_not_draggable() {
    let src = "body a
  base = box size: (40, 40, 2)
  for x in [-10, 10]
    cylinder d: 4 h: 6 at: (x, 0, 2)
";
    let s = sources(src);
    let tops: Vec<&FaceSource> = s
        .iter()
        .filter(|f| f.reference == "cylinder@4.top")
        .collect();
    assert_eq!(tops.len(), 2);
    for t in tops {
        assert!(t.driver.is_none());
        assert!(t.why_not.as_ref().unwrap().contains("more than once"));
    }
    assert!(by_ref(&s, "base.right").driver.is_some());
}
