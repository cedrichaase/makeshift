//! `makeshift intents FILE [--near] [--json] [--top N] [--apply ID] [-D name=value]...`
//! (ADR 0003): what the author probably meant by the file's literals, as
//! ranked one-edit rewrites, each verified by evaluation with the OCCT
//! kernel. `--apply ID` writes one of them into the file.

use std::path::PathBuf;

use makeshift_eval::Options;
use makeshift_eval::intent::{self, Class, Intent, IntentOptions};
use makeshift_kernel::OcctKernel;
use serde_json::json;

use crate::report::Reporter;

pub fn intents(args: &[String], reporter: &mut Reporter) -> Result<bool, String> {
    let mut file = None;
    let mut near = false;
    let mut as_json = false;
    let mut top = None;
    let mut apply = None;
    let mut reference = false;
    let mut overrides = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |flag: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("`{flag}` needs a value"))
        };
        match a.as_str() {
            "--near" => near = true,
            "--reference" => reference = true,
            "--json" => as_json = true,
            "--top" => {
                top = Some(
                    value(a)?
                        .parse::<usize>()
                        .map_err(|_| "`--top` takes a number".to_string())?,
                )
            }
            "--apply" => apply = Some(value(a)?),
            "-D" => overrides.push(crate::render::split_define(&value(a)?)?),
            s if s.starts_with("-D") && s.len() > 2 => {
                overrides.push(crate::render::split_define(&s[2..])?)
            }
            s if s.starts_with('-') => return Err(format!("unknown option `{s}`")),
            s => {
                if file.is_some() {
                    return Err("`intents` takes one file".into());
                }
                file = Some(PathBuf::from(s));
            }
        }
    }
    let Some(path) = file else {
        return Err("no input file".into());
    };
    if reference {
        if near {
            return Err("`--near` and `--reference` don't go together".into());
        }
        return crate::intents_ref::intents_reference(
            &path, as_json, top, apply, overrides, reporter,
        );
    }
    let name = path.display().to_string();
    let src = std::fs::read_to_string(&path).map_err(|e| format!("{name}: {e}"))?;
    let opts = Options {
        overrides,
        base_dir: Some(crate::base_dir(&path)),
        profile_dir: crate::user_profiles(),
        ..Default::default()
    };
    let io = IntentOptions {
        // `--apply` finds near misses too, so their ids work
        near_misses: near || apply.is_some(),
        ..Default::default()
    };
    let mut k = OcctKernel::new();
    let mut found = match intent::intents(&mut k, &src, &opts, &io) {
        Ok(f) => f,
        Err(f) => {
            reporter.eval_diagnostics(&name, &src, &f.diagnostics);
            reporter.note(&format!("{name}: no intents because it does not evaluate"));
            return Ok(false);
        }
    };
    if let Some(id) = apply {
        let Some(i) = found.iter().find(|i| i.id == id) else {
            let ids: Vec<&str> = found.iter().map(|i| i.id.as_str()).collect();
            return Err(format!(
                "{name}: no intent `{id}` (found: {})",
                if ids.is_empty() {
                    "none".into()
                } else {
                    ids.join(", ")
                }
            ));
        };
        std::fs::write(&path, intent::apply(&src, i)).map_err(|e| format!("{name}: {e}"))?;
        reporter.note(&format!("{name}: applied {} ({})", i.id, i.title));
        return Ok(true);
    }
    if let Some(n) = top {
        found.truncate(n);
    }
    if as_json {
        let list: Vec<_> = found.iter().map(|i| to_json(&src, i)).collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&list).map_err(|e| e.to_string())?
        );
        return Ok(true);
    }
    if found.is_empty() {
        reporter.note(&format!(
            "{name}: no intents{}",
            if near {
                ""
            } else {
                " (--near also looks for shapes drawn by eye)"
            }
        ));
        return Ok(true);
    }
    for (n, i) in found.iter().enumerate() {
        let alternatives =
            i.group.is_some() && found.iter().filter(|j| j.group == i.group).count() > 1;
        println!("{}", describe(n + 1, &src, i, alternatives));
    }
    reporter.note(&format!(
        "{name}: {} intent(s); apply one with `makeshift intents {name} --apply ID`",
        found.len()
    ));
    Ok(true)
}

fn line(src: &str, at: u32) -> usize {
    src[..at as usize].matches('\n').count() + 1
}

/// One intent for the terminal.
fn describe(n: usize, src: &str, i: &Intent, alternatives: bool) -> String {
    let what = match i.class {
        Class::Exact | Class::WithinReference => "same shape".to_string(),
        Class::NearMiss => {
            let mut s = "changes shape".to_string();
            if let Some(m) = i.moved {
                s.push_str(&format!(", moves ≤ {m:.2} mm"));
            }
            if let Some(v) = i.volume_change {
                s.push_str(&format!(", volume {v:+.0} mm³"));
            }
            s
        }
    };
    let c = i.covers[0];
    let (a, b) = (line(src, c.start().into()), line(src, c.end().into()));
    let lines = if a == b {
        format!("line {a}")
    } else {
        format!("lines {a}–{b}")
    };
    let mut out = format!("{n:>2}. {:.2}  {}  [{}]  {lines}\n", i.score, i.title, i.id);
    out.push_str(&format!("      {} ({what})\n", i.detail));
    for l in i.code.lines() {
        out.push_str(&format!("      │ {l}\n"));
    }
    if alternatives && let Some(g) = &i.group {
        out.push_str(&format!(
            "      alternatives: the other {g} intents (accept one)\n"
        ));
    }
    out
}

/// One intent as JSON. Offsets are bytes into the source.
fn to_json(src: &str, i: &Intent) -> serde_json::Value {
    let range = |r: makeshift_eval::intent::Edit| {
        json!({
            "from": u32::from(r.range.start()),
            "to": u32::from(r.range.end()),
            "insert": r.insert,
        })
    };
    json!({
        "id": i.id,
        "kind": i.kind,
        "class": i.class.as_str(),
        "score": i.score,
        "title": i.title,
        "detail": i.detail,
        "code": i.code,
        "edits": i.edits.iter().cloned().map(range).collect::<Vec<_>>(),
        "covers": i.covers.iter().map(|c| json!({
            "from": u32::from(c.start()),
            "to": u32::from(c.end()),
            "line": line(src, c.start().into()),
        })).collect::<Vec<_>>(),
        "group": i.group,
        "moved": i.moved,
        "volume_change": i.volume_change,
    })
}
