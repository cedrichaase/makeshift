//! Laser cutting: the second process (spec §16.3–§16.5), and the test that
//! the process interface carries more than FDM (§6 of the note).
//!
//! A laser cuts stock: a sheet material at one thickness. The body must be
//! a flat plate of constant thickness, and the stock is chosen by that
//! thickness first, then by the requirements, the same filter-then-rank as
//! FDM materials. `make` writes the plate's outline as SVG and DXF. Kerf is
//! never compensated implicitly: geometry that needs it says
//! `target.kerf` (P1).

use std::sync::Arc;

use crate::geometry::{self, NotPlate, Plate, Shape};
use crate::materials::{self, Material, Stock};
use crate::profile::{self, Profile};
use crate::rank::{self, Noun, Selection, accuracy_status, finish};
use crate::{
    Check, CheckOutcome, Choice, Cost, Derivation, Finding, Fix, Job, Output, Process, Quantity,
    ReqKind, Status, and_list, num,
};

/// A `laser` target.
#[derive(Clone, Debug, PartialEq)]
pub struct Laser {
    /// The stock it has; `None`: every bundled stock.
    pub stock: Option<Vec<String>>,
    /// Overrides the stock's kerf, mm.
    pub kerf: Option<f64>,
    /// The cut is offset by whoever cuts it: a service with
    /// `kerf_compensated = true` in its `[service]`. The evaluator sets it
    /// from the profile's [`crate::profile::ServiceInfo`] before wrapping the
    /// target in a [`crate::Service`]. Then `target.kerf` is 0 and the files
    /// are the part at its nominal size.
    pub kerf_compensated: bool,
    /// What it holds in the sheet's plane, ± mm.
    pub xy_tolerance: f64,
    /// The bed, mm; `None`: not checked.
    pub bed: Option<[f64; 2]>,
    /// What the machine can have: the bundled stock, or a profile's, each
    /// with its material, in ranking order. `stock:` narrows it.
    pub catalog: Vec<(Stock, Material)>,
    /// A profile's own `[values]`.
    pub extra: Vec<(String, Quantity)>,
    pub profile: Option<Arc<Profile>>,
}

impl Default for Laser {
    fn default() -> Self {
        Laser {
            stock: None,
            kerf: None,
            kerf_compensated: false,
            xy_tolerance: 0.1,
            bed: None,
            catalog: materials::bundled_stock(),
            extra: Vec::new(),
            profile: None,
        }
    }
}

const MACHINE_KEYS: &[&str] = &["bed", "xy_tolerance", "kerf"];

/// The labels `laser` takes besides `via:`, in canonical order.
pub const LABELS: &[&str] = &["stock", "kerf", "xy_tolerance", "bed"];

const VALUES: &[&str] = &["process", "thickness", "kerf", "min_web", "xy_tolerance"];

const MAKE_LABELS: &[&str] = &["stock"];

const NOUN: Noun = Noun {
    label: "stock",
    what: "stock",
};

/// How far a plate may be from the stock's thickness, mm.
const THICKNESS_TOL: f64 = 0.05;

impl Laser {
    /// The target a profile describes, before the target's labels.
    pub fn from_profile(p: Arc<Profile>) -> Result<Laser, String> {
        let m = &p.machine;
        let mut t = Laser::default();
        p.known_keys(MACHINE_KEYS)?;
        if let Some(b) = profile::lengths(m, "machine", "bed", 2)? {
            t.bed = Some([b[0], b[1]]);
        }
        if let Some(x) = profile::length(m, "machine", "xy_tolerance")? {
            t.xy_tolerance = x;
        }
        t.kerf = profile::length(m, "machine", "kerf")?;
        t.kerf_compensated = p.service.as_ref().is_some_and(|s| s.kerf_compensated);
        t.extra = profile::extra_values(&p.values, &[], VALUES)?;
        let st = p.stock()?;
        if !st.is_empty() {
            t.catalog = st;
        }
        t.profile = Some(p);
        Ok(t)
    }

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

    /// The one stock, when the target has exactly one.
    fn single(&self) -> Result<&Stock, String> {
        match self.stocks()[..] {
            [s] => Ok(s),
            ref all => Err(format!(
                "this laser target has {} stocks, so it has no single one; give it one with `stock: {}`",
                all.len(),
                all.first().map_or("plywood_6mm", |s| s.id.as_str())
            )),
        }
    }

    fn kerf_of(&self, s: &Stock) -> f64 {
        self.kerf.unwrap_or(s.kerf)
    }

    /// The stock choice for a job, and the plate analysis it rests on.
    fn select(&self, job: &Job) -> Picked<'_> {
        let plate = job.shape.map(geometry::plate);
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
        let fitting: Vec<&Material> = match &plate {
            Some(Ok(p)) => {
                let out: Vec<String> = available
                    .iter()
                    .filter(|m| !fits(m, p.thickness))
                    .map(|m| m.name.clone())
                    .collect();
                if !out.is_empty() {
                    reasons.push(format!(
                        "the plate is {}mm thick: excludes {}",
                        num(round3(p.thickness)),
                        out.join(", ")
                    ));
                }
                available
                    .iter()
                    .copied()
                    .filter(|m| fits(m, p.thickness))
                    .collect()
            }
            _ => available.clone(),
        };
        let chosen = job
            .overrides
            .stock
            .as_deref()
            .and_then(|id| self.material_of(id));
        // what the requirements would choose at any thickness: the stock a
        // thickness remedy aims at
        let any = rank::select(&available, job.requirements, Vec::new(), chosen, NOUN)
            .picked
            .and_then(|m| self.stock_of(&m.id));
        let sel = rank::select(&fitting, job.requirements, reasons, chosen, NOUN);
        Picked {
            sel,
            available,
            plate,
            aim: any,
        }
    }

    fn checks(&self, job: &Job, p: &Picked) -> Vec<Check> {
        let mut out = Vec::new();
        let stock = p.sel.picked.and_then(|m| self.stock_of(&m.id));
        let blank = |rule: &'static str, title: String| Check {
            rule,
            title,
            outcome: CheckOutcome::NotChecked,
            note: None,
            findings: Vec::new(),
        };
        let mut plate = blank("laser/plate", "a flat plate of constant thickness".into());
        let mut thick = blank("laser/thickness", "as thick as the stock".into());
        let mut web = blank(
            "laser/min_web",
            match stock {
                Some(s) => format!("webs ≥ {}mm", num(s.min_web)),
                None => "webs wide enough for the stock".into(),
            },
        );
        // only stock that says how small a hole it keeps (sheet metal)
        let hole_stock = stock.or(p.aim).filter(|s| s.min_hole.is_some());
        let mut hole = hole_stock
            .and_then(|s| s.min_hole)
            .map(|h| blank("laser/min_hole", format!("holes ≥ {}mm across", num(h))));
        let mut bed = self.bed.map(|b| {
            blank(
                "laser/bed",
                format!("fits the bed {} × {}mm", num(b[0]), num(b[1])),
            )
        });
        let s: &Shape = match (job.shape, &p.plate) {
            (Some(s), Some(_)) => s,
            _ => {
                plate.note = Some("the body has no geometry to check".into());
                out.push(plate);
                out.push(thick);
                out.push(web);
                out.extend(hole);
                out.extend(bed);
                return out;
            }
        };
        let pl: &Plate = match p.plate.as_ref().expect("checked above") {
            Ok(pl) => {
                plate.outcome = CheckOutcome::Pass;
                plate.note = Some(format!("{}mm", num(round3(pl.thickness))));
                pl
            }
            Err(e) => {
                plate.outcome = CheckOutcome::Fail;
                let (what, faces) = match e {
                    NotPlate::Empty => ("the body is empty".to_string(), Vec::new()),
                    NotPlate::Slanted(f) => (
                        format!(
                            "{} slant against the plate (chamfers, fillets or tapers on its faces)",
                            and_list(&s.face_names(f))
                        ),
                        f.clone(),
                    ),
                    NotPlate::Steps(f) => (
                        format!(
                            "{} lie between its top and bottom (pockets, steps or bosses)",
                            and_list(&s.face_names(f))
                        ),
                        f.clone(),
                    ),
                };
                plate.findings.push(Finding {
                    rule: plate.rule,
                    message: format!("a laser cuts flat plates of one thickness: {what}"),
                    faces,
                    help: Some(
                        "a laser-cut part is a different design: plates joined with slots or finger joints, written as such".into(),
                    ),
                    fix: None,
                });
                out.push(plate);
                out.push(thick);
                out.push(web);
                out.extend(hole);
                out.extend(bed);
                return out;
            }
        };
        // thickness
        match stock {
            Some(st) if (st.thickness - pl.thickness).abs() <= THICKNESS_TOL => {
                thick.outcome = CheckOutcome::Pass;
                thick.note = Some(format!("{}mm", num(st.thickness)));
            }
            _ => {
                thick.outcome = CheckOutcome::Fail;
                let aim = stock.or(p.aim);
                let have: Vec<String> = self
                    .stocks()
                    .iter()
                    .map(|s| format!("{}mm", num(s.thickness)))
                    .fold(Vec::new(), |mut v, t| {
                        if !v.contains(&t) {
                            v.push(t);
                        }
                        v
                    });
                thick.findings.push(Finding {
                    rule: thick.rule,
                    message: match stock {
                        Some(st) => format!(
                            "the plate is {}mm thick; the stock {} is {}mm",
                            num(round3(pl.thickness)),
                            self.material_of(&st.id).map_or("", |m| m.name.as_str()),
                            num(st.thickness)
                        ),
                        None => format!(
                            "the plate is {}mm thick; this target's stock is {}",
                            num(round3(pl.thickness)),
                            and_list(&have)
                        ),
                    },
                    faces: Vec::new(),
                    help: Some(
                        "make the plate as thick as the stock: `target.thickness` says it where the target has one stock".into(),
                    ),
                    fix: aim.map(|a| Fix::Thickness {
                        measured: pl.thickness,
                        stock: a.thickness,
                        value: self.single().ok().map(|_| "thickness"),
                    }),
                });
            }
        }
        // webs
        if let Some(st) = stock.or(p.aim) {
            let (thin, thinnest) = geometry::thin_webs(s, pl, st.min_web - 0.02);
            web.note = thinnest.map(|t| format!("narrowest {}mm", num(round2(t.thickness))));
            web.outcome = if thin.is_empty() {
                CheckOutcome::Pass
            } else {
                CheckOutcome::Fail
            };
            for t in thin.iter().take(3) {
                web.findings.push(Finding {
                    rule: web.rule,
                    message: format!(
                        "the web between {} and {} is {}mm; {}mm stock needs {}mm",
                        s.face_name(t.from),
                        s.face_name(t.to),
                        num(round2(t.thickness)),
                        num(st.thickness),
                        num(st.min_web)
                    ),
                    faces: vec![t.from, t.to],
                    help: Some("move the cuts apart, or make them smaller".into()),
                    fix: Some(Fix::Thicken {
                        measured: t.thickness,
                        needed: st.min_web,
                    }),
                });
            }
        }
        // holes
        if let (Some(c), Some(st)) = (hole.as_mut(), hole_stock) {
            let need = st.min_hole.expect("filtered above");
            let mut narrowest: Option<f64> = None;
            let mut small = Vec::new();
            for ct in geometry::outline(s, pl).iter().filter(|c| c.inner) {
                let w = min_width(&ct.points);
                narrowest = Some(narrowest.map_or(w, |n: f64| n.min(w)));
                if w < need - 0.02 {
                    small.push((w, contour_faces(s, pl, &ct.points)));
                }
            }
            c.note = narrowest.map(|w| format!("smallest {}mm", num(round2(w))));
            c.outcome = if small.is_empty() {
                CheckOutcome::Pass
            } else {
                CheckOutcome::Fail
            };
            let name = self.material_of(&st.id).map_or("", |m| m.name.as_str());
            for (w, faces) in small.into_iter().take(3) {
                let what = match faces.first().map(|&f| s.face_name(f)) {
                    Some(n) if n != "a face" => format!("the hole at {n}"),
                    _ => "a hole".to_string(),
                };
                c.findings.push(Finding {
                    rule: c.rule,
                    message: format!(
                        "{what} is {}mm across; the stock {name} keeps holes of {}mm or more",
                        num(round2(w)),
                        num(need)
                    ),
                    faces,
                    help: Some("make the hole larger, or drill it after cutting".into()),
                    fix: None,
                });
            }
        }
        // bed
        if let (Some(c), Some(b)) = (bed.as_mut(), self.bed) {
            let o = geometry::outline(s, pl);
            let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
            for q in o.iter().flat_map(|c| &c.points) {
                for k in 0..2 {
                    lo[k] = lo[k].min(q[k]);
                    hi[k] = hi[k].max(q[k]);
                }
            }
            let (w, h) = (hi[0] - lo[0], hi[1] - lo[1]);
            c.note = Some(format!("{} × {}mm", num(round2(w)), num(round2(h))));
            let fits =
                (w <= b[0] + 1e-6 && h <= b[1] + 1e-6) || (w <= b[1] + 1e-6 && h <= b[0] + 1e-6);
            c.outcome = if fits {
                CheckOutcome::Pass
            } else {
                CheckOutcome::Fail
            };
            if !fits {
                c.findings.push(Finding {
                    rule: c.rule,
                    message: format!(
                        "the plate is {} × {}mm; the bed is {} × {}mm",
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
        }
        out.push(plate);
        out.push(thick);
        out.push(web);
        out.extend(hole);
        out.extend(bed);
        out
    }
}

struct Picked<'a> {
    sel: Selection<'a>,
    available: Vec<&'a Material>,
    plate: Option<Result<Plate, NotPlate>>,
    /// The stock the requirements prefer at any thickness.
    aim: Option<&'a Stock>,
}

/// A contour's smallest width: its extent across eight directions, the
/// narrowest of them (exact for rectangles along the axes, within 8 % for
/// anything convex).
fn min_width(pts: &[[f64; 2]]) -> f64 {
    (0..8)
        .map(|k| {
            let a = f64::from(k) * std::f64::consts::PI / 8.0;
            let (c, s) = (a.cos(), a.sin());
            let (lo, hi) = pts
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), p| {
                    let d = p[0] * c + p[1] * s;
                    (l.min(d), h.max(d))
                });
            hi - lo
        })
        .fold(f64::INFINITY, f64::min)
}

/// The side faces of a plate that a contour runs along, in the order
/// found.
fn contour_faces(s: &Shape, p: &Plate, pts: &[[f64; 2]]) -> Vec<u32> {
    let near = |q: [f64; 2]| {
        (0..pts.len()).any(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let l2 = dx * dx + dy * dy;
            let t = if l2 > 0.0 {
                (((q[0] - a[0]) * dx + (q[1] - a[1]) * dy) / l2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (ex, ey) = (q[0] - a[0] - t * dx, q[1] - a[1] - t * dy);
            ex * ex + ey * ey < 0.05 * 0.05
        })
    };
    let mut out = Vec::new();
    for t in 0..s.triangles.len() {
        if geometry::dot(s.normal(t), p.normal).abs() >= 1e-3 {
            continue;
        }
        let c = geometry::centroid(s.tri(t));
        let f = s.face_of_tri[t];
        if !out.contains(&f) && near([geometry::dot(c, p.u), geometry::dot(c, p.v)]) {
            out.push(f);
        }
    }
    out
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// A coordinate for SVG and DXF: at most three decimals.
fn coord(v: f64) -> String {
    let v = round3(v);
    if v == 0.0 { "0".into() } else { num(v) }
}

impl Process for Laser {
    fn name(&self) -> &'static str {
        "laser"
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
            "process" => Ok(Quantity::Word("laser")),
            "xy_tolerance" => Ok(Quantity::Length(self.xy_tolerance)),
            "thickness" => self.single().map(|s| Quantity::Length(s.thickness)),
            "min_web" => self.single().map(|s| Quantity::Length(s.min_web)),
            "kerf" if self.kerf_compensated => Ok(Quantity::Length(0.0)),
            "kerf" => match self.kerf {
                Some(k) => Ok(Quantity::Length(k)),
                None => self.single().map(|s| Quantity::Length(s.kerf)),
            },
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
                    "`{id}` is not a laser stock; the table has {}",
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
        vec![Output::File("svg"), Output::File("dxf")]
    }

    fn write(&self, ext: &str, job: &Job) -> Result<Vec<u8>, String> {
        let s = job
            .shape
            .ok_or_else(|| format!("body `{}` has no geometry to cut", job.body))?;
        let p = geometry::plate(s).map_err(|_| {
            format!(
                "body `{}` is not a flat plate: a laser can't cut it",
                job.body
            )
        })?;
        let contours = geometry::outline(s, &p);
        let picked = self.select(job);
        let stock = picked
            .sel
            .picked
            .map(|m| m.name.clone())
            .unwrap_or_else(|| "no matching stock".into());
        let kerf = picked
            .sel
            .picked
            .and_then(|m| self.stock_of(&m.id))
            .map(|s| self.kerf_of(s));
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for q in contours.iter().flat_map(|c| &c.points) {
            for k in 0..2 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
        }
        if contours.is_empty() {
            return Err(format!("body `{}` has no outline", job.body));
        }
        let kerf = if self.kerf_compensated {
            "kerf compensated by the service: nominal size".to_string()
        } else {
            format!(
                "kerf {} not compensated",
                kerf.map_or("unknown".to_string(), |k| format!("{}mm", num(k)))
            )
        };
        let mut note = format!(
            "makeshift: body {}, {}, {}mm thick; {kerf}; inner contours first",
            job.body,
            stock,
            num(round3(p.thickness)),
        );
        if let Some(pr) = &self.profile {
            note.push_str(&format!("; profile {} {}", pr.id, pr.short_hash()));
        }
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
                o.push_str(
                    "<g id=\"cut\" fill=\"none\" stroke=\"#ff0000\" stroke-width=\"0.1\">\n",
                );
                for c in &contours {
                    let mut d = String::new();
                    for (i, q) in c.points.iter().enumerate() {
                        d.push_str(if i == 0 { "M" } else { " L" });
                        d.push_str(&format!("{} {}", coord(q[0] - lo[0]), coord(hi[1] - q[1])));
                    }
                    d.push_str(" Z");
                    o.push_str(&format!("<path d=\"{d}\"/>\n"));
                }
                o.push_str("</g>\n</svg>\n");
                Ok(o.into_bytes())
            }
            "dxf" => {
                // R12 ASCII: the format every laser program reads; mm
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
                for c in &contours {
                    g(0, "POLYLINE");
                    g(8, "CUT");
                    g(66, "1");
                    g(70, "1");
                    for q in &c.points {
                        g(0, "VERTEX");
                        g(8, "CUT");
                        g(10, &coord(q[0] - lo[0]));
                        g(20, &coord(q[1] - lo[1]));
                    }
                    g(0, "SEQEND");
                    g(8, "CUT");
                }
                g(0, "ENDSEC");
                g(0, "EOF");
                Ok(o.into_bytes())
            }
            other => Err(format!("a laser writes no `.{other}`")),
        }
    }

    fn derive(&self, job: &Job) -> Derivation {
        let reqs = job.requirements;
        let p = self.select(job);
        let strength = crate::strength::assess(job, p.sel.picked, false, None);
        let stock = p.sel.picked.and_then(|m| self.stock_of(&m.id));
        let mut settings = Vec::new();
        let mut details = Vec::new();
        if let Some(s) = stock {
            settings.push(if self.kerf_compensated {
                Choice {
                    name: "kerf",
                    value: "0mm".into(),
                    overridden: false,
                    why: Some(
                        "compensated by the service: draw the part at its nominal size".into(),
                    ),
                }
            } else {
                Choice {
                    name: "kerf",
                    value: format!("{}mm", num(self.kerf_of(s))),
                    overridden: false,
                    why: Some("not compensated: write `target.kerf` where a fit needs it".into()),
                }
            });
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
                (Some(sh), Some(p)) => details.push(format!(
                    "sheet {} × {}mm, {}",
                    num(sh[0]),
                    num(sh[1]),
                    p.describe()
                )),
                (Some(sh), None) => {
                    details.push(format!("sheet {} × {}mm", num(sh[0]), num(sh[1])))
                }
                (None, Some(p)) => details.push(format!("price {}", p.describe())),
                (None, None) => {}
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
                        // a cut plate is solid: the mass is known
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
                    notes.push("a laser leaves cut edges as they are (wood chars)".into());
                    Status::Unverified
                }
                ReqKind::Cost(Cost::Any) => {
                    notes.push("no cost preference".into());
                    Status::Met
                }
                ReqKind::Cost(Cost::Low) => p.sel.cost_status(r, reqs, NOUN, &mut notes),
                ReqKind::Quantity(_) => {
                    notes.push("laser doesn't use quantity".into());
                    Status::Unverified
                }
                _ => Status::Unverified,
            };
            statuses.push(finish(r, status, notes));
        }
        let mut checks = self.checks(job, &p);
        checks.extend(strength.check());
        Derivation {
            process: "laser",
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
    use crate::{Environment, Overrides, Requirement};

    fn job<'a>(s: &'a Shape, reqs: &'a [Requirement], ov: &'a Overrides) -> Job<'a> {
        Job {
            shape: Some(s),
            volume: Some(s.volume()),
            ..Job::new("panel", reqs, ov)
        }
    }

    #[test]
    fn stock_follows_the_plate_thickness() {
        let s = cuboid([0.0; 3], [100.0, 50.0, 6.0]);
        let ov = Overrides::default();
        let d = Laser::default().derive(&job(&s, &[], &ov));
        assert_eq!(d.material.as_ref().unwrap().value, "birch plywood 6mm");
        assert!(d.also.contains(&"MDF 6mm".to_string()), "{:?}", d.also);
        assert!(
            d.checks.iter().all(|c| c.outcome == CheckOutcome::Pass),
            "{:?}",
            d.checks
        );
        // outdoors only acrylic is left, and none is 6mm
        let reqs = [Requirement {
            name: "out".into(),
            kind: ReqKind::Environment(Environment::Outdoor),
            line: 1,
            links: vec![],
            on: None,
        }];
        let d = Laser::default().derive(&job(&s, &reqs, &ov));
        assert!(d.material.is_none());
        let f: Vec<&Finding> = d.findings().collect();
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(
            f[0].fix,
            Some(Fix::Thickness {
                measured: 6.0,
                stock: 3.0,
                value: None
            })
        );
    }

    #[test]
    fn a_block_is_not_a_plate_but_any_flat_box_is() {
        // a cube is a plate of 10mm: no stock is that thick
        let s = cuboid([0.0; 3], [10.0; 3]);
        let ov = Overrides::default();
        let d = Laser::default().derive(&job(&s, &[], &ov));
        assert_eq!(d.checks[0].outcome, CheckOutcome::Pass);
        assert_eq!(d.checks[1].outcome, CheckOutcome::Fail);
    }

    /// A square plate `w` wide and `t` thick with a square hole from `a` to
    /// `b` in x and y: faces bottom, top, four outer sides, four hole sides.
    fn plate_with_hole(w: f64, t: f64, a: f64, b: f64) -> Shape {
        let mut positions = Vec::new();
        for z in [0.0, t] {
            for (x, y) in [(0.0, 0.0), (w, 0.0), (w, w), (0.0, w)] {
                positions.push([x, y, z]);
            }
            for (x, y) in [(a, a), (b, a), (b, b), (a, b)] {
                positions.push([x, y, z]);
            }
        }
        // outer i, inner 4 + i; top layer + 8
        let mut triangles = Vec::new();
        let mut face_of_tri = Vec::new();
        let mut quad = |q: [u32; 4], f: u32| {
            triangles.push([q[0], q[1], q[2]]);
            triangles.push([q[0], q[2], q[3]]);
            face_of_tri.extend([f, f]);
        };
        for i in 0..4u32 {
            let j = (i + 1) % 4;
            // top ring, counter-clockwise from above
            quad([8 + i, 8 + j, 12 + j, 12 + i], 1);
            // bottom ring, seen from below
            quad([i, 4 + i, 4 + j, j], 0);
            // outer side
            quad([i, j, 8 + j, 8 + i], 2 + i);
            // hole side, facing into the hole
            quad([4 + j, 4 + i, 12 + i, 12 + j], 6 + i);
        }
        Shape {
            positions,
            triangles,
            face_of_tri,
            faces: vec![geometry::Face::default(); 10],
        }
    }

    #[test]
    fn small_holes_in_stock_that_says_so() {
        let s = plate_with_hole(40.0, 1.5, 10.0, 11.0);
        assert!((s.volume() - (1600.0 - 1.0) * 1.5).abs() < 1e-6);
        let ov = Overrides::default();
        let steel = Stock {
            id: "steel_1_5mm".into(),
            material: "steel_mild".into(),
            thickness: 1.5,
            kerf: 0.2,
            min_web: 1.5,
            min_hole: Some(1.5),
            processes: vec!["laser".into()],
            sheet: None,
            price: None,
            settings: Vec::new(),
        };
        let m = materials::stock_as_material(&steel, materials::lookup("steel_mild").unwrap());
        let t = Laser {
            catalog: vec![(steel.clone(), m.clone())],
            ..Laser::default()
        };
        let d = t.derive(&job(&s, &[], &ov));
        let c = d
            .checks
            .iter()
            .find(|c| c.rule == "laser/min_hole")
            .unwrap();
        assert_eq!(c.outcome, CheckOutcome::Fail);
        assert_eq!(c.note.as_deref(), Some("smallest 1mm"));
        let f = &c.findings[0];
        assert!(
            f.message
                .contains("a hole is 1mm across; the stock mild steel 1.5mm keeps holes of 1.5mm"),
            "{f:?}"
        );
        assert_eq!(f.faces, vec![6, 7, 8, 9]);
        assert_eq!(f.fix, None);
        // a larger hole passes
        let s = plate_with_hole(40.0, 1.5, 10.0, 14.0);
        let d = t.derive(&job(&s, &[], &ov));
        let c = d
            .checks
            .iter()
            .find(|c| c.rule == "laser/min_hole")
            .unwrap();
        assert_eq!(c.outcome, CheckOutcome::Pass, "{c:?}");
        // bundled stock doesn't say: no rule
        let s = plate_with_hole(40.0, 3.0, 10.0, 11.0);
        let d = Laser::default().derive(&job(&s, &[], &ov));
        assert!(d.checks.iter().all(|c| c.rule != "laser/min_hole"));
        // a slot is as wide as its narrow side
        let w = min_width(&[[0.0, 0.0], [4.0, 0.0], [4.0, 1.0], [0.0, 1.0]]);
        assert!((w - 1.0).abs() < 1e-9, "{w}");
    }

    #[test]
    fn writes_svg_and_dxf() {
        let s = cuboid([5.0, 5.0, 0.0], [25.0, 15.0, 3.0]);
        let ov = Overrides::default();
        let t = Laser {
            stock: Some(vec!["plywood_3mm".into()]),
            ..Laser::default()
        };
        let j = job(&s, &[], &ov);
        let svg = String::from_utf8(t.write("svg", &j).unwrap()).unwrap();
        assert!(svg.contains("width=\"20mm\" height=\"10mm\""), "{svg}");
        assert!(
            svg.contains("<path d=\"M0 10 L20 10 L20 0 L0 0 Z\"/>"),
            "{svg}"
        );
        assert!(svg.contains("birch plywood 3mm"), "{svg}");
        let dxf = String::from_utf8(t.write("dxf", &j).unwrap()).unwrap();
        assert!(dxf.contains("POLYLINE\n8\nCUT"), "{dxf}");
        assert!(dxf.ends_with("0\nEOF\n"));
        assert_eq!(t.value("thickness"), Some(Ok(Quantity::Length(3.0))));
        assert!(matches!(Laser::default().value("thickness"), Some(Err(_))));
    }
}
