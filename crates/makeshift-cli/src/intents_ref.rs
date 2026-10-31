//! `makeshift intents --reference FILE [--json] [--top N] [--apply ID|all]
//! [-D name=value]...` (concept `docs/design/reverse-engineering.md`
//! §3.14, T17): cleanup rewrites for reverse-engineered text
//! ([`makeshift_eval::cleanup`]), each verified against the file's
//! `reference` statements.
//!
//! A candidate is offered when
//! - it keeps every body identical (class `exact`, as ADR 0003), or
//! - it may change geometry (`round-within-tol`, a `derived` expression a
//!   little off, `symmetric`), every changed body has a `reference`
//!   statement, and at each of them the max deviation both ways stays
//!   within `tol:` and rises by at most half of it (class
//!   `within-reference`). A body already over its `tol:` gets only exact
//!   rewrites: its max deviation can't see a change elsewhere.
//!
//! Work is bounded: at most [`MAX_CANDIDATES`] candidates per run, each one
//! evaluation through a memo kernel and, when the geometry changed, one
//! deviation per affected statement. `--apply all` applies the best
//! verified candidate, detects again and repeats, at most [`MAX_ROUNDS`]
//! times, skipping candidates that failed before.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use makeshift_eval::cleanup::{self, Candidate};
use makeshift_eval::intent::{self, Class, Intent, Signature};
use makeshift_eval::{Options, Outcome, evaluate};
use makeshift_kernel::{MemoKernel, OcctKernel};
use serde_json::json;

use crate::compare::{self, Overrides, Want};
use crate::reference::{CliError, Loaded, Select, ShiftModel};
use crate::report::Reporter;

/// Candidates verified per run.
pub const MAX_CANDIDATES: usize = 40;
/// Rounds of `--apply all`.
pub const MAX_ROUNDS: usize = 60;

/// One `reference` statement's deviation.
#[derive(Clone, Debug)]
pub struct RefCheck {
    pub line: u32,
    pub body: String,
    pub tol: f64,
    pub max: f64,
    /// The max deviation before the rewrite.
    pub before: f64,
}

/// A verified cleanup.
pub struct Found {
    pub intent: Intent,
    pub checks: Vec<RefCheck>,
}

/// What a run found, besides the intents.
pub struct Run {
    pub found: Vec<Found>,
    pub base: Vec<RefCheck>,
    /// Candidates that did not verify, with why.
    pub rejected: Vec<(String, String)>,
}

struct Verifier<'a> {
    kernel: MemoKernel<OcctKernel>,
    path: &'a Path,
    name: String,
    opts: Options,
    refs: BTreeMap<PathBuf, Loaded>,
    overrides: Vec<(String, String)>,
}

impl Verifier<'_> {
    fn eval(&mut self, src: &str) -> Result<Outcome, makeshift_eval::Failure> {
        let o = evaluate(&mut self.kernel, src, &self.opts);
        self.kernel.finish();
        o
    }

    /// The max deviation of each `reference` statement of `outcome` whose
    /// body is in `bodies` (all with `None`).
    fn deviations(
        &mut self,
        src: &str,
        outcome: Outcome,
        bodies: Option<&[String]>,
        reporter: &mut Reporter,
    ) -> Result<Vec<RefCheck>, String> {
        let decls = outcome.references.clone();
        let m = Loaded {
            name: self.name.clone(),
            header: None,
            total: 0,
            warnings: Vec::new(),
            items: Vec::new(),
            shift: Some(ShiftModel {
                src: src.to_string(),
                outcome,
            }),
        };
        let none = Overrides {
            reference: None,
            ref_sel: Select::default(),
            frame: None,
            move_by: None,
            tol: None,
        };
        let want = Want {
            deviation: true,
            ..Default::default()
        };
        let mut out = Vec::new();
        for (i, d) in decls.iter().enumerate() {
            if bodies.is_some_and(|b| !b.contains(&d.body_name)) {
                continue;
            }
            if !d.path.as_ref().is_some_and(|p| p.exists()) {
                return Err(format!(
                    "line {}: reference file \"{}\" not found",
                    d.line, d.file
                ));
            }
            let job = compare::statement_job(i, d, &none);
            let o = compare::run_job(
                self.kernel.inner_mut(),
                &m,
                self.path,
                job,
                &want,
                &mut self.refs,
                &self.overrides,
                reporter,
            )
            .map_err(|e| match e {
                CliError::Io(m) | CliError::Usage(m) => m,
                CliError::Failed => "the comparison failed".into(),
            })?;
            let max = o.deviation.as_ref().map_or(0.0, |d| {
                d.model_to_ref.counted_max.max(d.ref_to_model.counted_max)
            });
            out.push(RefCheck {
                line: d.line,
                body: d.body_name.clone(),
                tol: d.tol,
                max,
                before: max,
            });
        }
        Ok(out)
    }

    /// The base: its signature and deviations, and the candidates.
    fn base(
        &mut self,
        src: &str,
        reporter: &mut Reporter,
    ) -> Result<(Signature, Vec<RefCheck>, Vec<Candidate>), Vec<makeshift_eval::Diagnostic>> {
        let o = self.eval(src).map_err(|f| f.diagnostics)?;
        let sig = intent::signature(&self.kernel, &o).map_err(|e| vec![plain(e)])?;
        let cands = cleanup::candidates(src, &o, MAX_CANDIDATES);
        let base = self
            .deviations(src, o, None, reporter)
            .map_err(|e| vec![plain(e)])?;
        Ok((sig, base, cands))
    }

    /// Verify one candidate: the intent and its checks, or why not.
    fn verify(
        &mut self,
        src: &str,
        sig: &Signature,
        base: &[RefCheck],
        c: &Candidate,
        reporter: &mut Reporter,
    ) -> Result<Found, String> {
        let text = cleanup::prepare(src, c).ok_or("the rewrite does not format")?;
        let o = self.eval(&text).map_err(|f| {
            if std::env::var_os("MAKESHIFT_DEBUG_INTENTS").is_some() {
                eprintln!("{text}\n{:?}", f.diagnostics);
            }
            "the rewritten file does not evaluate".to_string()
        })?;
        let after = intent::signature(&self.kernel, &o)?;
        if intent::identical(sig, &after) {
            return Ok(Found {
                intent: cleanup::finish(src, &text, c, Class::Exact),
                checks: Vec::new(),
            });
        }
        if c.exact_only {
            return Err("the geometry changed".into());
        }
        let changed = intent::changed_bodies(sig, &after).ok_or("the bodies changed")?;
        for b in &changed {
            match base.iter().find(|r| &r.body == b) {
                None => return Err(format!("body `{b}` changed and has no reference")),
                Some(r) if r.before > r.tol => {
                    return Err(format!(
                        "body `{b}` changed and is already over its tol ({:.3} > {:.3} mm)",
                        r.before, r.tol
                    ));
                }
                Some(_) => {}
            }
        }
        let mut checks = self.deviations(&text, o, Some(&changed), reporter)?;
        for ch in &mut checks {
            // the base statement of the same body (lines may have moved)
            let b = base
                .iter()
                .filter(|r| r.body == ch.body)
                .min_by_key(|r| r.line.abs_diff(ch.line))
                .map_or(0.0, |r| r.before);
            ch.before = b;
            if ch.max > ch.tol || ch.max > b + ch.tol / 2.0 {
                return Err(format!(
                    "`{}` would deviate {:.3} mm (was {:.3}, tol {:.3})",
                    ch.body, ch.max, b, ch.tol
                ));
            }
        }
        Ok(Found {
            intent: cleanup::finish(src, &text, c, Class::WithinReference),
            checks,
        })
    }
}

fn plain(msg: String) -> makeshift_eval::Diagnostic {
    makeshift_eval::Diagnostic::error(
        msg,
        makeshift_syntax::TextRange::empty(makeshift_syntax::TextSize::from(0)),
    )
}

/// Every verified candidate of `src`, best first.
fn run(
    v: &mut Verifier,
    src: &str,
    reporter: &mut Reporter,
) -> Result<Run, Vec<makeshift_eval::Diagnostic>> {
    let (sig, base, cands) = v.base(src, reporter)?;
    let mut found: Vec<Found> = Vec::new();
    let mut rejected = Vec::new();
    for c in &cands {
        match v.verify(src, &sig, &base, c, reporter) {
            Ok(mut f) => {
                let id = f.intent.id.clone();
                let mut n = 1;
                while found.iter().any(|o| o.intent.id == f.intent.id) {
                    n += 1;
                    f.intent.id = format!("{id}-{n}");
                }
                found.push(f);
            }
            Err(why) => rejected.push((format!("{} {}", c.kind, c.title), why)),
        }
    }
    Ok(Run {
        found,
        base,
        rejected,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn intents_reference(
    path: &Path,
    as_json: bool,
    top: Option<usize>,
    apply: Option<String>,
    overrides: Vec<(String, String)>,
    reporter: &mut Reporter,
) -> Result<bool, String> {
    let name = path.display().to_string();
    let src = std::fs::read_to_string(path).map_err(|e| format!("{name}: {e}"))?;
    let opts = Options {
        overrides: overrides.clone(),
        base_dir: Some(crate::base_dir(path)),
        profile_dir: crate::user_profiles(),
        ..Default::default()
    };
    // a mesh kept on a cached shape would change the next signature
    let mut occt = OcctKernel::new();
    occt.set_keep_meshes(false);
    let mut v = Verifier {
        kernel: MemoKernel::new(occt),
        path,
        name: name.clone(),
        opts,
        refs: BTreeMap::new(),
        overrides,
    };
    if apply.as_deref() == Some("all") {
        return apply_all(&mut v, &name, src, reporter);
    }
    let r = match run(&mut v, &src, reporter) {
        Ok(r) => r,
        Err(ds) => {
            reporter.eval_diagnostics(&name, &src, &ds);
            reporter.note(&format!("{name}: no intents because it does not evaluate"));
            return Ok(false);
        }
    };
    if let Some(id) = apply {
        let Some(f) = r.found.iter().find(|f| f.intent.id == id) else {
            let ids: Vec<&str> = r.found.iter().map(|f| f.intent.id.as_str()).collect();
            return Err(format!(
                "{name}: no intent `{id}` (found: {})",
                if ids.is_empty() {
                    "none".into()
                } else {
                    ids.join(", ")
                }
            ));
        };
        std::fs::write(path, intent::apply(&src, &f.intent)).map_err(|e| format!("{name}: {e}"))?;
        reporter.note(&format!(
            "{name}: applied {} ({})",
            f.intent.id, f.intent.title
        ));
        return Ok(true);
    }
    let mut found = r.found;
    if let Some(n) = top {
        found.truncate(n);
    }
    if as_json {
        println!(
            "{}",
            serde_json::to_string_pretty(&to_json(&name, &src, &r.base, &found, &r.rejected))
                .map_err(|e| e.to_string())?
        );
        return Ok(true);
    }
    for b in &r.base {
        reporter.note(&format!(
            "{name}:{}: `{}` max deviation {:.3} mm (tol {:.3} mm){}",
            b.line,
            b.body,
            b.max,
            b.tol,
            if b.max > b.tol {
                ": over tol, so only rewrites that keep its geometry are offered"
            } else {
                ""
            }
        ));
    }
    if r.base.is_empty() {
        reporter.note(&format!(
            "{name}: no `reference` statement: only rewrites that keep the geometry are offered"
        ));
    }
    if found.is_empty() {
        reporter.note(&format!("{name}: no cleanup intents"));
        return Ok(true);
    }
    for (n, f) in found.iter().enumerate() {
        println!("{}", describe(n + 1, &src, f));
    }
    reporter.note(&format!(
        "{name}: {} intent(s); apply one with `makeshift intents --reference {name} --apply ID` (or `--apply all`)",
        found.len()
    ));
    Ok(true)
}

/// Apply the best verified candidate, detect again, repeat.
fn apply_all(
    v: &mut Verifier,
    name: &str,
    mut src: String,
    reporter: &mut Reporter,
) -> Result<bool, String> {
    let mut failed: BTreeSet<String> = BTreeSet::new();
    let mut applied = 0;
    for _ in 0..MAX_ROUNDS {
        let (sig, base, cands) = match v.base(&src, reporter) {
            Ok(b) => b,
            Err(ds) => {
                reporter.eval_diagnostics(name, &src, &ds);
                return Ok(false);
            }
        };
        let mut next = None;
        for c in &cands {
            let key = format!("{} {} {}", c.kind, c.title, c.detail);
            if failed.contains(&key) {
                continue;
            }
            match v.verify(&src, &sig, &base, c, reporter) {
                Ok(f) => {
                    next = Some(f);
                    break;
                }
                Err(_) => {
                    failed.insert(key);
                }
            }
        }
        let Some(f) = next else { break };
        println!("applied {} ({})", f.intent.id, f.intent.title);
        src = intent::apply(&src, &f.intent);
        applied += 1;
    }
    std::fs::write(v.path, &src).map_err(|e| format!("{name}: {e}"))?;
    reporter.note(&format!("{name}: applied {applied} intent(s)"));
    Ok(true)
}

fn line(src: &str, at: u32) -> usize {
    src[..at as usize].matches('\n').count() + 1
}

fn describe(n: usize, src: &str, f: &Found) -> String {
    let i = &f.intent;
    let what = match i.class {
        Class::WithinReference => {
            let parts: Vec<String> = f
                .checks
                .iter()
                .map(|c| {
                    format!(
                        "`{}` max {:.3} mm, was {:.3}, tol {:.3}",
                        c.body, c.max, c.before, c.tol
                    )
                })
                .collect();
            format!("within reference: {}", parts.join("; "))
        }
        _ => "same shape".into(),
    };
    let c = i.covers[0];
    let mut out = format!(
        "{n:>2}. {:.2}  {}  [{}]  line {}\n",
        i.score,
        i.title,
        i.id,
        line(src, c.start().into())
    );
    out.push_str(&format!("      {} ({what})\n", i.detail));
    for l in i.code.lines() {
        out.push_str(&format!("      │ {l}\n"));
    }
    out
}

fn r3(v: f64) -> f64 {
    let r = (v * 1000.0).round() / 1000.0;
    if r == 0.0 { 0.0 } else { r }
}

fn to_json(
    name: &str,
    src: &str,
    base: &[RefCheck],
    found: &[Found],
    rejected: &[(String, String)],
) -> serde_json::Value {
    let check = |c: &RefCheck| {
        json!({
            "line": c.line,
            "body": c.body,
            "tol": r3(c.tol),
            "max_deviation": r3(c.max),
            "before": r3(c.before),
        })
    };
    json!({
        "schema": "makeshift.intents-reference/1",
        "file": name,
        "references": base.iter().map(|b| json!({
            "line": b.line,
            "body": b.body,
            "tol": r3(b.tol),
            "max_deviation": r3(b.max),
            "within": b.max <= b.tol,
        })).collect::<Vec<_>>(),
        "intents": found.iter().map(|f| {
            let i = &f.intent;
            json!({
                "id": i.id,
                "kind": i.kind,
                "class": i.class.as_str(),
                "score": i.score,
                "title": i.title,
                "detail": i.detail,
                "code": i.code,
                "edits": i.edits.iter().map(|e| json!({
                    "from": u32::from(e.range.start()),
                    "to": u32::from(e.range.end()),
                    "insert": e.insert,
                })).collect::<Vec<_>>(),
                "covers": i.covers.iter().map(|c| json!({
                    "from": u32::from(c.start()),
                    "to": u32::from(c.end()),
                    "line": line(src, c.start().into()),
                })).collect::<Vec<_>>(),
                "group": i.group,
                "checks": f.checks.iter().map(check).collect::<Vec<_>>(),
            })
        }).collect::<Vec<_>>(),
        "not_offered": rejected.iter().map(|(what, why)| json!({
            "what": what,
            "why": why,
        })).collect::<Vec<_>>(),
    })
}
