//! `makeshift flex FILE [--param NAME=LO..HI]... [--steps N] [--json]
//! [-D name=value]...` (concept `docs/design/reverse-engineering.md`
//! §3.14, T18): does the model survive changing its params?
//!
//! By default every numeric `param` (a length, an angle or a plain number)
//! is set to ×0.9 and ×1.1 of its value, one at a time (whole numbers stay
//! whole; literal `min:`/`max:` clamp and `step:` snaps). `--param` instead
//! sweeps the named params from LO to HI in `--steps` values (default 5).
//! Each run is one evaluation (through a memo kernel, so mostly cache
//! hits) and reports:
//! - whether every exported body is still as many valid solids as in the
//!   unchanged file (one, for a body that is one part),
//! - which statements fail (the evaluation's errors, with lines),
//! - which references now resolve to a different number of faces or edges
//!   than in the unchanged file (the §8.1 stability warning).
//!
//! A run **breaks** when the file no longer evaluates or an exported body
//! changes its number of solids or stops being valid; the exit status is
//! then 1. A value outside a
//! limit the evaluator checks (a `min:` that is an expression) is reported
//! as `out-of-range`, not as a break. `--json` gives `makeshift.flex/1`.

use std::path::PathBuf;

use makeshift_eval::{Diagnostic, Options, Outcome, evaluate, stability_warnings};
use makeshift_kernel::{Kernel, MemoKernel, OcctKernel};
use makeshift_syntax::params::{ParamInfo, params_of, split_number, unit};
use serde_json::json;

use crate::report::Reporter;

/// Runs per file at most.
const MAX_RUNS: usize = 200;

/// One value tried.
struct Run {
    /// The value as written into `-D`.
    text: String,
    /// In mm, degrees or as a number.
    value: f64,
    status: Status,
    clamped: bool,
    bodies: Vec<(String, u32, bool)>,
    errors: Vec<(usize, String)>,
    references: Vec<(usize, String)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Ok,
    Breaks,
    OutOfRange,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Breaks => "breaks",
            Status::OutOfRange => "out-of-range",
        }
    }
}

struct Flexed {
    name: String,
    /// The value as written.
    text: String,
    dim: &'static str,
    runs: Vec<Run>,
}

/// A `--param NAME=LO..HI`.
struct Sweep {
    name: String,
    lo: String,
    hi: String,
}

pub fn flex(args: &[String], reporter: &mut Reporter) -> Result<bool, String> {
    let mut file = None;
    let mut as_json = false;
    let mut steps = 5usize;
    let mut sweeps: Vec<Sweep> = Vec::new();
    let mut overrides = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |flag: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("`{flag}` needs a value"))
        };
        match a.as_str() {
            "--json" => as_json = true,
            "--steps" => {
                steps = value(a)?
                    .parse::<usize>()
                    .ok()
                    .filter(|n| (2..=50).contains(n))
                    .ok_or("`--steps` takes a number from 2 to 50")?
            }
            "--param" => {
                let v = value(a)?;
                let (name, range) = v
                    .split_once('=')
                    .ok_or("`--param` takes NAME=LO..HI, e.g. `--param wall=2mm..4mm`")?;
                let (lo, hi) = range
                    .split_once("..")
                    .ok_or("`--param` takes NAME=LO..HI, e.g. `--param wall=2mm..4mm`")?;
                sweeps.push(Sweep {
                    name: name.trim().to_string(),
                    lo: lo.trim().to_string(),
                    hi: hi.trim().to_string(),
                });
            }
            "-D" => overrides.push(crate::render::split_define(&value(a)?)?),
            s if s.starts_with("-D") && s.len() > 2 => {
                overrides.push(crate::render::split_define(&s[2..])?)
            }
            s if s.starts_with('-') => return Err(format!("unknown option `{s}`")),
            s => {
                if file.is_some() {
                    return Err("`flex` takes one file".into());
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
    let params = params_of(&src);
    // what to try: (param, values as text and number, clamped)
    let mut plan: Vec<(&ParamInfo, Vec<(String, f64, bool)>)> = Vec::new();
    if sweeps.is_empty() {
        for p in &params {
            if overrides.iter().any(|(n, _)| *n == p.name) || p.options.is_some() {
                continue;
            }
            if let Some(vals) = default_values(p) {
                plan.push((p, vals));
            }
        }
    } else {
        for s in &sweeps {
            let Some(p) = params.iter().find(|p| p.name == s.name) else {
                return Err(format!("{name}: no param `{}`", s.name));
            };
            let Some(n) = &p.value.num else {
                return Err(format!(
                    "{name}: param `{}` is not a number (`{}`)",
                    s.name, p.value.text
                ));
            };
            let lo = quantity(&s.lo, n.dim)
                .ok_or_else(|| format!("`--param`: `{}` is not a {}", s.lo, n.dim))?;
            let hi = quantity(&s.hi, n.dim)
                .ok_or_else(|| format!("`--param`: `{}` is not a {}", s.hi, n.dim))?;
            let vals = (0..steps)
                .map(|i| {
                    let v = lo + (hi - lo) * i as f64 / (steps - 1) as f64;
                    (written(v, n.dim), v, false)
                })
                .collect();
            plan.push((p, vals));
        }
    }

    let opts = |extra: Option<(String, String)>| Options {
        overrides: overrides.iter().cloned().chain(extra).collect(),
        base_dir: Some(crate::base_dir(&path)),
        profile_dir: crate::user_profiles(),
        ..Default::default()
    };
    let mut occt = OcctKernel::new();
    occt.set_keep_meshes(false);
    let mut k = MemoKernel::new(occt);
    let base = match evaluate(&mut k, &src, &opts(None)) {
        Ok(o) => o,
        Err(f) => {
            reporter.eval_diagnostics(&name, &src, &f.diagnostics);
            reporter.note(&format!("{name}: not flexed because it does not evaluate"));
            return Ok(false);
        }
    };
    let base_counts = base.ref_counts.clone();
    let base_check = bodies(&k, &base)?;
    k.finish();
    let line = |d: &Diagnostic| src[..usize::from(d.range.start())].matches('\n').count() + 1;

    let mut out: Vec<Flexed> = Vec::new();
    let mut total = 0usize;
    'params: for (p, vals) in plan {
        let mut f = Flexed {
            name: p.name.clone(),
            text: p.value.text.clone(),
            dim: p.value.num.as_ref().map_or("number", |n| n.dim),
            runs: Vec::new(),
        };
        for (text, value, clamped) in vals {
            if total >= MAX_RUNS {
                reporter.note(&format!(
                    "{name}: stopped after {MAX_RUNS} runs; use --param for the rest"
                ));
                out.push(f);
                break 'params;
            }
            total += 1;
            let mut run = Run {
                text: text.clone(),
                value,
                status: Status::Ok,
                clamped,
                bodies: Vec::new(),
                errors: Vec::new(),
                references: Vec::new(),
            };
            match evaluate(&mut k, &src, &opts(Some((p.name.clone(), text.clone())))) {
                Err(fail) => {
                    let errs: Vec<&Diagnostic> =
                        fail.diagnostics.iter().filter(|d| d.is_error()).collect();
                    run.errors = errs.iter().map(|d| (line(d), d.message.clone())).collect();
                    run.status = if errs.len() == 1
                        && errs[0].message.contains("is outside its range")
                        && errs[0].message.contains(&format!("`{}`", p.name))
                    {
                        Status::OutOfRange
                    } else {
                        Status::Breaks
                    };
                }
                Ok(o) => {
                    run.bodies = bodies(&k, &o)?;
                    if run.bodies.iter().any(|b| changed(b, &base_check)) {
                        run.status = Status::Breaks;
                    }
                    run.references = stability_warnings(&base_counts, &o.ref_counts)
                        .iter()
                        .map(|d| {
                            let at = usize::from(d.range.start());
                            let end = usize::from(d.range.end()).min(src.len());
                            (
                                line(d),
                                format!("`{}`: {}", &src[at..end.max(at)], d.message),
                            )
                        })
                        .collect();
                }
            }
            k.finish();
            f.runs.push(run);
        }
        out.push(f);
    }
    let breaks = out
        .iter()
        .flat_map(|f| &f.runs)
        .filter(|r| r.status == Status::Breaks)
        .count();
    if as_json {
        let j = json!({
            "schema": "makeshift.flex/1",
            "file": name,
            "base": base_check.iter().map(|(n, s, v)| json!({
                "body": n, "solids": s, "valid": v,
            })).collect::<Vec<_>>(),
            "params": out.iter().map(|f| json!({
                "name": f.name,
                "value": f.text,
                "dim": f.dim,
                "runs": f.runs.iter().map(|r| json!({
                    "value": r.text,
                    "number": r3(r.value),
                    "clamped": r.clamped,
                    "status": r.status.as_str(),
                    "bodies": r.bodies.iter().map(|(n, s, v)| json!({
                        "body": n, "solids": s, "valid": v,
                    })).collect::<Vec<_>>(),
                    "errors": r.errors.iter().map(|(l, m)| json!({
                        "line": l, "message": m,
                    })).collect::<Vec<_>>(),
                    "references": r.references.iter().map(|(l, m)| json!({
                        "line": l, "message": m,
                    })).collect::<Vec<_>>(),
                })).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "runs": total,
            "breaks": breaks,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&j).map_err(|e| e.to_string())?
        );
    } else {
        for f in &out {
            println!("{} = {}", f.name, f.text);
            for r in &f.runs {
                let mut s = format!(
                    "  {:<10} {}",
                    r.text,
                    match r.status {
                        Status::Ok => "ok",
                        Status::Breaks => "BREAKS",
                        Status::OutOfRange => "out of range",
                    }
                );
                if r.clamped {
                    s.push_str(" (clamped to the param's limit)");
                }
                for body in &r.bodies {
                    let (b, n, v) = body;
                    if changed(body, &base_check) {
                        s.push_str(&format!(
                            "\n    body `{b}`: {n} solid(s){}",
                            if *v { "" } else { ", not valid" }
                        ));
                    }
                }
                for (l, m) in &r.errors {
                    s.push_str(&format!("\n    line {l}: {m}"));
                }
                for (l, m) in &r.references {
                    s.push_str(&format!("\n    line {l}: {m}"));
                }
                println!("{s}");
            }
        }
        reporter.note(&format!(
            "{name}: {} param(s), {total} run(s), {breaks} break(s)",
            out.len()
        ));
    }
    Ok(breaks == 0)
}

/// Whether a body broke: a different number of solids than in the
/// unchanged file (one for a body that is new), or no longer valid.
fn changed(b: &(String, u32, bool), base: &[(String, u32, bool)]) -> bool {
    let (solids, valid) = base
        .iter()
        .find(|x| x.0 == b.0)
        .map_or((1, true), |x| (x.1, x.2));
    b.1 != solids || (valid && !b.2)
}

/// Every exported body: name, solids, valid.
fn bodies(k: &dyn Kernel, o: &Outcome) -> Result<Vec<(String, u32, bool)>, String> {
    let mut out = Vec::new();
    for (b, on) in o.bodies.iter().zip(makeshift_eval::render::exported(o)) {
        if !on {
            continue;
        }
        match b.shape {
            None => out.push((b.name.clone(), 0, false)),
            Some(s) => out.push((
                b.name.clone(),
                k.solid_count(s).map_err(|e| e.to_string())?,
                k.is_valid(s).map_err(|e| e.to_string())?,
            )),
        }
    }
    Ok(out)
}

fn r3(v: f64) -> f64 {
    let r = (v * 1000.0).round() / 1000.0;
    if r == 0.0 { 0.0 } else { r }
}

/// A number as the formatter writes it.
fn num(v: f64) -> String {
    let r = (v * 1e6).round() / 1e6;
    let s = format!("{r}");
    if s == "-0" { "0".into() } else { s }
}

/// A value in base units (mm, degrees) as `-D` text.
fn written(v: f64, dim: &str) -> String {
    match dim {
        "length" => format!("{}mm", num(v)),
        "angle" => format!("{}deg", num(v)),
        _ => num(v),
    }
}

/// `12mm`, `12` (in the param's base unit), `0.5in`, `30deg`: in base
/// units, if it is that dimension.
fn quantity(text: &str, dim: &str) -> Option<f64> {
    let (n, u) = split_number(text);
    let v: f64 = n.parse().ok()?;
    let (base, d) = unit(u)?;
    if u.is_empty() || d == dim {
        Some(v * if u.is_empty() { 1.0 } else { base })
    } else {
        None
    }
}

/// ×0.9 and ×1.1 of a numeric param, in its own unit; whole numbers stay
/// whole; clamped to literal `min:`/`max:`, snapped to a literal `step:`.
fn default_values(p: &ParamInfo) -> Option<Vec<(String, f64, bool)>> {
    let n = p.value.num.as_ref()?;
    if !matches!(n.dim, "length" | "angle" | "number") || n.value == 0.0 {
        return None;
    }
    let lim = |v: &Option<makeshift_syntax::params::ParamValue>| {
        v.as_ref()
            .and_then(|x| x.num.as_ref())
            .filter(|m| m.dim == n.dim)
            .map(|m| m.value * m.base / n.base)
    };
    let (min, max, step) = (lim(&p.min), lim(&p.max), lim(&p.step));
    let whole = n.dim == "number" && n.value.fract() == 0.0;
    let mut out: Vec<(String, f64, bool)> = Vec::new();
    for f in [0.9, 1.1] {
        let mut v = n.value * f;
        if whole {
            v = if f < 1.0 { v.floor() } else { v.ceil() };
        }
        if let Some(s) = step.filter(|s| *s > 0.0) {
            let from = min.unwrap_or(0.0);
            v = from + ((v - from) / s).round() * s;
        }
        let mut clamped = false;
        if let Some(m) = min
            && v < m
        {
            v = m;
            clamped = true;
        }
        if let Some(m) = max
            && v > m
        {
            v = m;
            clamped = true;
        }
        if (v - n.value).abs() < 1e-9 || out.iter().any(|o| (o.1 - v * n.base).abs() < 1e-9) {
            continue;
        }
        out.push((format!("{}{}", num(v), n.unit), v * n.base, clamped));
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn param(src: &str) -> ParamInfo {
        params_of(src).remove(0)
    }

    #[test]
    fn default_values_scale_clamp_and_stay_whole() {
        let v = default_values(&param("param wall = 2mm\n")).unwrap();
        assert_eq!(v[0].0, "1.8mm");
        assert_eq!(v[1].0, "2.2mm");
        let v = default_values(&param("param n = 5\n")).unwrap();
        assert_eq!(v[0].0, "4");
        assert_eq!(v[1].0, "6");
        let v = default_values(&param("param wall = 2mm min: 1.9mm\n")).unwrap();
        assert_eq!(v[0].0, "1.9mm");
        assert!(v[0].2);
        let v = default_values(&param("param a = 0.25in\n")).unwrap();
        assert_eq!(v[0].0, "0.225in");
        assert!((v[0].1 - 5.715).abs() < 1e-9);
        assert!(default_values(&param("param s = \"x\"\n")).is_none());
    }

    #[test]
    fn quantities() {
        assert_eq!(quantity("12mm", "length"), Some(12.0));
        assert_eq!(quantity("1in", "length"), Some(25.4));
        assert_eq!(quantity("12", "length"), Some(12.0));
        assert_eq!(quantity("12deg", "length"), None);
    }
}
