//! The intent report as text, for `makeshift check` (spec §16.4).

use crate::{BodyReport, Derivation, Report, ReqStatus, Status};

/// Renders the report: per body its target, the material and settings with
/// their reasons, and a status per requirement.
pub fn render(r: &Report) -> String {
    let mut out = String::new();
    for b in &r.bodies {
        body(&mut out, b);
    }
    out
}

fn body(out: &mut String, b: &BodyReport) {
    let w = b
        .statuses()
        .iter()
        .map(|s| s.name.chars().count())
        .chain([8])
        .max()
        .unwrap_or(8)
        + 2;
    let row = |out: &mut String, head: &str, lines: &[String]| {
        for (i, l) in lines.iter().enumerate() {
            let h = if i == 0 { head } else { "" };
            out.push_str(&format!("  {h:<w$} {l}\n"));
        }
    };
    match &b.derivation {
        None => out.push_str(&format!("{}: no `make`\n", b.body)),
        Some(d) => {
            out.push_str(&format!("{} → {} ({})\n", b.body, d.process, d.source));
            derivation(out, d, &row);
        }
    }
    for s in b.statuses() {
        row(out, &s.name, &status_lines(s));
    }
}

fn derivation(out: &mut String, d: &Derivation, row: &dyn Fn(&mut String, &str, &[String])) {
    let mut lines = vec![match &d.material {
        Some(m) if m.overridden => format!(
            "{} (set by `material:`; {})",
            m.value,
            m.why.as_deref().unwrap_or("")
        ),
        Some(m) => format!("{} (derived)", m.value),
        None => "none: no material meets the hard requirements".into(),
    }];
    lines.extend(d.reasons.iter().cloned());
    if !d.also.is_empty() {
        lines.push(format!("also possible: {}", d.also.join(", ")));
    }
    row(out, "material", &lines);
    let settings: Vec<String> = d
        .settings
        .iter()
        .map(|c| {
            let mut s = format!("{} {}", c.name, c.value);
            match (&c.why, c.overridden) {
                (Some(w), true) => s.push_str(&format!(" (set; {w})")),
                (Some(w), false) => s.push_str(&format!(" ({w})")),
                (None, _) => {}
            }
            s
        })
        .collect();
    row(out, "settings", &[settings.join(", ")]);
}

fn status_lines(s: &ReqStatus) -> Vec<String> {
    let mut lines = Vec::new();
    let mut notes = s.notes.iter();
    let head = s.status.word();
    match notes.next() {
        Some(n) if s.status != Status::NotChecked || n != "no target" => {
            lines.push(format!("{head}: {n}"))
        }
        Some(_) => lines.push(format!("{head}: no target")),
        None => lines.push(head.to_string()),
    }
    lines.extend(notes.cloned());
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BodyReport, Cost, Fdm, Job, Overrides, Process, ReqKind, Requirement};

    #[test]
    fn renders_a_body() {
        let reqs = vec![Requirement {
            name: "cheap".into(),
            kind: ReqKind::Cost(Cost::Low),
            line: 3,
            links: vec![],
        }];
        let d = Fdm::default().derive(&Job {
            body: "block",
            requirements: &reqs,
            overrides: &Overrides::default(),
            volume: None,
        });
        let r = Report {
            bodies: vec![
                BodyReport {
                    body: "block".into(),
                    derivation: Some(d),
                    statuses: vec![],
                },
                BodyReport::unchecked("lid", &reqs),
            ],
        };
        let text = render(&r);
        assert!(
            text.starts_with("block → fdm (generic machine values)\n"),
            "{text}"
        );
        assert!(text.contains("  material   PLA (derived)\n"), "{text}");
        assert!(text.contains("cheap (cost low): PLA (cheapest)"), "{text}");
        assert!(
            text.contains("  cheap      met: PLA: the cheapest"),
            "{text}"
        );
        assert!(
            text.contains("lid: no `make`\n  cheap      not checked: no target\n"),
            "{text}"
        );
    }
}
