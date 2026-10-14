//! What turning and scaling a whole sketch from the viewport rewrites
//! (design doc §5.4): its angle and length literals, or why it can't.

use std::path::PathBuf;

use makeshift_eval::sketch::{AngleLit, LenLit, XformLits};
use makeshift_eval::{Options, evaluate};
use makeshift_kernel::OcctKernel;

fn xform(entities: &str) -> (String, XformLits) {
    let src = format!("makeshift 0.1\n\nsketch s on: xy\n{entities}");
    let mut k = OcctKernel::new();
    let opts = Options {
        base_dir: Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")),
        ..Default::default()
    };
    let o = evaluate(&mut k, &src, &opts).unwrap_or_else(|f| panic!("{f}\n{src}"));
    (src, o.sketches[0].xform.clone())
}

fn lit_text<'a>(src: &'a str, a: &AngleLit) -> &'a str {
    match a {
        AngleLit::Lit((r, ..)) => &src[*r],
        AngleLit::Missing { .. } => "",
    }
}

#[test]
fn angles_and_lengths_of_every_kind() {
    let (src, x) = xform(
        "  r = rect at: (0, 0) size: (20, 10) round: 2 angle: 15deg
  c = circle at: (30, 0) d: 6
  p = polygon sides: 6 at: (0, 30) d: 8
  sl = slot from: (40, 0) to: (50, 0) w: 4
  a = arc at: (0, -30) r: 5 start: 0deg end: 90deg
  l = line from: (0, 0) to: (10, 10)
",
    );
    let angles = x.angles.expect("turnable");
    let texts: Vec<&str> = angles.iter().map(|a| lit_text(&src, a)).collect();
    // the rect's angle, the polygon's (missing) and the arc's start and end
    assert_eq!(texts, ["15", "", "0", "90"]);
    assert!(matches!(
        angles[1],
        AngleLit::Missing { label: "angle", .. }
    ));
    let lengths = x.lengths.expect("scalable");
    let texts: Vec<&str> = lengths
        .iter()
        .map(|l| match l {
            LenLit::Lit((r, ..)) => &src[*r],
            LenLit::Missing { .. } => "?",
        })
        .collect();
    assert_eq!(texts, ["20", "10", "2", "6", "8", "4", "5"]);
}

#[test]
fn missing_angle_goes_after_the_last_label() {
    let (src, x) =
        xform("  r = rect at: (1, 2) size: (20, 10) construction: true\n  c = circle d: 4\n");
    let angles = x.angles.unwrap();
    let AngleLit::Missing { at, .. } = angles[0] else {
        panic!("{angles:?}")
    };
    assert!(src[..usize::from(at)].ends_with("size: (20, 10)"));
}

#[test]
fn refusals() {
    // text has no angle, but scales
    let (_, x) = xform("  text \"hi\" at: (0, 0) size: 5\n");
    assert!(x.angles.unwrap_err().contains("`text`"));
    assert_eq!(x.lengths.unwrap().len(), 1);
    // a param size scales nothing, but turns
    let src = "  r = rect at: (0, 0) size: (w, 10)\n";
    let (_, x) = xform(&format!("  w = 20\n{src}"));
    assert!(x.lengths.unwrap_err().contains("`size:` is computed"));
    assert_eq!(x.angles.unwrap().len(), 1);
    // whatever refuses a move refuses both
    let (_, x) = xform("  r = rect at: (1 + 1, 0) size: (20, 10)\n");
    assert!(x.angles.is_err() && x.lengths.is_err());
}

#[test]
fn offsets_scale_their_distance() {
    let (src, x) = xform("  r = rect size: (20, 10)\n  o = offset r by: 2\n");
    let lengths = x.lengths.unwrap();
    let LenLit::Lit((r, ..)) = lengths[2] else {
        panic!("{lengths:?}")
    };
    assert_eq!(&src[r], "2");
}

#[test]
fn an_svg_without_width_gets_one() {
    let (_, x) = xform("  svg \"frame.svg\"\n");
    let lengths = x.lengths.unwrap();
    assert!(
        matches!(lengths[..], [LenLit::Missing { label: "w", mm, .. }] if mm > 0.0),
        "{lengths:?}"
    );
    let (_, x) = xform("  svg \"frame.svg\" angle: 30deg\n");
    assert!(x.lengths.unwrap_err().contains("`w:`"));
}
