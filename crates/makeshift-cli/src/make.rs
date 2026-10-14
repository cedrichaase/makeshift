//! `makeshift make FILE [--pin] [--out-dir DIR] [-D name=value]...` (spec
//! §16.7): writes the files of the file's `make` statements (not its
//! exports), or with `--pin` writes each `make`'s derived choices into it
//! as explicit labels, so a new material table or profile can't change
//! them.

use std::path::PathBuf;

use makeshift_eval::Options;
use makeshift_kernel::OcctKernel;

use crate::report::Reporter;

pub fn make(args: &[String], reporter: &mut Reporter) -> Result<bool, String> {
    if !args.iter().any(|a| a == "--pin") {
        return crate::render::run(args, reporter, true);
    }
    let mut file = None;
    let mut overrides = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--pin" => {}
            "-D" => {
                let kv = it.next().ok_or("`-D` needs a value")?;
                overrides.push(crate::render::split_define(kv)?);
            }
            s if s.starts_with("-D") && s.len() > 2 => {
                overrides.push(crate::render::split_define(&s[2..])?)
            }
            s if s.starts_with('-') => return Err(format!("unknown option `{s}` with `--pin`")),
            s => {
                if file.is_some() {
                    return Err("`make` takes one file".into());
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
    let (text, pinned) = match makeshift_eval::pin::pin(&mut k, &src, &opts) {
        Ok(r) => r,
        Err(e) => {
            reporter.note(&format!("{name}: nothing pinned: {e}"));
            return Ok(false);
        }
    };
    if pinned.is_empty() {
        reporter.note(&format!(
            "{name}: nothing to pin (no `make`, or every choice is set)"
        ));
        return Ok(true);
    }
    std::fs::write(&path, &text).map_err(|e| format!("{name}: {e}"))?;
    for p in &pinned {
        let labels: Vec<String> = p.labels.iter().map(|(l, v)| format!("{l}: {v}")).collect();
        reporter.note(&format!(
            "{name}:{}: pinned `make {}`: {}",
            p.line,
            p.body,
            labels.join(" ")
        ));
    }
    Ok(true)
}
