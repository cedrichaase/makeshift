//! FDM printing: the first process (spec §16.3–§16.5).
//!
//! Derivation is filter-then-rank (§4 of the note): the bundled materials
//! the target can print are filtered by the hard requirements, then the
//! soft ones narrow what is left in the order they are written, then the
//! table order breaks ties. Settings follow from `load` and `finish`. The
//! design rules (minimum wall, overhangs, bed size) run on the body as it
//! will be printed.

use crate::geometry::{self, Shape, dot};
use crate::materials::{self, Material};
use crate::rank::{self, Noun, accuracy_status, finish};
use crate::{
    Check, CheckOutcome, Choice, Cost, Derivation, Duty, Finding, Finish, Fix, Job, Output,
    Process, Quantity, ReqKind, Requirement, Status, and_list, num,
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
    /// The build volume, mm; `None`: not checked.
    pub bed: Option<[f64; 3]>,
    /// The longest bridge it prints without support, mm.
    pub max_bridge: f64,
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
            bed: None,
            max_bridge: 10.0,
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
    "bed",
    "max_bridge",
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
    "max_bridge",
    "enclosure",
    "hardened_nozzle",
];

const MAKE_LABELS: &[&str] = &["material", "perimeters", "infill", "layer", "rotate"];

const NOUN: Noun = Noun {
    label: "material",
    what: "FDM material",
};

/// The overhang an FDM printer prints without support, degrees from
/// vertical.
const MAX_OVERHANG: f64 = 45.0;

/// How much thinner than the minimum a wall may measure before it is
/// reported: the mesh's chords cut curved walls slightly.
const WALL_SLACK: f64 = 0.05;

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

    /// Three perimeters.
    pub fn min_wall(&self) -> f64 {
        round2(3.0 * self.nozzle)
    }

    /// The design rules on the body as printed.
    fn checks(&self, job: &Job) -> Vec<Check> {
        let mut out = vec![
            Check {
                rule: "fdm/min_wall",
                title: format!("min wall ≥ {}mm", num(self.min_wall())),
                outcome: CheckOutcome::NotChecked,
                note: None,
                findings: Vec::new(),
            },
            Check {
                rule: "fdm/overhang",
                title: format!(
                    "overhang ≤ {}deg, bridges ≤ {}mm",
                    num(MAX_OVERHANG),
                    num(self.max_bridge)
                ),
                outcome: CheckOutcome::NotChecked,
                note: None,
                findings: Vec::new(),
            },
        ];
        if let Some(b) = self.bed {
            out.push(Check {
                rule: "fdm/bed",
                title: format!(
                    "fits the bed {} × {} × {}mm",
                    num(b[0]),
                    num(b[1]),
                    num(b[2])
                ),
                outcome: CheckOutcome::NotChecked,
                note: None,
                findings: Vec::new(),
            });
        }
        let Some(s) = job.shape else {
            for c in &mut out {
                c.note = Some("the body has no geometry to check".into());
            }
            return out;
        };
        self.check_walls(s, &mut out[0]);
        self.check_overhangs(s, &mut out[1]);
        if let Some(c) = out.get_mut(2) {
            self.check_bed(s, c);
        }
        out
    }

    fn check_walls(&self, s: &Shape, c: &mut Check) {
        let need = self.min_wall();
        let (thin, thinnest) = geometry::thin_walls(s, need - WALL_SLACK);
        c.note = thinnest.map(|t| format!("thinnest {}mm", num(round2(t.thickness))));
        c.outcome = if thin.is_empty() {
            CheckOutcome::Pass
        } else {
            CheckOutcome::Fail
        };
        let n = thin.len();
        for (i, t) in thin.iter().take(3).enumerate() {
            let between = if t.from == t.to {
                format!("at {}", s.face_name(t.from))
            } else {
                format!("between {} and {}", s.face_name(t.from), s.face_name(t.to))
            };
            let more = if i == 2 && n > 3 {
                format!(" ({} more thin spots)", n - 3)
            } else {
                String::new()
            };
            c.findings.push(Finding {
                rule: c.rule,
                message: format!(
                    "the wall {between} is {}mm thick; this printer needs {}mm (three {}mm perimeters){more}",
                    num(round2(t.thickness)),
                    num(need),
                    num(self.nozzle)
                ),
                faces: vec![t.from, t.to],
                help: Some("thicken it, and link the change to the target or a requirement with `for:`".into()),
                fix: Some(Fix::Thicken {
                    measured: t.thickness,
                    needed: need,
                }),
            });
        }
    }

    fn check_overhangs(&self, s: &Shape, c: &mut Check) {
        let all = geometry::overhangs(s, MAX_OVERHANG);
        let (bridged, bad): (Vec<_>, Vec<_>) = all
            .into_iter()
            .partition(|o| o.bridgeable && o.span <= self.max_bridge + 1e-6);
        c.outcome = if bad.is_empty() {
            CheckOutcome::Pass
        } else {
            CheckOutcome::Fail
        };
        if !bridged.is_empty() {
            c.note = Some(format!(
                "{} bridged: {}",
                if bridged.len() == 1 {
                    "1 face"
                } else {
                    "faces"
                },
                s.face_names(&bridged.iter().map(|o| o.face).collect::<Vec<_>>())
                    .join(", ")
            ));
        }
        // a face split by a later feature is still one face to the reader
        let mut merged: Vec<(String, geometry::Overhang, Vec<u32>)> = Vec::new();
        for o in bad {
            let name = s.face_name(o.face);
            match merged.iter_mut().find(|m| m.0 == name && name != "a face") {
                Some(m) => {
                    m.1.area += o.area;
                    m.1.angle = m.1.angle.max(o.angle);
                    m.1.span = m.1.span.max(o.span);
                    m.2.push(o.face);
                }
                None => {
                    let f = o.face;
                    merged.push((name, o, vec![f]));
                }
            }
        }
        for (name, o, faces) in merged {
            let what = if o.bridgeable && o.span.is_finite() {
                format!(
                    "; as a bridge it would span {}mm, more than {}mm",
                    num(o.span.round()),
                    num(self.max_bridge)
                )
            } else {
                String::new()
            };
            c.findings.push(Finding {
                rule: c.rule,
                message: format!(
                    "{name} overhangs up to {}deg over {}mm² as printed{what}",
                    num(o.angle.round()),
                    num(o.area.round())
                ),
                faces,
                help: Some(format!(
                    "it needs support; or print it turned (`make … rotate:`), or change the shape so it stays within {}deg",
                    num(MAX_OVERHANG)
                )),
                fix: Some(Fix::Orient),
            });
        }
    }

    fn check_bed(&self, s: &Shape, c: &mut Check) {
        let Some(bed) = self.bed else { return };
        let (lo, hi) = s.bbox();
        let size = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
        c.note = Some(format!(
            "{} × {} × {}mm",
            num(round2(size[0])),
            num(round2(size[1])),
            num(round2(size[2]))
        ));
        // the slicer may turn it about z
        let fits = |a: f64, b: f64| a <= b + 1e-6;
        let xy = (fits(size[0], bed[0]) && fits(size[1], bed[1]))
            || (fits(size[0], bed[1]) && fits(size[1], bed[0]));
        if xy && fits(size[2], bed[2]) {
            c.outcome = CheckOutcome::Pass;
        } else {
            c.outcome = CheckOutcome::Fail;
            c.findings.push(Finding {
                rule: c.rule,
                message: format!(
                    "the body is {} × {} × {}mm as printed; the bed is {} × {} × {}mm",
                    num(round2(size[0])),
                    num(round2(size[1])),
                    num(round2(size[2])),
                    num(bed[0]),
                    num(bed[1]),
                    num(bed[2])
                ),
                faces: Vec::new(),
                help: Some("split it into parts, or print it turned (`make … rotate:`)".into()),
                fix: Some(Fix::Orient),
            });
        }
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// How a load runs relative to the layers, as printed.
pub(crate) fn layer_note(dir: [f64; 3], up: [f64; 3]) -> String {
    let c = dot(dir, up).abs().min(1.0);
    if c > 0.9 {
        "as printed it runs across the layers, where the layer bonds carry it".into()
    } else if c < 0.1 {
        "as printed it runs along the layers".into()
    } else {
        format!(
            "as printed it runs at {}deg to the layers",
            num(c.asin().to_degrees().round())
        )
    }
}

impl Process for Fdm {
    fn name(&self) -> &'static str {
        "fdm"
    }

    fn source(&self) -> String {
        "generic machine values".into()
    }

    fn value(&self, name: &str) -> Option<Result<Quantity, String>> {
        Some(Ok(match name {
            "process" => Quantity::Word("fdm"),
            "nozzle" => Quantity::Length(self.nozzle),
            "layer" => Quantity::Length(self.layer_base()),
            "min_wall" => Quantity::Length(self.min_wall()),
            "hole_fit" => Quantity::Length(self.hole_fit),
            "press_fit" => Quantity::Length(self.press_fit),
            "xy_tolerance" => Quantity::Length(self.xy_tolerance),
            "max_overhang" => Quantity::Angle(MAX_OVERHANG),
            "max_bridge" => Quantity::Length(self.max_bridge),
            "enclosure" => Quantity::Bool(self.enclosure),
            "hardened_nozzle" => Quantity::Bool(self.hardened_nozzle),
            _ => return None,
        }))
    }

    fn value_names(&self) -> &'static [&'static str] {
        VALUES
    }

    fn make_labels(&self) -> &'static [&'static str] {
        MAKE_LABELS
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

    fn outputs(&self) -> &'static [Output] {
        &[Output::Mesh("3mf")]
    }

    fn write(&self, ext: &str, _job: &Job) -> Result<Vec<u8>, String> {
        Err(format!("fdm writes no `.{ext}` itself"))
    }

    fn derive(&self, job: &Job) -> Derivation {
        let reqs = job.requirements;
        let ov = job.overrides;
        let (available, reasons) = self.available();
        let chosen = ov.material.as_deref().and_then(materials::lookup);
        let sel = rank::select(&available, reqs, reasons, chosen, NOUN);
        let picked = sel.picked;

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
        for r in reqs {
            let mut notes = Vec::new();
            let status = match &r.kind {
                k if rank::material_filter(k) => {
                    sel.material_status(r, reqs, &available, NOUN, &mut notes)
                }
                ReqKind::Accuracy { tol } => accuracy_status(*tol, self.xy_tolerance, &mut notes),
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
                ReqKind::Load { dir, .. } => {
                    notes.push("no strength estimate for this shape".into());
                    if ov.perimeters.is_none() {
                        notes.push(format!(
                            "settings: perimeters {perimeters}, infill {} % {pattern}",
                            num(infill)
                        ));
                    }
                    if let Some(d) = dir {
                        notes.push(format!("orientation: {}", layer_note(*d, job.up)));
                    }
                    notes.extend(sel.ranking(r, reqs));
                    if r.links.is_empty() {
                        notes.push("nothing links to it with `for:`".into());
                    }
                    Status::Unverified
                }
                ReqKind::Flex(_) => {
                    notes.push("no deflection estimate for this shape".into());
                    notes.extend(sel.ranking(r, reqs));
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
                ReqKind::Cost(Cost::Low) => sel.cost_status(r, reqs, NOUN, &mut notes),
                ReqKind::Quantity(_) => {
                    notes.push("fdm doesn't use quantity".into());
                    Status::Unverified
                }
                _ => Status::Unverified,
            };
            statuses.push(finish(r, status, notes));
        }

        Derivation {
            process: "fdm",
            source: self.source(),
            material: sel.choice(NOUN),
            reasons: sel.reasons,
            also: sel.also,
            settings,
            statuses,
            checks: self.checks(job),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Cost, Environment, Link, Overrides};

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
            volume: Some(10_000.0),
            ..Job::new("b", reqs, ov)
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
                dir: None,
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
        assert_eq!(t.value("min_wall"), Some(Ok(Quantity::Length(1.2))));
        assert_eq!(t.value("process"), Some(Ok(Quantity::Word("fdm"))));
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
