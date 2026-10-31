//! End-to-end tests of reverse engineering phase 2's `align` and `explain`
//! (concept `docs/design/reverse-engineering.md` §3.7, §3.8). Every STEP
//! file is our own export of a corpus example, made by the binary into a
//! scratch directory (decision D5).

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

fn render(src: &Path, out: &Path) {
    let o = run(&["render", s(src), "-o", s(out), "-q"]);
    assert!(o.status.success(), "{}", stderr(&o));
}

/// Replace `what` (which must occur exactly once) in `src`.
fn edit(src: &str, what: &str, with: &str) -> String {
    assert_eq!(src.matches(what).count(), 1, "`{what}` must occur once");
    src.replacen(what, with, 1)
}

/// The line of `needle` (1-based).
fn line_of(src: &str, needle: &str) -> usize {
    src.lines().position(|l| l.contains(needle)).unwrap() + 1
}

fn bracket() -> String {
    std::fs::read_to_string(examples().join("03_shelf_bracket.shift")).unwrap()
}

/// Example 3 exported in another pose: the body is moved by `-t`, then
/// turned by the inverse of `rotate by: (rx, ry, rz)` (z, then y, then x,
/// each negated), so the `reference` statement `rotate: (rx, ry, rz) move:
/// t` lays it back exactly.
fn turned_export(dir: &Path, name: &str, rot: [&str; 3], t: [&str; 3]) -> PathBuf {
    let mut extra = format!("\n  move by: ({}, {}, {})", neg(t[0]), neg(t[1]), neg(t[2]));
    for (i, a) in rot.iter().enumerate().rev() {
        if *a != "0" {
            let mut v = ["0", "0", "0"].map(str::to_string);
            v[i] = neg(a);
            extra.push_str(&format!("\n  rotate by: ({}, {}, {})", v[0], v[1], v[2]));
        }
    }
    let src = edit(
        &bracket(),
        "\nexport bracket",
        &format!("{extra}\n\nexport bracket on_bed: false"),
    );
    let shift = dir.join(format!("{name}.shift"));
    std::fs::write(&shift, src).unwrap();
    let step = dir.join(format!("{name}.step"));
    render(&shift, &step);
    step
}

fn neg(v: &str) -> String {
    match v.strip_prefix('-') {
        Some(p) => p.to_string(),
        None if v == "0" => "0".into(),
        None => format!("-{v}"),
    }
}

/// Example 3 with a `reference` statement before the export.
fn with_statement(dir: &Path, statement: &str) -> (PathBuf, String) {
    let src = edit(
        &bracket(),
        "\nexport bracket",
        &format!("\n  {statement}\n\nexport bracket"),
    );
    let p = dir.join("model.shift");
    std::fs::write(&p, &src).unwrap();
    (p, src)
}

#[test]
fn align_recovers_a_three_axis_pose() {
    let dir = scratch("align3");
    turned_export(
        &dir,
        "turned",
        ["10deg", "20deg", "35deg"],
        ["5", "-3", "2"],
    );
    let (model, src) = with_statement(&dir, "reference \"turned.step\" tol: 0.02mm");
    let line = line_of(&src, "reference \"turned.step\"");
    let o = run(&["align", s(&model)]);
    let out = stdout(&o);
    assert!(o.status.success(), "{out}{}", stderr(&o));
    assert!(out.contains(&format!("[align@{line}]")), "{out}");
    assert!(
        out.contains("snapped  rotate: (10deg, 20deg, 35deg)  move: (5, -3, 2)"),
        "{out}"
    );
    // deterministic
    assert_eq!(stdout(&run(&["align", s(&model)])), out);
    // JSON
    let o = run(&["align", s(&model), "--json"]);
    let j: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(j["schema"], "makeshift.align/1");
    let a = &j["alignments"][0];
    assert_eq!(a["mirrored"], false);
    assert_eq!(a["deviation"]["metric"], "max");
    assert_eq!(a["deviation"]["verified"], true);
    assert_eq!(a["rewrite"]["id"], format!("align@{line}"));
    // apply, then compare passes and align has nothing left to offer
    let o = run(&["align", s(&model), "--apply", &format!("align@{line}")]);
    assert!(o.status.success(), "{}", stderr(&o));
    let after = std::fs::read_to_string(&model).unwrap();
    assert!(
        after.contains(
            "reference \"turned.step\" rotate: (10deg, 20deg, 35deg) move: (5, -3, 2) tol: 0.02mm"
        ),
        "{after}"
    );
    assert!(run(&["fmt", "--check", s(&model)]).status.success());
    let o = run(&["compare", s(&model), "--deviation"]);
    assert!(o.status.success(), "{}", stdout(&o));
    assert!(stdout(&o).contains("PASS"), "{}", stdout(&o));
    let o = run(&["align", s(&model)]);
    assert!(o.status.success());
    assert!(
        stdout(&o).contains("already the best fit"),
        "{}",
        stdout(&o)
    );
    assert!(!stdout(&o).contains("[align@"), "{}", stdout(&o));
}

#[test]
fn align_rewrites_labels_of_a_long_statement() {
    // a single-axis turn; the statement's wrong pose is replaced in place
    let dir = scratch("align1");
    // (a long file name keeps the statement on several lines)
    let name = "a_turned_shelf_bracket_exported_for_alignment";
    turned_export(&dir, name, ["0", "30deg", "0"], ["4", "0", "6"]);
    let (model, src) = with_statement(
        &dir,
        &format!(
            "reference \"{name}.step\"\n      solid: 1\n      rotate: (0, 25deg, 0)\n      move: (1, 2, 3)\n      tol: 0.02mm"
        ),
    );
    assert!(run(&["fmt", "--check", s(&model)]).status.success());
    let line = line_of(&src, "reference \"a_turned");
    // with the wrong pose it fails
    let o = run(&["compare", s(&model), "--deviation"]);
    assert_eq!(o.status.code(), Some(1), "{}", stdout(&o));
    let o = run(&["align", s(&model)]);
    let out = stdout(&o);
    assert!(o.status.success(), "{out}{}", stderr(&o));
    assert!(
        out.contains("current  rotate: (0, 25deg, 0)  move: (1, 2, 3)"),
        "{out}"
    );
    assert!(
        out.contains("snapped  rotate: (0, 30deg, 0)  move: (4, 0, 6)"),
        "{out}"
    );
    assert!(out.contains("snapped to 15deg"), "{out}");
    let o = run(&["align", s(&model), "--apply", &format!("align@{line}")]);
    assert!(o.status.success(), "{}", stderr(&o));
    let after = std::fs::read_to_string(&model).unwrap();
    assert!(after.contains("rotate: (0, 30deg, 0)"), "{after}");
    assert!(after.contains("move: (4, 0, 6)"), "{after}");
    assert!(!after.contains("25deg"), "{after}");
    assert!(run(&["fmt", "--check", s(&model)]).status.success());
    let o = run(&["compare", s(&model), "--deviation"]);
    assert!(o.status.success(), "{}", stdout(&o));
}

#[test]
fn align_without_a_statement_prints_flags() {
    let dir = scratch("align_flags");
    let step = turned_export(&dir, "turned", ["0", "0", "90deg"], ["0", "10", "0"]);
    let model = dir.join("plain.shift");
    std::fs::write(&model, bracket()).unwrap();
    let o = run(&["align", s(&model), "--ref", s(&step)]);
    let out = stdout(&o);
    assert!(o.status.success(), "{out}{}", stderr(&o));
    assert!(
        out.contains("--ref-frame 0,0,90 --ref-move 0,10,0"),
        "{out}"
    );
    assert!(
        out.contains("rotate: (0, 0, 90deg) move: (0, 10, 0)"),
        "{out}"
    );
    assert!(!out.contains("[align@"), "{out}");
    // the flags work in compare
    let o = run(&[
        "compare",
        s(&model),
        "--ref",
        s(&step),
        "--ref-frame",
        "0,0,90",
        "--ref-move",
        "0,10,0",
        "--deviation",
        "--tol",
        "0.02",
    ]);
    assert!(o.status.success(), "{}", stdout(&o));
}

#[test]
fn align_reports_a_mirror_image() {
    let dir = scratch("align_mirror");
    // one countersunk hole instead of two: no mirror plane left
    let chiral = edit(
        &bracket(),
        "at: [(-width / 4, leg - 12), (width / 4, leg - 12)]",
        "at: [(-width / 4, leg - 12)]",
    );
    let mirrored = dir.join("mirrored.shift");
    std::fs::write(
        &mirrored,
        edit(
            &chiral,
            "\nexport bracket",
            "\n  mirror plane: yz keep: false\n  rotate by: (0, 0, 30deg)\n\nexport bracket on_bed: false",
        ),
    )
    .unwrap();
    render(&mirrored, &dir.join("mirrored.step"));
    let model = dir.join("model.shift");
    let src = edit(
        &chiral,
        "\nexport bracket",
        "\n  reference \"mirrored.step\" tol: 0.02mm\n\nexport bracket",
    );
    std::fs::write(&model, &src).unwrap();
    let o = run(&["align", s(&model)]);
    assert_eq!(o.status.code(), Some(1), "{}", stdout(&o));
    assert!(stdout(&o).contains("MIRRORED"), "{}", stdout(&o));
    let line = line_of(&src, "reference \"mirrored.step\"");
    let o = run(&["align", s(&model), "--apply", &format!("align@{line}")]);
    assert_eq!(o.status.code(), Some(2));
    assert!(stderr(&o).contains("mirror image"), "{}", stderr(&o));
    assert_eq!(std::fs::read_to_string(&model).unwrap(), src);
}

#[test]
fn explain_a_fillet_subject_on_a_line() {
    let ex = examples().join("03_shelf_bracket.shift");
    let line = line_of(&bracket(), "fillet edge(").to_string();
    let o = run(&["explain", s(&ex), "--line", &line]);
    let out = stdout(&o);
    assert!(o.status.success(), "{out}{}", stderr(&o));
    assert!(
        out.contains("`edge(l.side(foot.top), l.side(upright.right))` (body `bracket`"),
        "{out}"
    );
    assert!(out.contains("  1 edge\n"), "{out}");
    assert!(out.contains("line"), "{out}");
    assert!(out.contains("length 24.000mm"), "{out}");
    assert!(out.contains("as written"), "{out}");
    let o = run(&["explain", s(&ex), "--line", &line, "--json"]);
    let j: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(j["schema"], "makeshift.explain/1");
    let r = &j["references"][0];
    assert_eq!(r["kind"], "edges");
    assert_eq!(r["count"], 1);
    assert_eq!(r["stability"], "generator");
    assert_eq!(r["same_as_written"], true);
}

#[test]
fn explain_names_a_pick_and_a_selector() {
    let dir = scratch("explain_pick");
    let src = edit(
        &bracket(),
        "fillet edge(l.side(foot.top), l.side(upright.right)) r: wall",
        "fillet bracket.edge_near((4, 0, 4)) r: wall",
    );
    let model = dir.join("pick.shift");
    std::fs::write(&model, &src).unwrap();
    let line = line_of(&src, "fillet bracket.edge_near").to_string();
    let o = run(&["explain", s(&model), "--line", &line]);
    let out = stdout(&o);
    assert!(o.status.success(), "{out}{}", stderr(&o));
    assert!(out.contains("written as a pick"), "{out}");
    assert!(
        out.contains("`edge(l.side(foot.top), l.side(upright.right))` (generator)"),
        "{out}"
    );
    // a selector evaluated at a later line
    let at = line_of(&src, "sketch adjust on:").to_string();
    let o = run(&[
        "explain",
        s(&model),
        "--ref",
        "bracket.faces.where(normal: z).max(z)",
        "--at",
        &at,
    ]);
    let out = stdout(&o);
    assert!(o.status.success(), "{out}{}", stderr(&o));
    assert!(out.contains("  1 face\n"), "{out}");
    assert!(out.contains("a selector"), "{out}");
    assert!(out.contains("`l.side(upright.top)`"), "{out}");
    // usage errors
    let o = run(&["explain", s(&model), "--ref", "l.top"]);
    assert_eq!(o.status.code(), Some(2));
    let o = run(&["explain", s(&model), "--line", "1"]);
    assert_eq!(o.status.code(), Some(2), "{}", stdout(&o));
}

#[test]
fn explain_png_highlights_the_selection() {
    let dir = scratch("explain_png");
    let ex = examples().join("25_rear_light_clamp.shift");
    let src = std::fs::read_to_string(&ex).unwrap();
    let line = line_of(&src, "fillet c.side(rear).edges").to_string();
    let (a, b) = (dir.join("a.png"), dir.join("b.png"));
    for p in [&a, &b] {
        let o = run(&[
            "explain",
            s(&ex),
            "--line",
            &line,
            "--png",
            s(p),
            "--width",
            "400",
        ]);
        assert!(o.status.success(), "{}", stderr(&o));
        assert!(stdout(&o).contains("18 edges"), "{}", stdout(&o));
    }
    let bytes = std::fs::read(&a).unwrap();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(bytes, std::fs::read(&b).unwrap(), "PNG is deterministic");
}

#[test]
fn check_warns_about_a_subject_only_picks_name() {
    let dir = scratch("pick_lint");
    // the helper's edges came in with `join`: nothing in `b` names them
    let src = "\
makeshift 0.1

body helper
  box size: (10, 10, 10)
  move by: (0, 0, 20)

body b
  p = box size: (40, 30, 20)
  join helper
  fillet b.edges.parallel(z).near((5, 5, 25)) r: 1
  fillet b.edge_near((20, 0, 20)) r: 1

export b
";
    let f = dir.join("picks.shift");
    std::fs::write(&f, src).unwrap();
    assert!(run(&["fmt", "--check", s(&f)]).status.success());
    let o = run(&["check", s(&f)]);
    let err = stderr(&o);
    assert!(o.status.success(), "{err}");
    assert_eq!(
        err.matches("can only be named by picks").count(),
        1,
        "{err}"
    );
    assert!(
        err.contains("this subject can only be named by picks: `b.edges.parallel(z).near((5, 5, 25))`; build the faces in this body, or name the feature"),
        "{err}"
    );
    assert!(
        err.contains(&format!("picks.shift:{}:10", line_of(src, ".near("))),
        "{err}"
    );
    assert!(err.contains("1 warning"), "{err}");
}
