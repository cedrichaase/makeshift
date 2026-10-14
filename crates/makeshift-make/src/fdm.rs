//! FDM printing: the first process (phase 1 of the note).
//!
//! Derivation is filter-then-rank (§4 of the note): the bundled materials
//! the target can print are filtered by the hard requirements, then the
//! soft ones narrow what is left in the order they are written, then the
//! table order breaks ties. Settings follow from `load` and `finish`.

use crate::materials::{self, Material, Rating};
use crate::{
    Choice, Cost, Derivation, Duty, Environment, Finish, FlexKind, Job, Process, Quantity, ReqKind,
    ReqStatus, Requirement, Status, and_list, num,
};

/// An `fdm` target. Without a profile (phase 3) these are generic values,
/// set with the target's labels.
#[derive(Clone, Debug, PartialEq)]
pub struct Fdm {
    /// mm.
    pub nozzle: f64,
    pub enclosure: bool,
    pub hardened_nozzle: bool,
    /// The materials it has; `None`: every bundled FDM material.
    pub materials: Option<Vec<String>>,
    /// Diametral hole allowance, mm (`fit: target.hole_fit`).
    pub hole_fit: f64,
    /// Press-fit allowance, mm.
    pub press_fit: f64,
    /// What it holds in xy, ± mm.
    pub xy_tolerance: f64,
}

impl Default for Fdm {
    fn default() -> Self {
        Fdm {
            nozzle: 0.4,
            enclosure: false,
            hardened_nozzle: false,
            materials: None,
            hole_fit: 0.2,
            press_fit: 0.05,
            xy_tolerance: 0.1,
        }
    }
}

/// The labels `fdm` takes besides `via:`, in canonical order.
pub const LABELS: &[&str] = &[
    "nozzle",
    "enclosure",
    "hardened_nozzle",
    "materials",
    "hole_fit",
    "press_fit",
    "xy_tolerance",
];

const VALUES: &[&str] = &[
    "process",
    "nozzle",
    "layer",
    "min_wall",
    "hole_fit",
    "press_fit",
    "xy_tolerance",
    "max_overhang",
    "enclosure",
    "hardened_nozzle",
];

/// The share of hard-requirement filters a material is judged against.
fn material_filter(k: &ReqKind) -> bool {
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
fn judge(m: &Material, k: &ReqKind) -> Result<String, String> {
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
fn score(m: &Material, k: &ReqKind) -> Option<(i32, &'static str)> {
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

fn names(ms: &[&Material]) -> Vec<String> {
    ms.iter().map(|m| m.name.clone()).collect()
}

impl Fdm {
    /// What the target can print, and why the rest can't be.
    fn available(&self) -> (Vec<&'static Material>, Vec<String>) {
        let mut out = Vec::new();
        let mut why: Vec<(String, Vec<String>)> = Vec::new();
        let mut note = |reason: &str, m: &Material| match why.iter_mut().find(|w| w.0 == reason) {
            Some(w) => w.1.push(m.name.clone()),
            None => why.push((reason.to_string(), vec![m.name.clone()])),
        };
        for m in materials::for_process("fdm") {
            if let Some(list) = &self.materials
                && !list.contains(&m.id)
            {
                continue;
            }
            if m.needs.iter().any(|n| n == "enclosure") && !self.enclosure {
                note("this target has no enclosure", m);
                continue;
            }
            if m.needs.iter().any(|n| n == "hardened_nozzle") && !self.hardened_nozzle {
                note("this target has no hardened nozzle", m);
                continue;
            }
            out.push(m);
        }
        let mut reasons = Vec::new();
        if let Some(list) = &self.materials {
            let names: Vec<String> = list
                .iter()
                .filter_map(|id| materials::lookup(id).map(|m| m.name.clone()))
                .collect();
            reasons.push(format!("this target has {}", and_list(&names)));
        }
        for (r, ms) in why {
            reasons.push(format!("{r}: excludes {}", ms.join(", ")));
        }
        (out, reasons)
    }

    fn layer_base(&self) -> f64 {
        round2(self.nozzle * 0.5)
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// `name (description)` for a requirement in the report, or just the
/// description when it is unbound.
fn label(r: &Requirement) -> String {
    let d = r.kind.describe();
    if r.name == d {
        d
    } else {
        format!("{} ({d})", r.name)
    }
}

fn links_note(r: &Requirement) -> Option<String> {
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

impl Process for Fdm {
    fn name(&self) -> &'static str {
        "fdm"
    }

    fn source(&self) -> String {
        "generic machine values".into()
    }

    fn value(&self, name: &str) -> Option<Quantity> {
        Some(match name {
            "process" => Quantity::Word("fdm"),
            "nozzle" => Quantity::Length(self.nozzle),
            "layer" => Quantity::Length(self.layer_base()),
            // three perimeters
            "min_wall" => Quantity::Length(round2(3.0 * self.nozzle)),
            "hole_fit" => Quantity::Length(self.hole_fit),
            "press_fit" => Quantity::Length(self.press_fit),
            "xy_tolerance" => Quantity::Length(self.xy_tolerance),
            "max_overhang" => Quantity::Angle(45.0),
            "enclosure" => Quantity::Bool(self.enclosure),
            "hardened_nozzle" => Quantity::Bool(self.hardened_nozzle),
            _ => return None,
        })
    }

    fn value_names(&self) -> &'static [&'static str] {
        VALUES
    }

    fn check_material(&self, id: &str) -> Result<(), String> {
        let fdm = materials::for_process("fdm");
        let ids: Vec<&str> = fdm.iter().map(|m| m.id.as_str()).collect();
        if !ids.contains(&id) {
            return Err(format!(
                "`{id}` is not an FDM material; the table has {}",
                ids.join(" ")
            ));
        }
        if let Some(list) = &self.materials
            && !list.iter().any(|m| m == id)
        {
            return Err(format!(
                "this target doesn't have `{id}`; its `materials:` are {}",
                list.join(" ")
            ));
        }
        Ok(())
    }

    fn derive(&self, job: &Job) -> Derivation {
        let reqs = job.requirements;
        let (available, mut reasons) = self.available();

        // hard filters, one report line per material requirement
        let mut candidates: Vec<&Material> = available.clone();
        let mut hard_lines = Vec::new();
        for r in reqs.iter().filter(|r| material_filter(&r.kind)) {
            let out: Vec<String> = available
                .iter()
                .filter_map(|m| judge(m, &r.kind).err().map(|e| format!("{} ({e})", m.name)))
                .collect();
            candidates.retain(|m| judge(m, &r.kind).is_ok());
            hard_lines.push(if out.is_empty() {
                format!("{}: every material passes", label(r))
            } else {
                format!("{}: excludes {}", label(r), out.join(", "))
            });
        }
        reasons.splice(0..0, hard_lines);

        // soft ranking in written order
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
        let ov = job.overrides;
        let picked: Option<&Material> = match &ov.material {
            Some(id) => materials::lookup(id),
            None => derived,
        };
        let material = picked.map(|m| Choice {
            name: "material",
            value: m.name.clone(),
            overridden: ov.material.is_some(),
            why: ov.material.as_ref().map(|_| match derived {
                Some(d) => format!("derived: {}", d.name),
                None => "nothing meets the hard requirements".into(),
            }),
        });
        let also: Vec<String> = candidates
            .iter()
            .filter(|m| picked.is_none_or(|p| p.id != m.id))
            .map(|m| m.name.clone())
            .collect();

        // settings
        let loads: Vec<(&Requirement, Duty)> = reqs
            .iter()
            .filter_map(|r| match r.kind {
                ReqKind::Load { duty, .. } => Some((r, duty)),
                _ => None,
            })
            .collect();
        let finishes: Vec<(&Requirement, Finish)> = reqs
            .iter()
            .filter_map(|r| match r.kind {
                ReqKind::Finish(f) => Some((r, f)),
                _ => None,
            })
            .collect();
        let duty_rank = |d: Duty| match d {
            Duty::Static => 1,
            Duty::Cyclic => 2,
            Duty::Impact => 3,
        };
        let worst = loads.iter().map(|(_, d)| *d).max_by_key(|d| duty_rank(*d));
        let load_names: Vec<String> = loads.iter().map(|(r, _)| r.name.clone()).collect();
        let (perimeters, infill, pattern) = match worst {
            None => (2, 15.0, "grid"),
            Some(Duty::Static) => (3, 25.0, "gyroid"),
            Some(Duty::Cyclic) => (4, 25.0, "gyroid"),
            Some(Duty::Impact) => (4, 40.0, "gyroid"),
        };
        let base = self.layer_base();
        let mut layer = base;
        let mut finish_names = Vec::new();
        for (r, f) in &finishes {
            let l = round2(
                self.nozzle
                    * match f {
                        Finish::Smooth => 0.3,
                        Finish::Visible => 0.4,
                    },
            );
            layer = layer.min(l);
            finish_names.push(r.name.clone());
        }
        let for_ =
            |names: &[String]| (!names.is_empty()).then(|| format!("for {}", names.join(", ")));
        let choice =
            |name: &'static str, derived: String, over: Option<String>, why: Option<String>| {
                match over {
                    Some(v) => Choice {
                        name,
                        value: v,
                        overridden: true,
                        why: Some(format!("derived: {derived}")),
                    },
                    None => Choice {
                        name,
                        value: derived,
                        overridden: false,
                        why,
                    },
                }
            };
        let settings = vec![
            choice(
                "layer",
                format!("{}mm", num(layer)),
                ov.layer.map(|l| format!("{}mm", num(l))),
                for_(&finish_names),
            ),
            choice(
                "perimeters",
                perimeters.to_string(),
                ov.perimeters.map(|p| p.to_string()),
                for_(&load_names),
            ),
            choice(
                "infill",
                format!("{} % {pattern}", num(infill)),
                ov.infill.map(|i| format!("{} %", num(i))),
                for_(&load_names),
            ),
        ];

        // statuses, in written order
        let mut statuses = Vec::new();
        let material_reqs: Vec<&Requirement> =
            reqs.iter().filter(|r| material_filter(&r.kind)).collect();
        for r in reqs {
            let mut notes = Vec::new();
            let status = match &r.kind {
                k if material_filter(k) => match picked {
                    Some(m) => match judge(m, k) {
                        Ok(d) => {
                            notes.push(format!("{}: {d}", m.name));
                            Status::Met
                        }
                        Err(e) => {
                            notes.push(format!("{}: {e}", m.name));
                            if ov.material.is_some() {
                                notes.push(
                                    "the material is set by `material:` on the `make` line".into(),
                                );
                            }
                            Status::Violated
                        }
                    },
                    None => {
                        let alone = available.iter().any(|m| judge(m, k).is_ok());
                        if alone {
                            let others: Vec<String> = material_reqs
                                .iter()
                                .filter(|o| o.line != r.line || o.name != r.name)
                                .map(|o| o.name.clone())
                                .collect();
                            notes.push(format!(
                                "no FDM material this target has meets it together with {}",
                                and_list(&others)
                            ));
                        } else {
                            notes.push("no FDM material this target has meets it".into());
                        }
                        Status::Violated
                    }
                },
                ReqKind::Accuracy { tol } => {
                    if *tol + 1e-9 >= self.xy_tolerance {
                        notes.push(format!(
                            "this target holds ±{}mm in xy",
                            num(self.xy_tolerance)
                        ));
                        Status::Met
                    } else {
                        notes.push(format!(
                            "this target holds ±{}mm in xy; required ±{}mm",
                            num(self.xy_tolerance),
                            num(*tol)
                        ));
                        notes.push("options: relax `tol:`, or a more accurate target".into());
                        Status::Violated
                    }
                }
                ReqKind::Weight { max } => match (job.volume, picked) {
                    (Some(v), Some(m)) => {
                        let solid = v / 1000.0 * m.density;
                        if solid <= *max {
                            notes.push(format!(
                                "≤ {} g even printed solid in {}",
                                num(solid.ceil()),
                                m.name
                            ));
                            Status::Met
                        } else {
                            notes.push(format!(
                                "printed solid in {} it would be {} g; the printed mass depends on walls and infill",
                                m.name,
                                num(solid.round())
                            ));
                            Status::Unverified
                        }
                    }
                    (None, _) => {
                        notes.push("the body's volume is unknown".into());
                        Status::Unverified
                    }
                    (_, None) => {
                        notes.push("no material".into());
                        Status::Unverified
                    }
                },
                ReqKind::Load { .. } | ReqKind::Flex(_) => {
                    notes.push(match r.kind {
                        ReqKind::Load { .. } => "no strength estimate for this shape".into(),
                        _ => "no deflection estimate for this shape".to_string(),
                    });
                    if let ReqKind::Load { .. } = r.kind
                        && ov.perimeters.is_none()
                    {
                        notes.push(format!(
                            "settings: perimeters {perimeters}, infill {} % {pattern}",
                            num(infill)
                        ));
                    }
                    if let Some(n) =
                        ranking_note(r, reqs, ov.material.is_some(), picked, &candidates)
                    {
                        notes.push(n);
                    }
                    if r.links.is_empty() {
                        notes.push("nothing links to it with `for:`".into());
                    }
                    Status::Unverified
                }
                ReqKind::Finish(_) => {
                    notes.push("the print orientation isn't checked yet".into());
                    if ov.layer.is_none() {
                        notes.push(format!("settings: layer {}mm", num(layer)));
                    }
                    Status::Unverified
                }
                ReqKind::Cost(Cost::Any) => {
                    notes.push("no cost preference".into());
                    Status::Met
                }
                ReqKind::Cost(Cost::Low) => {
                    match ranking_note(r, reqs, ov.material.is_some(), picked, &candidates) {
                        Some(n) if n.starts_with("traded") => {
                            notes.push(n);
                            Status::TradedOff
                        }
                        _ => {
                            if let Some(m) = picked {
                                notes.push(format!(
                                    "{}: the cheapest material that meets the hard requirements",
                                    m.name
                                ));
                            }
                            Status::Met
                        }
                    }
                }
                ReqKind::Quantity(_) => {
                    notes.push("fdm doesn't use quantity".into());
                    Status::Unverified
                }
                _ => Status::Unverified,
            };
            let status = if status == Status::Unverified
                && matches!(r.kind, ReqKind::Flex(_))
                && notes.iter().any(|n| n.starts_with("traded"))
            {
                Status::TradedOff
            } else {
                status
            };
            notes.extend(links_note(r));
            statuses.push(ReqStatus {
                name: r.name.clone(),
                line: r.line,
                status,
                notes,
            });
        }

        Derivation {
            process: "fdm",
            source: self.source(),
            material,
            reasons,
            also,
            settings,
            statuses,
        }
    }
}

/// How a ranking requirement fared: chosen for it, or traded off against
/// one written before it (or a `material:` override).
fn ranking_note(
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Link, Overrides};

    fn req(name: &str, kind: ReqKind) -> Requirement {
        Requirement {
            name: name.into(),
            kind,
            line: 1,
            links: Vec::new(),
        }
    }

    fn derive(t: &Fdm, reqs: &[Requirement], ov: &Overrides) -> Derivation {
        t.derive(&Job {
            body: "b",
            requirements: reqs,
            overrides: ov,
            volume: Some(10_000.0),
        })
    }

    fn status(d: &Derivation, name: &str) -> Status {
        d.statuses.iter().find(|s| s.name == name).unwrap().status
    }

    #[test]
    fn no_requirements_takes_the_first_material() {
        let d = derive(&Fdm::default(), &[], &Overrides::default());
        assert_eq!(d.material.unwrap().value, "PLA");
        assert_eq!(d.settings[1].value, "2");
    }

    #[test]
    fn outdoor_and_hot_excludes_pla() {
        let reqs = [
            req("outdoor", ReqKind::Environment(Environment::Outdoor)),
            req(
                "hot",
                ReqKind::Temperature {
                    min: None,
                    max: Some(60.0),
                },
            ),
            req("cheap", ReqKind::Cost(Cost::Low)),
        ];
        let d = derive(&Fdm::default(), &reqs, &Overrides::default());
        assert_eq!(d.material.as_ref().unwrap().value, "PETG");
        assert!(d.reasons[0].contains("PLA (UV poor)"), "{:?}", d.reasons);
        assert!(d.reasons.iter().any(|r| r.contains("no enclosure")));
        assert_eq!(status(&d, "outdoor"), Status::Met);
        assert_eq!(status(&d, "cheap"), Status::Met);
        // with an enclosure, ASA is possible too
        let t = Fdm {
            enclosure: true,
            ..Fdm::default()
        };
        let d = derive(&t, &reqs, &Overrides::default());
        assert_eq!(d.material.unwrap().value, "PETG");
        assert!(d.also.contains(&"ASA".to_string()), "{:?}", d.also);
    }

    #[test]
    fn soft_requirements_rank_in_written_order() {
        let tough = req(
            "hit",
            ReqKind::Load {
                force: 10.0,
                duty: Duty::Impact,
                on: false,
            },
        );
        let cheap = req("cheap", ReqKind::Cost(Cost::Low));
        let d = derive(
            &Fdm::default(),
            &[cheap.clone(), tough.clone()],
            &Overrides::default(),
        );
        assert_eq!(d.material.as_ref().unwrap().value, "PLA");
        assert_eq!(status(&d, "hit"), Status::Unverified);
        assert!(
            d.statuses[1].notes.iter().any(|n| n.starts_with("traded")),
            "{:?}",
            d.statuses[1]
        );
        let d = derive(&Fdm::default(), &[tough, cheap], &Overrides::default());
        // TPU is the toughest of what an open printer can print
        assert_eq!(d.material.as_ref().unwrap().value, "TPU 95A");
        assert_eq!(status(&d, "cheap"), Status::TradedOff);
        assert_eq!(d.settings[1].value, "4");
        assert_eq!(d.settings[2].value, "40 % gyroid");
    }

    #[test]
    fn override_breaking_a_hard_requirement_is_violated() {
        let reqs = [req("outdoor", ReqKind::Environment(Environment::Outdoor))];
        let ov = Overrides {
            material: Some("pla".into()),
            perimeters: Some(5),
            ..Overrides::default()
        };
        let d = derive(&Fdm::default(), &reqs, &ov);
        let m = d.material.as_ref().unwrap();
        assert!(m.overridden);
        assert_eq!(m.why.as_deref(), Some("derived: PETG"));
        assert_eq!(status(&d, "outdoor"), Status::Violated);
        assert_eq!(d.settings[1].value, "5");
        assert!(d.settings[1].overridden);
    }

    #[test]
    fn impossible_requirements_leave_no_material() {
        let reqs = [req(
            "oven",
            ReqKind::Temperature {
                min: None,
                max: Some(200.0),
            },
        )];
        let d = derive(&Fdm::default(), &reqs, &Overrides::default());
        assert!(d.material.is_none());
        assert_eq!(status(&d, "oven"), Status::Violated);
    }

    #[test]
    fn accuracy_weight_and_links() {
        let mut fit = req("fit", ReqKind::Accuracy { tol: 0.05 });
        fit.links.push(Link {
            line: 7,
            what: "seat".into(),
        });
        let reqs = [
            fit,
            req("light", ReqKind::Weight { max: 20.0 }),
            req("heavy", ReqKind::Weight { max: 5.0 }),
        ];
        let d = derive(&Fdm::default(), &reqs, &Overrides::default());
        assert_eq!(status(&d, "fit"), Status::Violated);
        assert!(
            d.statuses[0]
                .notes
                .iter()
                .any(|n| n == "addressed by: seat (line 7)")
        );
        // 10 cm³ of PLA is 12.4 g
        assert_eq!(status(&d, "light"), Status::Met);
        assert_eq!(status(&d, "heavy"), Status::Unverified);
    }

    #[test]
    fn values_and_materials() {
        let t = Fdm::default();
        assert_eq!(t.value("min_wall"), Some(Quantity::Length(1.2)));
        assert_eq!(t.value("process"), Some(Quantity::Word("fdm")));
        assert!(t.check_material("petg").is_ok());
        assert!(t.check_material("wood").is_err());
        let t = Fdm {
            materials: Some(vec!["pla".into()]),
            ..Fdm::default()
        };
        assert!(t.check_material("petg").is_err());
        let d = derive(&t, &[], &Overrides::default());
        assert!(d.also.is_empty());
    }
}
