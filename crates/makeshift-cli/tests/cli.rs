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
