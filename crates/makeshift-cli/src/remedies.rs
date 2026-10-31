//! `makeshift remedies FILE [--json] [--apply ID] [-D name=value]...`
//! (spec §16.6): what would fix the design rules' findings, as rewrites of
//! the source, each verified by evaluation with the OCCT kernel.
//! `--apply ID` writes one of them into the file.

use std::path::PathBuf;

use makeshift_eval::Options;
use makeshift_eval::remedy::{self, Remedy};
use makeshift_kernel::{MemoKernel, OcctKernel};
use serde_json::json;

use crate::report::Reporter;

pub fn remedies(args: &[String], reporter: &mut Reporter) -> Result<bool, String> {
    let mut file = None;
    let mut as_json = false;
    let mut apply = None;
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
            "--apply" => apply = Some(value(a)?),
            "-D" => overrides.push(crate::render::split_define(&value(a)?)?),
            s if s.starts_with("-D") && s.len() > 2 => {
                overrides.push(crate::render::split_define(&s[2..])?)
            }
            s if s.starts_with('-') => return Err(format!("unknown option `{s}`")),
            s => {
                if file.is_some() {
                    return Err("`remedies` takes one file".into());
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
    let opts = Options {
        overrides,
        base_dir: Some(crate::base_dir(&path)),
        profile_dir: crate::user_profiles(),
        ..Default::default()
    };
    let mut k = OcctKernel::new();
    // whether the file evaluates: remedies for its failures otherwise
    let mut evaluates = true;
    let found = match remedy::remedies(&mut k, &src, &opts) {
        Ok(f) => f,
        Err(f) => {
            evaluates = false;
            reporter.eval_diagnostics(&name, &src, &f.diagnostics);
            // the trials share their unchanged ops through the memo kernel
            let mut mk = MemoKernel::new(OcctKernel::new());
            let found = remedy::failure_remedies(&mut mk, &src, &opts, &f);
            if found.is_empty() && !as_json {
                reporter.note(&format!(
                    "{name}: no remedies: it does not evaluate, and no verified rewrite of a failed fillet or chamfer was found"
                ));
                return Ok(false);
            }
            found
        }
    };
    if let Some(id) = apply {
        let Some(r) = found.iter().find(|r| r.id == id) else {
            let ids: Vec<&str> = found.iter().map(|r| r.id.as_str()).collect();
            return Err(format!(
                "{name}: no remedy `{id}` (found: {})",
                if ids.is_empty() {
                    "none".into()
                } else {
                    ids.join(", ")
                }
            ));
        };
        std::fs::write(&path, remedy::apply(&src, r)).map_err(|e| format!("{name}: {e}"))?;
        reporter.note(&format!("{name}: applied {} ({})", r.id, r.title));
        return Ok(true);
    }
    if as_json {
        let list: Vec<_> = found.iter().map(|r| to_json(&src, r)).collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&list).map_err(|e| e.to_string())?
        );
        return Ok(evaluates);
    }
    if found.is_empty() {
        reporter.note(&format!(
            "{name}: no remedies (they fix findings of the rules of a `make`; see `makeshift check`)"
        ));
        return Ok(true);
    }
    for (n, r) in found.iter().enumerate() {
        println!("{}", describe(n + 1, &src, r));
    }
    reporter.note(&format!(
        "{name}: {} remedy(ies); apply one with `makeshift remedies {name} --apply ID`",
        found.len()
    ));
    Ok(evaluates)
}

fn line(src: &str, at: u32) -> usize {
    src[..at as usize].matches('\n').count() + 1
}

/// One remedy for the terminal.
fn describe(n: usize, src: &str, r: &Remedy) -> String {
    let c = r.covers[0];
    let what = if r.geometry {
        "changes geometry"
    } else {
        "same geometry"
    };
    let mut out = format!(
        "{n:>2}. {}  {}  [{}]  line {}\n",
        r.rule,
        r.title,
        r.id,
        line(src, c.start().into())
    );
    out.push_str(&format!("      {} ({what})\n", r.detail));
    for l in r.code.lines() {
        out.push_str(&format!("      │ {l}\n"));
    }
    out
}

/// One remedy as JSON. Offsets are bytes into the source.
fn to_json(src: &str, r: &Remedy) -> serde_json::Value {
    json!({
        "id": r.id,
        "rule": r.rule,
        "kind": r.kind,
        "body": r.body,
        "title": r.title,
        "detail": r.detail,
        "code": r.code,
        "geometry": r.geometry,
        "edits": r.edits.iter().map(|e| json!({
            "from": u32::from(e.range.start()),
            "to": u32::from(e.range.end()),
            "insert": e.insert,
        })).collect::<Vec<_>>(),
        "covers": r.covers.iter().map(|c| json!({
            "from": u32::from(c.start()),
            "to": u32::from(c.end()),
            "line": line(src, c.start().into()),
        })).collect::<Vec<_>>(),
    })
}
