//! Evaluates the corpus examples and checks geometry against values derived
//! from their parameters. Renders go to `target/.../renders-test/`.

use std::f64::consts::PI;
use std::path::PathBuf;

use makeshift_eval::render::{self, MeshQuality};
use makeshift_eval::{Diagnostic, Options, Outcome, evaluate};
use makeshift_kernel::mesh::MeshReport;
use makeshift_kernel::{Kernel, OcctKernel};

fn example(name: &str) -> (PathBuf, String) {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(name);
    let src = std::fs::read_to_string(&p).unwrap();
    (p, src)
}

struct Rendered {
    k: OcctKernel,
    outcome: Outcome,
    /// (body name, mesh report in export orientation)
    meshes: Vec<(String, MeshReport)>,
}

impl Rendered {
    fn body(&self, name: &str) -> makeshift_kernel::ShapeId {
        self.outcome
            .bodies
            .iter()
            .find(|b| b.name == name)
            .and_then(|b| b.shape)
            .unwrap_or_else(|| panic!("no body {name}"))
    }
    fn volume(&self, name: &str) -> f64 {
        self.k.volume(self.body(name)).unwrap()
    }
    fn faces(&self, name: &str) -> usize {
        self.k.faces(self.body(name)).unwrap().len()
    }
    fn mesh(&self, name: &str) -> &MeshReport {
        &self.meshes.iter().find(|(n, _)| n == name).unwrap().1
    }
}

fn render_src(path: &std::path::Path, src: &str, defs: &[(&str, &str)]) -> Rendered {
    let mut k = OcctKernel::new();
    let opts = Options {
        overrides: defs
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect(),
        base_dir: path.parent().map(|d| d.to_path_buf()),
        ..Default::default()
    };
    let outcome =
        evaluate(&mut k, src, &opts).unwrap_or_else(|f| panic!("{}: {f}", path.display()));
    let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("renders-test");
    let stem = path.file_stem().unwrap().to_string_lossy().to_string();
    let plan = render::plan(&outcome, path, None, Some(&out.join(stem))).unwrap();
    let mut meshes = Vec::new();
    for f in &plan {
        let objs = render::meshes(&k, &outcome, f, MeshQuality::default()).unwrap();
        render::write(&f.path, &objs).unwrap();
        for (n, m) in objs {
            meshes.push((n, m.report()));
        }
    }
    for b in &outcome.bodies {
        let s = b.shape.unwrap();
        assert!(k.is_valid(s).unwrap(), "{}: invalid solid", b.name);
    }
    for (n, r) in &meshes {
        assert!(r.watertight(), "{n}: mesh not watertight: {r:?}");
        assert_eq!(r.degenerate, 0, "{n}: degenerate triangles");
        assert!(r.volume > 0.0, "{n}: inside-out mesh");
    }
    Rendered { k, outcome, meshes }
}

fn render(name: &str, defs: &[(&str, &str)]) -> Rendered {
    let (p, src) = example(name);
    render_src(&p, &src, defs)
}

fn fail(src: &str) -> Diagnostic {
    let mut k = OcctKernel::new();
    match evaluate(&mut k, src, &Options::default()) {
        Ok(_) => panic!("expected an error"),
        Err(f) => f.diagnostics.into_iter().find(|d| d.is_error()).unwrap(),
    }
}

fn line_of(src: &str, d: &Diagnostic) -> usize {
    src[..usize::from(d.range.start())].lines().count().max(1)
        + usize::from(src[..usize::from(d.range.start())].ends_with('\n'))
}

#[track_caller]
fn close(a: f64, b: f64, rel: f64) {
    assert!(
        (a - b).abs() <= rel * b.abs().max(1e-9),
        "{a} vs expected {b} (±{:.2}%)",
        rel * 100.0
    );
}

#[track_caller]
fn bbox(r: &MeshReport, lo: [f64; 3], hi: [f64; 3]) {
    for i in 0..3 {
        assert!(
            (r.bbox.0[i] - lo[i]).abs() < 0.02,
            "bbox min {:?} vs {lo:?}",
            r.bbox.0
        );
        assert!(
            (r.bbox.1[i] - hi[i]).abs() < 0.02,
            "bbox max {:?} vs {hi:?}",
            r.bbox.1
        );
    }
}

#[test]
fn spacer() {
    let r = render("01_spacer.shift", &[]);
    let (od, d, h) = (7.0, 3.4, 5.0);
    close(r.volume("spacer"), PI / 4.0 * (od * od - d * d) * h, 1e-6);
    close(
        r.mesh("spacer").volume,
        PI / 4.0 * (od * od - d * d) * h,
        0.005,
    );
    bbox(r.mesh("spacer"), [-3.5, -3.5, 0.0], [3.5, 3.5, 5.0]);
    assert_eq!(r.faces("spacer"), 4); // top, bottom, outside, bore
}

#[test]
fn spacer_param_override_changes_bbox() {
    let r = render("01_spacer.shift", &[("h", "12mm"), ("od", "10")]);
    bbox(r.mesh("spacer"), [-5.0, -5.0, 0.0], [5.0, 5.0, 12.0]);
    close(
        r.volume("spacer"),
        PI / 4.0 * (100.0 - 3.4 * 3.4) * 12.0,
        1e-6,
    );
}

#[test]
fn spacer_override_errors() {
    let (_, src) = example("01_spacer.shift");
    let mut k = OcctKernel::new();
    for (name, value, want) in [
        ("h", "45deg", "expected length, found angle"),
        ("h", "100mm", "outside its range"),
        ("hh", "3mm", "no parameter `hh`"),
    ] {
        let opts = Options {
            overrides: vec![(name.into(), value.into())],
            ..Default::default()
        };
        let e = evaluate(&mut k, &src, &opts).unwrap_err();
        let msg = e
            .diagnostics
            .iter()
            .map(|d| d.message.clone())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(msg.contains(want), "{name}={value}: {msg}");
    }
}

#[test]
fn hex_bit_holder() {
    let r = render("10_hex_bit_holder.shift", &[]);
    let (cols, rows, pitch, depth) = (6.0, 2.0, 12.0, 10.0);
    let (w, d, h) = (cols * pitch + 4.0, rows * pitch + 4.0, depth + 3.0);
    bbox(
        r.mesh("holder"),
        [-w / 2.0, -d / 2.0, 0.0],
        [w / 2.0, d / 2.0, h],
    );
    let corner = (4.0 - PI) * 9.0; // r = 3 fillet removes r²(1 − π/4) per corner
    let af: f64 = 0.25 * 25.4 + 0.25;
    let hex = 3f64.sqrt() / 2.0 * af * af; // regular hexagon by across-flats
    let expected = (w * d - corner) * h - cols * rows * hex * depth;
    // the 0.5 mm entry chamfers remove a little more
    let v = r.volume("holder");
    assert!(v < expected && v > expected * 0.995, "{v} vs {expected}");
    // 6 box faces + 4 fillets + 12 × (6 walls + floor + 6 chamfers)
    assert_eq!(r.faces("holder"), 10 + 12 * 13);
}

#[test]
fn hex_bit_holder_override() {
    let r = render("10_hex_bit_holder.shift", &[("cols", "3"), ("rows", "1")]);
    bbox(r.mesh("holder"), [-20.0, -8.0, 0.0], [20.0, 8.0, 13.0]);
}

#[test]
fn shelf_bracket() {
    let r = render("03_shelf_bracket.shift", &[]);
    let (wall, width, leg): (f64, f64, f64) = (4.0, 24.0, 50.0);
    bbox(r.mesh("bracket"), [0.0, -12.0, 0.0], [leg, 12.0, leg]);
    let l = (leg * wall + (leg - wall) * wall) * width;
    let fillet = (4.0 - PI) * wall * wall / 4.0 * width;
    let gusset = 0.5 * (leg * 0.6 - wall).powi(2) * wall;
    let slot = (10.0 * 4.5 + PI * 2.25 * 2.25) * wall;
    let v = r.volume("bracket");
    // countersinks and the gusset/fillet overlap take a few hundred mm³ more
    let upper = l + fillet + gusset - slot;
    assert!(v < upper && v > upper - 400.0, "{v} vs < {upper}");
}

#[test]
fn wall_hook() {
    let r = render("12_wall_hook.shift", &[]);
    let m = r.mesh("hook");
    bbox(m, [-15.0, -41.0, 0.0], [15.0, 0.0, 60.0]);
    let single = render("12_wall_hook.shift", &[("double", "false")]);
    // without the mirror there is one peg + ball fewer
    let peg_ball = PI * 16.0 * 30.0 + 4.0 / 3.0 * PI * 216.0;
    let dv = r.volume("hook") - single.volume("hook");
    assert!(dv > 0.8 * peg_ball && dv < peg_ball, "{dv} vs {peg_ball}");
    bbox(single.mesh("hook"), [-15.0, -41.0, 0.0], [15.0, 0.0, 60.0]);
}

#[test]
fn enclosure() {
    let r = render("04_enclosure.shift", &[]);
    bbox(r.mesh("base"), [-40.0, -30.0, 0.0], [40.0, 30.0, 30.0]);
    bbox(r.mesh("lid"), [-40.0, -30.0, 0.0], [40.0, 30.0, 6.0]);
    let rr = |w: f64, h: f64, r: f64| w * h - (4.0 - PI) * r * r;
    // shell: outer rounded box minus the inner one (radius 4 − 2), open top
    let shell = rr(80.0, 60.0, 4.0) * 30.0 - rr(76.0, 56.0, 2.0) * 28.0;
    let standoffs = 4.0 * (PI * 3.5 * 3.5 * 5.0 - PI * 2.0 * 2.0 * 6.7);
    let usb = rr(9.5, 3.5, 1.2) * 2.0;
    close(r.volume("base"), shell + standoffs - usb, 1e-4);
    let vents = 7.0 * (24.0 * 2.0 + PI) * 2.0;
    let lip = (rr(75.85, 55.85, 2.0) - 71.85 * 51.85) * 4.0;
    close(
        r.volume("lid"),
        rr(80.0, 60.0, 4.0) * 2.0 - vents + lip,
        1e-4,
    );
}

#[test]
fn funnel() {
    let r = render("11_funnel.shift", &[]);
    let (top_d, spout_d, h, spout_h, t) = (70.0, 10.0, 60.0, 20.0, 1.6);
    let pts = [
        (top_d / 2.0, h),
        (top_d / 2.0 + t, h),
        (spout_d / 2.0 + t, spout_h),
        (spout_d / 2.0 + t, 0.0),
        (spout_d / 2.0, 0.0),
        (spout_d / 2.0, spout_h),
    ];
    // Pappus: V = 2π ∫∫ r dA = (π/3) Σ (x_i y_{i+1} − x_{i+1} y_i)(x_i + x_{i+1})
    let n = pts.len();
    let v: f64 = (0..n)
        .map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            (a.0 * b.1 - b.0 * a.1) * (a.0 + b.0)
        })
        .sum::<f64>()
        .abs()
        * PI
        / 3.0;
    close(r.volume("funnel"), v, 1e-6);
    // exported wide end down (rotate: (180, 0, 0)), resting on z = 0
    let m = r.mesh("funnel");
    bbox(m, [-36.6, -36.6, 0.0], [36.6, 36.6, 60.0]);
}

#[test]
fn cable_clip() {
    let r = render("08_cable_clip.shift", &[]);
    let top = 4.6 + (4.6f64 * 4.6 - 2.25 * 2.25).sqrt();
    bbox(r.mesh("cable_clip"), [-12.6, -4.0, 0.0], [12.6, 4.0, top]);
    assert_eq!(r.outcome.bodies.len(), 1);
}

#[test]
fn knob() {
    let r = render("06_knob.shift", &[]);
    let m = r.mesh("knob");
    assert!((m.bbox.1[2] - 16.0).abs() < 0.02 && m.bbox.0[2].abs() < 0.02);
    assert!(m.bbox.1[1] <= 15.0 + 0.02 && m.bbox.1[1] > 14.9);
    let full = PI * 225.0 * 16.0;
    let v = r.volume("knob");
    assert!(v < full * 0.95 && v > full * 0.85, "{v} vs cylinder {full}");
}

#[test]
fn gridfinity_bin() {
    let r = render("07_gridfinity_bin.shift", &[]);
    bbox(r.mesh("bin"), [-41.75, -20.75, 0.0], [41.75, 20.75, 21.0]);
    assert_eq!(
        r.k.solid_count(r.body("bin")).unwrap(),
        1,
        "feet must fuse with the tub"
    );
    let v = r.volume("bin");
    assert!(v > 21_000.0 && v < 22_500.0, "{v}");
    let wide = render(
        "07_gridfinity_bin.shift",
        &[("units_x", "3"), ("magnets", "false")],
    );
    bbox(
        wide.mesh("bin"),
        [-62.75, -20.75, 0.0],
        [62.75, 20.75, 21.0],
    );
}

#[test]
fn gridfinity_baseplate() {
    let r = render(
        "13_gridfinity_baseplate.shift",
        &[("units_x", "2"), ("units_y", "1")],
    );
    // 2.4 mm magnet pockets over 0.8 mm skin, under the 4.65 mm profile
    bbox(r.mesh("baseplate"), [-42.0, -21.0, 0.0], [42.0, 21.0, 7.85]);
    assert_eq!(r.k.solid_count(r.body("baseplate")).unwrap(), 1);
    let v = r.volume("baseplate");
    // `lite` opens each cell's floor: about a third less than a solid floor
    assert!(v > 8_300.0 && v < 8_900.0, "{v}");
    let solid = render(
        "13_gridfinity_baseplate.shift",
        &[("units_x", "2"), ("units_y", "1"), ("lite", "false")],
    );
    let v = solid.volume("baseplate");
    assert!(v > 12_700.0 && v < 13_500.0, "{v}");
    let open = render(
        "13_gridfinity_baseplate.shift",
        &[("units_x", "3"), ("units_y", "2"), ("magnets", "false")],
    );
    bbox(
        open.mesh("baseplate"),
        [-63.0, -42.0, 0.0],
        [63.0, 42.0, 4.65],
    );
}

#[test]
fn renders_are_deterministic() {
    let (p, src) = example("03_shelf_bracket.shift");
    let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("determinism");
    let mut bytes = Vec::new();
    for i in 0..2 {
        let mut k = OcctKernel::new();
        let o = evaluate(&mut k, &src, &Options::default()).unwrap();
        let f = out.join(format!("{i}.3mf"));
        let plan = render::plan(&o, &p, Some(&f), None).unwrap();
        let objs = render::meshes(&k, &o, &plan[0], MeshQuality::default()).unwrap();
        render::write(&f, &objs).unwrap();
        bytes.push(std::fs::read(&f).unwrap());
    }
    assert!(bytes[0] == bytes[1], "two renders differ");
}

#[test]
fn calibration_cube() {
    let r = render("02_calibration_cube.shift", &[]);
    let v = r.volume("cube");
    // three letters, 8 mm cap height, 0.6 mm deep: a few mm³ each
    assert!(v < 8000.0 - 5.0 && v > 8000.0 - 60.0, "{v}");
    bbox(r.mesh("cube"), [-10.0, -10.0, 0.0], [10.0, 10.0, 20.0]);
    // 6 box faces + a floor and walls for each of X, Y and Z
    assert!(r.faces("cube") > 6 + 3 * 5, "{}", r.faces("cube"));
}

#[test]
fn name_tag() {
    let r = render("05_name_tag.shift", &[]);
    let letters = r.mesh("letters");
    // the letters are 0.8 mm tall and within the 44 mm budget; nothing in
    // MAKESHIFT descends, so the height is the cap height plus the S's
    // overshoot
    let w = letters.bbox.1[0] - letters.bbox.0[0];
    assert!(w > 30.0 && w <= 44.0, "{w}");
    close(letters.bbox.1[2] - letters.bbox.0[2], 0.8, 1e-3);
    close(letters.bbox.1[1] - letters.bbox.0[1], 5.0, 0.04);
    assert_eq!(r.k.solid_count(r.body("letters")).unwrap(), 9);
}

fn text_src(sketch: &str) -> String {
    format!("makeshift 0.1\n\nsketch s\n{sketch}\nbody b\n  extrude s by: 1\n")
}

#[test]
fn text_counters_follow_containment() {
    let p = std::path::Path::new("text.shift");
    let o = render_src(p, &text_src("  t = text \"O\" size: 12mm"), &[]);
    let ring = o.volume("b");
    assert_eq!(o.k.solid_count(o.body("b")).unwrap(), 1);

    // inside a rect the O's ring is a hole and its counter material (§6.4)
    let src = text_src(
        "  r = rect size: (30, 20)\n  t = text \"O\" size: 12mm align: center valign: center",
    );
    let r = render_src(p, &src, &[]);
    close(r.volume("b"), 600.0 - ring, 1e-6);
    assert_eq!(r.k.solid_count(r.body("b")).unwrap(), 2);

    // as an operand, text is its ink: `r - t` removes the ring only
    let src = text_src(
        "  r = rect size: (30, 20)\n  t = text \"O\" size: 12mm align: center valign: center\n  plate = r - t",
    );
    let d = render_src(p, &src, &[]);
    close(d.volume("b"), 600.0 - ring, 1e-6);
    assert_eq!(d.k.solid_count(d.body("b")).unwrap(), 2);
}

#[test]
fn text_is_deterministic() {
    let src = text_src("  text \"Make 42!\" size: 7mm font: \"Inter Bold\"");
    let a = render_src(std::path::Path::new("det_a.shift"), &src, &[]);
    let b = render_src(std::path::Path::new("det_b.shift"), &src, &[]);
    assert_eq!(a.volume("b"), b.volume("b"));
    assert_eq!(a.faces("b"), b.faces("b"));
}

#[test]
fn unknown_font_is_a_diagnostic() {
    let src = "makeshift 0.1\nsketch s\n  text \"hi\" size: 5mm font: \"Comic Sans\"\n";
    let d = fail(src);
    assert!(
        d.message.contains("unknown font \"Comic Sans\""),
        "{}",
        d.message
    );
    assert!(d.message.contains("\"Inter Bold\""), "{}", d.message);
    assert_eq!(&src[d.range], "\"Comic Sans\"");
}

// ------------------------------------------------------------- negatives --

#[test]
fn reference_to_removed_face() {
    let src = "\
body b
  plate = box size: (20, 20, 10)
  sketch s on: xy
    rect at: (-10, 0) size: (4, 40)
  cut s depth: through
  fillet plate.left.edges r: 1
";
    let d = fail(src);
    assert_eq!(d.message, "reference `plate.left` no longer exists");
    assert_eq!(d.label.as_deref(), Some("removed by `cut` at line 5"));
    assert_eq!(line_of(src, &d), 6);
}

#[test]
fn never_created() {
    let src = "\
body b
  plate = box size: (20, 20, 10)
  sketch s on: plate.top
    circle at: (0, 0) d: 4
  pocket = cut s depth: 3
  hole 2 at: (0, 0) on: pocket.start
";
    let d = fail(src);
    assert_eq!(d.message, "reference `pocket.start` was never created");
}

#[test]
fn unit_error() {
    let src = "body b\n  box size: 45deg\n";
    let d = fail(src);
    assert!(
        d.message.contains("expected length, found angle"),
        "{}",
        d.message
    );
    assert_eq!(&src[d.range], "45deg");
    let d = fail("param w = 2mm\nx = w + 10deg\n");
    assert!(
        d.message.contains("cannot add length and angle"),
        "{}",
        d.message
    );
}

#[test]
fn fillet_too_large_maps_to_its_line() {
    let src = "\
body b
  c = box size: (10, 10, 10)
  fillet c.edges.parallel(z) r: 30
";
    let d = fail(src);
    assert!(
        d.message.starts_with("fillet r: 30 is too large"),
        "{}",
        d.message
    );
    assert!(d.message.contains("max ≈ 4."), "{}", d.message);
    assert_eq!(line_of(src, &d), 3);
}

#[test]
fn empty_edge_set_is_an_error() {
    let src = "\
body b
  c = box size: (10, 10, 10)
  fillet c.top.edges.parallel(z) r: 1
";
    let d = fail(src);
    assert!(d.message.contains("resolves to no edges"), "{}", d.message);
    assert_eq!(&src[d.range], "c.top.edges.parallel(z)");
}

/// Bodies are checked with BRepCheck once, at their end, not after every
/// feature; an invalid result is still blamed on the feature that made it.
#[test]
fn invalid_result_is_blamed_on_its_feature() {
    // r > half the cube: OCCT says done, but the solid is invalid. The
    // later step is a `move`, which keeps it invalid on every OCCT build
    // (a fused cylinder is healed into a valid solid by some, e.g. Arch's
    // 7.9.3 on x86_64), so the newest result is invalid and the blame has
    // to go back to the fillet.
    let src = "body b\n  c = box size: (10, 10, 10)\n  fillet c.edges r: 6\n  move by: (5, 0, 0)\n";
    let d = fail(src);
    assert!(d.message.contains("not a valid solid"), "{}", d.message);
    assert!(d.message.starts_with("fillet r: 6 failed"), "{}", d.message);
    assert_eq!(line_of(src, &d), 3);
}

#[test]
fn cancelled_kernel_stops_evaluation() {
    let cancel = makeshift_kernel::Cancel::new();
    let mut k = OcctKernel::new();
    k.set_cancel(cancel.clone());
    let src = "body b\n  c = box size: (10, 10, 10)\n  cylinder d: 2 h: 30\n";
    assert!(evaluate(&mut k, src, &Options::default()).is_ok());
    cancel.cancel();
    let f = evaluate(&mut k, src, &Options::default()).unwrap_err();
    assert_eq!(f.diagnostics[0].message, "cancelled");
    // a kernel op stops too, not only the evaluator between statements
    let a = k.make_box([0.0; 3], [10.0; 3]).unwrap().shape;
    let b = k.make_box([5.0; 3], [10.0; 3]).unwrap().shape;
    let e = k.boolean(makeshift_kernel::BoolOp::Fuse, a, b).unwrap_err();
    assert!(e.message.contains("cancelled"), "{e}");
}

/// The app cancels a render as soon as the text changes; it has to stop
/// soon, also in the middle of a long boolean.
#[test]
fn cancel_stops_a_running_evaluation() {
    let (_, src) = example("13_gridfinity_baseplate.shift");
    let cancel = makeshift_kernel::Cancel::new();
    let mut k = OcctKernel::new();
    k.set_cancel(cancel.clone());
    let c = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        c.cancel();
    });
    let t = std::time::Instant::now();
    let opts = Options {
        overrides: vec![
            ("units_x".into(), "4".into()),
            ("units_y".into(), "3".into()),
        ],
        ..Default::default()
    };
    let f = evaluate(&mut k, &src, &opts).unwrap_err();
    let ms = t.elapsed().as_millis();
    println!("stopped {} ms after the cancel", ms.saturating_sub(300));
    assert!(
        f.diagnostics
            .iter()
            .any(|d| d.message == "cancelled" || d.message.contains("cancelled"))
    );
    assert!(ms < 3000, "took {ms} ms");
}

#[test]
fn single_face_slot_rejects_non_coplanar_sets() {
    let d = fail("body b\n  c = box size: (10, 10, 10)\n  hole 2 at: (0, 0) on: c.top + c.left\n");
    assert!(d.message.contains("not coplanar"), "{}", d.message);
}

#[test]
fn undefined_name_suggests() {
    let d = fail("param wall = 2mm\nx = wal * 2\n");
    assert_eq!(d.message, "undefined name `wal`");
    assert_eq!(d.help.as_deref(), Some("did you mean `wall`?"));
}

#[test]
fn ambiguous_sketch_entity() {
    let src = "\
sketch a
  foot = rect size: (4, 4)
sketch b
  foot = rect size: (5, 5)
body x
  e = extrude foot by: 2
";
    let d = fail(src);
    assert!(
        d.message
            .contains("ambiguous: `foot` is bound by sketches `a` and `b`"),
        "{}",
        d.message
    );
    // qualified access works
    let ok = src.replace("extrude foot", "extrude a.foot");
    let mut k = OcctKernel::new();
    let o = evaluate(&mut k, &ok, &Options::default()).unwrap();
    close(k.volume(o.bodies[0].shape.unwrap()).unwrap(), 32.0, 1e-9);
}

#[test]
fn macros_loops_and_lists() {
    let src = "\
def peg at: vec2 h: 3mm
  p = cylinder d: 2 h: h at: (at.x, at.y, 0)

body b
  base = box size: (20, 10, 2) at: (0, 0, -2)
  for q in grid(count: (3, 1), pitch: 5)
    s = peg at: q
  hole 1 at: [(-5, 0), (0, 0), (5, 0)] on: base.bottom depth: 1
";
    let mut k = OcctKernel::new();
    let o = evaluate(&mut k, src, &Options::default()).unwrap();
    let v = k.volume(o.bodies[0].shape.unwrap()).unwrap();
    close(v, 400.0 + 3.0 * PI * 3.0 - 3.0 * PI * 0.25, 1e-6);
}

#[test]
fn draft_extrude_heights_are_vertical() {
    let src = "\
sketch s
  rect size: (10, 10)
body b
  e = extrude s by: 2 draft: -45deg
";
    let mut k = OcctKernel::new();
    let o = evaluate(&mut k, src, &Options::default()).unwrap();
    let s = o.bodies[0].shape.unwrap();
    let (lo, hi) = k.bbox(s).unwrap();
    assert!((hi[2] - lo[2] - 2.0).abs() < 1e-6);
    assert!(
        (hi[0] - 7.0).abs() < 1e-3,
        "flares outwards to 14 wide: {hi:?}"
    );
    // The flare is an offset of the outline, so sharp convex corners round
    // over: A(t) = 100 + 40t + πt² for t in 0..2.
    close(k.volume(s).unwrap(), 200.0 + 80.0 + PI * 8.0 / 3.0, 1e-6);
}

#[test]
fn phone_stand_solves_its_constraints() {
    let r = render("09_phone_stand.shift", &[]);
    // Walk the chain back from the fixed lip: seat ⟂ rest (12), rest at 70° (60).
    let lean = 70f64.to_radians();
    let p5 = (6.0, 14.0);
    let p4 = (p5.0 + 12.0 * lean.sin(), p5.1 - 12.0 * lean.cos());
    let p3 = (p4.0 + 60.0 * lean.cos(), p4.1 + 60.0 * lean.sin());
    let m = r.mesh("stand");
    assert!(
        (m.bbox.1[2] - p3.1).abs() < 1e-3,
        "top {} vs {}",
        m.bbox.1[2],
        p3.1
    );
    assert!((m.bbox.0[0] + 35.0).abs() < 0.02 && (m.bbox.1[0] - 35.0).abs() < 0.02);
    // a steeper lean moves the top of the rest
    let steep = render("09_phone_stand.shift", &[("lean", "80deg")]);
    let p4 = (
        p5.0 + 12.0 * 80f64.to_radians().sin(),
        p5.1 - 12.0 * 80f64.to_radians().cos(),
    );
    let top = p4.1 + 60.0 * 80f64.to_radians().sin();
    assert!((steep.mesh("stand").bbox.1[2] - top).abs() < 1e-3);
}

#[test]
fn over_constrained_sketch_is_an_error() {
    let src = "\
sketch s
  a = line from: (0, 0) to: ~(10, 0)
  b = line from: a.end to: ~(10, 5)
  c = line from: b.end to: (0, 0)
  constrain horizontal(a)
  constrain a.length == 10
  constrain a.length == 12
body x
  extrude s by: 1
";
    let d = fail(src);
    assert!(
        d.message.contains("cannot all be satisfied"),
        "{}",
        d.message
    );
}

#[test]
fn corner_constrains_the_inside_angle() {
    // l2 leaves l1's end at 120° inside, so it rises at 60° from +x.
    let src = "\
sketch s
  l1 = line from: (0, 0) to: (20, 0)
  l2 = line from: l1.end to: ~(28, 15)
  l3 = line from: l2.end to: l1.start
  constrain corner(l1, l2) == 120deg
  constrain l2.length == 20
body b
  extrude s by: 5
";
    let r = render_src(std::path::Path::new("corner.shift"), src, &[]);
    let top = 20.0 * 60f64.to_radians().sin();
    bbox(r.mesh("b"), [0.0, 0.0, 0.0], [30.0, top, 5.0]);

    let d = fail(&src.replace("from: l1.end to: ~(28, 15)", "from: (21, 0) to: ~(28, 15)"));
    assert!(d.message.contains("share an end point"), "{}", d.message);
}

#[test]
fn strings_interpolate_and_assert() {
    let ok = "param w = 60mm\nparam d = 40mm\nlabel = \"{w}x{d}\"\nassert label == \"60x40\" message: \"interpolation\"\n";
    let mut k = OcctKernel::new();
    assert!(evaluate(&mut k, ok, &Options::default()).is_ok());
    let o = Options {
        overrides: vec![("w".into(), "61mm".into())],
        ..Default::default()
    };
    let e = evaluate(&mut k, ok, &o).unwrap_err();
    let d = e.diagnostics.iter().find(|d| d.is_error()).unwrap();
    assert_eq!(d.message, "assertion failed: interpolation");
}

#[test]
fn coaster() {
    let r = render("14_coaster.shift", &[]);
    // the emblem engraved into one part and raised on the other has the
    // same area in both
    let chamfered_disc = PI * 25.0f64.powi(2) * 4.0 - 0.18 * 2.0 * PI * (25.0 - 0.2);
    let engraved = (chamfered_disc - r.volume("coaster")) / 0.8;
    let slab = (44.0f64.powi(2) - (4.0 - PI) * 16.0) * 2.0;
    let raised = (r.volume("plaque") - slab) / 1.2;
    close(engraved, raised, 1e-6);
    assert!(raised > 300.0 && raised < 500.0, "{raised}");
    // 30 mm wide, centred on the plaque, on top of its 2 mm slab
    bbox(r.mesh("plaque"), [38.0, -22.0, 0.0], [82.0, 22.0, 3.2]);
    assert_eq!(r.k.solid_count(r.body("plaque")).unwrap(), 1);
}

#[test]
fn rear_light_clamp() {
    let r = render("25_rear_light_clamp.shift", &[]);
    // Re-modelled from a reference of 11028.3 and 4207.9 mm3; the model is
    // within 0.03 % of it. The extents are the reference's in the same
    // print poses, to 0.01 mm.
    close(r.volume("clamp"), 11028.3, 3e-4);
    close(r.volume("cap"), 4207.9, 1e-4);
    close(r.volume("clamp"), 11030.94, 1e-5);
    close(r.volume("cap"), 4208.04, 1e-5);
    bbox(r.mesh("clamp"), [-17.74, -11.0, 0.0], [14.39, 11.0, 29.91]);
    bbox(r.mesh("cap"), [-16.80, -43.0, 0.0], [12.48, -21.0, 20.75]);
    // The tube, the clip's slot and the snap joint are helper bodies: only
    // the two parts are exported, each one solid
    let mut exported: Vec<&str> = r.meshes.iter().map(|(n, _)| n.as_str()).collect();
    exported.sort();
    assert_eq!(exported, ["cap", "clamp"]);
    for b in ["clamp", "cap"] {
        assert_eq!(r.k.solid_count(r.body(b)).unwrap(), 1, "{b}");
    }
}
