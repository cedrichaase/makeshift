//! Diagnostic rendering in the spec §14 style (codespan-reporting with
//! ASCII art: `-->`, `|`, `^^^`).

use codespan_reporting::diagnostic::{Diagnostic, Label, Severity};
use codespan_reporting::files::SimpleFile;
use codespan_reporting::term::termcolor::{ColorChoice, StandardStream};
use codespan_reporting::term::{self, Chars, Config};
use makeshift_syntax::SyntaxError;

use crate::check::Problem;

pub struct Reporter {
    color: bool,
    config: Config,
}

/// Converts a syntax error into a codespan diagnostic.
pub fn syntax_diagnostic(e: &SyntaxError) -> Diagnostic<()> {
    let mut label = Label::primary((), e.range);
    if let Some(l) = &e.label {
        label = label.with_message(l);
    }
    let mut d = Diagnostic::error()
        .with_message(&e.message)
        .with_labels(vec![label]);
    if let Some(h) = &e.help {
        d = d.with_notes(vec![format!("help: {h}")]);
    }
    d
}

fn problem_diagnostic(p: &Problem) -> Diagnostic<()> {
    let mut label = Label::primary((), p.range);
    if let Some(l) = &p.label {
        label = label.with_message(l);
    }
    let base = if p.is_error() {
        Diagnostic::error()
    } else {
        Diagnostic::new(Severity::Warning)
    };
    let mut labels = vec![label];
    if let Some((range, msg)) = &p.secondary {
        labels.push(Label::secondary((), *range).with_message(msg));
    }
    let mut d = base.with_message(&p.message).with_labels(labels);
    if let Some(h) = &p.help {
        d = d.with_notes(vec![format!("help: {h}")]);
    }
    d
}

pub fn config() -> Config {
    Config {
        chars: Chars::ascii(),
        ..Config::default()
    }
}

impl Reporter {
    pub fn new(color: bool) -> Self {
        Self {
            color,
            config: config(),
        }
    }

    fn emit(&mut self, name: &str, src: &str, d: &Diagnostic<()>) {
        let file = SimpleFile::new(name, src);
        let choice = if self.color {
            ColorChoice::Auto
        } else {
            ColorChoice::Never
        };
        let stream = StandardStream::stderr(choice);
        let mut lock = stream.lock();
        let _ = term::emit_to_write_style(&mut lock, &self.config, &file, d);
    }

    pub fn syntax_errors(&mut self, name: &str, src: &str, errors: &[SyntaxError]) {
        for e in errors {
            self.emit(name, src, &syntax_diagnostic(e));
        }
    }

    pub fn problems(&mut self, name: &str, src: &str, problems: &[Problem]) {
        for p in problems {
            self.emit(name, src, &problem_diagnostic(p));
        }
    }

    /// Evaluator diagnostics (§14). A diagnostic without a real span (for
    /// example a bad `-D` override) is printed without source context.
    pub fn eval_diagnostics(&mut self, name: &str, src: &str, ds: &[makeshift_eval::Diagnostic]) {
        for d in ds {
            if d.range.is_empty() && d.range.start() == 0.into() {
                let kind = if d.is_error() { "error" } else { "warning" };
                eprintln!("{kind}: {}", d.message);
                for n in &d.notes {
                    eprintln!("note: {n}");
                }
                if let Some(h) = &d.help {
                    eprintln!("help: {h}");
                }
                continue;
            }
            let mut label = Label::primary((), d.range);
            if let Some(l) = &d.label {
                label = label.with_message(l);
            }
            let mut labels = vec![label];
            for (r, m) in &d.secondary {
                labels.push(Label::secondary((), *r).with_message(m));
            }
            let base = if d.is_error() {
                Diagnostic::error()
            } else {
                Diagnostic::new(Severity::Warning)
            };
            let mut cd = base.with_message(&d.message).with_labels(labels);
            let mut notes: Vec<String> = d.notes.iter().map(|n| format!("note: {n}")).collect();
            if let Some(h) = &d.help {
                notes.push(format!("help: {h}"));
            }
            if !notes.is_empty() {
                cd = cd.with_notes(notes);
            }
            self.emit(name, src, &cd);
        }
    }

    pub fn plain_error(&mut self, msg: &str) {
        eprintln!("error: {msg}");
    }

    pub fn note(&mut self, msg: &str) {
        eprintln!("{msg}");
    }

    /// `fmt --check`: names the file and shows the first lines that differ.
    pub fn not_formatted(&mut self, name: &str, src: &str, formatted: &str) {
        eprintln!("{name}: not formatted");
        let want: Vec<&str> = formatted.lines().collect();
        let have: Vec<&str> = src.lines().collect();
        let mut shown = 0;
        for i in 0..want.len().max(have.len()) {
            let (h, w) = (have.get(i), want.get(i));
            if h != w {
                eprintln!("  line {}:", i + 1);
                if let Some(h) = h {
                    eprintln!("    - {h}");
                }
                if let Some(w) = w {
                    eprintln!("    + {w}");
                }
                shown += 1;
                if shown == 3 {
                    eprintln!("  ...");
                    break;
                }
            }
        }
    }
}
