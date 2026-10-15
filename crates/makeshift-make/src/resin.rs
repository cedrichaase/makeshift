//! Resin printing (MSLA/SLA): a phase 4 process (spec §16.3–§16.5).
//!
//! A resin print is solid, so its mass follows from the volume, and its
//! settings are few: the layer height follows `finish`. Exposure depends on
//! the resin and is never derived: it comes from the resin's own slicer
//! profile. Material choice is filter-then-rank, as for FDM. The design
//! rules check the thinnest wall, closed voids (resin stays trapped in
//! them, and each peel's suction can crack the part) and the build volume.

use std::sync::Arc;

use crate::geometry::{self, Shape};
use crate::materials::{self, Material};
use crate::profile::{self, Profile};
use crate::rank::{self, Noun, accuracy_status, finish};
use crate::{
    Check, CheckOutcome, Choice, Configure, Cost, Derivation, Finding, Finish, Fix, Job, LabelKind,
    LabelValue, Output, Process, Quantity, ReqKind, Requirement, Status, and_list, num,
};

/// A `resin` target: generic values, or a profile's (`via:`), and the
/// target's labels over either.
#[derive(Clone, Debug, PartialEq)]
pub struct Resin {
    /// The machine's layer height, mm.
    pub layer: f64,
    /// What it holds in xy, ± mm.
    pub xy_tolerance: f64,
    /// The resins it has; `None`: every one of the catalogue.
    pub materials: Option<Vec<String>>,
    /// Diametral hole allowance, mm (`fit: target.hole_fit`).
    pub hole_fit: f64,
    /// Press-fit allowance, mm.
    pub press_fit: f64,
    /// Clearance between moving parts, per side, mm.
    pub clearance: f64,
    /// The thinnest unsupported wall it prints, mm.
    pub min_wall: f64,
    /// The smallest hole that stays open, mm.
    pub min_hole: f64,
    /// The drain hole diameter it needs, mm.
    pub drain_d: f64,
    /// The build volume, mm; `None`: not checked.
    pub bed: Option<[f64; 3]>,
    /// What the machine can have: the bundled resins, or a profile's, in
    /// ranking order. `materials:` narrows it.
    pub catalog: Vec<Material>,
    /// A profile's own `[values]`.
    pub extra: Vec<(String, Quantity)>,
    pub profile: Option<Arc<Profile>>,
}

impl Default for Resin {
    fn default() -> Self {
        Resin {
            layer: 0.05,
            xy_tolerance: 0.1,
            materials: None,
            hole_fit: 0.2,
            press_fit: 0.05,
            clearance: 0.5,
            // unsupported walls on consumer MSLA; Formlabs' 0.4 is for
            // walls joined on two sides
            min_wall: 0.6,
            min_hole: 0.8,
            drain_d: 3.5,
            bed: None,
            catalog: materials::for_process("resin")
                .into_iter()
                .cloned()
                .collect(),
            extra: Vec::new(),
            profile: None,
        }
    }
}

/// The `[machine]` keys of a resin profile.
const MACHINE_KEYS: &[&str] = &["bed", "xy_tolerance", "layer"];

/// The `[values]` keys a resin profile can set; any other key is a value of
/// its own.
const VALUE_KEYS: &[&str] = &[
    "min_wall",
    "min_hole",
    "drain_d",
    "hole_fit",
    "press_fit",
    "clearance",
];

/// Cup floors smaller than this don't count, mm²: a blind pin hole
/// facing up is no suction cup to speak of.
const CUP_AREA: f64 = 25.0;

/// The labels `resin` takes besides `via:`, in canonical order.
pub const LABELS: &[(&str, LabelKind)] = &[
    ("materials", LabelKind::Words),
    ("layer", LabelKind::Length),
    ("hole_fit", LabelKind::Length),
    ("press_fit", LabelKind::Length),
    ("clearance", LabelKind::Length),
    ("xy_tolerance", LabelKind::Length),
    ("bed", LabelKind::Size3),
];

const VALUES: &[&str] = &[
    "process",
    "layer",
    "min_wall",
    "min_hole",
    "drain_d",
    "hole_fit",
    "press_fit",
    "clearance",
    "xy_tolerance",
];

const MAKE_LABELS: &[&str] = &["material", "layer", "rotate"];

const NOUN: Noun = Noun {
    label: "material",
    what: "resin",
};

/// The layer `finish smooth` asks for, at most, mm.
const SMOOTH_LAYER: f64 = 0.03;

/// How much thinner than the minimum a wall may measure before it is
/// reported: the mesh's chords cut curved walls slightly.
const WALL_SLACK: f64 = 0.05;

impl Resin {
    fn material(&self, id: &str) -> Option<&Material> {
        self.catalog.iter().find(|m| m.id == id)
    }

    /// What the target can print, and the lines that say why.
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

    /// The design rules on the body as printed.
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
                "resin/min_wall",
                format!("min wall ≥ {}mm", num(self.min_wall)),
            ),
            blank("resin/drain", "no closed voids that trap resin".into()),
            blank(
                "resin/cup",
                "no cups open towards the film as printed".into(),
            ),
        ];
        if let Some(b) = self.bed {
            out.push(blank(
                "resin/bed",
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
        self.check_cups(s, &mut out[2]);
        if let Some(c) = out.get_mut(3) {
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
                    "the wall {between} is {}mm thick; this resin printer needs {}mm for a wall standing on its own{more}",
                    num(round2(t.thickness)),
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
        if voids.is_empty() {
            c.outcome = CheckOutcome::Pass;
            c.note = Some("no closed voids".into());
            return;
        }
        c.outcome = CheckOutcome::Fail;
        for v in &voids {
            let names = s.face_names(&v.faces);
            let at = if names.iter().all(|n| n == "a face") {
                String::new()
            } else {
                format!(" inside {}", and_list(&names))
            };
            c.findings.push(Finding {
                rule: c.rule,
                message: format!(
                    "a closed void of {}mm³{at} traps uncured resin, and the suction on each peel can crack the part",
                    num(v.volume.abs().round().max(1.0))
                ),
                faces: v.faces.clone(),
                help: Some(format!(
                    "add at least two drain holes of {}mm (`target.drain_d`), one near the build plate (its lowest point as printed is at z = {}mm) and one as a vent; or make it solid",
                    num(self.drain_d),
                    num(round2(v.lowest[2]))
                )),
                fix: Some(Fix::Drain {
                    d: self.drain_d,
                    value: "drain_d",
                }),
            });
        }
    }

    /// Hollows open upwards as printed (§16.8, phase 6): suction cups.
    fn check_cups(&self, s: &Shape, c: &mut Check) {
        let cups = geometry::cups(s, CUP_AREA);
        c.outcome = if cups.is_empty() {
            CheckOutcome::Pass
        } else {
            CheckOutcome::Fail
        };
        if cups.is_empty() {
            c.note = Some("none".into());
        }
        for cup in cups.iter().take(3) {
            c.findings.push(Finding {
                rule: c.rule,
                message: format!(
                    "{} is the floor of a hollow open towards the film as printed ({}mm²): each peel pulls a vacuum in it, which can tear the print off its supports",
                    s.face_name(cup.face),
                    num(cup.area.round())
                ),
                faces: vec![cup.face],
                help: Some(format!(
                    "print it turned so the hollow opens towards the build plate (`make … rotate:`), or vent its floor with a {}mm hole (`target.drain_d`)",
                    num(self.drain_d)
                )),
                fix: Some(Fix::Orient),
            });
        }
    }

    fn check_bed(&self, s: &Shape, c: &mut Check) {
        let Some(bed) = self.bed else { return };
        let (lo, hi) = s.bbox();
        let size = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
        let dims = |v: [f64; 3]| {
            format!(
                "{} × {} × {}mm",
                num(round2(v[0])),
                num(round2(v[1])),
                num(round2(v[2]))
            )
        };
        c.note = Some(dims(size));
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
                    "the body is {} as printed; the build volume is {} × {} × {}mm",
                    dims(size),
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

fn positive(label: &str, v: f64) -> Result<f64, String> {
    if v > 0.0 {
        Ok(v)
    } else {
        Err(format!("`{label}:` must be positive"))
    }
}

fn not_negative(label: &str, v: f64) -> Result<f64, String> {
    if v >= 0.0 {
        Ok(v)
    } else {
        Err(format!("`{label}:` can't be negative"))
    }
}

impl Configure for Resin {
    fn labels() -> &'static [(&'static str, LabelKind)] {
        LABELS
    }

    fn generic() -> Self {
        Resin::default()
    }

    fn from_profile(p: Arc<Profile>) -> Result<Resin, String> {
        if p.process != "resin" {
            return Err(format!(
                "the profile {} is for `{}`, not `resin`",
                p.id, p.process
            ));
        }
        p.known_keys(MACHINE_KEYS)?;
        if p.slicer != profile::Slicer::default() {
            return Err(
                "slicer: a resin profile has no [slicer] presets; a material's `slicer` names its resin profile"
                    .into(),
            );
        }
        let m = &p.machine;
        let mut t = Resin::default();
        if let Some(b) = profile::lengths(m, "machine", "bed", 3)? {
            t.bed = Some([b[0], b[1], b[2]]);
        }
        if let Some(l) = profile::length(m, "machine", "layer")? {
            if l <= 0.0 {
                return Err("machine.layer must be positive".into());
            }
            t.layer = l;
        }
        if let Some(x) = profile::length(m, "machine", "xy_tolerance")? {
            t.xy_tolerance = x;
        }
        let v = &p.values;
        for (key, slot) in [
            ("min_wall", &mut t.min_wall),
            ("min_hole", &mut t.min_hole),
            ("drain_d", &mut t.drain_d),
            ("hole_fit", &mut t.hole_fit),
            ("press_fit", &mut t.press_fit),
            ("clearance", &mut t.clearance),
        ] {
            if let Some(x) = profile::length(v, "values", key)? {
                *slot = x;
            }
        }
        for (key, x) in [
            ("min_wall", t.min_wall),
            ("min_hole", t.min_hole),
            ("drain_d", t.drain_d),
        ] {
            if x <= 0.0 {
                return Err(format!("values.{key} must be positive"));
            }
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
        let len = |v: &LabelValue| match v {
            LabelValue::Length(x) => Ok(*x),
            _ => Err(format!("`{label}:` takes a length")),
        };
        match label {
            "materials" => {
                let LabelValue::Words(ids) = v else {
                    return Err(
                        "`materials:` takes resin ids: `materials: [resin_standard, resin_tough]`"
                            .into(),
                    );
                };
                if ids.is_empty() {
                    return Err("`materials:` needs at least one resin".into());
                }
                self.materials = None;
                for id in &ids {
                    self.check_material(id)?;
                }
                self.materials = Some(ids);
            }
            "layer" => self.layer = positive(label, len(&v)?)?,
            "hole_fit" => self.hole_fit = not_negative(label, len(&v)?)?,
            "press_fit" => self.press_fit = not_negative(label, len(&v)?)?,
            "clearance" => self.clearance = not_negative(label, len(&v)?)?,
            "xy_tolerance" => self.xy_tolerance = not_negative(label, len(&v)?)?,
            "bed" => match v {
                LabelValue::Size(s) if s.len() == 3 => {
                    if s.iter().any(|x| *x <= 0.0) {
                        return Err("`bed:` must be positive in every direction".into());
                    }
                    self.bed = Some([s[0], s[1], s[2]]);
                }
                _ => return Err("`bed:` takes the build volume, `(211.68, 118.37, 220)`".into()),
            },
            other => {
                let names: Vec<&str> = LABELS.iter().map(|(n, _)| *n).collect();
                return Err(format!(
                    "`{other}:` is not a resin label; it has {}",
                    names.join(" ")
                ));
            }
        }
        Ok(())
    }
}

impl Process for Resin {
    fn name(&self) -> &'static str {
        "resin"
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
            "process" => Quantity::Word("resin"),
            "layer" => Quantity::Length(self.layer),
            "min_wall" => Quantity::Length(self.min_wall),
            "min_hole" => Quantity::Length(self.min_hole),
            "drain_d" => Quantity::Length(self.drain_d),
            "hole_fit" => Quantity::Length(self.hole_fit),
            "press_fit" => Quantity::Length(self.press_fit),
            "clearance" => Quantity::Length(self.clearance),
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
            return Err(match &self.profile {
                Some(p) if materials::for_process("resin").iter().any(|m| m.id == id) => format!(
                    "the profile {} doesn't list `{id}`; it has {}",
                    p.id,
                    ids.join(" ")
                ),
                Some(p) => format!(
                    "`{id}` is not a resin of the profile {}; it has {}",
                    p.id,
                    ids.join(" ")
                ),
                None => format!("`{id}` is not a resin; the table has {}", ids.join(" ")),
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
        // Chitubox, Lychee and PrusaSlicer all read STL
        vec![Output::Mesh("stl")]
    }

    fn write(&self, ext: &str, _job: &Job) -> Result<Vec<u8>, String> {
        Err(format!("resin writes no `.{ext}` itself"))
    }

    fn derive(&self, job: &Job) -> Derivation {
        let reqs = job.requirements;
        let ov = job.overrides;
        let (available, reasons) = self.available();
        let chosen = ov.material.as_deref().and_then(|id| self.material(id));
        let sel = rank::select(&available, reqs, reasons, chosen, NOUN);
        let picked = sel.picked;
        // a resin print is solid and isotropic enough
        let strength = crate::strength::assess(job, picked, false, None);

        // settings: the layer follows `finish`
        let finishes: Vec<(&Requirement, Finish)> = reqs
            .iter()
            .filter_map(|r| match r.kind {
                ReqKind::Finish(f) => Some((r, f)),
                _ => None,
            })
            .collect();
        let mut layer = self.layer;
        let mut finish_names = Vec::new();
        for (r, f) in &finishes {
            if *f == Finish::Smooth {
                layer = layer.min(SMOOTH_LAYER);
            }
            finish_names.push(r.name.clone());
        }
        let derived = format!("{}mm", num(layer));
        let layer_choice = match ov.layer {
            Some(l) => Choice {
                name: "layer",
                value: format!("{}mm", num(l)),
                overridden: true,
                why: Some(format!("derived: {derived}")),
            },
            None => Choice {
                name: "layer",
                value: derived,
                overridden: false,
                why: (!finish_names.is_empty()).then(|| format!("for {}", finish_names.join(", "))),
            },
        };
        let settings = vec![
            layer_choice,
            Choice {
                name: "exposure",
                value: "from the resin's own slicer profile".into(),
                overridden: false,
                why: Some(
                    "it depends on the resin, its colour and the printer: makeshift doesn't derive it"
                        .into(),
                ),
            },
        ];

        // statuses, in written order
        let mut statuses = Vec::new();
        for (i, r) in reqs.iter().enumerate() {
            let mut notes = Vec::new();
            let status = match &r.kind {
                k if rank::material_filter(k) => {
                    sel.material_status(r, reqs, &available, NOUN, &mut notes)
                }
                ReqKind::Accuracy { tol } => accuracy_status(*tol, self.xy_tolerance, &mut notes),
                ReqKind::Weight { max } => match (job.volume, picked) {
                    (Some(v), Some(m)) => {
                        // a resin print is solid: the mass is known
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
                    notes.push(
                        "supports leave marks where they touch: turn cosmetic faces away from them (`make … rotate:`)"
                            .into(),
                    );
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
                    notes.push(if picked.is_some_and(|m| m.price.is_some()) {
                        "it multiplies the price estimate; resin settings don't depend on it".into()
                    } else {
                        "resin doesn't use quantity".into()
                    });
                    Status::Unverified
                }
                _ => Status::Unverified,
            };
            statuses.push(finish(r, status, notes));
        }

        let mut details = Vec::new();
        if let Some(m) = picked {
            if let Some(s) = &m.spool {
                details.push(format!("resin: {s}"));
            }
            if let Some(p) = &m.price {
                let est = job.volume.and_then(|v| {
                    let g = v / 1000.0 * m.density;
                    p.of_mass(g, m.density).map(|c| (g, c))
                });
                let n = reqs.iter().find_map(|r| match r.kind {
                    ReqKind::Quantity(n) => Some(n),
                    _ => None,
                });
                let money = crate::fdm::money;
                details.push(match (est, n) {
                    (Some((g, c)), Some(n)) if n > 1 => format!(
                        "price {}: {}{} each ({} g, without supports), {}{} for {n}",
                        p.describe(),
                        money(c),
                        p.currency,
                        num(g.ceil()),
                        money(c * f64::from(n)),
                        p.currency
                    ),
                    (Some((g, c)), _) => format!(
                        "price {}: {}{} ({} g, without supports)",
                        p.describe(),
                        money(c),
                        p.currency,
                        num(g.ceil())
                    ),
                    (None, _) => format!("price {}", p.describe()),
                });
            }
        }
        let mut pins = Vec::new();
        if ov.material.is_none()
            && let Some(m) = picked
        {
            pins.push(("material", m.id.clone()));
        }
        if ov.layer.is_none() {
            pins.push(("layer", format!("{}mm", num(layer))));
        }
        Derivation {
            process: "resin",
            source: self.source(),
            material: sel.choice(NOUN),
            reasons: sel.reasons,
            also: sel.also,
            settings,
            details,
            statuses,
            checks: self
                .checks(job)
                .into_iter()
                .chain(strength.check())
                .collect(),
            pins,
            slicer: Vec::new(),
            slicer_filament: picked.and_then(|m| m.slicer.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::tests::cuboid;
    use crate::profile::Origin;
    use crate::{Duty, Environment, Overrides};

    fn req(name: &str, kind: ReqKind) -> Requirement {
        Requirement {
            name: name.into(),
            kind,
            line: 1,
            links: Vec::new(),
            on: None,
        }
    }

    fn job<'a>(s: &'a Shape, reqs: &'a [Requirement], ov: &'a Overrides) -> Job<'a> {
        Job {
            shape: Some(s),
            volume: Some(s.volume()),
            ..Job::new("part", reqs, ov)
        }
    }

    fn status(d: &Derivation, name: &str) -> Status {
        d.statuses.iter().find(|s| s.name == name).unwrap().status
    }

    fn check<'d>(d: &'d Derivation, rule: &str) -> &'d Check {
        d.checks.iter().find(|c| c.rule == rule).unwrap()
    }

    /// A 10mm cube with a 4mm cavity inside, its faces 6–11.
    fn hollow() -> Shape {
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

    const PROFILE: &str = r#"
[profile]
name = "R"
kind = "machine"
process = "resin"

[machine]
bed = [100, 60, 150]
layer = 0.04

[values]
drain_d = 2
key_gap = 0.3

[[material]]
id = "resin_tough"
slicer = "Siraya Blu"
price = "30EUR/kg"

[[material]]
id = "resin_standard"
"#;

    #[test]
    fn no_requirements_take_standard_resin() {
        let s = cuboid([0.0; 3], [10.0; 3]);
        let ov = Overrides::default();
        let d = Resin::default().derive(&job(&s, &[], &ov));
        assert_eq!(d.process, "resin");
        assert_eq!(d.material.as_ref().unwrap().value, "standard resin");
        assert_eq!(d.settings[0].value, "0.05mm");
        assert_eq!(d.settings[1].name, "exposure");
        assert_eq!(
            d.pins,
            vec![
                ("material", "resin_standard".to_string()),
                ("layer", "0.05mm".to_string())
            ]
        );
        assert!(d.slicer.is_empty());
        assert!(
            d.checks.iter().all(|c| c.outcome == CheckOutcome::Pass),
            "{:?}",
            d.checks
        );
        assert_eq!(d.checks.len(), 3, "no bed: not checked");
    }

    #[test]
    fn requirements_choose_the_resin() {
        let s = cuboid([0.0; 3], [10.0; 3]);
        let ov = Overrides::default();
        let t = Resin::default();
        let hot = req(
            "hot",
            ReqKind::Temperature {
                min: None,
                max: Some(100.0),
            },
        );
        let d = t.derive(&job(&s, std::slice::from_ref(&hot), &ov));
        assert_eq!(d.material.as_ref().unwrap().value, "high-temp resin");
        assert_eq!(status(&d, "hot"), Status::Met);
        let hit = req(
            "hit",
            ReqKind::Load {
                force: 10.0,
                duty: Duty::Impact,
                on: false,
                dir: None,
                held: false,
            },
        );
        let d = t.derive(&job(&s, std::slice::from_ref(&hit), &ov));
        assert_eq!(d.material.as_ref().unwrap().value, "flexible resin (80A)");
        assert_eq!(status(&d, "hit"), Status::Unverified);
        // every resin yellows outdoors
        let out = req("out", ReqKind::Environment(Environment::Outdoor));
        let d = t.derive(&job(&s, std::slice::from_ref(&out), &ov));
        assert!(d.material.is_none());
        assert_eq!(status(&d, "out"), Status::Violated);
        let food = req("food", ReqKind::Contact("food".into()));
        let d = t.derive(&job(&s, std::slice::from_ref(&food), &ov));
        assert!(d.material.is_none());
        // `materials:` narrows, an override wins
        let mut t = Resin::default();
        t.set(
            "materials",
            LabelValue::Words(vec!["resin_tough".into(), "resin_washable".into()]),
        )
        .unwrap();
        let d = t.derive(&job(&s, &[], &ov));
        assert_eq!(d.material.as_ref().unwrap().value, "tough resin (ABS-like)");
        assert!(
            d.reasons[0].starts_with("this target has"),
            "{:?}",
            d.reasons
        );
        let ov = Overrides {
            material: Some("resin_washable".into()),
            layer: Some(0.1),
            ..Overrides::default()
        };
        let d = t.derive(&job(&s, &[], &ov));
        assert!(d.material.as_ref().unwrap().overridden);
        assert!(d.settings[0].overridden);
        assert!(d.pins.is_empty(), "{:?}", d.pins);
    }

    #[test]
    fn finish_weight_quantity_and_accuracy() {
        let s = cuboid([0.0; 3], [10.0; 3]);
        let ov = Overrides::default();
        let reqs = [
            req("smooth", ReqKind::Finish(Finish::Smooth)),
            req("light", ReqKind::Weight { max: 2.0 }),
            req("feather", ReqKind::Weight { max: 1.0 }),
            req("fit", ReqKind::Accuracy { tol: 0.05 }),
            req("ten", ReqKind::Quantity(10)),
        ];
        let d = Resin::default().derive(&job(&s, &reqs, &ov));
        assert_eq!(d.settings[0].value, "0.03mm");
        assert_eq!(d.settings[0].why.as_deref(), Some("for smooth"));
        assert_eq!(status(&d, "smooth"), Status::Unverified);
        assert!(d.statuses[0].notes[0].contains("supports"));
        // 1cm³ of standard resin is 1.15 g, solid
        assert_eq!(status(&d, "light"), Status::Met);
        assert_eq!(status(&d, "feather"), Status::Violated);
        assert_eq!(status(&d, "fit"), Status::Violated);
        assert_eq!(status(&d, "ten"), Status::Unverified);
        // visible keeps the machine layer
        let reqs = [req("v", ReqKind::Finish(Finish::Visible))];
        let d = Resin::default().derive(&job(&s, &reqs, &ov));
        assert_eq!(d.settings[0].value, "0.05mm");
    }

    #[test]
    fn thin_walls_fail() {
        let s = cuboid([0.0; 3], [20.0, 10.0, 0.4]);
        let ov = Overrides::default();
        let d = Resin::default().derive(&job(&s, &[], &ov));
        let c = check(&d, "resin/min_wall");
        assert_eq!(c.outcome, CheckOutcome::Fail);
        match c.findings[0].fix {
            Some(Fix::Thicken { measured, needed }) => {
                assert!((measured - 0.4).abs() < 1e-6);
                assert_eq!(needed, 0.6);
            }
            ref f => panic!("{f:?}"),
        }
        assert!(c.findings[0].message.contains("0.4mm thick"), "{c:?}");
    }

    #[test]
    fn closed_voids_need_drain_holes() {
        let s = hollow();
        let ov = Overrides::default();
        let d = Resin::default().derive(&job(&s, &[], &ov));
        let c = check(&d, "resin/drain");
        assert_eq!(c.outcome, CheckOutcome::Fail);
        assert_eq!(c.findings.len(), 1);
        let f = &c.findings[0];
        assert_eq!(f.faces, vec![6, 7, 8, 9, 10, 11]);
        assert!(f.message.contains("64mm³"), "{}", f.message);
        assert!(f.help.as_ref().unwrap().contains("3.5mm"), "{f:?}");
        assert!(f.help.as_ref().unwrap().contains("z = 3mm"), "{f:?}");
        assert_eq!(
            f.fix,
            Some(Fix::Drain {
                d: 3.5,
                value: "drain_d"
            })
        );
        // the walls around it are 3mm: fine
        assert_eq!(check(&d, "resin/min_wall").outcome, CheckOutcome::Pass);
        let s = cuboid([0.0; 3], [10.0; 3]);
        let d = Resin::default().derive(&job(&s, &[], &ov));
        let c = check(&d, "resin/drain");
        assert_eq!(c.outcome, CheckOutcome::Pass);
        assert_eq!(c.note.as_deref(), Some("no closed voids"));
    }

    #[test]
    fn the_build_volume_may_turn_about_z() {
        let mut t = Resin::default();
        t.set("bed", LabelValue::Size(vec![211.68, 118.37, 220.0]))
            .unwrap();
        let ov = Overrides::default();
        let s = cuboid([0.0; 3], [100.0, 200.0, 10.0]);
        let d = t.derive(&job(&s, &[], &ov));
        assert_eq!(check(&d, "resin/bed").outcome, CheckOutcome::Pass);
        let s = cuboid([0.0; 3], [100.0, 250.0, 10.0]);
        let d = t.derive(&job(&s, &[], &ov));
        let c = check(&d, "resin/bed");
        assert_eq!(c.outcome, CheckOutcome::Fail);
        assert_eq!(c.findings[0].fix, Some(Fix::Orient));
        // without geometry nothing is checked
        let d = t.derive(&Job::new("p", &[], &ov));
        assert!(
            d.checks
                .iter()
                .all(|c| c.outcome == CheckOutcome::NotChecked)
        );
        assert_eq!(d.checks.len(), 4);
    }

    #[test]
    fn labels_and_values() {
        let names: Vec<&str> = Resin::labels().iter().map(|(n, _)| *n).collect();
        assert_eq!(
            names,
            [
                "materials",
                "layer",
                "hole_fit",
                "press_fit",
                "clearance",
                "xy_tolerance",
                "bed"
            ]
        );
        let mut t = Resin::generic();
        assert_eq!(t.value("process"), Some(Ok(Quantity::Word("resin"))));
        assert_eq!(t.value("drain_d"), Some(Ok(Quantity::Length(3.5))));
        assert_eq!(t.value("min_wall"), Some(Ok(Quantity::Length(0.6))));
        assert_eq!(t.value("clearance"), Some(Ok(Quantity::Length(0.5))));
        assert_eq!(t.value("nozzle"), None);
        assert_eq!(t.value_names().len(), VALUES.len());
        t.set("clearance", LabelValue::Length(0.3)).unwrap();
        assert_eq!(t.value("clearance"), Some(Ok(Quantity::Length(0.3))));
        assert!(t.set("hole_fit", LabelValue::Length(-0.1)).is_err());
        assert!(t.set("layer", LabelValue::Length(0.0)).is_err());
        assert!(t.set("layer", LabelValue::Bool(true)).is_err());
        assert!(t.set("bed", LabelValue::Size(vec![1.0, 2.0])).is_err());
        assert!(t.set("bed", LabelValue::Size(vec![1.0, 0.0, 2.0])).is_err());
        assert!(t.set("nozzle", LabelValue::Length(0.4)).is_err());
        let e = t
            .set("materials", LabelValue::Words(vec!["pla".into()]))
            .unwrap_err();
        assert!(e.contains("not a resin"), "{e}");
        assert!(t.check_material("resin_flexible").is_ok());
        t.set("materials", LabelValue::Words(vec!["resin_tough".into()]))
            .unwrap();
        assert!(t.check_material("resin_flexible").is_err());
        assert_eq!(t.outputs(), vec![Output::Mesh("stl")]);
        let ov = Overrides::default();
        assert!(t.write("stl", &Job::new("p", &[], &ov)).is_err());
        assert_eq!(t.make_labels(), ["material", "layer", "rotate"]);
    }

    #[test]
    fn from_a_profile() {
        let p = Profile::parse("x/r", PROFILE, Origin::Bundled).unwrap();
        let t = Resin::from_profile(Arc::new(p)).unwrap();
        assert_eq!(t.bed, Some([100.0, 60.0, 150.0]));
        assert_eq!(t.layer, 0.04);
        assert_eq!(t.value("drain_d"), Some(Ok(Quantity::Length(2.0))));
        assert_eq!(t.value("key_gap"), Some(Ok(Quantity::Length(0.3))));
        let e = t.check_material("resin_flexible").unwrap_err();
        assert!(e.contains("doesn't list"), "{e}");
        let s = cuboid([0.0; 3], [10.0; 3]);
        let ov = Overrides::default();
        let d = t.derive(&job(&s, &[req("n", ReqKind::Quantity(4))], &ov));
        assert_eq!(d.material.as_ref().unwrap().value, "tough resin (ABS-like)");
        assert_eq!(d.slicer_filament.as_deref(), Some("Siraya Blu"));
        assert_eq!(d.settings[0].value, "0.04mm");
        assert!(d.details[0].contains("for 4"), "{:?}", d.details);
        assert!(
            d.reasons[0].starts_with("the profile x/r has"),
            "{:?}",
            d.reasons
        );
        for (bad, msg) in [
            (
                PROFILE.replace("layer = 0.04", "nozzle = 0.4"),
                "machine.nozzle",
            ),
            (
                PROFILE.replace("layer = 0.04", "layer = 0"),
                "machine.layer",
            ),
            (
                PROFILE.replace("key_gap = 0.3", "process = 1"),
                "values.process",
            ),
            (
                PROFILE.replace("[values]", "[slicer]\nprinter = \"x\"\n\n[values]"),
                "slicer",
            ),
            (
                PROFILE.replace("process = \"resin\"", "process = \"fdm\""),
                "not `resin`",
            ),
        ] {
            let p = Profile::parse("x/r", &bad, Origin::Bundled).unwrap();
            let e = Resin::from_profile(Arc::new(p)).unwrap_err();
            assert!(e.contains(msg), "{e}");
        }
    }

    #[test]
    fn a_box_open_at_the_top_is_a_cup() {
        // 10 x 10 cells of 2mm: a 4mm high tray with a 12 x 12mm well, 2mm deep
        let tray = crate::milling::tests::heightfield(10, 10, 2.0, &|x, y| {
            if (2..8).contains(&x) && (2..8).contains(&y) {
                2.0
            } else {
                4.0
            }
        });
        let ov = Overrides::default();
        let d = Resin::default().derive(&job(&tray, &[], &ov));
        let c = d.checks.iter().find(|c| c.rule == "resin/cup").unwrap();
        assert_eq!(c.outcome, CheckOutcome::Fail, "{c:?}");
        assert_eq!(c.findings[0].fix, Some(Fix::Orient));
        // a block has no cup, and a well open at the side isn't walled in
        let d = Resin::default().derive(&job(&cuboid([0.0; 3], [20.0; 3]), &[], &ov));
        let c = d.checks.iter().find(|c| c.rule == "resin/cup").unwrap();
        assert_eq!(c.outcome, CheckOutcome::Pass);
        let step = crate::milling::tests::heightfield(10, 10, 2.0, &|x, _| {
            if x < 5 { 2.0 } else { 4.0 }
        });
        let d = Resin::default().derive(&job(&step, &[], &ov));
        let c = d.checks.iter().find(|c| c.rule == "resin/cup").unwrap();
        assert_eq!(c.outcome, CheckOutcome::Pass, "{c:?}");
    }

    #[test]
    fn bundled_profiles_build_their_process() {
        for (id, src) in profile::BUNDLED {
            let p = Arc::new(Profile::parse(id, src, Origin::Bundled).unwrap());
            match p.process.as_str() {
                "resin" => {
                    let t = Resin::from_profile(p).unwrap();
                    assert!(t.bed.is_some(), "{id}");
                    assert_eq!(t.layer, 0.05, "{id}");
                    assert_eq!(t.catalog.len(), 5, "{id}: any resin");
                }
                "fdm" => {
                    crate::Fdm::from_profile(p).unwrap();
                }
                "laser" => {
                    crate::Laser::from_profile(p).unwrap();
                }
                _ => {}
            }
        }
        let p = Profile::parse(
            "elegoo/saturn-4-ultra-16k",
            profile::bundled("elegoo/saturn-4-ultra-16k").unwrap(),
            Origin::Bundled,
        )
        .unwrap();
        assert_eq!(p.name, "Elegoo Saturn 4 Ultra 16K");
        let t = Resin::from_profile(Arc::new(p)).unwrap();
        assert_eq!(t.bed, Some([211.68, 118.37, 220.0]));
        let p = Profile::parse(
            "anycubic/photon-mono-m7-pro",
            profile::bundled("anycubic/photon-mono-m7-pro").unwrap(),
            Origin::Bundled,
        )
        .unwrap();
        assert_eq!(p.name, "Anycubic Photon Mono M7 Pro");
        let t = Resin::from_profile(Arc::new(p)).unwrap();
        assert_eq!(t.bed, Some([223.0, 126.0, 230.0]));
    }

    #[test]
    fn the_table_has_five_resins_in_order() {
        let ids: Vec<&str> = materials::for_process("resin")
            .iter()
            .map(|m| m.id.as_str())
            .collect();
        assert_eq!(
            ids,
            [
                "resin_standard",
                "resin_tough",
                "resin_washable",
                "resin_flexible",
                "resin_high_temp"
            ]
        );
        assert!(
            materials::for_process("resin")
                .iter()
                .all(|m| m.contact.is_empty() && m.uv == materials::Rating::Poor)
        );
    }
}
