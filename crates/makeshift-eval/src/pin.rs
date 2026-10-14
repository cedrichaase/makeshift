//! `makeshift make --pin` (spec §16.7): writes each `make`'s derived
//! choices into the statement as explicit labels (`material: petg
//! perimeters: 3 …`), so that a new material table or profile can't change
//! them. The rewrite is formatted and evaluated before it is returned, and
//! must derive the same choices.

use makeshift_kernel::Kernel;
use makeshift_make::Derivation;

use crate::intent::{Edit, apply_edits, shifted_ranges};
use crate::{Options, Outcome};

/// One pinned `make`.
#[derive(Clone, Debug, PartialEq)]
pub struct Pinned {
    pub body: String,
    /// 1-based line of the `make`.
    pub line: u32,
    /// The labels written, as source text: `("material", "petg")`.
    pub labels: Vec<(&'static str, String)>,
}

/// The source with every `make` pinned, and what was pinned. A `make`
/// whose derivation chose no material or stock pins only its settings.
/// Fails if the source doesn't evaluate, or (a bug) if the pinned source
/// derives something else.
pub fn pin(k: &mut dyn Kernel, src: &str, opts: &Options) -> Result<(String, Vec<Pinned>), String> {
    let before = crate::evaluate(k, src, opts).map_err(|f| describe(&f.diagnostics))?;
    let mut edits = Vec::new();
    let mut pinned = Vec::new();
    for m in &before.makes {
        let body = &before.bodies[m.body].name;
        let Some(d) = derivation(&before, body) else {
            continue;
        };
        if d.pins.is_empty() {
            continue;
        }
        let text: String = d.pins.iter().map(|(l, v)| format!(" {l}: {v}")).collect();
        edits.push(Edit {
            range: makeshift_syntax::TextRange::empty(m.range.end()),
            insert: text,
        });
        pinned.push(Pinned {
            body: body.clone(),
            line: src[..usize::from(m.range.start())].matches('\n').count() as u32 + 1,
            labels: d.pins.clone(),
        });
    }
    if edits.is_empty() {
        return Ok((src.to_string(), pinned));
    }
    edits.sort_by_key(|e| e.range.start());
    let raw = apply_edits(src, &edits);
    let text = makeshift_fmt::format_ranges_text(&raw, &shifted_ranges(&edits))
        .map_err(|e| format!("the pinned source doesn't format: {e:?}"))?;
    let after = crate::evaluate(k, &text, opts).map_err(|f| {
        format!(
            "the pinned source doesn't evaluate: {}",
            describe(&f.diagnostics)
        )
    })?;
    for p in &pinned {
        let (a, b) = (derivation(&before, &p.body), derivation(&after, &p.body));
        let same = match (a, b) {
            (Some(a), Some(b)) => {
                a.material.as_ref().map(|m| &m.value) == b.material.as_ref().map(|m| &m.value)
                    && a.slicer == b.slicer
                    && a.settings
                        .iter()
                        .map(|s| (s.name, &s.value))
                        .eq(b.settings.iter().map(|s| (s.name, &s.value)))
                    && b.pins.is_empty()
            }
            _ => false,
        };
        if !same {
            return Err(format!(
                "pinning `make {}` (line {}) would change what it derives; nothing was written",
                p.body, p.line
            ));
        }
    }
    Ok((text, pinned))
}

fn derivation<'o>(o: &'o Outcome, body: &str) -> Option<&'o Derivation> {
    o.intent
        .bodies
        .iter()
        .find(|b| b.body == body)
        .and_then(|b| b.derivation.as_ref())
}

fn describe(ds: &[crate::Diagnostic]) -> String {
    ds.iter()
        .find(|d| d.is_error())
        .map_or_else(|| "it has errors".into(), |d| d.message.clone())
}
