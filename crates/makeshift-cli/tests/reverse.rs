//! End-to-end tests of `inspect`, `section` and `compare` (reverse
//! engineering, phase 1). Every STEP file here is our own export of a
//! corpus example or an inline `.shift`, made by the binary into a scratch
//! directory (decision D5: no third-party STEP files in the repository).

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
fn inspect_of_a_step_export_matches_the_shift_body() {
    let dir = scratch("re_inspect_spacer");
    let src = examples().join("01_spacer.shift");
    let step = dir.join("spacer.step");
    to_step(&src, &step);

    let a = json(&["inspect", s(&step), "--group", "--json"]);
    let b = json(&["inspect", s(&src), "--group", "--json"]);
    assert_eq!(a["schema"], "makeshift.inspect/1");
    assert_eq!(b["schema"], "makeshift.inspect/1");
    assert_eq!(a["source"], "step");
    assert_eq!(b["source"], "shift");
    assert_eq!(a["header"]["units"], "mm");
    assert!(b["header"].is_null());
    let (sa, sb) = (&a["solids"][0], &b["solids"][0]);
    assert_eq!(sa["label"], "solid 1");
    assert_eq!(sa["product"], "spacer");
    assert_eq!(sb["label"], "spacer");
    // everything but the names is the same: the same schema, so they diff
    for key in [
        "volume",
        "area",
        "bbox",
        "size",
        "center_of_mass",
        "principal_axes",
        "valid",
        "solids",
        "shells",
        "faces",
        "faces_merged",
        "face_types",
        "edges",
        "mirror_planes",
        "groups",
    ] {
        assert_eq!(sa[key], sb[key], "{key}");
    }
    assert!((num(&sa["volume"]) - 147.027).abs() < 1e-9);

    // the text differs only in the header and the solid's title line
    let ta = ok(&["inspect", s(&step), "--group"]);
    let tb = ok(&["inspect", s(&src), "--group"]);
    let body = |t: &str| {
        t.lines()
            .skip_while(|l| !l.starts_with("  volume"))
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    assert_eq!(body(&ta), body(&tb));
    assert!(ta.contains("planes (grouped)") && ta.contains("R  1.700  concave"));

    // flat faces: one line per face
    let flat = ok(&["inspect", s(&step), "--faces"]);
    assert_eq!(flat.lines().filter(|l| l.contains(" face ")).count(), 4);
}

#[test]
fn frame_auto_squares_a_turned_part() {
    let dir = scratch("re_frame_auto");
    let src = dir.join("turned.shift");
    std::fs::write(
        &src,
        "makeshift 0.1\n\nbody part\n  b = box size: (30mm, 20mm, 10mm)\n  hole m3 at: (5mm, 5mm) on: b.top\n  rotate by: (0, -30deg, 0)\n\nexport part\n",
    )
    .unwrap();
    let step = dir.join("turned.step");
    to_step(&src, &step);

    let j = json(&["inspect", s(&step), "--frame", "auto", "--group", "--json"]);
    let f: Vec<f64> = j["frame"].as_array().unwrap().iter().map(num).collect();
    assert_eq!(f, vec![0.0, 30.0, 0.0], "{}", j["frame_candidates"]);
    // in that frame every plane is square and the box is 30 x 20 x 10
    let solid = &j["solids"][0];
    let size: Vec<f64> = solid["size"].as_array().unwrap().iter().map(num).collect();
    assert_eq!(size, vec![30.0, 20.0, 10.0]);
    for g in solid["groups"].as_array().unwrap() {
        if g["type"] == "plane" {
            let n: Vec<f64> = g["normal"].as_array().unwrap().iter().map(num).collect();
            assert_eq!(n.iter().filter(|c| c.abs() == 1.0).count(), 1, "{g}");
        }
    }
    let text = ok(&["inspect", s(&step), "--frame", "auto"]);
    assert!(
        text.contains("frame auto: rotate (0deg, 30deg, 0deg)"),
        "{text}"
    );

    // an explicit frame gives the same numbers
    let k = json(&["inspect", s(&step), "--frame", "0,30,0", "--json"]);
    assert_eq!(k["solids"][0]["size"], solid["size"]);
    assert_eq!(k["solids"][0]["volume"], solid["volume"]);
}

#[test]
fn section_text_svg_and_png_are_deterministic() {
    let dir = scratch("re_section");
    let src = examples().join("01_spacer.shift");
    let step = dir.join("spacer.step");
    to_step(&src, &step);

    let text = ok(&["section", s(&step), "--plane", "xy", "--at", "2.5"]);
    assert!(text.contains("section xy.offset(2.500) (u = +x, v = +y, normal +z)"));
    assert!(text.contains("loop 1 (outer"), "{text}");
    assert!(text.contains("loop 2 (hole"), "{text}");
    assert!(text.contains("arc") && text.contains("R 3.500") && text.contains("R 1.700"));

    // xz: u = +x, v = +z, so the coordinates paste into a sketch `on: xz`
    let j = json(&["section", s(&step), "--plane", "xz", "--at", "0", "--json"]);
    assert_eq!(j["schema"], "makeshift.section/1");
    assert_eq!(j["v_axis"], serde_json::json!([0.0, 0.0, 1.0]));
    let loops = j["section"]["loops"].as_array().unwrap();
    assert_eq!(loops.len(), 2, "{j}");
    let mut vmax = f64::MIN;
    for l in loops {
        for seg in l["segments"].as_array().unwrap() {
            vmax = vmax.max(num(&seg["a"][1]));
        }
    }
    assert!((vmax - 5.0).abs() < 1e-9);

    // the .shift body cuts the same as its export; overlay and images
    let outs: Vec<(Vec<u8>, Vec<u8>)> = (0..2)
        .map(|i| {
            let svg = dir.join(format!("s{i}.svg"));
            let png = dir.join(format!("s{i}.png"));
            ok(&[
                "section",
                s(&src),
                "--plane",
                "xz",
                "--at",
                "0",
                "--against",
                s(&step),
                "--svg",
                s(&svg),
                "--png",
                s(&png),
                "--width",
                "300",
            ]);
            (std::fs::read(svg).unwrap(), std::fs::read(png).unwrap())
        })
        .collect();
    assert_eq!(outs[0].0, outs[1].0, "SVG differs between runs");
    assert_eq!(outs[0].1, outs[1].1, "PNG differs between runs");
    assert!(String::from_utf8_lossy(&outs[0].0).contains("hatch_a"));
    assert!(outs[0].1.starts_with(b"\x89PNG"));
    // nothing is written next to the input
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["s0.png", "s0.svg", "s1.png", "s1.svg", "spacer.step"]
    );
}

#[test]
fn compare_with_its_own_export_is_zero() {
    let dir = scratch("re_compare");
    let src = examples().join("25_rear_light_clamp.shift");
    let step = dir.join("clamp.step");
    to_step(&src, &step);

    let j = json(&[
        "compare",
        s(&src),
        "--body",
        "clamp",
        "--ref",
        s(&step),
        "--solid",
        "1",
        "--json",
    ]);
    assert_eq!(j["schema"], "makeshift.compare/2");
    assert_eq!(j["comparisons"].as_array().unwrap().len(), 1);
    let sm = &j["comparisons"][0]["summary"];
    assert!(num(&sm["volume"]["delta"]).abs() < 0.01, "{sm}");
    assert!(num(&sm["area"]["delta"]).abs() < 0.01, "{sm}");
    for r in sm["size"].as_array().unwrap() {
        assert!(num(&r["delta"]).abs() < 0.001, "{sm}");
    }
    let vol = num(&sm["volume"]["model"]);
    assert!((num(&sm["common_volume"]) - vol).abs() < 0.01, "{sm}");
    assert!(num(&sm["model_minus_ref"]) < 0.01 && num(&sm["ref_minus_model"]) < 0.01);

    let text = ok(&[
        "compare",
        s(&src),
        "--body",
        "clamp",
        "--ref",
        s(&step),
        "--solid",
        "1",
    ]);
    assert!(text.starts_with("clamp  vs  "), "{text}");
    assert!(text.contains("common "), "{text}");

    // two bodies, no --body: say which there are
    let o = run(&["compare", s(&src), "--ref", s(&step), "--solid", "1"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(stderr(&o).contains("(clamp, cap)"), "{}", stderr(&o));
    // the deviation against its own export is zero
    let o = run(&[
        "compare",
        s(&src),
        "--body",
        "clamp",
        "--ref",
        s(&step),
        "--deviation",
    ]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        stdout(&o).contains("PASS  max 0.000 <= 0.050mm"),
        "{}",
        stdout(&o)
    );
}

#[test]
fn bad_step_input_is_an_error_not_a_panic() {
    let dir = scratch("re_bad_step");
    let src = examples().join("01_spacer.shift");
    let good = dir.join("good.step");
    to_step(&src, &good);
    let bytes = std::fs::read(&good).unwrap();
    let garbage = dir.join("garbage.step");
    std::fs::write(&garbage, b"this is not a STEP file \x00\x01\x02").unwrap();
    let truncated = dir.join("truncated.STP");
    std::fs::write(&truncated, &bytes[..bytes.len() / 2]).unwrap();
    let missing = dir.join("missing.step");
    for f in [&garbage, &truncated, &missing] {
        for args in [
            vec!["inspect", s(f)],
            vec!["section", s(f), "--plane", "xy", "--at", "1"],
            vec!["compare", s(&src), "--ref", s(f)],
            vec!["compare", s(f), "--ref", s(&good)],
        ] {
            let o = run(&args);
            assert_eq!(o.status.code(), Some(2), "{args:?}: {}", stderr(&o));
            let e = stderr(&o);
            assert!(e.starts_with("error: "), "{args:?}: {e}");
            assert!(!e.contains("panicked"), "{args:?}: {e}");
        }
    }
}

#[test]
fn reverse_usage_errors() {
    let src = examples().join("25_rear_light_clamp.shift");
    let o = run(&["inspect", s(&src), "--frame", "ref"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(stderr(&o).contains("has no `reference` statement (--frame ref)"));
    let o = run(&["inspect", s(&src), "--body", "nope"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(
        stderr(&o).contains("no body `nope` with material; bodies: tube, channel"),
        "{}",
        stderr(&o)
    );
    let o = run(&["inspect", s(&src), "--solid", "1"]);
    assert_eq!(o.status.code(), Some(2));
    let o = run(&["section", s(&src), "--plane", "xw", "--at", "0"]);
    assert_eq!(o.status.code(), Some(2));
    let o = run(&["section", s(&src), "--plane", "xz"]);
    assert_eq!(o.status.code(), Some(2));
    let o = run(&["inspect", s(&src), "--faces", "--group"]);
    assert_eq!(o.status.code(), Some(2));
    let o = run(&["compare", s(&src), "--body", "clamp"]);
    assert_eq!(o.status.code(), Some(2));
}

#[test]
fn inspect_relations_of_two_bodies() {
    // example 25's clamp and cap: one envelope (shared planes), no overlap
    let src = examples().join("25_rear_light_clamp.shift");
    let j = json(&["inspect", s(&src), "--json"]);
    let solids = j["solids"].as_array().unwrap();
    assert_eq!(solids.len(), 2);
    assert_eq!(solids[0]["label"], "clamp");
    assert_eq!(solids[1]["label"], "cap");
    let rel = &j["relations"];
    assert!(rel.is_object(), "{j}");
    assert!(num(&rel["interference"]) < 1e-6, "{rel}");
    assert!(num(&rel["min_distance"]["distance"]) > 1.0, "{rel}");
}
