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
    assert!(text.contains("round     R 1.700 concave cylinder"), "{text}");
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
