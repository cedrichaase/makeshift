//! End-to-end tests of reverse engineering, phase 3: `inspect --decode` and
//! `--features` (T10, T11), `section --sketch` (T12) and `render --png`
//! (T16). Every STEP file here is our own export of a corpus example or an
//! inline `.shift`, made by the binary into a scratch directory (decision
//! D5: no third-party STEP files in the repository).

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_makeshift"))
}

fn examples() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn run(args: &[&str]) -> Output {
    bin().args(args).output().unwrap()
}

fn ok(args: &[&str]) -> String {
    let o = run(args);
    assert!(o.status.success(), "{args:?}: {}", stderr(&o));
    stdout(&o)
}

fn json(args: &[&str]) -> Value {
    let out = ok(args);
    serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}"))
}

/// `render FILE -o OUT.step`.
fn to_step(src: &Path, out: &Path) {
    let o = bin()
        .arg("render")
        .arg(src)
        .arg("-o")
        .arg(out)
        .arg("-q")
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", stderr(&o));
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

#[test]
fn decode_and_features_of_the_spacer() {
    let dir = scratch("p3_decode_spacer");
    let src = examples().join("01_spacer.shift");
    let step = dir.join("spacer.step");
    to_step(&src, &step);

    let j = json(&["inspect", s(&step), "--decode", "--features", "--json"]);
    assert_eq!(j["schema"], "makeshift.inspect/1");
    let values = j["decode"]["values"].as_array().unwrap();
    // the two radii are round: R 1.7 (step 0.1) and R 3.5 (step 0.5)
    for (r, step) in [(1.7, 0.1), (3.5, 0.5)] {
        let v = values
            .iter()
            .find(|v| v["kind"] == "radius" && (num(&v["value"]) - r).abs() < 0.002)
            .unwrap_or_else(|| panic!("no R {r}: {values:?}"));
        assert_eq!(v["class"], "round", "{v}");
        assert_eq!(num(&v["step"]), step, "{v}");
    }
    assert!(values.iter().all(|v| v["class"] != "unround"));

    let f = j["solids"][0]["features"]["candidates"].as_array().unwrap();
    let hole = f.iter().find(|c| c["kind"] == "hole").expect("a hole");
    assert!((num(&hole["radius"]) - 1.7).abs() < 0.002, "{hole}");
    assert_eq!(hole["through"], true);
    let prism = f.iter().find(|c| c["kind"] == "prism").expect("a prism");
    assert_eq!(prism["axis"], "z");
    assert!((num(&prism["length"]) - 5.0).abs() < 0.002, "{prism}");

    // the .shift body gives the same decode (up to the solid's label in
    // the descriptions) and features
    let k = json(&["inspect", s(&src), "--decode", "--features", "--json"]);
    let key = |v: &Value| {
        let vs = v["decode"]["values"].as_array().unwrap();
        vs.iter()
            .map(|q| (q["kind"].clone(), q["value"].clone(), q["class"].clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(key(&k), key(&j));
    assert_eq!(k["solids"][0]["features"], j["solids"][0]["features"]);

    let text = ok(&["inspect", s(&step), "--decode", "--features"]);
    assert!(text.contains("  features: "), "{text}");
    assert!(text.contains("hole D 3.400, through"), "{text}");
    assert!(text.contains("\ndecode: "), "{text}");
    assert!(
        text.contains("round     R 1.700 concave cylinder"),
        "{text}"
    );
    assert_eq!(text, ok(&["inspect", s(&step), "--decode", "--features"]));

    // without the flags, neither appears
    let plain = json(&["inspect", s(&step), "--json"]);
    assert_eq!(plain["decode"], Value::Null);
    assert!(plain["solids"][0].get("features").is_none());
}

#[test]
fn a_prism_is_found_along_its_extrude_direction() {
    // the shelf bracket's side profile is extruded along y
    let src = examples().join("03_shelf_bracket.shift");
    let j = json(&["inspect", s(&src), "--features", "--json"]);
    let f = j["solids"][0]["features"]["candidates"].as_array().unwrap();
    let prism = f
        .iter()
        .find(|c| c["kind"] == "prism")
        .unwrap_or_else(|| panic!("no prism: {f:?}"));
    assert_eq!(prism["axis"], "y", "{prism}");
    assert!((num(&prism["length"]) - 24.0).abs() < 0.002, "{prism}");
}

fn loop_areas(j: &Value) -> Vec<f64> {
    j["section"]["loops"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| num(&l["area"]))
        .collect()
}

#[test]
fn section_sketch_is_verified_and_pastes_into_a_fresh_file() {
    let dir = scratch("p3_sketch");
    let step = dir.join("25.step");
    to_step(&examples().join("25_rear_light_clamp.shift"), &step);
    // the cap in its print pose, cut across its bore: lines and arcs
    let base = [
        "section",
        s(&step),
        "--solid",
        "2",
        "--plane",
        "xz",
        "--at",
        "32",
    ];
    macro_rules! with {
        ($($e:expr),*) => {{
            let mut v: Vec<&str> = base.to_vec();
            $(v.push($e);)*
            v
        }};
    }
    let o = run(&with!("--sketch", "cap"));
    assert!(o.status.success(), "{}", stderr(&o));
    let text = stdout(&o);
    assert!(
        text.starts_with("sketch cap on: xz.offset(32mm)\n"),
        "{text}"
    );
    assert!(text.contains("  arc "), "{text}");
    assert!(
        stderr(&o).contains("sketch `cap` verified"),
        "{}",
        stderr(&o)
    );
    assert_eq!(text, stdout(&run(&with!("--sketch", "cap"))));

    let j = json(&with!("--sketch", "cap", "--json"));
    assert_eq!(j["sketch"]["text"].as_str(), Some(text.as_str()));
    assert!(num(&j["sketch"]["verified_max"]) <= 0.01);

    // offered as a rewrite of a fresh file, before its first body and the
    // comment above it
    let fresh = dir.join("fresh.shift");
    let orig =
        "makeshift 0.1\n\nw = 5mm\n\n# a cube\nbody other\n  box size: (w, w, w)\n\nexport other\n";
    std::fs::write(&fresh, orig).unwrap();
    let out = ok(&with!("--sketch", "cap", "--into", s(&fresh)));
    assert!(out.contains("[sketch@5] insert sketch `cap` into"), "{out}");
    assert_eq!(std::fs::read_to_string(&fresh).unwrap(), orig);
    // a wrong id is an error, the right one writes
    let o = run(&with!(
        "--sketch",
        "cap",
        "--into",
        s(&fresh),
        "--apply",
        "sketch@1"
    ));
    assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
    ok(&with!(
        "--sketch",
        "cap",
        "--into",
        s(&fresh),
        "--apply",
        "sketch@5"
    ));
    let written = std::fs::read_to_string(&fresh).unwrap();
    assert!(
        written.contains(&format!("w = 5mm\n\n{text}\n# a cube\n")),
        "{written}"
    );
    ok(&["fmt", "--check", s(&fresh)]);
    // a second time: the name is taken, not offered (exit 1)
    let o = run(&with!("--sketch", "cap", "--into", s(&fresh)));
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(stdout(&o).contains("not offered"), "{}", stdout(&o));

    // the pasted sketch extrudes to the same section
    let mut src = written.clone();
    src.push_str("\nbody p\n  extrude cap by: 2mm symmetric: true\n");
    std::fs::write(&fresh, &src).unwrap();
    let a = json(&with!("--json"));
    let b = json(&[
        "section",
        s(&fresh),
        "--body",
        "p",
        "--plane",
        "xz",
        "--at",
        "32",
        "--json",
    ]);
    let (aa, ba) = (loop_areas(&a), loop_areas(&b));
    assert_eq!(aa.len(), ba.len());
    for (x, y) in aa.iter().zip(&ba) {
        assert!((x - y).abs() < 0.05, "{aa:?} vs {ba:?}");
    }
}

#[test]
fn section_sketch_refuses_sampled_curves_and_bad_usage() {
    let dir = scratch("p3_sketch_refuse");
    let rod = dir.join("rod.shift");
    std::fs::write(
        &rod,
        "makeshift 0.1\n\nbody rod\n  cylinder d: 10mm h: 40mm at: (0, 0, -20mm)\n  rotate by: (30deg, 0, 0)\n\nexport rod\n",
    )
    .unwrap();
    // an oblique cut of a cylinder is an ellipse: sampled, refused
    let o = run(&[
        "section",
        s(&rod),
        "--plane",
        "xy",
        "--at",
        "0",
        "--sketch",
        "cut",
    ]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stdout(&o).is_empty());
    assert!(
        stderr(&o).contains("unsupported: loop 1 has a sampled curve"),
        "{}",
        stderr(&o)
    );

    let spacer = examples().join("01_spacer.shift");
    for args in [
        vec![
            "section",
            s(&spacer),
            "--plane",
            "xy",
            "--at",
            "1",
            "--into",
            "x.shift",
        ],
        vec![
            "section",
            s(&spacer),
            "--plane",
            "xy",
            "--at",
            "1",
            "--sketch",
            "1bad",
        ],
        vec![
            "section",
            s(&spacer),
            "--plane",
            "xy",
            "--at",
            "1",
            "--sketch",
            "a",
            "--apply",
            "sketch@1",
        ],
    ] {
        let o = run(&args);
        assert_eq!(o.status.code(), Some(2), "{args:?}: {}", stderr(&o));
    }
    // the plane misses: no loops, exit 1
    let o = run(&[
        "section",
        s(&spacer),
        "--plane",
        "xy",
        "--at",
        "50",
        "--sketch",
        "a",
    ]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
}

/// Pixels well away from white and grey in the picture's top 85 % (the
/// heatmap legend is drawn at the bottom right).
fn coloured_pixels(png: &Path) -> usize {
    let bytes = std::fs::read(png).unwrap();
    let p = resvg::tiny_skia::Pixmap::decode_png(&bytes).unwrap();
    let (w, h) = (p.width() as usize, p.height() as usize);
    let data = p.data();
    let mut n = 0;
    for y in 0..h * 85 / 100 {
        for x in 0..w {
            let i = (y * w + x) * 4;
            let (r, b) = (data[i] as i32, data[i + 2] as i32);
            if (r - b).abs() > 80 {
                n += 1;
            }
        }
    }
    n
}

#[test]
fn render_png_views_ghost_heatmap_and_highlight() {
    let dir = scratch("p3_render_png");
    // a part turned after its reference statement: the reference (its own
    // export, in the final pose; turned about z so the export, which sits
    // on the bed, is not moved) is turned back by the statement and carried
    // forward by the `rotate`
    let part = |mv: &str| {
        format!(
            "makeshift 0.1\n\nbody part\n  b = box size: (30mm, 20mm, 10mm)\n  hole m3 at: (5mm, 5mm) on: b.top\n  reference \"part.step\" rotate: (0, 0, -30deg) move: {mv} tol: 0.1mm\n  rotate by: (0, 0, 30deg)\n\nexport part\n"
        )
    };
    let src = dir.join("part.shift");
    std::fs::write(&src, part("(0, 0, 0)")).unwrap();
    to_step(&src, &dir.join("part.step"));

    let png = |name: &str, extra: &[&str]| {
        let out = dir.join(name);
        let mut args = vec!["render", s(&src), "--png", s(&out)];
        args.extend_from_slice(extra);
        let o = run(&args);
        assert!(o.status.success(), "{args:?}: {}", stderr(&o));
        assert!(stderr(&o).contains("wrote "), "{}", stderr(&o));
        out
    };
    let a = png("a.png", &[]);
    let b = png("b.png", &[]);
    let bytes = std::fs::read(&a).unwrap();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(bytes, std::fs::read(&b).unwrap(), "deterministic bytes");
    let p = resvg::tiny_skia::Pixmap::decode_png(&bytes).unwrap();
    assert_eq!((p.width(), p.height()), (800, 600));
    let small = png(
        "small.png",
        &["--view", "top", "--width", "200", "--height", "100"],
    );
    let p = resvg::tiny_skia::Pixmap::decode_png(&std::fs::read(&small).unwrap()).unwrap();
    assert_eq!((p.width(), p.height()), (200, 100));
    // no export was written by --png
    assert!(!dir.join("part.3mf").exists());

    let ghost = png("ghost.png", &["--ghost"]);
    assert_ne!(std::fs::read(&ghost).unwrap(), bytes);
    // in place, the heatmap is white; a reference 0.5mm off is coloured
    let hm = png("heat.png", &["--heatmap"]);
    assert_eq!(coloured_pixels(&hm), 0);
    std::fs::write(&src, part("(0.5mm, 0, 0)")).unwrap();
    let off = png("off.png", &["--heatmap"]);
    assert!(coloured_pixels(&off) > 1000, "{}", coloured_pixels(&off));
    std::fs::write(&src, part("(0, 0, 0)")).unwrap();

    // highlight: the top face (orange), and its edges (four and the hole)
    let hl = png("hl.png", &["--highlight", "b.top"]);
    assert!(coloured_pixels(&hl) > 1000);
    let o = run(&[
        "render",
        s(&src),
        "--png",
        s(&dir.join("e.png")),
        "--highlight",
        "b.top.edges",
    ]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(stderr(&o).contains("0 faces, 5 edges"), "{}", stderr(&o));

    // errors: no reference, a bad view, an unresolved reference
    let plain = dir.join("plain.shift");
    std::fs::write(
        &plain,
        "makeshift 0.1\n\nbody part\n  box size: (3mm, 2mm, 1mm)\n\nexport part\n",
    )
    .unwrap();
    let o = run(&[
        "render",
        s(&plain),
        "--png",
        s(&dir.join("x.png")),
        "--ghost",
    ]);
    assert_eq!(o.status.code(), Some(2));
    assert!(
        stderr(&o).contains("no `reference` statement"),
        "{}",
        stderr(&o)
    );
    let o = run(&[
        "render",
        s(&plain),
        "--png",
        s(&dir.join("x.png")),
        "--view",
        "up",
    ]);
    assert_eq!(o.status.code(), Some(2));
    let o = run(&[
        "render",
        s(&plain),
        "--png",
        s(&dir.join("x.png")),
        "--highlight",
        "nothing.top",
    ]);
    assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
    assert!(!stderr(&o).contains("panicked"));
    // render without --png still writes exports
    let o = run(&["render", s(&plain), "-o", s(&dir.join("plain.stl")), "-q"]);
    assert!(o.status.success());
    assert!(dir.join("plain.stl").exists());
}

/// T14: a failed fillet gets verified rewrites; `--apply` makes the file
/// evaluate (log 2.1, reduced: round the top before `subtract channel`).
#[test]
fn remedies_for_a_failed_fillet_apply_and_evaluate() {
    let dir = scratch("remedies_failure");
    let file = dir.join("clamp.shift");
    std::fs::write(
        &file,
        "\
makeshift 0.1

sketch clamp_side on: xz
  top = line from: (1mm, 17.2mm) to: (15.25mm, 22.89mm)
  rear = line from: top.end to: (30.25mm, -3.09mm)
  foot = line from: rear.end to: (9.25mm, -12.06mm)
  base = line from: foot.end to: (1mm, -12.24mm)
  split = line from: base.end to: top.start

body channel
  sketch tee on: xy.offset(-33mm)
    rect at: (-1.7mm, 0) size: (2mm, 8.5mm) anchor: left
  t = extrude tee by: 37mm
  rotate by: (0, -30deg, 0)
  move by: (15.25mm, 0, 22.89mm)

body clamp
  c = extrude clamp_side by: 22mm symmetric: true
  subtract channel
  slot_floor = clamp.faces.where(normal: (cos(30deg), 0, sin(30deg)))
  fillet edge(c.side(top), slot_floor.except(c.side(rear))) r: 0.3mm
  sides = clamp.faces.where(normal: y) + clamp.faces.where(normal: -y)
  fillet edge(c.side(top), sides) r: 2mm
",
    )
    .unwrap();
    // the file fails: exit 1, the diagnostic and the remedies
    let o = run(&["remedies", s(&file)]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    let out = stdout(&o);
    assert!(out.contains("[fillet-earlier@23]"), "{out}");
    assert!(
        stderr(&o).contains("makeshift remedies FILE"),
        "{}",
        stderr(&o)
    );
    let o = run(&["remedies", s(&file), "--json"]);
    let j: Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(j[0]["id"], "fillet-earlier@23");
    assert_eq!(j[0]["rule"], "evaluation");
    ok(&["remedies", s(&file), "--apply", "fillet-earlier@23"]);
    ok(&["check", s(&file)]);
}

/// T13: `propose` drafts the spacer exactly, deterministically, with the
/// header and the `reference` statement, and the draft evaluates.
#[test]
fn propose_drafts_the_spacer() {
    let dir = scratch("propose_spacer");
    let step = dir.join("spacer.step");
    to_step(&examples().join("01_spacer.shift"), &step);
    let draft = dir.join("draft.shift");
    let j = json(&["propose", s(&step), "-o", s(&draft), "--json"]);
    assert_eq!(j["schema"], "makeshift.propose/1");
    let b = &j["bodies"][0];
    assert_eq!(b["body"], "spacer");
    assert!(num(&b["volume_delta_percent"]).abs() < 0.01, "{b}");
    assert_eq!(b["pass"], true, "{b}");
    let text = std::fs::read_to_string(&draft).unwrap();
    assert!(
        text.contains("# Draft by makeshift propose: spacer.step"),
        "{text}"
    );
    assert!(
        text.contains("reference \"spacer.step\" solid: 1"),
        "{text}"
    );
    assert!(text.contains("extrude spacer_profile by: 5mm"), "{text}");
    assert_eq!(j["text"].as_str(), Some(text.as_str()));
    ok(&["fmt", "--check", s(&draft)]);
    ok(&["check", "--references", s(&draft)]);
    // deterministic
    let again = json(&["propose", s(&step), "-o", s(&draft), "--json"]);
    assert_eq!(again, j);
}

/// The synthetic benchmark's turn: a 2.5D part exported turned by an
/// arbitrary rotation is drafted within 1 % volume in the frame `--frame
/// auto` finds (squared exactly before sectioning).
#[test]
fn propose_finds_a_turned_prism() {
    let dir = scratch("propose_turned");
    let src = std::fs::read_to_string(examples().join("17_bag_hook.shift")).unwrap();
    // turn the body as its last statement
    let mut out = String::new();
    let mut in_body = false;
    for l in src.lines() {
        if in_body && !l.is_empty() && !l.starts_with(' ') && !l.starts_with('#') {
            out.push_str("  rotate by: (17deg, 31deg, 9deg)\n\n");
            in_body = false;
        }
        if l.starts_with("body ") {
            in_body = true;
        }
        out.push_str(l);
        out.push('\n');
    }
    if in_body {
        out.push_str("  rotate by: (17deg, 31deg, 9deg)\n");
    }
    let turned = dir.join("hook.shift");
    std::fs::write(&turned, out).unwrap();
    let step = dir.join("hook.step");
    to_step(&turned, &step);
    let j = json(&["propose", s(&step), "--json"]);
    let b = &j["bodies"][0];
    assert!(num(&b["volume_delta_percent"]).abs() < 1.0, "{b}");
    assert!(b["prism"].as_str().unwrap_or("").contains("along"), "{b}");
    // the frame is not the identity, and the statement carries it
    let text = j["text"].as_str().unwrap();
    assert!(text.contains(" rotate: ("), "{text}");
}

/// `--append` adds the draft to a model under a free name; `--name` names
/// the body; bad usage exits 2.
#[test]
fn propose_appends_to_a_model() {
    let dir = scratch("propose_append");
    let step = dir.join("spacer.step");
    to_step(&examples().join("01_spacer.shift"), &step);
    let model = dir.join("model.shift");
    std::fs::write(
        &model,
        "makeshift 0.1\n\nbody post\n  box size: (10, 10, 10)\n\nexport post\n",
    )
    .unwrap();
    ok(&["propose", s(&step), "--name", "post", "--append", s(&model)]);
    let text = std::fs::read_to_string(&model).unwrap();
    assert!(text.contains("body post\n  box size"), "{text}");
    assert!(text.contains("body post_2\n"), "{text}");
    assert!(text.contains("export post_2"), "{text}");
    ok(&["check", s(&model)]);
    let o = run(&["propose", s(&model)]);
    assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
    let o = run(&["propose", s(&step), "--name", "9x"]);
    assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
}
