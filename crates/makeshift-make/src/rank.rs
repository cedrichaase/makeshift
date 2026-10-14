//! Derivation shared by the processes (spec §16.4): judging a material
//! against the hard requirements, ranking by the soft ones in written
//! order, and the report lines that explain it.

use crate::materials::{Material, Rating};
use crate::{
    Cost, Duty, Environment, FlexKind, ReqKind, ReqStatus, Requirement, Status, and_list, num,
};

/// The share of hard-requirement filters a material is judged against.
pub(crate) fn material_filter(k: &ReqKind) -> bool {
    matches!(
        k,
        ReqKind::Environment(_)
            | ReqKind::Temperature { .. }
            | ReqKind::Chemical(_)
            | ReqKind::Contact(_)
    )
}

/// Whether `m` meets a material requirement: `Ok` with a detail for the
/// report, or `Err` with why not.
pub(crate) fn judge(m: &Material, k: &ReqKind) -> Result<String, String> {
    let at_least = |r: Rating, what: &str| {
        if r >= Rating::Fair {
            Ok(format!("{what} {}", r.word()))
        } else {
            Err(format!("{what} {}", r.word()))
        }
    };
    match k {
        ReqKind::Environment(Environment::Indoor) => Ok("indoors, no material limit".into()),
        ReqKind::Environment(Environment::Outdoor) => {
            let uv = at_least(m.uv, "UV")?;
            let wet = at_least(m.moisture, "moisture")?;
            Ok(format!("{uv}, {wet}"))
        }
        ReqKind::Environment(e) => {
            let water = m.chemicals.get("water").copied().unwrap_or(Rating::None);
            let need = if *e == Environment::Submerged {
                Rating::Good
            } else {
                Rating::Fair
            };
            if m.moisture < Rating::Good {
                return Err(format!("moisture {}", m.moisture.word()));
            }
            if water < need {
                return Err(format!("water {}", water.word()));
            }
            Ok(format!(
                "moisture {}, water {}",
                m.moisture.word(),
                water.word()
            ))
        }
        ReqKind::Temperature { min, max } => {
            if let Some(max) = max
                && m.temp_max < *max
            {
                return Err(format!("rated to {}degC", num(m.temp_max)));
            }
            if let Some(min) = min
                && m.temp_min > *min
            {
                return Err(format!("brittle below {}degC", num(m.temp_min)));
            }
            Ok(format!("rated {}–{}degC", num(m.temp_min), num(m.temp_max)))
        }
        ReqKind::Chemical(c) => {
            let r = m.chemicals.get(c).copied().unwrap_or(Rating::None);
            at_least(r, c)
        }
        ReqKind::Contact(c) => {
            let what = c.replace('_', " ");
            if m.contact.iter().any(|x| x == c) {
                Ok(format!(
                    "the material permits {what} contact; makeshift can't certify a printed part"
                ))
            } else {
                Err(format!("not rated for {what} contact"))
            }
        }
        _ => Ok(String::new()),
    }
}

/// A soft requirement's score for a material (higher is better) and what
/// it prefers, for the report. `None`: it doesn't rank materials.
pub(crate) fn score(m: &Material, k: &ReqKind) -> Option<(i32, &'static str)> {
    let (s, t) = (m.stiffness as i32, m.toughness as i32);
    Some(match k {
        ReqKind::Cost(Cost::Low) => (-(m.cost as i32), "cheapest"),
        ReqKind::Flex(FlexKind::Hinge) => (t, "toughest"),
        ReqKind::Flex(_) => (t + s, "tough and stiff"),
        ReqKind::Load {
            duty: Duty::Static, ..
        } => (s, "stiffest"),
        ReqKind::Load { .. } => (t, "toughest"),
        _ => return None,
    })
}

pub(crate) fn names(ms: &[&Material]) -> Vec<String> {
    ms.iter().map(|m| m.name.clone()).collect()
}

/// `name (description)` for a requirement in the report, or just the
/// description when it is unbound.
pub(crate) fn label(r: &Requirement) -> String {
    let d = r.kind.describe();
    if r.name == d {
        d
    } else {
        format!("{} ({d})", r.name)
    }
}

pub(crate) fn links_note(r: &Requirement) -> Option<String> {
    if r.links.is_empty() {
        return None;
    }
    let l: Vec<String> = r
        .links
        .iter()
        .map(|l| format!("{} (line {})", l.what, l.line))
        .collect();
    Some(format!("addressed by: {}", l.join(", ")))
}

/// How a ranking requirement fared: chosen for it, or traded off against
/// one written before it (or a `material:` override).
pub(crate) fn ranking_note(
    r: &Requirement,
    reqs: &[Requirement],
    overridden: bool,
    picked: Option<&Material>,
    candidates: &[&Material],
) -> Option<String> {
    let m = picked?;
    let (mine, prefers) = score(m, &r.kind)?;
    let best = candidates
        .iter()
        .filter_map(|c| score(c, &r.kind).map(|s| s.0))
        .max()
        .unwrap_or(mine);
    if mine >= best {
        Some(format!("material ranked for it ({prefers})"))
    } else {
        let better: Vec<String> = candidates
            .iter()
            .filter(|c| score(c, &r.kind).is_some_and(|s| s.0 == best))
            .map(|c| c.name.clone())
            .collect();
        let by = if overridden {
            "`material:` on the `make` line".to_string()
        } else {
            // the first ranking requirement written before this one
            reqs.iter()
                .take_while(|o| !std::ptr::eq(*o, r))
                .find(|o| score(m, &o.kind).is_some())
                .map(|o| format!("`{}`, written before it,", o.name))
                .unwrap_or_else(|| "the table order".into())
        };
        Some(format!(
            "traded off: {} would be {prefers}; {by} chose {}",
            and_list(&better),
            m.name
        ))
    }
}

/// How a process names what it chooses: `material` for FDM, `stock` for
/// the laser.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Noun {
    /// The `make` label that overrides it, and the report row.
    pub label: &'static str,
    /// In sentences: `FDM material`, `stock`.
    pub what: &'static str,
}

/// The outcome of filter-then-rank.
pub(crate) struct Selection<'m> {
    /// What meets the hard requirements, in table order.
    pub candidates: Vec<&'m Material>,
    /// The derived choice, before any override.
    pub derived: Option<&'m Material>,
    /// The choice: the override, else the derived one.
    pub picked: Option<&'m Material>,
    pub overridden: bool,
    pub reasons: Vec<String>,
    pub also: Vec<String>,
}

/// Filters `available` by the hard material requirements, then narrows by
/// the soft ones in written order (§16.4). `reasons` are lines that come
/// after the hard ones (what the machine can't do). `chosen` is the
/// override, if any.
pub(crate) fn select<'m>(
    available: &[&'m Material],
    reqs: &[Requirement],
    mut reasons: Vec<String>,
    chosen: Option<&'m Material>,
    noun: Noun,
) -> Selection<'m> {
    let mut candidates: Vec<&Material> = available.to_vec();
    let mut hard_lines = Vec::new();
    for r in reqs.iter().filter(|r| material_filter(&r.kind)) {
        let out: Vec<String> = available
            .iter()
            .filter_map(|m| judge(m, &r.kind).err().map(|e| format!("{} ({e})", m.name)))
            .collect();
        candidates.retain(|m| judge(m, &r.kind).is_ok());
        hard_lines.push(if out.is_empty() {
            format!("{}: every {} passes", label(r), noun.label)
        } else {
            format!("{}: excludes {}", label(r), out.join(", "))
        });
    }
    reasons.splice(0..0, hard_lines);

    let mut narrowed = candidates.clone();
    for r in reqs {
        // only a choice between several candidates is worth a line
        if narrowed.len() < 2 {
            break;
        }
        let Some((_, prefers)) = narrowed.first().and_then(|m| score(m, &r.kind)) else {
            continue;
        };
        let best = narrowed
            .iter()
            .map(|m| score(m, &r.kind).expect("score").0)
            .max()
            .expect("candidates");
        narrowed.retain(|m| score(m, &r.kind).expect("score").0 == best);
        reasons.push(format!(
            "{}: {} ({prefers})",
            label(r),
            and_list(&names(&narrowed))
        ));
    }
    let derived = narrowed.first().copied();
    let picked = chosen.or(derived);
    let also = candidates
        .iter()
        .filter(|m| picked.is_none_or(|p| p.id != m.id))
        .map(|m| m.name.clone())
        .collect();
    Selection {
        candidates,
        derived,
        picked,
        overridden: chosen.is_some(),
        reasons,
        also,
    }
}

impl Selection<'_> {
    /// The report's choice line.
    pub fn choice(&self, noun: Noun) -> Option<crate::Choice> {
        self.picked.map(|m| crate::Choice {
            name: noun.label,
            value: m.name.clone(),
            overridden: self.overridden,
            why: self.overridden.then(|| match self.derived {
                Some(d) => format!("derived: {}", d.name),
                None => "nothing meets the hard requirements".into(),
            }),
        })
    }

    /// The status of a hard material requirement (`environment`,
    /// `temperature`, `chemical`, `contact`).
    pub fn material_status(
        &self,
        r: &Requirement,
        reqs: &[Requirement],
        available: &[&Material],
        noun: Noun,
        notes: &mut Vec<String>,
    ) -> Status {
        match self.picked {
            Some(m) => match judge(m, &r.kind) {
                Ok(d) => {
                    notes.push(format!("{}: {d}", m.name));
                    Status::Met
                }
                Err(e) => {
                    notes.push(format!("{}: {e}", m.name));
                    if self.overridden {
                        notes.push(format!(
                            "the {} is set by `{}:` on the `make` line",
                            noun.label, noun.label
                        ));
                    }
                    Status::Violated
                }
            },
            None => {
                if available.iter().any(|m| judge(m, &r.kind).is_ok()) {
                    let others: Vec<String> = reqs
                        .iter()
                        .filter(|o| material_filter(&o.kind))
                        .filter(|o| o.line != r.line || o.name != r.name)
                        .map(|o| o.name.clone())
                        .collect();
                    if others.is_empty() {
                        notes.push(format!(
                            "no {} this target has meets it and fits the part",
                            noun.what
                        ));
                    } else {
                        notes.push(format!(
                            "no {} this target has meets it together with {}",
                            noun.what,
                            and_list(&others)
                        ));
                    }
                } else {
                    notes.push(format!("no {} this target has meets it", noun.what));
                }
                Status::Violated
            }
        }
    }

    /// The status of `cost low`.
    pub fn cost_status(
        &self,
        r: &Requirement,
        reqs: &[Requirement],
        noun: Noun,
        notes: &mut Vec<String>,
    ) -> Status {
        match ranking_note(r, reqs, self.overridden, self.picked, &self.candidates) {
            Some(n) if n.starts_with("traded") => {
                notes.push(n);
                Status::TradedOff
            }
            _ => {
                if let Some(m) = self.picked {
                    notes.push(format!(
                        "{}: the cheapest {} that meets the hard requirements",
                        m.name, noun.label
                    ));
                }
                Status::Met
            }
        }
    }

    /// A ranking note for a load or flex.
    pub fn ranking(&self, r: &Requirement, reqs: &[Requirement]) -> Option<String> {
        ranking_note(r, reqs, self.overridden, self.picked, &self.candidates)
    }
}

/// `accuracy`: met when the target holds the tolerance.
pub(crate) fn accuracy_status(tol: f64, holds: f64, notes: &mut Vec<String>) -> Status {
    if tol + 1e-9 >= holds {
        notes.push(format!("this target holds ±{}mm in xy", num(holds)));
        Status::Met
    } else {
        notes.push(format!(
            "this target holds ±{}mm in xy; required ±{}mm",
            num(holds),
            num(tol)
        ));
        notes.push("options: relax `tol:`, or a more accurate target".into());
        Status::Violated
    }
}

/// The finished status line of a requirement.
pub(crate) fn finish(r: &Requirement, status: Status, mut notes: Vec<String>) -> ReqStatus {
    let status = if status == Status::Unverified
        && matches!(r.kind, ReqKind::Flex(_))
        && notes.iter().any(|n| n.starts_with("traded"))
    {
        Status::TradedOff
    } else {
        status
    };
    notes.extend(links_note(r));
    ReqStatus {
        name: r.name.clone(),
        line: r.line,
        status,
        notes,
    }
}
