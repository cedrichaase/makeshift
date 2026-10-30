//! End-to-end tests of the `makeshift` binary.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_makeshift"))
}

fn examples() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

fn corpus_files() -> Vec<PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(examples())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "shift"))
        .collect();
    v.sort();
    v
}

/// A fresh scratch directory under the target dir.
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

#[test]
fn check_corpus_is_clean() {
    let out = bin().arg("check").args(corpus_files()).output().unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        stderr(&out).trim(),
        format!("ok ({} files)", corpus_files().len())
    );
}

#[test]
fn check_prints_the_intent_report_only_for_intent_files() {
    // P0: plain geometry files print nothing on stdout
    let plain: Vec<PathBuf> = corpus_files()
        .into_iter()
        .filter(|p| {
            ![
                "15_bearing_block.shift",
                "16_tool_rack.shift",
                "17_bag_hook.shift",
                "18_keycap.shift",
                "19_tool_tray.shift",
                "20_strap_clip.shift",
                "21_motor_mount.shift",
                "22_carabiner.shift",
                "23_spring_carabiner.shift",
                "24_climbing_hold.shift",
            ]
            .iter()
            .any(|e| p.ends_with(e))
        })
        .collect();
    let out = bin().arg("check").args(&plain).output().unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), "");

    let out = bin()
        .arg("check")
        .arg(examples().join("15_bearing_block.shift"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    let s = stdout(&out);
    assert!(s.contains("block → fdm (generic machine values)\n"), "{s}");
    assert!(s.contains("  material   PLA (derived)\n"), "{s}");
    assert!(
        s.contains("  radial     estimated: estimate: about "),
        "{s}"
    );
    assert!(
        s.contains("addressed by: wall (line 16), fillet (line 29)"),
        "{s}"
    );

    // sized for 5 kN: the estimate holds, in nylon
    let out = bin()
        .arg("check")
        .arg(examples().join("22_carabiner.shift"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    let s = stdout(&out);
    assert!(s.contains("  material   PA (nylon) (derived)\n"), "{s}");
    assert!(
        s.contains("  pull       estimated: estimate: about "),
        "{s}"
    );

    // a violated requirement is a warning, not an error
    let dir = scratch("check-intent");
    let f = dir.join("hot.shift");
    std::fs::write(
        &f,
        "printer = fdm\nbody b\n  box size: (1, 1, 1)\n  temperature max: 200degC\nmake b with: printer\n",
    )
    .unwrap();
    let out = bin().arg("check").arg(&f).output().unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stderr(&out).contains("is violated"), "{}", stderr(&out));
    assert!(stdout(&out).contains("none: no material meets the hard requirements"));
}

#[test]
fn fmt_check_corpus_is_clean() {
    let out = bin()
        .args(["fmt", "--check"])
        .args(corpus_files())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    // Directories are expanded too.
    let out = bin()
        .args(["fmt", "--check"])
        .arg(examples())
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
}

#[test]
fn check_reports_syntax_errors_with_snippets() {
    let dir = scratch("check_errors");
    let file = dir.join("bad.shift");
    std::fs::write(&file, "body b\n  move -5\n  x = (1, 2\n  y = 3mmm\n").unwrap();
    let out = bin().arg("check").arg(&file).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    let name = file.display().to_string();
    let expected = format!(
        "\
error: a command subject cannot start with `-`
  --> {name}:2:8
  |
2 |   move -5
  |        ^^ ambiguous: this reads as an expression
  |
  = help: pass the value with a label instead, for example `move by: -5`
"
    );
    assert!(err.starts_with(&expected), "{err}");
    assert!(err.contains("error: unclosed `(`"), "{err}");
    assert!(err.contains(&format!("--> {name}:3:7")), "{err}");
    assert!(err.contains("error: unknown unit `mmm`"), "{err}");
    assert!(err.contains("help: did you mean `mm`?"), "{err}");
    assert!(
        err.trim_end().ends_with("3 error(s) in 1 of 1 file(s)"),
        "{err}"
    );
}

#[test]
fn check_reports_name_errors() {
    let dir = scratch("check_names");
    let file = dir.join("names.shift");
    std::fs::write(
        &file,
        "makeshift 0.1\n\nparam wall = 2mm\n\nbody b\n  c = cylinder d: wal h: 3\n  filet c.top.edges r: 1\n  rect at: (0, 0) sizee: 1\n",
    )
    .unwrap();
    let out = bin().arg("check").arg(&file).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.contains("error: undefined name `wal`"), "{err}");
    assert!(err.contains("help: did you mean `wall`?"), "{err}");
    assert!(err.contains("error: unknown command `filet`"), "{err}");
    assert!(err.contains("help: did you mean `fillet`?"), "{err}");
    assert!(
        err.contains("warning: unknown label `sizee:` for `rect`"),
        "{err}"
    );
    assert!(err.contains("2 error(s)"), "{err}");
}

#[test]
fn fmt_check_reports_unformatted_files() {
    let dir = scratch("fmt_check");
    let file = dir.join("messy.shift");
    std::fs::write(&file, "makeshift 0.1\n\nx=1\n").unwrap();
    let out = bin().args(["fmt", "--check"]).arg(&file).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.contains("messy.shift: not formatted"), "{err}");
    assert!(err.contains("- x=1") && err.contains("+ x = 1"), "{err}");
    // --check never writes.
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "makeshift 0.1\n\nx=1\n"
    );
}

#[test]
fn fmt_writes_in_place() {
    let dir = scratch("fmt_write");
    let file = dir.join("messy.shift");
    std::fs::write(&file, "circle d:3 at:(0,0)\n").unwrap();
    let out = bin().arg("fmt").arg(&file).output().unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "makeshift 0.1\n\ncircle at: (0, 0) d: 3\n"
    );
    let out = bin().args(["fmt", "--check"]).arg(&file).output().unwrap();
    assert!(out.status.success());
}

#[test]
fn fmt_stdout_and_stdin() {
    let dir = scratch("fmt_stdout");
    let file = dir.join("messy.shift");
    std::fs::write(&file, "x=1\n").unwrap();
    let out = bin().args(["fmt", "--stdout"]).arg(&file).output().unwrap();
    assert!(out.status.success());
    assert_eq!(stdout(&out), "makeshift 0.1\n\nx = 1\n");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "x=1\n",
        "--stdout does not write"
    );

    let mut child = bin()
        .args(["fmt", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"y=2\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    assert_eq!(stdout(&out), "makeshift 0.1\n\ny = 2\n");
}

#[test]
fn fmt_refuses_files_with_syntax_errors() {
    let dir = scratch("fmt_refuse");
    let file = dir.join("bad.shift");
    std::fs::write(&file, "move -5\n").unwrap();
    let out = bin().arg("fmt").arg(&file).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("not formatted because of syntax errors"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "move -5\n");
}

#[test]
fn usage_errors() {
    assert_eq!(bin().output().unwrap().status.code(), Some(2));
    assert_eq!(
        bin().arg("frobnicate").output().unwrap().status.code(),
        Some(2)
    );
    assert_eq!(
        bin()
            .args(["fmt", "--bogus", "x.shift"])
            .output()
            .unwrap()
            .status
            .code(),
        Some(2)
    );
    assert_eq!(bin().arg("fmt").output().unwrap().status.code(), Some(2));
    let out = bin()
        .arg("check")
        .arg("/nonexistent/file.shift")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(bin().arg("--help").output().unwrap().status.success());
}

#[test]
fn render_prints_every_error_with_its_help_line() {
    let dir = scratch("render-help");
    let src = dir.join("removed.shift");
    std::fs::write(
        &src,
        "makeshift 0.1\n\nbody b\n  blk = box size: (40, 30, 20)\n  sketch s on: blk.top\n    \
         rect size: (50, 40)\n  cut1 = cut s depth: 5\n  hole m3 at: (0, 0) on: blk.top\n\n\
         assert 1 == 2\n",
    )
    .unwrap();
    let out = bin()
        .arg("render")
        .arg(&src)
        .arg("-o")
        .arg(dir.join("out.3mf"))
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(
        err.contains("reference `blk.top` no longer exists"),
        "{err}"
    );
    assert!(
        err.contains("help: refer to the faces the `cut` made instead: `cut1.end`, `cut1.sides`"),
        "{err}"
    );
    // evaluation went on past the failed body
    assert!(err.contains("assertion failed: 1 == 2"), "{err}");
}

#[test]
fn fmt_suggest_refs_reports_and_writes() {
    let dir = scratch("suggest-refs");
    let src = dir.join("pick.shift");
    let text = "makeshift 0.1\n\nbody b\n  blk = box size: (40, 30, 20)\n  \
                fillet b.edge_near((20, 0, 20)) r: 2\n";
    std::fs::write(&src, text).unwrap();
    let out = bin()
        .args(["fmt", "--suggest-refs"])
        .arg(&src)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    let err = stderr(&out);
    assert!(
        err.contains("fragile pick `b.edge_near((20, 0, 20))`"),
        "{err}"
    );
    assert!(
        err.contains("help: replace it with `edge(blk.top, blk.right)` (generator)"),
        "{err}"
    );
    assert_eq!(
        std::fs::read_to_string(&src).unwrap(),
        text,
        "untouched without --write"
    );
    let out = bin()
        .args(["fmt", "--suggest-refs", "--write"])
        .arg(&src)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        std::fs::read_to_string(&src).unwrap(),
        "makeshift 0.1\n\nbody b\n  blk = box size: (40, 30, 20)\n  fillet edge(blk.top, blk.right) r: 2\n"
    );
    let out = bin().args(["fmt", "--write"]).arg(&src).output().unwrap();
    assert_eq!(out.status.code(), Some(2), "--write needs --suggest-refs");
}

#[test]
fn laser_example_checks_and_renders_its_outline() {
    let f = examples().join("16_tool_rack.shift");
    let out = bin().arg("check").arg(&f).output().unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    let s = stdout(&out);
    assert!(s.contains("rack → laser (generic machine values)\n"), "{s}");
    assert!(
        s.contains("  stock      birch plywood 6mm (derived)\n"),
        "{s}"
    );
    assert!(
        s.contains("a flat plate of constant thickness: ok, 6mm"),
        "{s}"
    );
    let dir = scratch("render-laser");
    let out = bin()
        .arg("render")
        .arg(&f)
        .arg("--out-dir")
        .arg(&dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    let svg = std::fs::read_to_string(dir.join("rack.svg")).unwrap();
    // 5 holes and 2 slots before the outer outline
    assert_eq!(svg.matches("<path").count(), 8, "{svg}");
    assert!(dir.join("rack.dxf").exists());
    assert!(!dir.join("rack.3mf").exists());
}

#[test]
fn remedies_lists_and_applies_a_fix() {
    let dir = scratch("remedies");
    let f = dir.join("thin.shift");
    std::fs::write(
        &f,
        "makeshift 0.1\n\nprinter = fdm\n\nparam wall = 0.8mm\n\nbody plate\n  box size: (30, 20, wall)\n\nmake plate with: printer\n",
    )
    .unwrap();
    let out = bin().arg("remedies").arg(&f).output().unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    let s = stdout(&out);
    assert!(
        s.contains("fdm/min_wall  raise `wall` from 0.8mm to 1.2mm  [thicken@5]"),
        "{s}"
    );
    let out = bin()
        .args(["remedies", "--apply", "thicken@5"])
        .arg(&f)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    let src = std::fs::read_to_string(&f).unwrap();
    assert!(src.contains("param wall = 1.2mm for: printer\n"), "{src}");
    let out = bin().arg("check").arg(&f).output().unwrap();
    assert!(!stderr(&out).contains("warning"), "{}", stderr(&out));
}

#[test]
fn k1_example_writes_slicer_settings_into_its_3mf() {
    let f = examples().join("17_bag_hook.shift");
    let out = bin().arg("check").arg(&f).output().unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    let s = stdout(&out);
    assert!(
        s.contains("hook → fdm (profile creality/k1: Creality K1, bundled, "),
        "{s}"
    );
    assert!(s.contains("fits the bed 220 × 220 × 250mm: ok"), "{s}");
    let dir = scratch("render-k1");
    let out = bin()
        .arg("render")
        .arg(&f)
        .arg("--out-dir")
        .arg(&dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    // stored zip entries: the configs are readable in the bytes
    let zip = std::fs::read(dir.join("hook.3mf")).unwrap();
    let text = String::from_utf8_lossy(&zip);
    for want in [
        "Metadata/Slic3r_PE_model.config",
        "<metadata type=\"object\" key=\"perimeters\" value=\"3\"/>",
        "<metadata key=\"wall_loops\" value=\"3\"/>",
        "<metadata key=\"sparse_infill_density\" value=\"25%\"/>",
        "<Default Extension=\"config\" ContentType=\"text/xml\"/>",
    ] {
        assert!(text.contains(want), "{want}");
    }
    // OrcaSlicer: the profile's presets, the object on the filament
    for want in [
        "Metadata/project_settings.config",
        "\"printer_settings_id\": \"Creality K1 (0.4 nozzle)\"",
        "\"print_settings_id\": \"0.20mm Standard @Creality K1 (0.4 nozzle)\"",
        "\"filament_settings_id\": [\"Creality Generic PLA\"]",
        "\"curr_bed_type\": \"High Temp Plate\"",
        "<metadata key=\"extruder\" value=\"1\"/>",
    ] {
        assert!(text.contains(want), "{want}");
    }
    // no order sheet: the bundled profile doesn't ask for one
    assert!(!dir.join("hook.order.md").exists());
    // one file (`-o`, the app's File → Export): the same 3MF
    let one = dir.join("one.3mf");
    let out = bin()
        .arg("render")
        .arg(&f)
        .arg("-o")
        .arg(&one)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        std::fs::read(&one).unwrap() == zip,
        "-o differs from the make's 3MF"
    );
}

#[test]
fn make_writes_order_sheets_and_pins() {
    let dir = scratch("make-pin");
    std::fs::create_dir_all(dir.join("profiles/space")).unwrap();
    std::fs::write(
        dir.join("profiles/space/k1.toml"),
        "[profile]\nname = \"Bay 3\"\nkind = \"machine\"\nprocess = \"fdm\"\ncontact = \"3d@space.example\"\norder_sheet = true\n\n[[material]]\nid = \"petg\"\nprice = \"20EUR/kg\"\n",
    )
    .unwrap();
    let f = dir.join("part.shift");
    std::fs::write(
        &f,
        "makeshift 0.1\n\nprinter = fdm via: \"space/k1\"\n\nbody part\n  quantity 3\n  b = box size: (30, 20, 5)\n  accuracy on: b.top tol: 0.2mm\n\nmake part with: printer\n\nexport part file: \"part.stl\"\n",
    )
    .unwrap();
    let out = bin().arg("make").arg(&f).output().unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(dir.join("part.3mf").exists());
    assert!(!dir.join("part.stl").exists(), "`make` writes no exports");
    let sheet = std::fs::read_to_string(dir.join("part.order.md")).unwrap();
    for want in [
        "# part\n",
        "| machine | Bay 3 (profile `space/k1`, ",
        "| contact | 3d@space.example |",
        "| quantity | 3 |",
        "| material | PETG |",
        "for 3 |",
        "| files | `part.3mf` |",
        "- ±0.2mm on `b.top`",
    ] {
        assert!(sheet.contains(want), "{want}\n{sheet}");
    }
    let out = bin().args(["make", "--pin"]).arg(&f).output().unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("pinned `make part`: material: petg"),
        "{}",
        stderr(&out)
    );
    let src = std::fs::read_to_string(&f).unwrap();
    assert!(
        src.contains(
            "make part with: printer material: petg perimeters: 2 infill: 15 layer: 0.2mm\n"
        ),
        "{src}"
    );
    let out = bin().args(["make", "--pin"]).arg(&f).output().unwrap();
    assert!(stderr(&out).contains("nothing to pin"), "{}", stderr(&out));
}

#[test]
fn phase_4_examples_write_their_processes_files() {
    let dir = scratch("make-phase4");
    for f in ["18_keycap", "19_tool_tray", "20_strap_clip"] {
        let out = bin()
            .arg("make")
            .arg(examples().join(format!("{f}.shift")))
            .arg("--out-dir")
            .arg(&dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "{f}: {}", stderr(&out));
    }
    // resin: an STL for the resin slicer
    assert!(dir.join("cap.stl").exists());
    // router: a layer per depth, and the solid for CAM that reads floors
    let dxf = std::fs::read_to_string(dir.join("tray.dxf")).unwrap();
    assert!(dxf.contains("\nPOCKET_10mm\n"), "{dxf}");
    assert!(dxf.contains("\nPROFILE_THROUGH_18mm\n"));
    let svg = std::fs::read_to_string(dir.join("tray.svg")).unwrap();
    assert!(svg.contains("<g id=\"POCKET_10mm\""), "{svg}");
    assert!(dir.join("tray.step").exists());
    // service: what it takes, and the order sheet
    assert!(dir.join("keeper.3mf").exists());
    assert!(dir.join("keeper.step").exists());
    let sheet = std::fs::read_to_string(dir.join("keeper.order.md")).unwrap();
    for want in [
        "| service | Generic SLS service (PA12) (profile `generic/sls-pa12`, ",
        "| quantity | 4 |",
        "| finish | dyed_black |",
        "| upload | `keeper.3mf`, `keeper.step` |",
    ] {
        assert!(sheet.contains(want), "{want}\n{sheet}");
    }
}
