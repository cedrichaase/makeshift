//! CNC routing, 2.5D (spec §16.3–§16.5, research note §6): a plate cut
//! from stock of its full height, milled from the top with a flat end
//! mill: through cuts and pockets at depths.
//!
//! The stock is chosen by the plate's height first, then by the
//! requirements, as the laser chooses. `make` writes the outline and the
//! pocket floors as SVG and DXF, one layer per operation and depth, and
//! the solid as STEP for CAM that reads floors from it. Toolpaths, tabs
//! and feeds stay in CAM; the geometry is never changed for the tool
//! (P1): inner corners that need the tool's radius say `target.tool_r`.

use std::sync::Arc;

use crate::geometry::{self, Plate, Shape};
use crate::materials::{self, Material, Stock};
use crate::milling::{self, Contour, Milled, NotMilled};
use crate::profile::{self, Profile};
use crate::rank::{self, Noun, Selection, accuracy_status, finish};
use crate::{
    Check, CheckOutcome, Choice, Configure, Cost, Derivation, Finding, Fix, Job, LabelKind,
    LabelValue, Output, Process, Quantity, ReqKind, Status, and_list, num,
};

/// A `cnc_router` target.
#[derive(Clone, Debug, PartialEq)]
pub struct Router {
    /// The stock it has; `None`: every bundled router stock.
    pub stock: Option<Vec<String>>,
    /// The end mill's diameter, mm.
    pub tool: f64,
    /// Its cutting length, mm: the deepest it cuts beside a wall.
    pub flute: f64,
    /// What it holds in xy, ± mm.
    pub xy_tolerance: f64,
    /// The work area x, y and the z clearance, mm; `None`: not checked.
    pub bed: Option<[f64; 3]>,
    /// The bundled stock, or a profile's, each with its material, in
    /// ranking order. `stock:` narrows it.
    pub catalog: Vec<(Stock, Material)>,
    /// A profile's own `[values]`.
    pub extra: Vec<(String, Quantity)>,
    pub profile: Option<Arc<Profile>>,
}

impl Default for Router {
    fn default() -> Self {
        Router {
            stock: None,
            tool: 6.35,
            flute: 19.0,
            xy_tolerance: 0.2,
            bed: None,
            catalog: materials::bundled_stock_for(NAME),
            extra: Vec::new(),
            profile: None,
        }
    }
}

const NAME: &str = "cnc_router";

const MACHINE_KEYS: &[&str] = &["bed", "xy_tolerance", "tool", "flute"];

/// The labels `cnc_router` takes besides `via:`, in canonical order.
pub const LABELS: &[(&str, LabelKind)] = &[
    ("stock", LabelKind::Words),
    ("tool", LabelKind::Length),
    ("flute", LabelKind::Length),
    ("xy_tolerance", LabelKind::Length),
    ("bed", LabelKind::Size3),
];

const VALUES: &[&str] = &[
    "process",
    "thickness",
    "min_web",
    "tool",
    "tool_r",
    "flute",
    "xy_tolerance",
];

const MAKE_LABELS: &[&str] = &["stock", "rotate"];

const NOUN: Noun = Noun {
    label: "stock",
    what: "stock",
};

/// How far a plate may be from the stock's thickness, mm.
const THICKNESS_TOL: f64 = 0.05;

/// What a material needs from the operator, for the report.
const CARE: &[(&str, &str)] = &[(
    "aluminium_6061",
    "aluminium needs care: a single-flute carbide bit, shallow passes (0.25–0.5mm) and lubricant",
)];

impl Router {
    fn stocks(&self) -> Vec<&Stock> {
        self.catalog
            .iter()
            .map(|(s, _)| s)
            .filter(|s| self.stock.as_ref().is_none_or(|l| l.contains(&s.id)))
            .collect()
    }

    fn stock_of(&self, id: &str) -> Option<&Stock> {
        self.catalog
            .iter()
            .find(|(s, _)| s.id == id)
            .map(|(s, _)| s)
    }

    fn material_of(&self, id: &str) -> Option<&Material> {
        self.catalog
            .iter()
            .find(|(s, _)| s.id == id)
            .map(|(_, m)| m)
    }

    fn single(&self) -> Result<&Stock, String> {
        match self.stocks()[..] {
            [s] => Ok(s),
            ref all => Err(format!(
                "this cnc_router target has {} stocks, so it has no single one; give it one with `stock: {}`",
                all.len(),
                all.first().map_or("plywood_12mm", |s| s.id.as_str())
            )),
        }
    }

    fn tool_r(&self) -> f64 {
        self.tool / 2.0
    }

    fn tool_name(&self) -> String {
        format!("{}mm end mill, {}mm flute", num(self.tool), num(self.flute))
    }

    fn select(&self, job: &Job) -> Picked<'_> {
        let milled = job.shape.map(milling::milled);
        let height = job.shape.filter(|s| !s.triangles.is_empty()).map(|s| {
            let (lo, hi) = s.bbox();
            hi[2] - lo[2]
        });
        let available: Vec<&Material> = self
            .stocks()
            .iter()
            .filter_map(|s| self.material_of(&s.id))
            .collect();
        let mut reasons = Vec::new();
        if let Some(list) = &self.stock {
            let names: Vec<String> = list
                .iter()
                .filter_map(|id| self.material_of(id).map(|m| m.name.clone()))
                .collect();
            reasons.push(format!("this target has {}", and_list(&names)));
        }
        let fits = |m: &Material, t: f64| {
            self.stock_of(&m.id)
                .is_some_and(|s| (s.thickness - t).abs() <= THICKNESS_TOL)
        };
        let fitting: Vec<&Material> = match height {
            Some(t) => {
                let out: Vec<String> = available
                    .iter()
                    .filter(|m| !fits(m, t))
                    .map(|m| m.name.clone())
                    .collect();
                if !out.is_empty() {
                    reasons.push(format!(
                        "the plate is {}mm thick: excludes {}",
                        num(round3(t)),
                        out.join(", ")
                    ));
                }
                available.iter().copied().filter(|m| fits(m, t)).collect()
            }
            None => available.clone(),
        };
        let chosen = job
            .overrides
            .stock
            .as_deref()
            .and_then(|id| self.material_of(id));
        let aim = rank::select(&available, job.requirements, Vec::new(), chosen, NOUN)
            .picked
            .and_then(|m| self.stock_of(&m.id));
        let sel = rank::select(&fitting, job.requirements, reasons, chosen, NOUN);
        Picked {
            sel,
            available,
            milled,
            aim,
        }
    }

    fn checks(&self, job: &Job, p: &Picked) -> Vec<Check> {
        let stock = p.sel.picked.and_then(|m| self.stock_of(&m.id));
        let blank = |rule: &'static str, title: String| Check {
            rule,
            title,
            outcome: CheckOutcome::NotChecked,
            note: None,
            findings: Vec::new(),
        };
        let tr = self.tool_r();
        let mut d25 = blank("cnc_router/2.5d", "milled from the top".into());
        let mut thick = blank("cnc_router/thickness", "as thick as the stock".into());
        let mut depth = blank(
            "cnc_router/depth",
            format!("cuts ≤ the {}mm flute", num(self.flute)),
        );
        let mut corner = blank(
            "cnc_router/corner",
            format!("inner corners r ≥ {}mm", num(tr)),
        );
        let mut slot = blank(
            "cnc_router/slot",
            format!("gaps ≥ the {}mm tool", num(self.tool)),
        );
        let mut web = blank(
            "cnc_router/min_web",
            match stock.or(p.aim) {
                Some(s) => format!("webs ≥ {}mm", num(s.min_web)),
                None => "webs wide enough for the stock".into(),
            },
        );
        let mut bed = self.bed.map(|b| {
            blank(
                "cnc_router/bed",
                format!(
                    "fits the work area {} × {}mm, {}mm clearance",
                    num(b[0]),
                    num(b[1]),
                    num(b[2])
                ),
            )
        });
        let done = |d25, thick, depth, corner, slot, web, bed: Option<Check>| {
            let mut v = vec![d25, thick, depth, corner, slot, web];
            v.extend(bed);
            v
        };
        let (s, m): (&Shape, &Milled) = match (job.shape, &p.milled) {
            (Some(s), Some(Ok(m))) => {
                d25.outcome = CheckOutcome::Pass;
                d25.note = Some(match m.levels.len() {
                    0 => "through cuts only".into(),
                    1 => "1 pocket depth".into(),
                    n => format!("{n} pocket depths"),
                });
                (s, m)
            }
            (Some(s), Some(Err(e))) => {
                d25.outcome = CheckOutcome::Fail;
                let (what, faces) = match e {
                    NotMilled::Empty => ("the body is empty".to_string(), Vec::new()),
                    NotMilled::Slanted(f) => (
                        format!(
                            "{} slant (chamfers, fillets on horizontal edges or tapers): a flat end mill cuts only floors and vertical walls",
                            and_list(&s.face_names(f))
                        ),
                        f.clone(),
                    ),
                    NotMilled::Undercut(f) => (
                        format!(
                            "{} can't be reached from above (undercuts)",
                            and_list(&s.face_names(f))
                        ),
                        f.clone(),
                    ),
                };
                let turn = !matches!(e, NotMilled::Empty) && milling::another_way_up(s);
                d25.findings.push(Finding {
                    rule: d25.rule,
                    message: format!("a 2.5D router mills from the top: {what}"),
                    faces,
                    help: Some(if turn {
                        "turn it with `make … rotate:` so the pockets face up".into()
                    } else {
                        "turn it with `make … rotate:` so the pockets face up, or cut it from two sides as two parts".into()
                    }),
                    fix: turn.then_some(Fix::Orient),
                });
                return done(d25, thick, depth, corner, slot, web, bed);
            }
            _ => {
                d25.note = Some("the body has no geometry to check".into());
                return done(d25, thick, depth, corner, slot, web, bed);
            }
        };
        let t = m.thickness;
        // thickness
        match stock {
            Some(st) if (st.thickness - t).abs() <= THICKNESS_TOL => {
                thick.outcome = CheckOutcome::Pass;
                thick.note = Some(format!("{}mm", num(st.thickness)));
            }
            _ => {
                thick.outcome = CheckOutcome::Fail;
                let aim = stock.or(p.aim);
                let mut have: Vec<String> = Vec::new();
                for s in self.stocks() {
                    let x = format!("{}mm", num(s.thickness));
                    if !have.contains(&x) {
                        have.push(x);
                    }
                }
                thick.findings.push(Finding {
                    rule: thick.rule,
                    message: match stock {
                        Some(st) => format!(
                            "the plate is {}mm thick; the stock {} is {}mm",
                            num(round3(t)),
                            self.material_of(&st.id).map_or("", |m| m.name.as_str()),
                            num(st.thickness)
                        ),
                        None => format!(
                            "the plate is {}mm thick; this target's stock is {}",
                            num(round3(t)),
                            and_list(&have)
                        ),
                    },
                    faces: Vec::new(),
                    help: Some(
                        "make the plate as thick as the stock: `target.thickness` says it where the target has one stock".into(),
                    ),
                    fix: aim.map(|a| Fix::Thickness {
                        measured: t,
                        stock: a.thickness,
                        value: self.single().ok().map(|_| "thickness"),
                    }),
                });
            }
        }
        // depth
        let deepest = m.levels.iter().map(|l| l.depth).fold(t, f64::max);
        depth.note = Some(format!("deepest {}mm", num(round3(deepest))));
        let help = "a tool with a longer flute (`flute:` on the target), or thinner stock";
        for l in m.levels.iter().filter(|l| l.depth > self.flute + 1e-6) {
            depth.findings.push(Finding {
                rule: depth.rule,
                message: format!(
                    "the pocket at {} is {}mm deep; the tool's flute is {}mm",
                    and_list(&s.face_names(&l.faces)),
                    num(round3(l.depth)),
                    num(self.flute)
                ),
                faces: l.faces.clone(),
                help: Some(help.into()),
                fix: None,
            });
        }
        if t > self.flute + 1e-6 {
            depth.findings.push(Finding {
                rule: depth.rule,
                message: format!(
                    "the through cut is {}mm deep; the tool's flute is {}mm",
                    num(round3(t)),
                    num(self.flute)
                ),
                faces: Vec::new(),
                help: Some(help.into()),
                fix: None,
            });
        }
        depth.outcome = outcome(&depth.findings);
        // corners, on a slice through each band
        let limit = tr - 0.01;
        let mut seen: Vec<([u32; 2], [i64; 2])> = Vec::new();
        let mut holes: Vec<milling::RoundHole> = Vec::new();
        let mut tightest: Option<f64> = None;
        for z in m.bands() {
            for c in milling::slice(s, z) {
                let (corners, hole) = milling::inner_corners(&c);
                if let Some(h) = hole
                    && h.radius * 1.03 < limit
                    && !holes.iter().any(|o| o.faces == h.faces)
                {
                    holes.push(h);
                }
                for k in corners {
                    tightest = Some(tightest.map_or(k.radius, |x: f64| x.min(k.radius)));
                    if k.radius * 1.03 >= limit {
                        continue;
                    }
                    let at = k.at.map(|x| (x * 100.0).round() as i64);
                    if seen.iter().any(|(w, a)| *w == k.walls && *a == at) {
                        continue;
                    }
                    seen.push((k.walls, at));
                    let r = round2(k.radius);
                    corner.findings.push(Finding {
                        rule: corner.rule,
                        message: format!(
                            "the inner corner between {} and {} is {}; the {}mm tool leaves r {}mm",
                            s.face_name(k.walls[0]),
                            s.face_name(k.walls[1]),
                            if r == 0.0 {
                                "sharp".to_string()
                            } else {
                                format!("r {}mm", num(r))
                            },
                            num(self.tool),
                            num(tr)
                        ),
                        faces: k.walls.to_vec(),
                        help: Some(
                            "fillet the corner with `r: target.tool_r`, or a dogbone where a square mating corner is needed".into(),
                        ),
                        fix: Some(Fix::Radius {
                            measured: r,
                            needed: tr,
                            value: Some("tool_r"),
                        }),
                    });
                }
            }
        }
        corner.note = tightest.map(|r| match round2(r) {
            0.0 => "tightest sharp".to_string(),
            r => format!("tightest r {}mm", num(r)),
        });
        corner.outcome = outcome(&corner.findings);
        // slots and small holes
        let gaps = milling::narrow_gaps(s, self.tool - 0.01);
        slot.note = gaps
            .first()
            .map(|g| format!("narrowest {}mm", num(round2(g.width))));
        for g in gaps.iter().take(5) {
            slot.findings.push(Finding {
                rule: slot.rule,
                message: format!(
                    "the gap between {} and {} is {}mm; the {}mm tool doesn't fit",
                    s.face_name(g.from),
                    s.face_name(g.to),
                    num(round2(g.width)),
                    num(self.tool)
                ),
                faces: vec![g.from, g.to],
                help: Some(
                    "widen it to at least `target.tool`, or give the target a smaller tool".into(),
                ),
                fix: None,
            });
        }
        for h in &holes {
            slot.findings.push(Finding {
                rule: slot.rule,
                message: format!(
                    "the hole {} is {}mm across; the {}mm tool doesn't fit",
                    and_list(&s.face_names(&h.faces)),
                    num(round2(2.0 * h.radius)),
                    num(self.tool)
                ),
                faces: h.faces.clone(),
                help: Some("make it at least `target.tool` across, or drill it".into()),
                fix: None,
            });
        }
        slot.outcome = outcome(&slot.findings);
        // webs
        if let Some(st) = stock.or(p.aim) {
            let plate = Plate {
                normal: [0.0, 0.0, 1.0],
                thickness: t,
                u: [1.0, 0.0, 0.0],
                v: [0.0, 1.0, 0.0],
                top: m.top,
            };
            let (thin, thinnest) = geometry::thin_webs(s, &plate, st.min_web - 0.02);
            web.note = thinnest.map(|x| format!("narrowest {}mm", num(round2(x.thickness))));
            for x in thin.iter().take(3) {
                web.findings.push(Finding {
                    rule: web.rule,
                    message: format!(
                        "the web between {} and {} is {}mm; {}mm stock needs {}mm",
                        s.face_name(x.from),
                        s.face_name(x.to),
                        num(round2(x.thickness)),
                        num(st.thickness),
                        num(st.min_web)
                    ),
                    faces: vec![x.from, x.to],
                    help: Some("move the cuts apart, or make them smaller".into()),
                    fix: Some(Fix::Thicken {
                        measured: x.thickness,
                        needed: st.min_web,
                    }),
                });
            }
            web.outcome = outcome(&web.findings);
        }
        // the work area
        if let (Some(c), Some(b)) = (bed.as_mut(), self.bed) {
            let (lo, hi) = s.bbox();
            let (w, h) = (hi[0] - lo[0], hi[1] - lo[1]);
            c.note = Some(format!(
                "{} × {} × {}mm",
                num(round2(w)),
                num(round2(h)),
                num(round2(t))
            ));
            let le = |a: f64, b: f64| a <= b + 1e-6;
            let xy = (le(w, b[0]) && le(h, b[1])) || (le(w, b[1]) && le(h, b[0]));
            if !xy {
                c.findings.push(Finding {
                    rule: c.rule,
                    message: format!(
                        "the plate is {} × {}mm; the work area is {} × {}mm",
                        num(round2(w)),
                        num(round2(h)),
                        num(b[0]),
                        num(b[1])
                    ),
                    faces: Vec::new(),
                    help: Some("split it into plates that join".into()),
                    fix: None,
                });
            }
            if !le(t, b[2]) {
                c.findings.push(Finding {
                    rule: c.rule,
                    message: format!(
                        "the plate is {}mm thick; the machine clears {}mm",
                        num(round2(t)),
                        num(b[2])
                    ),
                    faces: Vec::new(),
                    help: Some("thinner stock, or plates stacked and joined".into()),
                    fix: None,
                });
            }
            c.outcome = outcome(&c.findings);
        }
        done(d25, thick, depth, corner, slot, web, bed)
    }

    /// The layers `make` writes: each pocket depth, shallowest first, then
    /// the through cut.
    fn layers(&self, s: &Shape, m: &Milled) -> Vec<Layer> {
        let mut out: Vec<Layer> = m
            .levels
            .iter()
            .map(|l| Layer {
                name: format!("POCKET_{}mm", num(round3(l.depth))),
                depth: l.depth,
                through: false,
                loops: milling::floor_loops(s, l),
            })
            .filter(|l| !l.loops.is_empty())
            .collect();
        out.push(Layer {
            name: format!("PROFILE_THROUGH_{}mm", num(round3(m.thickness))),
            depth: m.thickness,
            through: true,
            loops: m
                .bands()
                .first()
                .map(|&z| milling::slice(s, z))
                .unwrap_or_default(),
        });
        out
    }
}

struct Layer {
    name: String,
    depth: f64,
    through: bool,
    loops: Vec<Contour>,
}

struct Picked<'a> {
    sel: Selection<'a>,
    available: Vec<&'a Material>,
    milled: Option<Result<Milled, NotMilled>>,
    /// The stock the requirements prefer at any thickness.
    aim: Option<&'a Stock>,
}

fn outcome(f: &[Finding]) -> CheckOutcome {
    if f.is_empty() {
        CheckOutcome::Pass
    } else {
        CheckOutcome::Fail
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn coord(v: f64) -> String {
    let v = round3(v);
    if v == 0.0 { "0".into() } else { num(v) }
}

/// Easel's depth grey: white is no cut, black through.
fn grey(depth: f64, thickness: f64) -> String {
    let f = (depth / thickness).clamp(0.0, 1.0);
    let v = (255.0 * (1.0 - f)).round() as u8;
    format!("#{v:02x}{v:02x}{v:02x}")
}

impl Configure for Router {
    fn labels() -> &'static [(&'static str, LabelKind)] {
        LABELS
    }

    fn generic() -> Self {
        Router::default()
    }

    fn from_profile(p: Arc<Profile>) -> Result<Router, String> {
        if p.process != NAME {
            return Err(format!(
                "the profile {} is for `{}`, not `{NAME}`",
                p.id, p.process
            ));
        }
        let m = &p.machine;
        let mut t = Router::default();
        p.known_keys(MACHINE_KEYS)?;
        if let Some(b) = profile::lengths(m, "machine", "bed", 3)? {
            t.bed = Some([b[0], b[1], b[2]]);
        }
        if let Some(x) = profile::length(m, "machine", "xy_tolerance")? {
            t.xy_tolerance = x;
        }
        for (key, slot) in [("tool", &mut t.tool), ("flute", &mut t.flute)] {
            if let Some(x) = profile::length(m, "machine", key)? {
                if x <= 0.0 {
                    return Err(format!("machine.{key} must be positive"));
                }
                *slot = x;
            }
        }
        t.extra = profile::extra_values(&p.values, &[], VALUES)?;
        let st = p.stock()?;
        if !st.is_empty() {
            t.catalog = st;
        }
        t.profile = Some(p);
        Ok(t)
    }

    fn set(&mut self, label: &str, v: LabelValue) -> Result<(), String> {
        let positive = |what: &str, x: f64| {
            if x > 0.0 {
                Ok(x)
            } else {
                Err(format!("`{what}:` must be positive"))
            }
        };
        match (label, v) {
            ("stock", LabelValue::Words(ids)) => {
                self.stock = None;
                for id in &ids {
                    self.check_material(id)?;
                }
                self.stock = Some(ids);
            }
            ("tool", LabelValue::Length(x)) => self.tool = positive("tool", x)?,
            ("flute", LabelValue::Length(x)) => self.flute = positive("flute", x)?,
            ("xy_tolerance", LabelValue::Length(x)) => self.xy_tolerance = x.max(0.0),
            ("bed", LabelValue::Size(s)) => match s[..] {
                [x, y, z] if x > 0.0 && y > 0.0 && z > 0.0 => self.bed = Some([x, y, z]),
                _ => {
                    return Err(
                        "`bed:` takes the work area and the z clearance, `(1237, 1237, 100)`"
                            .into(),
                    );
                }
            },
            (l, _) => return Err(format!("cnc_router has no label `{l}` of this kind")),
        }
        Ok(())
    }
}

impl Process for Router {
    fn name(&self) -> &'static str {
        NAME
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
        Some(match name {
            "process" => Ok(Quantity::Word(NAME)),
            "thickness" => self.single().map(|s| Quantity::Length(s.thickness)),
            "min_web" => self.single().map(|s| Quantity::Length(s.min_web)),
            "tool" => Ok(Quantity::Length(self.tool)),
            "tool_r" => Ok(Quantity::Length(self.tool_r())),
            "flute" => Ok(Quantity::Length(self.flute)),
            "xy_tolerance" => Ok(Quantity::Length(self.xy_tolerance)),
            _ => return None,
        })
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
        let ids: Vec<&str> = self.catalog.iter().map(|(s, _)| s.id.as_str()).collect();
        if !ids.contains(&id) {
            return Err(match &self.profile {
                Some(p) => format!(
                    "the profile {} has no stock `{id}`; it has {}",
                    p.id,
                    ids.join(" ")
                ),
                None => format!(
                    "`{id}` is not a cnc_router stock; the table has {}",
                    ids.join(" ")
                ),
            });
        }
        if let Some(list) = &self.stock
            && !list.iter().any(|m| m == id)
        {
            return Err(format!(
                "this target doesn't have `{id}`; its `stock:` is {}",
                list.join(" ")
            ));
        }
        Ok(())
    }

    fn outputs(&self) -> Vec<Output> {
        vec![Output::File("svg"), Output::File("dxf"), Output::Step]
    }

    fn write(&self, ext: &str, job: &Job) -> Result<Vec<u8>, String> {
        let s = job
            .shape
            .ok_or_else(|| format!("body `{}` has no geometry to mill", job.body))?;
        let m = milling::milled(s).map_err(|_| {
            format!(
                "body `{}` can't be milled from the top: a 2.5D router can't make it",
                job.body
            )
        })?;
        let layers = self.layers(s, &m);
        let pts = || layers.iter().flat_map(|l| &l.loops).flat_map(|c| &c.points);
        if pts().next().is_none() {
            return Err(format!("body `{}` has no outline", job.body));
        }
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for q in pts() {
            for k in 0..2 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
        }
        let picked = self.select(job);
        let stock = picked
            .sel
            .picked
            .map(|m| m.name.clone())
            .unwrap_or_else(|| "no matching stock".into());
        let mut note = format!(
            "makeshift: body {}, {}, {}mm thick; tool {}; depths from the top by layer; toolpaths and tabs are set in CAM",
            job.body,
            stock,
            num(round3(m.thickness)),
            self.tool_name()
        );
        if let Some(pr) = &self.profile {
            note.push_str(&format!("; profile {} {}", pr.id, pr.short_hash()));
        }
        let path = |c: &Contour| {
            let mut d = String::new();
            for (i, q) in c.points.iter().enumerate() {
                d.push_str(if i == 0 { "M" } else { " L" });
                d.push_str(&format!("{} {}", coord(q[0] - lo[0]), coord(hi[1] - q[1])));
            }
            d.push_str(" Z");
            d
        };
        match ext {
            "svg" => {
                let (w, h) = (round3(hi[0] - lo[0]), round3(hi[1] - lo[1]));
                let mut o = String::new();
                o.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
                o.push_str(&format!(
                    "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}mm\" height=\"{}mm\" viewBox=\"0 0 {} {}\">\n",
                    coord(w),
                    coord(h),
                    coord(w),
                    coord(h)
                ));
                o.push_str(&format!("<!-- {note} -->\n"));
                for l in &layers {
                    if l.through {
                        o.push_str(&format!(
                            "<g id=\"{}\" stroke=\"#000000\" stroke-width=\"0.1\">\n",
                            l.name
                        ));
                        for c in &l.loops {
                            if c.inner {
                                o.push_str(&format!(
                                    "<path fill=\"#000000\" fill-rule=\"nonzero\" d=\"{}\"/>\n",
                                    path(c)
                                ));
                            } else {
                                o.push_str(&format!("<path fill=\"none\" d=\"{}\"/>\n", path(c)));
                            }
                        }
                    } else {
                        o.push_str(&format!(
                            "<g id=\"{}\" fill=\"{}\" fill-rule=\"nonzero\" stroke=\"none\">\n",
                            l.name,
                            grey(l.depth, m.thickness)
                        ));
                        // one path: the floor's holes wind the other way,
                        // so nonzero leaves them out (Easel ignores evenodd)
                        let d: Vec<String> = l.loops.iter().map(path).collect();
                        o.push_str(&format!("<path d=\"{}\"/>\n", d.join(" ")));
                    }
                    o.push_str("</g>\n");
                }
                o.push_str("</svg>\n");
                Ok(o.into_bytes())
            }
            "dxf" => {
                let mut o = String::new();
                let mut g = |code: i32, v: &str| o.push_str(&format!("{code}\n{v}\n"));
                g(999, &note);
                g(0, "SECTION");
                g(2, "HEADER");
                g(9, "$INSUNITS");
                g(70, "4");
                g(0, "ENDSEC");
                g(0, "SECTION");
                g(2, "ENTITIES");
                for l in &layers {
                    for c in &l.loops {
                        g(0, "POLYLINE");
                        g(8, &l.name);
                        g(66, "1");
                        g(70, "1");
                        for q in &c.points {
                            g(0, "VERTEX");
                            g(8, &l.name);
                            g(10, &coord(q[0] - lo[0]));
                            g(20, &coord(q[1] - lo[1]));
                        }
                        g(0, "SEQEND");
                        g(8, &l.name);
                    }
                }
                g(0, "ENDSEC");
                g(0, "EOF");
                Ok(o.into_bytes())
            }
            other => Err(format!("a cnc_router writes no `.{other}`")),
        }
    }

    fn derive(&self, job: &Job) -> Derivation {
        let reqs = job.requirements;
        let p = self.select(job);
        let strength = crate::strength::assess(job, p.sel.picked, false, None);
        let stock = p.sel.picked.and_then(|m| self.stock_of(&m.id));
        let mut settings = vec![Choice {
            name: "tool",
            value: self.tool_name(),
            overridden: false,
            why: None,
        }];
        if let Some(Ok(m)) = &p.milled {
            let mut v = format!("through {}mm", num(round3(m.thickness)));
            if !m.levels.is_empty() {
                let d: Vec<String> = m
                    .levels
                    .iter()
                    .rev()
                    .map(|l| format!("{}mm", num(round3(l.depth))))
                    .collect();
                v.push_str(&format!(
                    "; {} {}",
                    if d.len() == 1 { "pocket" } else { "pockets" },
                    d.join(", ")
                ));
            }
            settings.push(Choice {
                name: "depths",
                value: v,
                overridden: false,
                why: Some("from the top; the layers of the SVG and DXF".into()),
            });
        }
        let mut details = Vec::new();
        if let Some(s) = stock {
            if !s.settings.is_empty() {
                let v: Vec<String> = s.settings.iter().map(|(k, v)| format!("{k} {v}")).collect();
                settings.push(Choice {
                    name: "cut",
                    value: v.join(", "),
                    overridden: false,
                    why: Some("from the profile".into()),
                });
            }
            match (s.sheet, &s.price) {
                (Some(sh), Some(pr)) => details.push(format!(
                    "sheet {} × {}mm, {}",
                    num(sh[0]),
                    num(sh[1]),
                    pr.describe()
                )),
                (Some(sh), None) => {
                    details.push(format!("sheet {} × {}mm", num(sh[0]), num(sh[1])))
                }
                (None, Some(pr)) => details.push(format!("price {}", pr.describe())),
                (None, None) => {}
            }
            if let Some((_, c)) = CARE.iter().find(|(id, _)| *id == s.material) {
                details.push(c.to_string());
            }
        }
        let pins = match (&job.overrides.stock, p.sel.picked) {
            (None, Some(m)) => vec![("stock", m.id.clone())],
            _ => Vec::new(),
        };
        let mut statuses = Vec::new();
        for (i, r) in reqs.iter().enumerate() {
            let mut notes = Vec::new();
            let status = match &r.kind {
                k if rank::material_filter(k) => {
                    p.sel
                        .material_status(r, reqs, &p.available, NOUN, &mut notes)
                }
                ReqKind::Accuracy { tol } => accuracy_status(*tol, self.xy_tolerance, &mut notes),
                ReqKind::Weight { max } => match (job.volume, p.sel.picked) {
                    (Some(v), Some(m)) => {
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
                        notes.push("no stock".into());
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
                    notes.extend(p.sel.ranking(r, reqs));
                    if r.links.is_empty() {
                        notes.push("nothing links to it with `for:`".into());
                    }
                    st
                }
                ReqKind::Finish(_) => {
                    notes.push(
                        "milled edges may need sanding; plywood can tear out at the top face"
                            .into(),
                    );
                    Status::Unverified
                }
                ReqKind::Cost(Cost::Any) => {
                    notes.push("no cost preference".into());
                    Status::Met
                }
                ReqKind::Cost(Cost::Low) => p.sel.cost_status(r, reqs, NOUN, &mut notes),
                ReqKind::Quantity(_) => {
                    notes.push("cnc_router doesn't use quantity".into());
                    Status::Unverified
                }
                _ => Status::Unverified,
            };
            statuses.push(finish(r, status, notes));
        }
        let mut checks = self.checks(job, &p);
        checks.extend(strength.check());
        Derivation {
            process: NAME,
            source: self.source(),
            material: p.sel.choice(NOUN),
            reasons: p.sel.reasons,
            also: p.sel.also,
            settings,
            details,
            statuses,
            checks,
            pins,
            slicer: Vec::new(),
            slicer_filament: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::tests::cuboid;
    use crate::milling::tests::heightfield;
    use crate::{Environment, Overrides, Requirement};

    fn job<'a>(s: &'a Shape, reqs: &'a [Requirement], ov: &'a Overrides) -> Job<'a> {
        Job {
            shape: Some(s),
            volume: Some(s.volume()),
            ..Job::new("panel", reqs, ov)
        }
    }

    fn check<'a>(d: &'a Derivation, rule: &str) -> &'a Check {
        d.checks.iter().find(|c| c.rule == rule).unwrap()
    }

    /// 12mm plate of 10 × 8 cells of 10mm: a 10mm square through hole at
    /// cell (2, 3) and a 20 × 20mm pocket 6mm deep at cells 5..7, 3..5.
    fn panel() -> Shape {
        heightfield(10, 8, 10.0, &|i, j| match (i, j) {
            (2, 3) => 0.0,
            (5..7, 3..5) => 6.0,
            _ => 12.0,
        })
    }

    #[test]
    fn stock_follows_the_plate_and_corners_fail() {
        let s = panel();
        let ov = Overrides::default();
        let d = Router::default().derive(&job(&s, &[], &ov));
        assert_eq!(d.material.as_ref().unwrap().value, "birch plywood 12mm");
        assert!(d.also.contains(&"MDF 12mm".to_string()), "{:?}", d.also);
        assert_eq!(d.pins, vec![("stock", "plywood_12mm".to_string())]);
        let rules: Vec<&str> = d.checks.iter().map(|c| c.rule).collect();
        assert_eq!(
            rules,
            [
                "cnc_router/2.5d",
                "cnc_router/thickness",
                "cnc_router/depth",
                "cnc_router/corner",
                "cnc_router/slot",
                "cnc_router/min_web"
            ]
        );
        for r in [
            "cnc_router/2.5d",
            "cnc_router/thickness",
            "cnc_router/depth",
        ] {
            assert_eq!(check(&d, r).outcome, CheckOutcome::Pass, "{r}");
        }
        assert_eq!(check(&d, "cnc_router/slot").outcome, CheckOutcome::Pass);
        assert_eq!(check(&d, "cnc_router/min_web").outcome, CheckOutcome::Pass);
        // the hole and the pocket each have four sharp corners
        let c = check(&d, "cnc_router/corner");
        assert_eq!(c.outcome, CheckOutcome::Fail);
        assert_eq!(c.findings.len(), 8, "{:?}", c.findings);
        for f in &c.findings {
            assert_eq!(f.faces.len(), 2);
            assert_ne!(f.faces[0], f.faces[1]);
            assert_eq!(
                f.fix,
                Some(Fix::Radius {
                    measured: 0.0,
                    needed: 3.175,
                    value: Some("tool_r")
                })
            );
        }
        let depths = d.settings.iter().find(|c| c.name == "depths").unwrap();
        assert_eq!(depths.value, "through 12mm; pocket 6mm");
        assert_eq!(d.settings[0].value, "6.35mm end mill, 19mm flute");
        // a tool with no radius cuts any corner
        let t = Router {
            tool: 0.01,
            ..Router::default()
        };
        let d = t.derive(&job(&s, &[], &ov));
        assert!(d.findings().next().is_none(), "{:?}", d.checks);
    }

    #[test]
    fn requirements_and_thickness() {
        let s = cuboid([0.0; 3], [100.0, 50.0, 12.0]);
        let ov = Overrides::default();
        let reqs = [Requirement {
            name: "out".into(),
            kind: ReqKind::Environment(Environment::Outdoor),
            line: 1,
            links: vec![],
            on: None,
        }];
        let d = Router::default().derive(&job(&s, &reqs, &ov));
        assert_eq!(d.material.as_ref().unwrap().value, "HDPE 12mm");
        // 10mm: nothing is that thick
        let s = cuboid([0.0; 3], [100.0, 50.0, 10.0]);
        let one = Router {
            stock: Some(vec!["mdf_12mm".into()]),
            ..Router::default()
        };
        let d = one.derive(&job(&s, &[], &ov));
        let f: Vec<&Finding> = d.findings().collect();
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(
            f[0].fix,
            Some(Fix::Thickness {
                measured: 10.0,
                stock: 12.0,
                value: Some("thickness")
            })
        );
    }

    #[test]
    fn depth_slots_and_bed() {
        let ov = Overrides::default();
        // 25mm: deeper than the flute
        let s = cuboid([0.0; 3], [100.0, 50.0, 25.0]);
        let t = Router {
            bed: Some([80.0, 200.0, 20.0]),
            ..Router::default()
        };
        let d = t.derive(&job(&s, &[], &ov));
        assert_eq!(check(&d, "cnc_router/depth").findings.len(), 1);
        // turned about z it fits the area, not the clearance
        let b = check(&d, "cnc_router/bed");
        assert_eq!(b.findings.len(), 1, "{:?}", b.findings);
        assert!(b.findings[0].message.contains("clears 20mm"));
        // a 4mm slot
        let s = heightfield(11, 4, 4.0, &|i, _| if i == 5 { 0.0 } else { 12.0 });
        let d = Router::default().derive(&job(&s, &[], &ov));
        let c = check(&d, "cnc_router/slot");
        assert_eq!(c.outcome, CheckOutcome::Fail);
        assert!(c.findings[0].message.contains("is 4mm"), "{:?}", c.findings);
        // 2mm webs between holes in 12mm ply need 6mm
        let s = heightfield(9, 5, 2.0, &|i, j| {
            if j == 2 && i % 2 == 1 { 0.0 } else { 12.0 }
        });
        let d = Router {
            tool: 1.0,
            ..Router::default()
        }
        .derive(&job(&s, &[], &ov));
        assert_eq!(
            check(&d, "cnc_router/min_web").outcome,
            CheckOutcome::Fail,
            "{:?}",
            d.checks
        );
    }

    #[test]
    fn an_undercut_fails_2_5d() {
        let mut s = cuboid([0.0; 3], [20.0, 20.0, 12.0]);
        crate::milling::tests::append(&mut s, &cuboid([5.0; 3], [15.0, 15.0, 8.0]), true);
        let ov = Overrides::default();
        let d = Router::default().derive(&job(&s, &[], &ov));
        let c = check(&d, "cnc_router/2.5d");
        assert_eq!(c.outcome, CheckOutcome::Fail);
        assert!(c.findings[0].message.contains("undercuts"));
        assert_eq!(c.findings[0].fix, None);
        assert!(
            d.checks[1..]
                .iter()
                .all(|c| c.outcome == CheckOutcome::NotChecked)
        );
        assert!(Router::default().write("svg", &job(&s, &[], &ov)).is_err());
    }

    #[test]
    fn writes_layers() {
        let s = panel();
        let ov = Overrides::default();
        let j = job(&s, &[], &ov);
        let t = Router::default();
        let dxf = String::from_utf8(t.write("dxf", &j).unwrap()).unwrap();
        assert!(dxf.contains("POLYLINE\n8\nPOCKET_6mm\n"), "{dxf}");
        assert!(dxf.contains("POLYLINE\n8\nPROFILE_THROUGH_12mm\n"), "{dxf}");
        assert_eq!(dxf.matches("POLYLINE\n8\nPROFILE_THROUGH_12mm").count(), 2);
        assert!(dxf.find("POCKET_6mm") < dxf.find("PROFILE_THROUGH"));
        assert!(dxf.ends_with("0\nEOF\n"));
        let svg = String::from_utf8(t.write("svg", &j).unwrap()).unwrap();
        assert!(svg.contains("width=\"100mm\" height=\"80mm\""), "{svg}");
        assert!(
            svg.contains("<g id=\"POCKET_6mm\" fill=\"#808080\" fill-rule=\"nonzero\""),
            "{svg}"
        );
        assert!(svg.contains("<g id=\"PROFILE_THROUGH_12mm\""), "{svg}");
        // the through hole, black, before the outline
        let hole = svg
            .find("fill=\"#000000\" fill-rule=\"nonzero\" d=\"M20 50")
            .unwrap();
        let outline = svg.find("<path fill=\"none\" d=\"M0 80 L100 80").unwrap();
        assert!(hole < outline, "{svg}");
        assert!(svg.contains("toolpaths and tabs are set in CAM"));
        assert_eq!(t.write("svg", &j).unwrap(), t.write("svg", &j).unwrap());
        assert_eq!(
            t.outputs(),
            vec![Output::File("svg"), Output::File("dxf"), Output::Step]
        );
    }

    #[test]
    fn values_labels_and_profiles() {
        let mut t = Router::generic();
        assert_eq!(t.value("tool_r"), Some(Ok(Quantity::Length(3.175))));
        assert_eq!(t.value("process"), Some(Ok(Quantity::Word("cnc_router"))));
        assert!(matches!(t.value("thickness"), Some(Err(_))));
        assert_eq!(t.value("kerf"), None);
        t.set("stock", LabelValue::Words(vec!["plywood_18mm".into()]))
            .unwrap();
        assert_eq!(t.value("thickness"), Some(Ok(Quantity::Length(18.0))));
        assert_eq!(t.value("min_web"), Some(Ok(Quantity::Length(9.0))));
        assert!(
            t.set("stock", LabelValue::Words(vec!["plywood_3mm".into()]))
                .unwrap_err()
                .contains("not a cnc_router stock")
        );
        t.set("tool", LabelValue::Length(3.175)).unwrap();
        assert_eq!(t.value("tool_r"), Some(Ok(Quantity::Length(1.5875))));
        assert!(t.set("bed", LabelValue::Size(vec![1.0, 2.0])).is_err());
        t.set("bed", LabelValue::Size(vec![600.0, 400.0, 80.0]))
            .unwrap();
        assert_eq!(t.bed, Some([600.0, 400.0, 80.0]));
        let labels: Vec<&str> = Router::labels().iter().map(|l| l.0).collect();
        assert_eq!(labels, ["stock", "tool", "flute", "xy_tolerance", "bed"]);
        for id in ["carbide3d/shapeoko-5-pro-4x4", "sienci/longmill-mk2-48x30"] {
            let src = profile::bundled(id).unwrap();
            let p = Profile::parse(id, src, profile::Origin::Bundled).unwrap();
            let r = Router::from_profile(Arc::new(p)).unwrap();
            assert_eq!(r.tool, 6.35);
            assert!(r.bed.is_some());
            let s = cuboid([0.0; 3], [100.0, 50.0, 12.0]);
            let ov = Overrides::default();
            let d = r.derive(&job(&s, &[], &ov));
            let cut = d.settings.iter().find(|c| c.name == "cut").unwrap();
            assert!(cut.value.contains("rpm"), "{cut:?}");
        }
        // laser stock is not the router's, and the other way round
        let laser = materials::bundled_stock();
        assert!(laser.iter().all(|(s, _)| s.id != "plywood_12mm"));
        assert!(Router::default().check_material("plywood_6mm").is_ok());
    }
}
