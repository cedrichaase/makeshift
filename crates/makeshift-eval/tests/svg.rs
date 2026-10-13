//! `svg` import evaluated end to end (spec §6.3): a drawing behaves like
//! any sketch entity, on planes and faces, extruded, cut and moved.

use std::path::PathBuf;

use makeshift_eval::sketch::PointLit;
use makeshift_eval::{Diagnostic, Level, Options, Outcome, evaluate};
use makeshift_kernel::{Kernel, OcctKernel};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn opts() -> Options {
    Options {
        base_dir: Some(fixtures()),
        ..Default::default()
    }
}

fn eval(src: &str) -> (OcctKernel, Outcome) {
    let mut k = OcctKernel::new();
    let out = evaluate(&mut k, src, &opts()).unwrap_or_else(|f| panic!("{f}\n{src}"));
    (k, out)
}

fn body(k: &OcctKernel, o: &Outcome, name: &str) -> makeshift_kernel::ShapeId {
    let s = o
        .bodies
        .iter()
        .find(|b| b.name == name)
        .and_then(|b| b.shape)
        .expect("material");
    assert!(k.is_valid(s).unwrap(), "{name}: invalid solid");
    s
}

fn fail(src: &str, opts: &Options) -> Diagnostic {
    let mut k = OcctKernel::new();
    match evaluate(&mut k, src, opts) {
        Ok(_) => panic!("expected an error\n{src}"),
        Err(f) => f.diagnostics.into_iter().find(|d| d.is_error()).unwrap(),
    }
}

#[track_caller]
fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol, "{a} vs expected {b} (±{tol})");
}

#[test]
fn extrudes_with_its_holes() {
    let src = "\
makeshift 0.1

sketch logo on: xy
  f = svg \"frame.svg\"

body b
  extrude logo by: 2
";
    let (k, o) = eval(src);
    let s = body(&k, &o, "b");
    close(k.volume(s).unwrap(), 160.0 * 2.0, 1e-6);
    // the file's own size, centred on the origin
    let (lo, hi) = k.bbox(s).unwrap();
    close(lo[0], -10.0, 1e-6);
    close(hi[1], 5.0, 1e-6);
}

#[test]
fn shapes_are_unioned_and_unpainted_ones_left_out() {
    let src = "\
makeshift 0.1

sketch s on: xy
  svg \"layers.svg\"

body b
  extrude s by: 1
";
    let (k, o) = eval(src);
    close(k.volume(body(&k, &o, "b")).unwrap(), 250.0, 1e-6);
    let w: Vec<&Diagnostic> = o
        .warnings
        .iter()
        .filter(|d| d.level == Level::Warning && d.message.contains("stroke"))
        .collect();
    assert_eq!(w.len(), 1, "{:?}", o.warnings);
    assert!(
        w[0].message.starts_with("1 path drawn only with a stroke"),
        "{}",
        w[0].message
    );
    assert_eq!(&src[w[0].range], "\"layers.svg\"");
}

#[test]
fn scaled_anchored_and_rotated() {
    let src = "\
makeshift 0.1

sketch s on: xy
  f = svg \"frame.svg\" at: (5, 0) w: 40 anchor: bottom_left angle: 90deg

body b
  extrude s by: 1
";
    let (k, o) = eval(src);
    let s = body(&k, &o, "b");
    // twice the size: 4 × the area
    close(k.volume(s).unwrap(), 640.0, 1e-6);
    // 40 × 20, its bottom left corner at (5, 0), turned a quarter about it
    let (lo, hi) = k.bbox(s).unwrap();
    close(lo[0], -15.0, 1e-6);
    close(hi[0], 5.0, 1e-6);
    close(lo[1], 0.0, 1e-6);
    close(hi[1], 40.0, 1e-6);
}

#[test]
fn inside_a_rect_it_is_a_hole() {
    // containment (§6.4): the drawing is cut out of the plate, and the
    // frame's window stays as an island
    let src = "\
makeshift 0.1

sketch s on: xy
  rect size: (40, 30)
  svg \"frame.svg\"

body b
  extrude s by: 1
";
    let (k, o) = eval(src);
    close(k.volume(body(&k, &o, "b")).unwrap(), 1200.0 - 160.0, 1e-6);
}

#[test]
fn cut_into_a_face() {
    let src = "\
makeshift 0.1

body b
  blk = box size: (40, 30, 10)
  sketch logo on: blk.top
    svg \"frame.svg\" h: 5
  c = cut logo depth: 1
";
    let (k, o) = eval(src);
    let s = body(&k, &o, "b");
    // half the size: a quarter of the area, 1 deep
    close(k.volume(s).unwrap(), 12000.0 - 40.0, 1e-6);
    let (_, hi) = k.bbox(s).unwrap();
    close(hi[2], 10.0, 1e-9);
}

#[test]
fn members_and_sketch_moves() {
    let src = "\
makeshift 0.1

sketch s on: xy
  f = svg \"frame.svg\" anchor: bottom_left
  b = svg \"frame.svg\" at: (30, 0)

body p
  extrude s by: 1
";
    let (_, o) = eval(src);
    let sk = &o.sketches[0];
    // moving the sketch writes `at:` into the first and shifts the second
    let moves = sk.moves.as_ref().expect("movable");
    assert_eq!(moves.len(), 2, "{moves:?}");
    assert!(matches!(moves[0], PointLit::Missing { .. }));
    assert!(matches!(moves[1], PointLit::Tuple { .. }));
    assert_eq!(sk.entities[0].kind, "svg");
    assert!(sk.entities[0].path.is_empty(), "drawn from its profile");
    // `.bounds` is the placed drawing's box
    let src2 = src.replace(
        "body p\n",
        "sketch t on: xy\n  rect at: f.bounds.max size: (1, 1)\n\nbody p\n",
    );
    eval(&src2);
}

#[test]
fn errors() {
    let base = "makeshift 0.1\n\nsketch s on: xy\n  svg X\n";
    let src = |x: &str| base.replace('X', x);

    let s = src("\"missing.svg\"");
    let d = fail(&s, &opts());
    assert!(d.message.starts_with("cannot read"), "{}", d.message);
    assert_eq!(&s[d.range], "\"missing.svg\"");

    let d = fail(&src("\"frame.svg\""), &Options::default());
    assert!(d.message.contains("save it first"), "{}", d.message);

    let s = src("\"frame.svg\" w: 10 h: 10");
    let d = fail(&s, &opts());
    assert!(d.message.contains("either `w:` or `h:`"), "{}", d.message);

    let d = fail(&src("\"strokes.svg\""), &opts());
    assert!(
        d.message.contains("no filled shapes, only strokes"),
        "{}",
        d.message
    );

    let d = fail(&src("3"), &opts());
    assert!(d.message.contains("expected a file name"), "{}", d.message);
}

#[test]
fn absolute_paths_need_no_base() {
    let p = fixtures().join("frame.svg");
    let src = format!(
        "makeshift 0.1\n\nsketch s on: xy\n  svg \"{}\"\n\nbody b\n  extrude s by: 1\n",
        p.display()
    );
    let mut k = OcctKernel::new();
    evaluate(&mut k, &src, &Options::default()).unwrap();
}

#[test]
fn any_file_name_can_be_written_as_a_literal() {
    // what the app writes for a picked file: quotes, braces, backslashes
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("svg-names");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let name = "odd {name} \"q\" \\ ä.svg";
    std::fs::copy(fixtures().join("frame.svg"), dir.join(name)).unwrap();
    let lit = makeshift_eval::svg::string_literal(name);
    let src =
        format!("makeshift 0.1\n\nsketch s on: xy\n  svg {lit}\n\nbody b\n  extrude s by: 1\n");
    let o = Options {
        base_dir: Some(dir),
        ..Default::default()
    };
    let mut k = OcctKernel::new();
    evaluate(&mut k, &src, &o).unwrap_or_else(|f| panic!("{f}\n{src}"));
}
