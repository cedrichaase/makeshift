//! The `reference` statement (spec §7.2): what evaluation records, its
//! errors, and that it changes nothing about the body.

use makeshift_eval::{AfterStep, Diagnostic, Options, Outcome, evaluate};
use makeshift_kernel::{Kernel, OcctKernel, Transform};

fn opts() -> Options {
    Options {
        base_dir: Some("/models".into()),
        ..Default::default()
    }
}

fn ok_k(k: &mut OcctKernel, src: &str) -> Outcome {
    evaluate(k, src, &opts()).unwrap_or_else(|f| panic!("{f}\n{:?}", f.diagnostics))
}

fn ok(src: &str) -> Outcome {
    ok_k(&mut OcctKernel::new(), src)
}

fn errors(src: &str) -> Vec<Diagnostic> {
    let mut k = OcctKernel::new();
    match evaluate(&mut k, src, &opts()) {
        Ok(_) => panic!("expected an error"),
        Err(f) => f.diagnostics.into_iter().filter(|d| d.is_error()).collect(),
    }
}

fn first_error(src: &str) -> String {
    errors(src)
        .first()
        .map(|d| d.message.clone())
        .unwrap_or_default()
}

const BODY: &str = "body b\n  base = box size: (10, 20, 30)\n";

#[test]
fn records_every_label() {
    let src = format!(
        "{BODY}  reference \"parts/b.step\" solid: 2 rotate: (90deg, 0, -30deg) move: (1, 2, 3mm) tol: 0.02mm except: [base.top, base.bottom]\n"
    );
    let o = ok(&src);
    assert_eq!(o.references.len(), 1);
    let r = &o.references[0];
    assert_eq!(r.body, 0);
    assert_eq!(r.body_name, "b");
    assert_eq!(r.file, "parts/b.step");
    assert_eq!(
        r.path.as_deref(),
        Some(std::path::Path::new("/models/parts/b.step"))
    );
    assert_eq!(r.solid, Some(2));
    assert_eq!(r.product, None);
    assert!((r.rotate[0] - 90f64.to_radians()).abs() < 1e-12);
    assert_eq!(r.rotate[1], 0.0);
    assert!((r.rotate[2] + 30f64.to_radians()).abs() < 1e-12);
    assert_eq!(r.move_by, [1.0, 2.0, 3.0]);
    assert_eq!(r.tol, 0.02);
    assert_eq!(r.line, 3);
    assert_eq!(&src[r.range], &src.lines().nth(2).unwrap()[2..]);
    assert_eq!(r.except.len(), 2);
    assert_eq!(r.except[0].text, "base.top");
    assert_eq!(r.except[1].text, "base.bottom");
    assert_eq!(r.except[0].faces.len(), 1);
    assert_ne!(r.except[0].faces, r.except[1].faces);
    assert_eq!(r.except_faces().len(), 2);
    assert_eq!(r.step, 0);
    assert_eq!(Some(r.shape), o.bodies[0].shape);
    assert!(r.after.is_empty());
}

#[test]
fn defaults_and_product() {
    let o = ok(&format!(
        "{BODY}  reference \"b.step\" product: \"Mount\"\n"
    ));
    let r = &o.references[0];
    assert_eq!(r.solid, None);
    assert_eq!(r.product.as_deref(), Some("Mount"));
    assert_eq!(r.rotate, [0.0; 3]);
    assert_eq!(r.move_by, [0.0; 3]);
    assert_eq!(r.tol, makeshift_eval::reference::DEFAULT_TOL);
    assert!(r.except.is_empty());
    // a single face set, not in a list
    let o = ok(&format!("{BODY}  reference \"b.step\" except: base.top\n"));
    assert_eq!(o.references[0].except[0].text, "base.top");
    // without a base directory a relative name has no path, and no error
    let mut k = OcctKernel::new();
    let o = evaluate(
        &mut k,
        &format!("{BODY}  reference \"b.step\"\n"),
        &Options::default(),
    )
    .unwrap();
    assert_eq!(o.references[0].path, None);
}

#[test]
fn state_at_the_statement_and_steps_after() {
    let src = "body b\n  base = box size: (10, 20, 30)\n  reference \"b.step\" except: base.top\n  fillet base.top.edges r: 2\n  rotate by: (0, 90deg, 0)\n  move by: (0, 0, 5)\n  reference \"b.step\" solid: 2\n";
    let mut k = OcctKernel::new();
    let o = ok_k(&mut k, src);
    assert_eq!(o.references.len(), 2);
    let (a, b) = (&o.references[0], &o.references[1]);
    assert_eq!(a.step, 0);
    assert_eq!(b.step, 3);
    assert_eq!(Some(b.shape), o.bodies[0].shape);
    assert_ne!(a.shape, b.shape);
    // the state at the first statement is the plain box: 6 faces
    assert_eq!(k.faces(a.shape).unwrap().len(), 6);
    assert!(k.faces(b.shape).unwrap().len() > 6);
    assert!((k.volume(a.shape).unwrap() - 6000.0).abs() < 1e-6);
    assert_eq!(a.after.len(), 3);
    assert!(matches!(
        a.after[0],
        AfterStep::Other {
            op: "fillet",
            line: 4
        }
    ));
    match &a.after[1] {
        AfterStep::Rigid {
            op: "rotate",
            line: 5,
            transforms,
        } => {
            assert_eq!(transforms.len(), 1);
            assert!(matches!(
                transforms[0],
                Transform::Rotate {
                    axis: [0.0, 1.0, 0.0],
                    ..
                }
            ));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(a.carried().len(), 2);
    assert!(matches!(
        a.carried()[1],
        Transform::Translate([0.0, 0.0, 5.0])
    ));
    assert!(b.after.is_empty());
}

#[test]
fn errors_have_spans() {
    let at = |src: &str, needle: &str| {
        let e = errors(src);
        let d = e.first().unwrap_or_else(|| panic!("no error for {src}"));
        assert_eq!(&src[d.range], needle, "{}: {}", d.message, &src[d.range]);
        d.message.clone()
    };
    let m = at("reference \"x.step\"\n", "reference");
    assert!(m.contains("inside a `body` block"), "{m}");
    let m = at("body b\n  reference \"x.step\"\n", "reference");
    assert!(m.contains("no material yet"), "{m}");
    let m = at(
        &format!("{BODY}  reference \"x.step\" solid: 1 product: \"A\"\n"),
        "\"A\"",
    );
    assert!(m.contains("give one"), "{m}");
    let m = at(&format!("{BODY}  reference 3\n"), "3");
    assert!(m.contains("file name in quotes"), "{m}");
    let m = at(&format!("{BODY}  reference \"x.step\" solid: 0\n"), "0");
    assert!(m.contains("from 1"), "{m}");
    let m = at(&format!("{BODY}  reference \"x.step\" tol: 5deg\n"), "5deg");
    assert!(m.contains("unit error"), "{m}");
    let m = at(&format!("{BODY}  reference \"x.step\" tol: 0mm\n"), "0mm");
    assert!(m.contains("positive"), "{m}");
    let m = at(
        &format!("{BODY}  reference \"x.step\" move: (1, 2)\n"),
        "(1, 2)",
    );
    assert!(m.contains("(x, y, z)"), "{m}");
    let m = at(
        &format!("{BODY}  reference \"x.step\" rotate: (1mm, 0, 0)\n"),
        "(1mm, 0, 0)",
    );
    assert!(m.contains("unit error"), "{m}");
    let m = at(&format!("{BODY}  reference \"x.step\" except: [1]\n"), "1");
    assert!(m.contains("takes faces"), "{m}");
    let m = at(
        &format!("{BODY}  reference \"x.step\" solids: 1\n"),
        "solids",
    );
    assert!(m.contains("unknown label"), "{m}");
    let m = first_error(&format!(
        "body a\n  box size: (1, 1, 1)\n{BODY}  reference \"x.step\" except: a.faces\n"
    ));
    assert!(m.contains("of the body the reference is in"), "{m}");
    let m = first_error(&format!(
        "{BODY}  sketch s on: xy\n    reference \"x.step\"\n"
    ));
    assert!(m.contains("inside a `body` block"), "{m}");
}

#[test]
fn changes_nothing_about_the_body() {
    let plain = "body b\n  base = box size: (10, 20, 30)\n  fillet base.top.edges r: 2\n  rotate by: (0, 0, 30deg)\n";
    let with = "body b\n  base = box size: (10, 20, 30)\n  reference \"missing.step\" except: base.top\n  fillet base.top.edges r: 2\n  reference \"other.step\" solid: 3\n  rotate by: (0, 0, 30deg)\n";
    let (mut k1, mut k2) = (OcctKernel::new(), OcctKernel::new());
    let a = ok_k(&mut k1, plain);
    let b = ok_k(&mut k2, with);
    assert_eq!(a.bodies[0].steps, b.bodies[0].steps);
    let (sa, sb) = (a.bodies[0].shape.unwrap(), b.bodies[0].shape.unwrap());
    assert_eq!(k1.volume(sa).unwrap(), k2.volume(sb).unwrap());
    assert_eq!(k1.faces(sa).unwrap().len(), k2.faces(sb).unwrap().len());
    let (ma, mb) = (k1.mesh(sa, 0.02).unwrap(), k2.mesh(sb, 0.02).unwrap());
    assert_eq!(ma.positions, mb.positions);
    assert_eq!(ma.triangles, mb.triangles);
    assert_eq!(ma.face_of_tri, mb.face_of_tri);
    assert!(a.warnings.is_empty() && b.warnings.is_empty());
    assert_eq!(b.references.len(), 2);
}

#[test]
fn in_a_macro_and_a_loop() {
    let src = "def ref n: number\n  reference \"b.step\" solid: n\nbody b\n  box size: (1, 1, 1)\n  for i in [1, 2]\n    ref n: i\n";
    let o = ok(src);
    let solids: Vec<_> = o.references.iter().map(|r| r.solid).collect();
    assert_eq!(solids, [Some(1), Some(2)]);
}
