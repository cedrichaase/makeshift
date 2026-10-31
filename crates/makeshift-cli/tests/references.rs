//! End-to-end tests of the `reference` statement (spec §7.2) in `render`,
//! `compare` (deviation, faces, heatmap), `check --references` and
//! `--frame ref` (reverse engineering, phase 2). Every STEP file is our own
//! export of a corpus example, made by the binary into a scratch directory
//! (decision D5: no third-party STEP files in the repository).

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

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

fn render(src: &Path, out: &Path) {
    let o = run(&["render", s(src), "-o", s(out), "-q"]);
    assert!(o.status.success(), "{}", stderr(&o));
}

/// Replace `what` (which must occur exactly once) in `src`.
fn edit(src: &str, what: &str, with: &str) -> String {
    assert_eq!(src.matches(what).count(), 1, "`{what}` must occur once");
    src.replacen(what, with, 1)
}

/// Example 25 with a `reference` statement in each body, placed before
/// the print pose: the export is in the print pose, so each statement turns
/// it back by the inverse pose (one rotation about y each, so the inverse
/// is one `rotate:` and a `move:`).
fn example25_with_references(file: &str, tol: &str) -> String {
    let src = std::fs::read_to_string(examples().join("25_rear_light_clamp.shift")).unwrap();
    let src = edit(
        &src,
        "lead_in = 0.75mm",
        "pose_z = rail_x * cos(tube_angle) + rail_z * sin(tube_angle)\nlead_in = 0.75mm",
    );
    let src = edit(
        &src,
        "  move by: (0, 0, rail_x * cos(tube_angle) + rail_z * sin(tube_angle))",
        "  move by: (0, 0, pose_z)",
    );
    let src = edit(
        &src,
        "  subtract tube\n\n  # Print pose: on the rear face",
        &format!(
            "  subtract tube\n\n  reference \"{file}\"\n      solid: 1\n      rotate: (0, -90deg - tube_angle, 0)\n      move: (pose_z * sin(90deg + tube_angle), 0, -pose_z * cos(90deg + tube_angle))\n      tol: {tol}\n\n  # Print pose: on the rear face"
        ),
    );
    edit(
        &src,
        "  # Print pose: on the flat outer face",
        &format!(
            "  reference \"{file}\"\n      product: \"cap\"\n      rotate: (0, 90deg, 0)\n      move: (-cap_x, width + 10mm, 0)\n      tol: {tol}\n\n  # Print pose: on the flat outer face"
        ),
    )
}

/// The line of `needle` (1-based).
fn line_of(src: &str, needle: &str) -> u64 {
    src.lines().position(|l| l.contains(needle)).unwrap() as u64 + 1
}

#[test]
fn outputs_are_byte_identical_with_a_reference() {
    let dir = scratch("ref_bytes");
    let plain = dir.join("plain.shift");
    std::fs::copy(examples().join("25_rear_light_clamp.shift"), &plain).unwrap();
    // the referenced file does not exist: evaluation never reads it
    let with = dir.join("with.shift");
    std::fs::write(&with, example25_with_references("missing.step", "0.02mm")).unwrap();
    assert!(run(&["fmt", "--check", s(&with)]).status.success());
    let o = run(&["check", s(&with)]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(!stdout(&o).contains(" vs "), "check reads no reference");
    for ext in ["3mf", "step"] {
        let (a, b) = (dir.join(format!("a.{ext}")), dir.join(format!("b.{ext}")));
        render(&plain, &a);
        render(&with, &b);
        assert!(
            std::fs::read(&a).unwrap() == std::fs::read(&b).unwrap(),
            "{ext} differs with a reference statement"
        );
    }
}

#[test]
fn example25_check_references_passes() {
    // 5a: example 25 against its own STEP export, compared at the
    // statements (before the print poses), tol 0.02mm
    let dir = scratch("ref_check");
    let step = dir.join("x.step");
    render(&examples().join("25_rear_light_clamp.shift"), &step);
    let model = dir.join("clamp.shift");
    let src = example25_with_references("x.step", "0.02mm");
    std::fs::write(&model, &src).unwrap();

    let o = run(&["check", "--references", s(&model)]);
    assert!(o.status.success(), "{}{}", stdout(&o), stderr(&o));
    let out = stdout(&o);
    let clamp = line_of(&src, "reference \"x.step\"");
    assert!(
        out.contains(&format!(":{clamp}: `clamp` vs x.step solid 1:")),
        "{out}"
    );
    assert!(out.contains("`cap` vs x.step solid 2:"), "{out}");
    assert_eq!(out.matches(": PASS").count(), 2, "{out}");

    // compare with no flags: every body's reference, summary only
    let o = run(&["compare", s(&model), "--json"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let j: Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(j["schema"], "makeshift.compare/2");
    let cs = j["comparisons"].as_array().unwrap();
    assert_eq!(cs.len(), 2);
    assert_eq!(cs[0]["body"], "clamp");
    assert_eq!(cs[0]["line"].as_u64(), Some(clamp));
    assert_eq!(cs[0]["solid"], 1);
    assert_eq!(cs[1]["body"], "cap");
    assert_eq!(cs[1]["product"], "cap");
    assert_eq!(cs[1]["solid"], 2);
    assert!(
        num(&cs[0]["ref_frame"][1]) == -120.0,
        "{}",
        cs[0]["ref_frame"]
    );
    for c in cs {
        assert!(num(&c["summary"]["model_minus_ref"]) < 0.01, "{c}");
        assert!(num(&c["summary"]["ref_minus_model"]) < 0.01, "{c}");
        assert!(c["deviation"].is_null());
    }

    // --frame ref: the STEP solid placed by the statement measures as the
    // body at the statement
    let a: Value = serde_json::from_str(&stdout(&run(&[
        "inspect",
        s(&model),
        "--body",
        "clamp",
        "--frame",
        "ref",
        "--json",
    ])))
    .unwrap();
    let b: Value = serde_json::from_str(&stdout(&run(&[
        "inspect",
        s(&step),
        "--frame",
        "ref",
        "--ref-of",
        s(&model),
        "--ref-body",
        "clamp",
        "--json",
    ])))
    .unwrap();
    for k in 0..3 {
        for m in 0..2 {
            let (x, y) = (
                num(&a["solids"][0]["bbox"][m][k]),
                num(&b["solids"][0]["bbox"][m][k]),
            );
            assert!((x - y).abs() < 0.002, "{x} vs {y}");
        }
    }
    let o = run(&["inspect", s(&step), "--frame", "ref", "--ref-of", s(&model)]);
    assert_eq!(o.status.code(), Some(2));
    assert!(
        stderr(&o).contains("choose with `--ref-body NAME`"),
        "{}",
        stderr(&o)
    );

    // without the file: a warning in check, an error in compare naming the line
    std::fs::remove_file(&step).unwrap();
    let o = run(&["check", "--references", s(&model)]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        stderr(&o).contains(&format!(
            ":{clamp}: reference file \"x.step\" not found; body `clamp` not compared"
        )),
        "{}",
        stderr(&o)
    );
    let o = run(&["compare", s(&model)]);
    assert_eq!(o.status.code(), Some(2));
    assert!(
        stderr(&o).contains(&format!(
            "clamp.shift:{clamp}: reference file \"x.step\" not found"
        )),
        "{}",
        stderr(&o)
    );
}

#[test]
fn shifted_socket_is_a_region_on_the_socket_faces() {
    // 5b, the log's 2.8 case: the socket pockets 0.1mm off, against the
    // original's export
    let dir = scratch("ref_shift");
    let step = dir.join("orig.step");
    render(&examples().join("25_rear_light_clamp.shift"), &step);
    let src = example25_with_references("orig.step", "0.05mm");
    let src = edit(
        &src,
        "        at: (gap + flange_len, latch_z)",
        "        at: (gap + flange_len + 0.1mm, latch_z)",
    );
    let model = dir.join("shifted.shift");
    std::fs::write(&model, &src).unwrap();
    let args = [
        "compare",
        s(&model),
        "--body",
        "clamp",
        "--deviation",
        "--tol",
        "0.02mm",
        "--json",
    ];
    let o = run(&args);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    let j: Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(j["pass"], false);
    let c = &j["comparisons"][0];
    assert_eq!(c["tol"].as_f64(), Some(0.02));
    let d = &c["deviation"];
    assert_eq!(d["pass"], false);
    for dir in d["directions"].as_array().unwrap() {
        let m = num(&dir["max"]);
        assert!((m - 0.1).abs() < 0.005, "max {m}");
    }
    let clusters = d["clusters"].as_array().unwrap();
    assert!(!clusters.is_empty());
    let pos = line_of(&src, "subtract sockets_pos");
    let neg = line_of(&src, "subtract sockets_neg");
    let side = line_of(&src, "c = extrude clamp_side");
    let mut faces = Vec::new();
    for (i, cl) in clusters.iter().enumerate() {
        let line = cl["statement_line"].as_u64().unwrap();
        let r = cl["model_ref"].as_str().unwrap();
        assert!(num(&cl["max"]).abs() <= 0.105, "{cl}");
        if i < 4 {
            // the biggest: the pockets' ends, 0.1mm off, on both sides
            assert!(line == pos || line == neg, "{cl}");
            assert!(r.contains("made by `subtract sockets_"), "{r}");
            assert!((num(&cl["max"]).abs() - 0.1).abs() < 0.005, "{cl}");
        } else if line == side {
            // the side faces around the pockets' openings, by name
            assert!(
                r.starts_with("`c.start`") || r.starts_with("`c.end`"),
                "{r}"
            );
        } else {
            assert!(line == pos || line == neg, "{cl}");
        }
        faces.push(cl["model_face"].as_u64().unwrap().to_string());
    }

    let text = stdout(&run(&args[..args.len() - 1]));
    assert!(text.contains("over tol:"), "{text}");
    assert!(
        text.contains(&format!("made by `subtract sockets_pos` (line {pos})")),
        "{text}"
    );
    assert!(text.contains("FAIL"), "{text}");

    // excepting the faces of the regions passes (a reference sample's
    // nearest model face can be a neighbour: add those as they show up)
    let mut passed = false;
    for _ in 0..3 {
        faces.sort();
        faces.dedup();
        let mut ex: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        for f in &faces {
            ex.push("--except".into());
            ex.push(f.clone());
        }
        let ex: Vec<&str> = ex.iter().map(String::as_str).collect();
        let o = run(&ex);
        let j: Value = serde_json::from_str(&stdout(&o)).unwrap();
        let cl = j["comparisons"][0]["deviation"]["clusters"]
            .as_array()
            .unwrap();
        assert!(cl.iter().any(|c| c["excepted"] == true));
        if o.status.success() {
            assert_eq!(j["pass"], true);
            passed = true;
            break;
        }
        for c in cl.iter().filter(|c| c["excepted"] == false) {
            faces.push(c["model_face"].as_u64().unwrap().to_string());
        }
    }
    assert!(passed, "excepting the regions' faces never passed");

    // the heatmap: a separate, deterministic debug 3MF with vertex colours
    let h1 = dir.join("h1.3mf");
    let h2 = dir.join("h2.3mf");
    for h in [&h1, &h2] {
        let o = run(&[
            "compare",
            s(&model),
            "--body",
            "clamp",
            "--tol",
            "0.02mm",
            "--heatmap",
            s(h),
        ]);
        assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    }
    let bytes = std::fs::read(&h1).unwrap();
    assert_eq!(bytes, std::fs::read(&h2).unwrap());
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("<m:colorgroup id=\"1\">"));
    assert!(text.contains("#FF0000") || text.contains("#0000FF"));
    let o = run(&["compare", s(&model), "--heatmap", s(&h1)]);
    assert_eq!(o.status.code(), Some(2), "two comparisons, one heatmap");
}

#[test]
fn rotated_reference_is_turned_back() {
    // 5c: a corpus example exported turned by -30deg about y; the
    // statement turns it back
    let dir = scratch("ref_rot");
    let orig = std::fs::read_to_string(examples().join("03_shelf_bracket.shift")).unwrap();
    let turned = dir.join("turned.shift");
    std::fs::write(
        &turned,
        edit(
            &orig,
            "export bracket",
            "export bracket rotate: (0, -30deg, 0) on_bed: false",
        ),
    )
    .unwrap();
    render(&turned, &dir.join("turned.step"));
    let model = dir.join("bracket.shift");
    let src = edit(
        &orig,
        "\nexport bracket",
        "\n  reference \"turned.step\" rotate: (0, 30deg, 0) tol: 0.02mm\n\nexport bracket",
    );
    std::fs::write(&model, &src).unwrap();
    assert!(run(&["fmt", "--check", s(&model)]).status.success());
    let o = run(&["compare", s(&model), "--deviation", "--faces"]);
    let out = stdout(&o);
    assert!(o.status.success(), "{out}{}", stderr(&o));
    assert!(out.contains("PASS"), "{out}");
    assert!(out.contains("turned by (0, 30deg, 0)"), "{out}");
    assert!(out.contains("faces  reference "), "{out}");
    assert!(!out.contains("unmatched"), "{out}");
    // without the turn it fails
    let o = run(&["compare", s(&model), "--ref-frame", "0,0,0", "--deviation"]);
    assert_eq!(o.status.code(), Some(1), "{}", stdout(&o));
}

#[test]
fn compare_errors() {
    let src = examples().join("25_rear_light_clamp.shift");
    // no statement and no --ref
    let o = run(&["compare", s(&src)]);
    assert_eq!(o.status.code(), Some(2));
    assert!(
        stderr(&o).contains("no `reference` statement"),
        "{}",
        stderr(&o)
    );
    let o = run(&["inspect", s(&src), "--frame", "ref"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(
        stderr(&o).contains("has no `reference` statement"),
        "{}",
        stderr(&o)
    );
    let o = run(&["compare", s(&src), "--tol", "-1"]);
    assert_eq!(o.status.code(), Some(2));
}
