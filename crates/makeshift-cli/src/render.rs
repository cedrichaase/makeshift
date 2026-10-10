//! `makeshift render FILE [-o OUT] [--out-dir DIR] [-D name=value]...`
//!
//! Evaluates the file with the OCCT kernel and writes its exports (§11):
//! with `-o`, everything goes into OUT; otherwise each `export` statement
//! names its file, written next to the source (or into `--out-dir`).

use std::path::PathBuf;
use std::time::Instant;

use makeshift_eval::render::{self, MeshQuality};
use makeshift_eval::{Options, evaluate};
use makeshift_kernel::OcctKernel;

use crate::report::Reporter;

pub fn render(args: &[String], reporter: &mut Reporter) -> Result<bool, String> {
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
            "-o" | "--output" => output = Some(PathBuf::from(value(a)?)),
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
                    return Err("`render` takes one file".into());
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
    let opts = Options { overrides };
    let outcome = match evaluate(&mut kernel, &src, &opts) {
        Ok(o) => o,
        Err(f) => {
            reporter.eval_diagnostics(&name, &src, &f.diagnostics);
            return Ok(false);
        }
    };
    reporter.eval_diagnostics(&name, &src, &outcome.warnings);
    let plan = match render::plan(&outcome, &path, output.as_deref(), out_dir.as_deref()) {
        Ok(p) => p,
        Err(d) => {
            reporter.eval_diagnostics(&name, &src, &[d]);
            return Ok(false);
        }
    };
    let t_mesh = Instant::now();
    let mut ok = true;
    for f in &plan {
        let objects = match render::meshes(&kernel, &outcome, f, quality) {
            Ok(o) => o,
            Err(d) => {
                reporter.eval_diagnostics(&name, &src, &[d]);
                ok = false;
                continue;
            }
        };
        if let Err(e) = render::write(&f.path, &objects) {
            reporter.plain_error(&e);
            ok = false;
            continue;
        }
        if !quiet {
            let tris: usize = objects.iter().map(|(_, m)| m.triangles.len()).sum();
            let watertight = objects.iter().all(|(_, m)| m.report().watertight());
            let names: Vec<&str> = objects.iter().map(|(n, _)| n.as_str()).collect();
            reporter.note(&format!(
                "wrote {} ({}; {tris} triangles{})",
                f.path.display(),
                names.join(", "),
                if watertight {
                    ", watertight"
                } else {
                    ", NOT watertight"
                }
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

fn split_define(kv: &str) -> Result<(String, String), String> {
    let (k, v) = kv
        .split_once('=')
        .ok_or_else(|| format!("`-D {kv}`: expected name=value"))?;
    if k.is_empty() {
        return Err(format!("`-D {kv}`: missing name"));
    }
    Ok((k.trim().to_string(), v.trim().to_string()))
}
