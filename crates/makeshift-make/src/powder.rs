//! Powder-bed printing, `sls` and `mjf` (spec §16.3–§16.5, research note
//! §6): nylon sintered or fused in a bed of powder, almost always by a
//! service. The loose powder holds the part while it is made, so nothing
//! needs support and the orientation is the service's choice; what can go
//! wrong is a wall too thin to survive cleaning, and a closed cavity, which
//! keeps its unsintered powder for ever.
//!
//! The two processes share every rule; they differ in their values (a
//! profile's) and their names. Material choice is the same
//! filter-then-rank as FDM.

use std::sync::Arc;

use crate::fdm::money;
use crate::geometry::{self, Shape};
use crate::materials::{self, Material};
use crate::profile::{self, Profile};
use crate::rank::{self, Noun, accuracy_status, finish};
use crate::{
    Check, CheckOutcome, Configure, Cost, Derivation, Finding, Fix, Job, LabelKind, LabelValue,
    Output, Process, Quantity, ReqKind, Status, and_list, num,
};

/// An `sls` or `mjf` target: generic values, or a profile's (`via:`), and
/// the target's labels over either.
#[derive(Clone, Debug, PartialEq)]
pub struct Powder {
    /// `sls` or `mjf`.
    pub process: &'static str,
    /// The materials it has; `None`: every one of the catalogue.
    pub materials: Option<Vec<String>>,
    /// What it holds in xy, ± mm.
    pub xy_tolerance: f64,
    /// The build volume, mm; `None`: not checked.
    pub bed: Option<[f64; 3]>,
    /// mm.
    pub min_wall: f64,
    /// The smallest hole that stays open, mm.
    pub min_hole: f64,
    /// The diameter of an escape hole for powder, mm.
    pub escape_d: f64,
    /// The gap between parts printed assembled, mm.
    pub clearance: f64,
    /// Diametral hole allowance, mm (`fit: target.hole_fit`).
    pub hole_fit: f64,
    /// The bundled materials of the process, or a profile's, in ranking
    /// order. `materials:` narrows it.
    pub catalog: Vec<Material>,
    /// A profile's own `[values]`.
    pub extra: Vec<(String, Quantity)>,
    pub profile: Option<Arc<Profile>>,
}

/// The processes this module makes.
pub const PROCESSES: &[&str] = &["sls", "mjf"];

const MACHINE_KEYS: &[&str] = &["bed", "xy_tolerance"];

/// The `[values]` keys a profile sets; any other key is a value of its own.
const VALUE_KEYS: &[&str] = &["min_wall", "min_hole", "escape_d", "clearance", "hole_fit"];

/// The labels `sls` and `mjf` take besides `via:`, in canonical order.
pub const LABELS: &[(&str, LabelKind)] = &[
    ("materials", LabelKind::Words),
    ("xy_tolerance", LabelKind::Length),
    ("bed", LabelKind::Size3),
];

const VALUES: &[&str] = &[
    "process",
    "min_wall",
    "min_hole",
    "escape_d",
    "clearance",
    "hole_fit",
    "xy_tolerance",
];

const MAKE_LABELS: &[&str] = &["material", "rotate"];

/// How much thinner than the minimum a wall may measure before it is
/// reported: the mesh's chords cut curved walls slightly.
const WALL_SLACK: f64 = 0.05;

/// The canonical `&'static str` of a process name.
fn process_name(p: &str) -> Option<&'static str> {
    PROCESSES.iter().copied().find(|x| *x == p)
}

impl Powder {
    /// Generic values for `sls` or `mjf`; `None` for another process.
    pub fn generic_for(process: &str) -> Option<Powder> {
        let process = process_name(process)?;
        Some(Powder {
            process,
            materials: None,
            xy_tolerance: 0.3,
            bed: None,
            min_wall: 0.8,
            min_hole: 1.5,
            escape_d: 4.0,
            clearance: 0.5,
            hole_fit: 0.3,
            catalog: materials::for_process(process)
                .into_iter()
                .cloned()
                .collect(),
            extra: Vec::new(),
            profile: None,
        })
    }

    /// `SLS`, `MJF`: in sentences.
    fn upper(&self) -> &'static str {
        match self.process {
            "mjf" => "MJF",
            _ => "SLS",
        }
    }

    fn noun(&self) -> Noun {
        Noun {
            label: "material",
            what: match self.process {
                "mjf" => "MJF material",
                _ => "SLS material",
            },
        }
    }

    fn rule(&self, what: &str) -> &'static str {
        match (self.process, what) {
            ("mjf", "min_wall") => "mjf/min_wall",
            ("mjf", "escape") => "mjf/escape",
            ("mjf", _) => "mjf/bed",
            (_, "min_wall") => "sls/min_wall",
            (_, "escape") => "sls/escape",
            _ => "sls/bed",
        }
    }

    fn material(&self, id: &str) -> Option<&Material> {
        self.catalog.iter().find(|m| m.id == id)
    }

    /// What the target has, and the reason lines that say so.
    fn available(&self) -> (Vec<&Material>, Vec<String>) {
        let out: Vec<&Material> = self
            .catalog
            .iter()
            .filter(|m| self.materials.as_ref().is_none_or(|l| l.contains(&m.id)))
            .collect();
        let mut reasons = Vec::new();
        if let Some(list) = &self.materials {
            let names: Vec<String> = list
                .iter()
                .filter_map(|id| self.material(id).map(|m| m.name.clone()))
                .collect();
            reasons.push(format!("this target has {}", and_list(&names)));
        } else if let Some(p) = self.profile.as_ref().filter(|p| p.lists_materials()) {
            let names: Vec<String> = self.catalog.iter().map(|m| m.name.clone()).collect();
            reasons.push(format!("the profile {} has {}", p.id, and_list(&names)));
        }
        (out, reasons)
    }

    /// The design rules on the body as made.
    fn checks(&self, job: &Job) -> Vec<Check> {
        let blank = |rule: &'static str, title: String| Check {
            rule,
            title,
            outcome: CheckOutcome::NotChecked,
            note: None,
            findings: Vec::new(),
        };
        let mut out = vec![
            blank(
                self.rule("min_wall"),
                format!("min wall ≥ {}mm", num(self.min_wall)),
            ),
            blank(
                self.rule("escape"),
                "no closed cavities: loose powder must get out".into(),
            ),
        ];
        if let Some(b) = self.bed {
            out.push(blank(
                self.rule("bed"),
                format!(
                    "fits the build volume {} × {} × {}mm",
                    num(b[0]),
                    num(b[1]),
                    num(b[2])
                ),
            ));
        }
        let Some(s) = job.shape else {
            for c in &mut out {
                c.note = Some("the body has no geometry to check".into());
            }
            return out;
        };
        self.check_walls(s, &mut out[0]);
        self.check_voids(s, &mut out[1]);
        if let Some(c) = out.get_mut(2) {
            self.check_bed(s, c);
        }
        out
    }

    fn check_walls(&self, s: &Shape, c: &mut Check) {
        let need = self.min_wall;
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
                    "the wall {between} is {}mm thick; {} needs {}mm, or it breaks when the powder is blasted off{more}",
                    num(round2(t.thickness)),
                    self.upper(),
                    num(need)
                ),
                faces: vec![t.from, t.to],
                help: Some(
                    "thicken it, and link the change to the target or a requirement with `for:`"
                        .into(),
                ),
                fix: Some(Fix::Thicken {
                    measured: t.thickness,
                    needed: need,
                }),
            });
        }
    }

    fn check_voids(&self, s: &Shape, c: &mut Check) {
        let voids = geometry::closed_voids(s);
        c.outcome = if voids.is_empty() {
            CheckOutcome::Pass
        } else {
            CheckOutcome::Fail
        };
        c.note = Some(match voids.len() {
            0 => "none".into(),
            1 => "1 closed cavity".into(),
            n => format!("{n} closed cavities"),
        });
        let n = voids.len();
        for (i, v) in voids.iter().take(3).enumerate() {
            let names = s.face_names(&v.faces);
            let at = if names.iter().all(|n| n == "a face") {
                String::new()
            } else {
                format!(", inside {}", and_list(&names[..names.len().min(3)]))
            };
            let more = if i == 2 && n > 3 {
                format!(" ({} more)", n - 3)
            } else {
                String::new()
            };
            c.findings.push(Finding {
                rule: c.rule,
                message: format!(
                    "a closed cavity of {}mm³{at}: the unsintered powder in it stays trapped{more}",
                    num(round2(v.volume))
                ),
                faces: v.faces.clone(),
                help: Some(format!(
                    "add at least two escape holes of {}mm (`target.escape_d`), at opposite ends, so the powder can be blown out; or make it solid",
                    num(self.escape_d)
                )),
                fix: Some(Fix::Drain {
                    d: self.escape_d,
                    value: "escape_d",
                }),
            });
        }
    }

    fn check_bed(&self, s: &Shape, c: &mut Check) {
        let Some(bed) = self.bed else { return };
        let (lo, hi) = s.bbox();
        let size = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
        let dims = format!(
            "{} × {} × {}mm",
            num(round2(size[0])),
            num(round2(size[1])),
            num(round2(size[2]))
        );
        c.note = Some(dims.clone());
        // the service turns it any way it likes: a box fits a box turned
        // some way when its sorted sides fit the sorted sides
        let sorted = |mut v: [f64; 3]| {
            v.sort_by(f64::total_cmp);
            v
        };
        let (a, b) = (sorted(size), sorted(bed));
        if (0..3).all(|k| a[k] <= b[k] + 1e-6) {
            c.outcome = CheckOutcome::Pass;
        } else {
            c.outcome = CheckOutcome::Fail;
            c.findings.push(Finding {
                rule: c.rule,
                message: format!(
                    "the body is {dims}; the build volume is {} × {} × {}mm, whichever way it is turned",
                    num(bed[0]),
                    num(bed[1]),
                    num(bed[2])
                ),
                faces: Vec::new(),
                help: Some("split it into parts that join".into()),
                fix: None,
            });
        }
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn positive(label: &str, v: f64) -> Result<f64, String> {
    if v > 0.0 {
        Ok(v)
    } else {
        Err(format!("{label} must be positive"))
    }
}

impl Configure for Powder {
    fn labels() -> &'static [(&'static str, LabelKind)] {
        LABELS
    }

    fn generic() -> Self {
        Powder::generic_for("sls").expect("sls is a powder process")
    }

    fn from_profile(p: Arc<Profile>) -> Result<Powder, String> {
        let mut t = Powder::generic_for(&p.process).ok_or_else(|| {
            format!(
                "the profile {} is for {}, not for sls or mjf",
                p.id, p.process
            )
        })?;
        p.known_keys(MACHINE_KEYS)?;
        let m = &p.machine;
        if let Some(b) = profile::lengths(m, "machine", "bed", 3)? {
            t.bed = Some([b[0], b[1], b[2]]);
        }
        if let Some(x) = profile::length(m, "machine", "xy_tolerance")? {
            t.xy_tolerance = x;
        }
        let v = &p.values;
        for (key, slot) in [
            ("min_wall", &mut t.min_wall),
            ("min_hole", &mut t.min_hole),
            ("escape_d", &mut t.escape_d),
            ("clearance", &mut t.clearance),
            ("hole_fit", &mut t.hole_fit),
        ] {
            if let Some(x) = profile::length(v, "values", key)? {
                *slot = x;
            }
        }
        for (key, x) in [
            ("min_wall", t.min_wall),
            ("min_hole", t.min_hole),
            ("escape_d", t.escape_d),
        ] {
            positive(&format!("values.{key}"), x)?;
        }
        t.extra = profile::extra_values(v, VALUE_KEYS, VALUES)?;
        let ms = p.materials()?;
        if !ms.is_empty() {
            t.catalog = ms;
        }
        t.profile = Some(p);
        Ok(t)
    }

    fn set(&mut self, label: &str, v: LabelValue) -> Result<(), String> {
        match (label, v) {
            ("materials", LabelValue::Words(ids)) => {
                if ids.is_empty() {
                    return Err("`materials:` names at least one material".into());
                }
                // checked against the catalogue, not an earlier list
                let old = self.materials.take();
                if let Some(e) = ids.iter().find_map(|id| self.check_material(id).err()) {
                    self.materials = old;
                    return Err(e);
                }
                self.materials = Some(ids);
            }
            ("xy_tolerance", LabelValue::Length(x)) => {
                if x < 0.0 {
                    return Err("xy_tolerance can't be negative".into());
                }
                self.xy_tolerance = x;
            }
            ("bed", LabelValue::Size(s)) => match s[..] {
                [a, b, c] if a > 0.0 && b > 0.0 && c > 0.0 => self.bed = Some([a, b, c]),
                _ => return Err("`bed:` takes three positive lengths, `(340, 340, 600)`".into()),
            },
            (l, _) => {
                return Err(format!(
                    "`{l}:` is not a label of {}; it takes {}",
                    self.process,
                    LABELS.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(" ")
                ));
            }
        }
        Ok(())
    }
}

impl Process for Powder {
    fn name(&self) -> &'static str {
        self.process
    }

    fn source(&self) -> String {
        match &self.profile {
            Some(p) => p.describe(),
            None => "generic machine values".into(),
        }
    }

    fn profile(&self) -> Option<&Profile> {
        self.profile.as_deref()
    }

    fn value(&self, name: &str) -> Option<Result<Quantity, String>> {
        if let Some((_, q)) = self.extra.iter().find(|(n, _)| n == name) {
            return Some(Ok(q.clone()));
        }
        Some(Ok(match name {
            "process" => Quantity::Word(self.process),
            "min_wall" => Quantity::Length(self.min_wall),
            "min_hole" => Quantity::Length(self.min_hole),
            "escape_d" => Quantity::Length(self.escape_d),
            "clearance" => Quantity::Length(self.clearance),
            "hole_fit" => Quantity::Length(self.hole_fit),
            "xy_tolerance" => Quantity::Length(self.xy_tolerance),
            _ => return None,
        }))
    }

    fn value_names(&self) -> Vec<String> {
        VALUES
            .iter()
            .map(|v| v.to_string())
            .chain(self.extra.iter().map(|(n, _)| n.clone()))
            .collect()
    }

    fn make_labels(&self) -> &'static [&'static str] {
        MAKE_LABELS
    }

    fn check_material(&self, id: &str) -> Result<(), String> {
        let ids: Vec<&str> = self.catalog.iter().map(|m| m.id.as_str()).collect();
        if !ids.contains(&id) {
            let what = self.noun().what;
            return Err(match &self.profile {
                Some(p)
                    if materials::for_process(self.process)
                        .iter()
                        .any(|m| m.id == id) =>
                {
                    format!(
                        "the profile {} doesn't list `{id}`; it has {}",
                        p.id,
                        ids.join(" ")
                    )
                }
                Some(p) => format!(
                    "`{id}` is not an {what} of the profile {}; it has {}",
                    p.id,
                    ids.join(" ")
                ),
                None => format!("`{id}` is not an {what}; the table has {}", ids.join(" ")),
            });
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

    fn outputs(&self) -> Vec<Output> {
        vec![Output::Mesh("3mf")]
    }

    fn write(&self, ext: &str, _job: &Job) -> Result<Vec<u8>, String> {
        Err(format!("{} writes no `.{ext}` itself", self.process))
    }

    fn derive(&self, job: &Job) -> Derivation {
        let reqs = job.requirements;
        let ov = job.overrides;
        let noun = self.noun();
        let (available, mut reasons) = self.available();
        reasons.push(format!(
            "layer and orientation: the service or the machine's operator chooses them ({} needs no support)",
            self.upper()
        ));
        let chosen = ov.material.as_deref().and_then(|id| self.material(id));
        let sel = rank::select(&available, reqs, reasons, chosen, noun);
        let picked = sel.picked;
        // powder parts are nearly isotropic: the table's layer_strength
        let strength = crate::strength::assess(job, picked, true, None);

        let mut statuses = Vec::new();
        for (i, r) in reqs.iter().enumerate() {
            let mut notes = Vec::new();
            let status = match &r.kind {
                k if rank::material_filter(k) => {
                    sel.material_status(r, reqs, &available, noun, &mut notes)
                }
                ReqKind::Accuracy { tol } => accuracy_status(*tol, self.xy_tolerance, &mut notes),
                ReqKind::Weight { max } => match (job.volume, picked) {
                    (Some(v), Some(m)) => {
                        // a powder-bed part is solid: the mass is known
                        let g = v / 1000.0 * m.density;
                        notes.push(format!("{} g in {}", num(round2(g)), m.name));
                        if g <= *max {
                            Status::Met
                        } else {
                            Status::Violated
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
                    let st = match r.kind {
                        ReqKind::Load { .. } => strength.status(i, job.shape, &mut notes),
                        _ => {
                            notes.push("no deflection estimate for this shape".to_string());
                            Status::Unverified
                        }
                    };
                    notes.extend(sel.ranking(r, reqs));
                    if r.links.is_empty() {
                        notes.push("nothing links to it with `for:`".into());
                    }
                    st
                }
                ReqKind::Finish(_) => {
                    notes.push(format!(
                        "{} parts come out matte and slightly grainy; a smoothing finish (a service's vapor smoothing) makes them smooth",
                        self.upper()
                    ));
                    Status::Unverified
                }
                ReqKind::Cost(Cost::Any) => {
                    notes.push("no cost preference".into());
                    Status::Met
                }
                ReqKind::Cost(Cost::Low) => sel.cost_status(r, reqs, noun, &mut notes),
                ReqKind::Quantity(_) => {
                    notes.push(format!(
                        "{} settings don't depend on it; the order sheet carries it",
                        self.process
                    ));
                    Status::Unverified
                }
                _ => Status::Unverified,
            };
            statuses.push(finish(r, status, notes));
        }

        let mut details = Vec::new();
        if let Some(m) = picked
            && let Some(p) = &m.price
        {
            let est = job.volume.and_then(|v| {
                let g = v / 1000.0 * m.density;
                p.of_mass(g, m.density).map(|c| (g, c))
            });
            let n = reqs.iter().find_map(|r| match r.kind {
                ReqKind::Quantity(n) => Some(n),
                _ => None,
            });
            details.push(match (est, n) {
                (Some((g, c)), Some(n)) if n > 1 => format!(
                    "price {}: about {}{} each ({} g), {}{} for {n}",
                    p.describe(),
                    money(c),
                    p.currency,
                    num(g.ceil()),
                    money(c * f64::from(n)),
                    p.currency
                ),
                (Some((g, c)), _) => format!(
                    "price {}: about {}{} ({} g)",
                    p.describe(),
                    money(c),
                    p.currency,
                    num(g.ceil())
                ),
                (None, _) => format!("price {}", p.describe()),
            });
        }
        let mut pins = Vec::new();
        if ov.material.is_none()
            && let Some(m) = picked
        {
            pins.push(("material", m.id.clone()));
        }
        Derivation {
            process: self.process,
            source: self.source(),
            material: sel.choice(noun),
            reasons: sel.reasons,
            also: sel.also,
            settings: Vec::new(),
            details,
            statuses,
            checks: self
                .checks(job)
                .into_iter()
                .chain(strength.check())
                .collect(),
            pins,
            slicer: Vec::new(),
            slicer_filament: None,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::geometry::tests::cuboid;
    use crate::profile::Origin;
    use crate::{Duty, Environment, Finish, Overrides, Requirement};

    pub(crate) fn req(name: &str, kind: ReqKind) -> Requirement {
        Requirement {
            name: name.into(),
            kind,
            line: 1,
            links: Vec::new(),
            on: None,
        }
    }

    pub(crate) fn job<'a>(s: &'a Shape, reqs: &'a [Requirement], ov: &'a Overrides) -> Job<'a> {
        Job {
            shape: Some(s),
            volume: Some(s.volume()),
            ..Job::new("part", reqs, ov)
        }
    }

    /// A 10mm cube with a 4mm cube cavity in the middle.
    pub(crate) fn hollow_cube() -> Shape {
        let mut s = cuboid([0.0; 3], [10.0; 3]);
        let inner = cuboid([3.0; 3], [7.0; 3]);
        let base = s.positions.len() as u32;
        s.positions.extend(inner.positions.iter().copied());
        s.triangles.extend(
            inner
                .triangles
                .iter()
                .map(|t| [t[0] + base, t[2] + base, t[1] + base]),
        );
        s.face_of_tri
            .extend(inner.face_of_tri.iter().map(|f| f + 6));
        s.faces.extend(inner.faces);
        s
    }

    fn rules(d: &Derivation) -> Vec<(&'static str, CheckOutcome)> {
        d.checks.iter().map(|c| (c.rule, c.outcome)).collect()
    }

    #[test]
    fn derives_pa12_and_passes_a_solid_block() {
        let s = cuboid([0.0; 3], [20.0, 20.0, 10.0]);
        let ov = Overrides::default();
        let t = Powder {
            bed: Some([340.0, 340.0, 600.0]),
            ..Powder::generic()
        };
        let d = t.derive(&job(&s, &[], &ov));
        assert_eq!(d.process, "sls");
        assert_eq!(d.material.as_ref().unwrap().value, "PA12 (nylon 12)");
        assert_eq!(d.also, vec!["PA11".to_string(), "TPU 88A".into()]);
        assert!(d.settings.is_empty());
        assert!(
            d.reasons
                .iter()
                .any(|r| r.starts_with("layer and orientation")),
            "{:?}",
            d.reasons
        );
        assert_eq!(
            rules(&d),
            vec![
                ("sls/min_wall", CheckOutcome::Pass),
                ("sls/escape", CheckOutcome::Pass),
                ("sls/bed", CheckOutcome::Pass),
            ]
        );
        assert_eq!(d.pins, vec![("material", "pa12".to_string())]);
        assert_eq!(t.outputs(), vec![Output::Mesh("3mf")]);
        assert_eq!(t.make_labels(), &["material", "rotate"]);
    }

    #[test]
    fn requirements_rank_and_weigh() {
        let s = cuboid([0.0; 3], [10.0, 10.0, 10.0]);
        let ov = Overrides::default();
        let t = Powder::generic_for("mjf").unwrap();
        let reqs = [
            req(
                "hit",
                ReqKind::Load {
                    force: 10.0,
                    duty: Duty::Impact,
                    on: false,
                    dir: None,
                    held: false,
                },
            ),
            req("light", ReqKind::Weight { max: 1.2 }),
            req("heavy", ReqKind::Weight { max: 1.0 }),
            req("fit", ReqKind::Accuracy { tol: 0.1 }),
            req("smooth", ReqKind::Finish(Finish::Smooth)),
            req("out", ReqKind::Environment(Environment::Outdoor)),
        ];
        let d = t.derive(&job(&s, &reqs, &ov));
        // the toughest first in table order
        assert_eq!(d.material.as_ref().unwrap().value, "PA11");
        let st = |n: &str| d.statuses.iter().find(|s| s.name == n).unwrap().status;
        // 1 cm³ of PA11 is 1.05 g, solid
        assert_eq!(st("light"), Status::Met);
        assert_eq!(st("heavy"), Status::Violated);
        assert_eq!(st("fit"), Status::Violated);
        assert_eq!(st("smooth"), Status::Unverified);
        assert_eq!(st("out"), Status::Met);
        assert_eq!(st("hit"), Status::Unverified);
        assert_eq!(d.checks[0].rule, "mjf/min_wall");
        assert_eq!(d.checks.len(), 3, "no bed, no bed rule");
        // a load without `held:` isn't estimated
        assert_eq!(d.checks[2].rule, "strength");
        assert_eq!(d.checks[2].outcome, CheckOutcome::NotChecked);
    }

    #[test]
    fn thin_walls_fail_with_a_thicken_fix() {
        let s = cuboid([0.0; 3], [20.0, 10.0, 0.5]);
        let ov = Overrides::default();
        let d = Powder::generic().derive(&job(&s, &[], &ov));
        let c = &d.checks[0];
        assert_eq!(c.outcome, CheckOutcome::Fail);
        assert_eq!(c.note.as_deref(), Some("thinnest 0.5mm"));
        assert!(c.findings[0].message.contains("SLS needs 0.8mm"), "{c:?}");
        assert_eq!(
            c.findings[0].fix,
            Some(Fix::Thicken {
                measured: 0.5,
                needed: 0.8
            })
        );
    }

    #[test]
    fn a_closed_cavity_traps_powder() {
        let s = hollow_cube();
        let ov = Overrides::default();
        let d = Powder::generic().derive(&job(&s, &[], &ov));
        let c = &d.checks[1];
        assert_eq!(c.rule, "sls/escape");
        assert_eq!(c.outcome, CheckOutcome::Fail);
        assert_eq!(c.findings.len(), 1);
        let f = &c.findings[0];
        assert!(f.message.contains("cavity of 64mm³"), "{f:?}");
        assert_eq!(f.faces, vec![6, 7, 8, 9, 10, 11]);
        assert!(f.help.as_ref().unwrap().contains("escape holes of 4mm"));
        assert_eq!(
            f.fix,
            Some(Fix::Drain {
                d: 4.0,
                value: "escape_d"
            })
        );
        // 3mm walls are fine
        assert_eq!(d.checks[0].outcome, CheckOutcome::Pass);
    }

    #[test]
    fn the_bed_may_be_used_any_way_round() {
        let ov = Overrides::default();
        let t = Powder {
            bed: Some([370.0, 274.0, 370.0]),
            ..Powder::generic_for("mjf").unwrap()
        };
        // too tall standing, fits lying down: the service turns it
        let s = cuboid([0.0; 3], [100.0, 100.0, 360.0]);
        assert_eq!(
            t.derive(&job(&s, &[], &ov)).checks[2].outcome,
            CheckOutcome::Pass
        );
        let s = cuboid([0.0; 3], [300.0, 300.0, 300.0]);
        let d = t.derive(&job(&s, &[], &ov));
        assert_eq!(d.checks[2].rule, "mjf/bed");
        assert_eq!(d.checks[2].outcome, CheckOutcome::Fail);
        // no geometry: nothing checked
        let reqs: [Requirement; 0] = [];
        let d = t.derive(&Job::new("p", &reqs, &ov));
        assert!(
            d.checks
                .iter()
                .all(|c| c.outcome == CheckOutcome::NotChecked)
        );
    }

    #[test]
    fn values_labels_and_materials() {
        let mut t = Powder::generic();
        assert_eq!(t.value("process"), Some(Ok(Quantity::Word("sls"))));
        assert_eq!(t.value("escape_d"), Some(Ok(Quantity::Length(4.0))));
        assert_eq!(t.value("clearance"), Some(Ok(Quantity::Length(0.5))));
        assert_eq!(t.value("nozzle"), None);
        assert!(t.check_material("pla").is_err());
        let e = t
            .set(
                "materials",
                LabelValue::Words(vec!["pa12".into(), "pla".into()]),
            )
            .unwrap_err();
        assert!(e.contains("`pla` is not an SLS material"), "{e}");
        assert_eq!(t.materials, None);
        t.set("materials", LabelValue::Words(vec!["pa11".into()]))
            .unwrap();
        assert!(t.check_material("pa12").is_err());
        // a later list replaces it
        t.set("materials", LabelValue::Words(vec!["pa12".into()]))
            .unwrap();
        t.set("xy_tolerance", LabelValue::Length(0.2)).unwrap();
        t.set("bed", LabelValue::Size(vec![100.0, 100.0, 100.0]))
            .unwrap();
        assert!(t.set("bed", LabelValue::Size(vec![1.0, 2.0])).is_err());
        assert!(t.set("nozzle", LabelValue::Length(0.4)).is_err());
        assert_eq!(t.bed, Some([100.0; 3]));
        let ov = Overrides {
            material: Some("pa12".into()),
            ..Overrides::default()
        };
        let reqs: [Requirement; 0] = [];
        assert!(t.derive(&Job::new("p", &reqs, &ov)).pins.is_empty());
    }

    #[test]
    fn from_profiles() {
        for (id, process, bed) in [
            ("generic/sls-pa12", "sls", [340.0, 340.0, 600.0]),
            ("generic/mjf-pa12", "mjf", [370.0, 274.0, 370.0]),
        ] {
            let src = profile::bundled(id).unwrap();
            let p = Arc::new(Profile::parse(id, src, Origin::Bundled).unwrap());
            let t = Powder::from_profile(p).unwrap();
            assert_eq!(t.process, process);
            assert_eq!(t.bed, Some(bed));
            assert_eq!(t.min_wall, 0.8);
            assert_eq!(t.catalog.len(), 3);
            assert!(t.source().starts_with(&format!("service {id}: ")));
        }
        let src = profile::bundled("creality/k1").unwrap();
        let p = Arc::new(Profile::parse("creality/k1", src, Origin::Bundled).unwrap());
        assert!(
            Powder::from_profile(p)
                .unwrap_err()
                .contains("not for sls or mjf")
        );
        let own = "[profile]\nname = \"S\"\nkind = \"machine\"\nprocess = \"sls\"\n[values]\nmin_wall = 1\nfoo_gap = 0.4\n[[material]]\nid = \"pla\"\n";
        let p = Arc::new(Profile::parse("x/s", own, Origin::Bundled).unwrap());
        let e = Powder::from_profile(p).unwrap_err();
        assert!(e.contains("not a bundled sls material"), "{e}");
        let own = own.replace("[[material]]\nid = \"pla\"\n", "");
        let p = Arc::new(Profile::parse("x/s", &own, Origin::Bundled).unwrap());
        let t = Powder::from_profile(p).unwrap();
        assert_eq!(t.min_wall, 1.0);
        assert_eq!(t.value("foo_gap"), Some(Ok(Quantity::Length(0.4))));
        assert!(t.source().starts_with("profile x/s: "));
    }
}
