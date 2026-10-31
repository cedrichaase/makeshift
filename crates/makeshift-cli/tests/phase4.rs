//! End-to-end tests of reverse engineering, phase 4: `intents --reference`
//! (T17) and `flex` (T18). Every STEP file here is made by the binary from
//! an inline `.shift` into a scratch directory (decision D5).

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

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

/// Write `design` and export it as `ref.step` next to it.
fn reference(dir: &Path, design: &str) {
    let src = dir.join("design.shift");
    std::fs::write(&src, design).unwrap();
    ok(&["render", s(&src), "-o", s(&dir.join("ref.step")), "-q"]);
}

/// The design: a plate with a boss and two holes.
const DESIGN: &str = "makeshift 0.1

sketch a on: xy
  rect at: (0, 0) size: (40, 20)
  circle at: (12, 0) d: 5.3
  circle at: (-12, 0) d: 5.3

sketch b on: xy.offset(4mm)
  circle at: (0, 0) d: 20

body plate
  extrude a by: 4mm
  extrude b by: 4mm

export plate
";

/// A draft of it as `propose` writes one: literals, a rect as four lines,
/// the holes 0.02 mm too big.
const DRAFT: &str = "makeshift 0.1

sketch a on: xy
  line from: (-20, -10) to: (20, -10)
  line from: (20, -10) to: (20, 10)
  line from: (20, 10) to: (-20, 10)
  line from: (-20, 10) to: (-20, -10)
  circle at: (12, 0) d: 5.32
  circle at: (-12, 0) d: 5.32

sketch b on: xy.offset(4mm)
  circle at: (0, 0) d: 20

body plate
  extrude a by: 4mm
  extrude b by: 4mm
  reference \"ref.step\" solid: 1 tol: 0.05mm

export plate
";

fn intents_of(j: &Value) -> Vec<(String, String)> {
    j["intents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| {
            (
                i["id"].as_str().unwrap().to_string(),
                i["class"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[test]
fn intents_reference_finds_and_verifies_cleanups() {
    let dir = scratch("p4_intents");
    reference(&dir, DESIGN);
    let model = dir.join("draft.shift");
    std::fs::write(&model, DRAFT).unwrap();

    let j = json(&["intents", "--reference", s(&model), "--json"]);
    assert_eq!(j["schema"], "makeshift.intents-reference/1");
    assert_eq!(j["references"][0]["line"], 17);
    assert_eq!(j["references"][0]["within"], true);
    let found = intents_of(&j);
    let has = |id: &str, class: &str| found.iter().any(|(i, c)| i == id && c == class);
    // 4mm in the plane offset and both extrudes, 20 in both sketches
    assert!(has("repeated-literal@4", "exact"), "{found:?}");
    assert!(has("repeated-literal@11", "exact"), "{found:?}");
    // the four lines are a rect; the faces may split differently
    assert!(found.iter().any(|(i, _)| i == "rect@4"), "{found:?}");
    // 5.32 rounds to 5.3 within the tolerance (and is closer to the
    // reference); as a param marked measured, the alternative
    assert!(has("round-within-tol@8", "within-reference"), "{found:?}");
    assert!(has("measured@8", "exact"), "{found:?}");
    let round = j["intents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == "round-within-tol@8")
        .unwrap();
    assert!(
        round["code"].as_str().unwrap().contains("d: 5.3"),
        "{round}"
    );
    let check = &round["checks"][0];
    assert!(check["max_deviation"].as_f64().unwrap() <= 0.05);
    let measured = j["intents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == "measured@8")
        .unwrap();
    assert!(
        measured["edits"][0]["insert"]
            .as_str()
            .unwrap()
            .contains("Measured from the reference."),
        "{measured}"
    );

    // the text form lists the same ids
    let text = ok(&["intents", "--reference", s(&model)]);
    assert!(text.contains("[round-within-tol@8]"), "{text}");
    assert!(text.contains("within reference"), "{text}");

    // apply one by id
    ok(&[
        "intents",
        "--reference",
        s(&model),
        "--apply",
        "round-within-tol@8",
    ]);
    let after = std::fs::read_to_string(&model).unwrap();
    assert!(
        after.contains("d: 5.3\n") && !after.contains("5.32"),
        "{after}"
    );

    // apply all: still within the reference, formatted, deterministic
    std::fs::write(&model, DRAFT).unwrap();
    let copy = dir.join("draft2.shift");
    std::fs::write(&copy, DRAFT).unwrap();
    ok(&["intents", "--reference", s(&model), "--apply", "all"]);
    ok(&["intents", "--reference", s(&copy), "--apply", "all"]);
    let a = std::fs::read_to_string(&model).unwrap();
    let b = std::fs::read_to_string(&copy).unwrap();
    assert_eq!(a, b);
    assert!(a.contains("rect at: (0, 0) size: ("), "{a}");
    assert!(a.contains("param "), "{a}");
    ok(&["fmt", "--check", s(&model)]);
    let o = run(&["check", "--references", s(&model)]);
    assert!(o.status.success(), "{}{}", stdout(&o), stderr(&o));
}

#[test]
fn without_a_reference_only_exact_rewrites_are_offered() {
    let dir = scratch("p4_intents_noref");
    let model = dir.join("draft.shift");
    let src = DRAFT.replace("  reference \"ref.step\" solid: 1 tol: 0.05mm\n", "");
    std::fs::write(&model, &src).unwrap();
    let j = json(&["intents", "--reference", s(&model), "--json"]);
    let found = intents_of(&j);
    assert!(found.iter().all(|(_, c)| c == "exact"), "{found:?}");
    assert!(
        found.iter().any(|(i, _)| i == "repeated-literal@4"),
        "{found:?}"
    );
    // nothing is measured or rounded without a reference
    assert!(
        !found
            .iter()
            .any(|(i, _)| i.starts_with("round") || i.starts_with("measured")),
        "{found:?}"
    );
}

#[test]
fn derived_and_symmetric() {
    let dir = scratch("p4_intents_sym");
    let design = "makeshift 0.1

param wall = 3mm
param w = 24mm

sketch a on: xz
  rect at: (0, 10) size: (40, 20)

body part
  extrude a by: w symmetric: true

export part
";
    reference(&dir, design);
    // slabs as propose writes them: two mirrored and one across the plane
    let draft = "makeshift 0.1

param wall = 3mm
param w = 24mm

sketch s1 on: xz.offset(4mm)
  rect at: (0, 10) size: (40, 20)

sketch s2 on: xz.offset(-4mm)
  rect at: (0, 10) size: (40, 20)

sketch s3 on: xz.offset(-12mm)
  rect at: (0, 10) size: (40, 20)

body part
  p1 = extrude s1 by: 8mm
  p2 = extrude s2 by: 8mm
  p3 = extrude s3 by: 8mm
  reference \"ref.step\" solid: 1 tol: 0.05mm

export part
";
    let model = dir.join("draft.shift");
    std::fs::write(&model, draft).unwrap();
    let j = json(&["intents", "--reference", s(&model), "--json"]);
    let found = intents_of(&j);
    assert!(
        found
            .iter()
            .any(|(i, c)| i == "symmetric@16" && c != "near-miss"),
        "{found:?}"
    );
    let sym = j["intents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == "symmetric@16")
        .unwrap();
    let edits: String = sym["edits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["insert"].as_str().unwrap().to_string())
        .collect();
    assert!(edits.contains("mirror plane: xz"), "{sym}");
    // 12mm is w / 2 (exact): a derived expression for a plane offset
    assert!(
        found.iter().any(|(i, c)| i == "derived@12" && c == "exact"),
        "{found:?}"
    );
    ok(&[
        "intents",
        "--reference",
        s(&model),
        "--apply",
        "symmetric@16",
    ]);
    let after = std::fs::read_to_string(&model).unwrap();
    assert!(
        after.contains("mirror plane: xz") && !after.contains("s3"),
        "{after}"
    );
    let o = run(&["check", "--references", s(&model)]);
    assert!(o.status.success(), "{}{}", stdout(&o), stderr(&o));
}

#[test]
fn intents_reference_usage() {
    let o = run(&["intents", "--reference", "--near", "x.shift"]);
    assert_eq!(o.status.code(), Some(2));
    let _ = examples();
}
