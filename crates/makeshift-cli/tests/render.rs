//! End-to-end tests of `makeshift render`.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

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

fn read_3mf_model(path: &Path) -> String {
    // stored (uncompressed) zip: the model is plain text inside the file
    let bytes = std::fs::read(path).unwrap();
    let s = String::from_utf8_lossy(&bytes).into_owned();
    let start = s.find("<model").unwrap();
    let end = s.find("</model>").unwrap();
    s[start..end].to_string()
}

fn max_z(model: &str) -> f64 {
    model
        .match_indices(" z=\"")
        .map(|(i, _)| {
            let rest = &model[i + 4..];
            rest[..rest.find('"').unwrap()].parse::<f64>().unwrap()
        })
        .fold(f64::NEG_INFINITY, f64::max)
}

#[test]
fn spacer_with_output_and_define() {
    let dir = scratch("render-spacer");
    let out = dir.join("spacer.3mf");
    let o = bin()
        .arg("render")
        .arg(examples().join("01_spacer.shift"))
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(stderr(&o).contains("watertight"), "{}", stderr(&o));
    assert!((max_z(&read_3mf_model(&out)) - 5.0).abs() < 1e-6);

    let tall = dir.join("tall.3mf");
    let o = bin()
        .arg("render")
        .arg(examples().join("01_spacer.shift"))
        .args(["-D", "h=12mm", "-o"])
        .arg(&tall)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", stderr(&o));
    assert!((max_z(&read_3mf_model(&tall)) - 12.0).abs() < 1e-6);
}

#[test]
fn follows_export_statements() {
    let dir = scratch("render-exports");
    let o = bin()
        .arg("render")
        .arg(examples().join("04_enclosure.shift"))
        .arg("--out-dir")
        .arg(&dir)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(dir.join("base.3mf").exists() && dir.join("lid.3mf").exists());
    // the funnel exports rotated 180° about x, still resting on z = 0
    let o = bin()
        .arg("render")
        .arg(examples().join("11_funnel.shift"))
        .arg("--out-dir")
        .arg(&dir)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", stderr(&o));
    let m = read_3mf_model(&dir.join("funnel.3mf"));
    assert!((max_z(&m) - 60.0).abs() < 1e-6);
    assert!(!m.contains(" z=\"-"), "nothing below the bed");
}

#[test]
fn byte_identical_output() {
    let dir = scratch("render-determinism");
    let mut outs = Vec::new();
    for i in 0..2 {
        let f = dir.join(format!("hook{i}.stl"));
        let o = bin()
            .args(["render", "-q"])
            .arg(examples().join("12_wall_hook.shift"))
            .arg("-o")
            .arg(&f)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", stderr(&o));
        outs.push(std::fs::read(&f).unwrap());
    }
    assert!(outs[0] == outs[1]);
}

#[test]
fn errors_have_spans() {
    let dir = scratch("render-errors");
    let f = dir.join("bad.shift");
    std::fs::write(
        &f,
        "body b\n  c = box size: (10, 10, 10)\n  fillet c.edges.parallel(z) r: 30\n",
    )
    .unwrap();
    let o = bin().arg("render").arg(&f).output().unwrap();
    assert_eq!(o.status.code(), Some(1));
    let e = stderr(&o);
    assert!(e.contains("fillet r: 30 is too large"), "{e}");
    assert!(e.contains("bad.shift:3:3"), "{e}");
    let o = bin()
        .arg("render")
        .arg(examples().join("01_spacer.shift"))
        .args(["-D", "nope=1", "-o"])
        .arg(dir.join("x.3mf"))
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("no parameter `nope`"), "{}", stderr(&o));
}

#[test]
fn measure_spacer() {
    let (od, d, h) = (7.0_f64, 3.4_f64, 5.0_f64);
    let want = std::f64::consts::PI / 4.0 * (od * od - d * d) * h;
    let o = bin()
        .arg("measure")
        .arg(examples().join("01_spacer.shift"))
        .arg("--json")
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", stderr(&o));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let b = &v[0];
    assert_eq!(b["name"], "spacer");
    assert!((b["volume"].as_f64().unwrap() - want).abs() < 1e-3 + 1e-9);
    assert_eq!(b["bbox_min"], serde_json::json!([-3.5, -3.5, 0.0]));
    assert_eq!(b["size"], serde_json::json!([7.0, 7.0, 5.0]));
    assert_eq!(b["solids"], 1);
    assert_eq!(b["faces"], 4);
    assert_eq!(b["valid"], true);
    // -D overrides apply; text output is deterministic
    let t = |h: &str| {
        bin()
            .args(["measure", "-D", h])
            .arg(examples().join("01_spacer.shift"))
            .output()
            .unwrap()
    };
    let (a, c) = (t("h=12mm"), t("h=12mm"));
    assert_eq!(a.stdout, c.stdout);
    assert!(String::from_utf8_lossy(&a.stdout).contains("size      7.000  7.000  12.000"));
}

#[test]
fn measure_reports_errors() {
    let o = bin()
        .args(["measure", "-D", "hh=3mm"])
        .arg(examples().join("01_spacer.shift"))
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("no parameter `hh`"), "{}", stderr(&o));
}
