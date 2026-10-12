//! `makeshift fmt --suggest-refs [--write] FILES...` (spec §8): proposes a
//! stable reference for every fragile pick. Unlike plain `fmt`, this
//! evaluates the file (with the OCCT kernel), since what a pick names is
//! only known after evaluation.

use makeshift_eval::suggest::{self, RefSuggestion};
use makeshift_eval::{Diagnostic, Options};
use makeshift_kernel::OcctKernel;

use crate::Input;
use crate::report::Reporter;

pub fn suggest_refs(files: &[Input], write: bool, reporter: &mut Reporter) -> Result<bool, String> {
    let mut ok = true;
    for input in files {
        let name = input.name();
        let src = match input.read() {
            Ok(s) => s,
            Err(e) => {
                reporter.plain_error(&e);
                ok = false;
                continue;
            }
        };
        let mut k = OcctKernel::new();
        let sugs = match suggest::suggest_refs(
            &mut k,
            &src,
            &Options {
                overrides: Vec::new(),
            },
        ) {
            Ok(s) => s,
            Err(f) => {
                reporter.eval_diagnostics(&name, &src, &f.diagnostics);
                reporter.note(&format!(
                    "{name}: no suggestions because it does not evaluate"
                ));
                ok = false;
                continue;
            }
        };
        let diags: Vec<Diagnostic> = sugs.iter().map(|s| diagnostic(&src, s)).collect();
        reporter.eval_diagnostics(&name, &src, &diags);
        let usable = sugs.iter().filter(|s| s.replacement.is_ok()).count();
        if write && usable > 0 {
            let edited = suggest::apply(&src, &sugs);
            let out = makeshift_fmt::format(&edited).map_err(|e| format!("{name}: {e}"))?;
            match input {
                Input::File(p) => {
                    std::fs::write(p, &out).map_err(|e| format!("{name}: {e}"))?;
                    reporter.note(&format!("{name}: replaced {usable} pick(s)"));
                }
                Input::Stdin => print!("{out}"),
            }
        } else {
            reporter.note(&format!(
                "{name}: {} pick(s), {usable} with a more stable reference",
                sugs.len()
            ));
        }
    }
    Ok(ok)
}

/// A suggestion as a warning on the pick, with the replacement as `help:`.
fn diagnostic(src: &str, s: &RefSuggestion) -> Diagnostic {
    let d = Diagnostic::warning(format!("fragile pick `{}`", s.pick), s.range);
    match &s.replacement {
        Ok(r) => {
            let mut help = format!(
                "replace it with `{}` ({})",
                r.reference,
                r.stability.as_str()
            );
            if let Some(b) = &r.binding {
                let line = src[..usize::from(b.at)].matches('\n').count() + 1;
                help.push_str(&format!(
                    " and bind the feature on line {line}: `{}…`",
                    b.text
                ));
            }
            d.with_label("a stable reference names the same geometry")
                .with_help(help)
        }
        Err(why) => d
            .with_label("no more stable reference")
            .with_help(why.clone()),
    }
}
