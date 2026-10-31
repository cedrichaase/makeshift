//! `makeshift render FILE [-o OUT] [--out-dir DIR] [-D name=value]...`
//!
//! Evaluates the file with the OCCT kernel and writes its exports (§11):
//! with `-o`, everything goes into OUT; otherwise each `export` statement
//! names its file, written next to the source (or into `--out-dir`).
//! `render FILE --png OUT.png …` draws a picture instead (`render_view.rs`).

use std::path::PathBuf;
use std::time::Instant;

use makeshift_eval::render::{self, MeshQuality};
use makeshift_eval::{Options, evaluate};
use makeshift_kernel::OcctKernel;

use crate::report::Reporter;

pub fn render(args: &[String], reporter: &mut Reporter) -> Result<bool, String> {
    run(args, reporter, false)
}

/// `render`, or with `only_makes` the files of `make` statements only
/// (`makeshift make`).
pub fn run(args: &[String], reporter: &mut Reporter, only_makes: bool) -> Result<bool, String> {
    let cmd = if only_makes { "make" } else { "render" };
    let mut file = None;
    let mut output = None;
    let mut out_dir = None;
    let mut overrides = Vec::new();
    let mut quality = MeshQuality::default();
    let mut quiet = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |flag: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("`{flag}` needs a value"))
        };
        match a.as_str() {
            "-o" | "--output" if !only_makes => output = Some(PathBuf::from(value(a)?)),
            "--out-dir" => out_dir = Some(PathBuf::from(value(a)?)),
            "--tolerance" => {
                quality.linear = value(a)?
                    .trim_end_matches("mm")
                    .parse()
                    .map_err(|_| "`--tolerance` takes a length in mm".to_string())?
            }
            "-q" | "--quiet" => quiet = true,
            "-D" => {
                let kv = value(a)?;
                overrides.push(split_define(&kv)?);
            }
            s if s.starts_with("-D") && s.len() > 2 => overrides.push(split_define(&s[2..])?),
            s if s.starts_with('-') => return Err(format!("unknown option `{s}`")),
            s => {
                if file.is_some() {
                    return Err(format!("`{cmd}` takes one file"));
                }
                file = Some(PathBuf::from(s));
            }
        }
    }
    let Some(path) = file else {
        return Err("no input file".into());
    };
    let name = path.display().to_string();
    let src = std::fs::read_to_string(&path).map_err(|e| format!("{name}: {e}"))?;
    let mut kernel = OcctKernel::new();
    let opts = Options {
        overrides,
        base_dir: Some(crate::base_dir(&path)),
        profile_dir: crate::user_profiles(),
        ..Default::default()
    };
    let outcome = match evaluate(&mut kernel, &src, &opts) {
        Ok(o) => o,
        Err(f) => {
            reporter.eval_diagnostics(&name, &src, &f.diagnostics);
            return Ok(false);
        }
    };
    reporter.eval_diagnostics(&name, &src, &outcome.warnings);
    let plan = match render::plan(&outcome, &path, output.as_deref(), out_dir.as_deref()) {
        Ok(p) if only_makes => p
            .into_iter()
            .filter(|f| f.make.is_some())
            .collect::<Vec<_>>(),
        Ok(p) => p,
        Err(d) => {
            reporter.eval_diagnostics(&name, &src, &[d]);
            return Ok(false);
        }
    };
    let t_mesh = Instant::now();
    let mut ok = true;
    for f in &plan {
        let w = match render::write_file(&mut kernel, &outcome, f, quality) {
            Ok(w) => w,
            Err(d) => {
                reporter.eval_diagnostics(&name, &src, &[d]);
                ok = false;
                continue;
            }
        };
        if !quiet {
            let what = match w.mesh {
                Some((tris, watertight)) => format!(
                    "{tris} triangles{}",
                    if watertight {
                        ", watertight"
                    } else {
                        ", NOT watertight"
                    }
                ),
                None if f.path.to_string_lossy().ends_with(".order.md") => "order sheet".into(),
                None if render::is_step(&f.path) => "B-rep".into(),
                None => match f.make.map(|i| outcome.makes[i].process.name()) {
                    Some("cnc_router") => "a layer per depth".into(),
                    _ => "cut outline".into(),
                },
            };
            reporter.note(&format!(
                "wrote {} ({}; {what})",
                f.path.display(),
                w.bodies.join(", "),
            ));
        }
    }
    if !quiet {
        reporter.note(&format!(
            "eval {:.1} ms, mesh + write {:.1} ms",
            outcome.elapsed.as_secs_f64() * 1e3,
            t_mesh.elapsed().as_secs_f64() * 1e3
        ));
    }
    Ok(ok)
}

pub(crate) fn split_define(kv: &str) -> Result<(String, String), String> {
    let (k, v) = kv
        .split_once('=')
        .ok_or_else(|| format!("`-D {kv}`: expected name=value"))?;
    if k.is_empty() {
        return Err(format!("`-D {kv}`: missing name"));
    }
    Ok((k.trim().to_string(), v.trim().to_string()))
}
