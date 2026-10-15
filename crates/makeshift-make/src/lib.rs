//! Manufacturing intent (ADR 0006, `docs/research/manufacturing-intent.md`):
//! the requirement vocabulary, process targets, the bundled material table
//! and the derivation of the choices that don't change geometry (material,
//! print settings), with an explanation and a status per requirement.
//!
//! The evaluator turns the source into plain data ([`Requirement`],
//! [`Overrides`], a [`Process`]) and calls [`Process::derive`]. Nothing here
//! touches geometry: P1 of the note, a process never moves a face.

pub mod fdm;
pub mod geometry;
pub mod laser;
pub mod materials;
pub mod milling;
pub mod order;
pub mod powder;
pub mod profile;
mod rank;
mod report;
pub mod resin;
pub mod router;
pub mod service;
pub mod slicer;
pub mod strength;

pub use fdm::Fdm;
pub use geometry::Shape;
pub use laser::Laser;
pub use powder::Powder;
pub use profile::Profile;
pub use report::render;
pub use resin::Resin;
pub use router::Router;
pub use service::Service;

/// The version of the bundled tables, tied to the `makeshift 0.1` header.
pub const TABLE_VERSION: &str = "0.1";

/// The chemicals `chemical` knows (spec §16.1).
pub const CHEMICALS: &[&str] = &["oil", "fuel", "ipa", "acetone", "water", "cleaner"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Environment {
    Indoor,
    Outdoor,
    Wet,
    Submerged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Duty {
    Static,
    Cyclic,
    Impact,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlexKind {
    Snap,
    Hinge,
    Spring,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finish {
    Visible,
    Smooth,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cost {
    Low,
    Any,
}

macro_rules! words {
    ($t:ident { $($v:ident = $w:literal),* $(,)? }) => {
        impl $t {
            pub const WORDS: &'static [&'static str] = &[$($w),*];
            pub fn from_word(w: &str) -> Option<$t> {
                match w { $($w => Some($t::$v),)* _ => None }
            }
            pub fn word(self) -> &'static str {
                match self { $($t::$v => $w),* }
            }
        }
    };
}

words!(Environment { Indoor = "indoor", Outdoor = "outdoor", Wet = "wet", Submerged = "submerged" });
words!(Duty { Static = "static", Cyclic = "cyclic", Impact = "impact" });
words!(FlexKind { Snap = "snap", Hinge = "hinge", Spring = "spring" });
words!(Finish { Visible = "visible", Smooth = "smooth" });
words!(Cost { Low = "low", Any = "any" });

/// What contact a part may have.
pub const CONTACTS: &[&str] = &["food", "skin", "potable_water"];

/// One requirement, as written (spec §16.1).
#[derive(Clone, Debug, PartialEq)]
pub enum ReqKind {
    Environment(Environment),
    /// Service temperature in degC.
    Temperature {
        min: Option<f64>,
        max: Option<f64>,
    },
    Chemical(String),
    Contact(String),
    /// Force in N.
    Load {
        force: f64,
        duty: Duty,
        on: bool,
        /// The direction it acts in, model coordinates.
        dir: Option<[f64; 3]>,
        /// It says where the body is held (`held:`), so its strength can be
        /// estimated (§16.9).
        held: bool,
    },
    Flex(FlexKind),
    /// mm.
    Accuracy {
        tol: f64,
    },
    Finish(Finish),
    /// g.
    Weight {
        max: f64,
    },
    Cost(Cost),
    Quantity(u32),
}

impl ReqKind {
    /// Hard requirements filter, soft ones rank (§3.1 of the note).
    pub fn is_hard(&self) -> bool {
        matches!(
            self,
            ReqKind::Environment(_)
                | ReqKind::Temperature { .. }
                | ReqKind::Chemical(_)
                | ReqKind::Contact(_)
                | ReqKind::Accuracy { .. }
                | ReqKind::Weight { .. }
        )
    }

    /// The command that writes it.
    pub fn command(&self) -> &'static str {
        match self {
            ReqKind::Environment(_) => "environment",
            ReqKind::Temperature { .. } => "temperature",
            ReqKind::Chemical(_) => "chemical",
            ReqKind::Contact(_) => "contact",
            ReqKind::Load { .. } => "load",
            ReqKind::Flex(_) => "flex",
            ReqKind::Accuracy { .. } => "accuracy",
            ReqKind::Finish(_) => "finish",
            ReqKind::Weight { .. } => "weight",
            ReqKind::Cost(_) => "cost",
            ReqKind::Quantity(_) => "quantity",
        }
    }

    /// A short description: `environment outdoor`, `load 80N cyclic`.
    pub fn describe(&self) -> String {
        match self {
            ReqKind::Environment(e) => format!("environment {}", e.word()),
            ReqKind::Temperature { min, max } => match (min, max) {
                (Some(a), Some(b)) => format!("temperature {}–{}degC", num(*a), num(*b)),
                (Some(a), None) => format!("temperature ≥ {}degC", num(*a)),
                (None, Some(b)) => format!("temperature ≤ {}degC", num(*b)),
                (None, None) => "temperature".into(),
            },
            ReqKind::Chemical(c) => format!("chemical {c}"),
            ReqKind::Contact(c) => format!("contact {c}"),
            ReqKind::Load { force, duty, .. } => format!("load {}N {}", num(*force), duty.word()),
            ReqKind::Flex(k) => format!("flex {}", k.word()),
            ReqKind::Accuracy { tol } => format!("accuracy ±{}mm", num(*tol)),
            ReqKind::Finish(f) => format!("finish {}", f.word()),
            ReqKind::Weight { max } => format!("weight ≤ {}g", num(*max)),
            ReqKind::Cost(c) => format!("cost {}", c.word()),
            ReqKind::Quantity(n) => format!("quantity {n}"),
        }
    }
}

/// A requirement a body has, with the statements that link to it.
#[derive(Clone, Debug, PartialEq)]
pub struct Requirement {
    /// The name it is bound to, or its description when it is unbound.
    pub name: String,
    pub kind: ReqKind,
    /// 1-based source line.
    pub line: u32,
    /// Statements with `for: <this requirement>`.
    pub links: Vec<Link>,
    /// The source text of its `on:` faces, for the order sheet.
    pub on: Option<String>,
}

/// A statement that links to a requirement or target with `for:`.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub line: u32,
    /// What the statement is: `wall`, `fillet`, `make`.
    pub what: String,
}

/// What a `make` statement sets explicitly, winning over derivation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Overrides {
    pub material: Option<String>,
    pub perimeters: Option<u32>,
    /// Percent.
    pub infill: Option<f64>,
    /// mm.
    pub layer: Option<f64>,
    /// A laser stock id.
    pub stock: Option<String>,
    /// A service's finish (`dyed_black`), from its profile's list.
    pub finish: Option<String>,
    /// The orientation it is made in: angles about x, then y, then z, as
    /// `export … rotate:` (spec §11).
    pub rotate: Option<[f64; 3]>,
}

/// One `make`: the body, its requirements and the explicit choices.
#[derive(Clone, Debug)]
pub struct Job<'a> {
    pub body: &'a str,
    pub requirements: &'a [Requirement],
    pub overrides: &'a Overrides,
    /// The body's volume in mm³, for `weight`.
    pub volume: Option<f64>,
    /// The body's mesh in the orientation it is made in (`make … rotate:`),
    /// resting on z = 0. `None` without material, or when meshing failed:
    /// then the geometry rules are not checked.
    pub shape: Option<&'a Shape>,
    /// The model direction that points up while it is made (+z unless
    /// `rotate:` turns it), for loads relative to the layers.
    pub up: [f64; 3],
    /// The faces of each `load`, on the body as made, for the strength
    /// estimate (§16.9).
    pub loads: &'a [strength::LoadFaces],
}

impl Job<'_> {
    /// A job without geometry, as phase 1 had it.
    pub fn new<'a>(
        body: &'a str,
        requirements: &'a [Requirement],
        overrides: &'a Overrides,
    ) -> Job<'a> {
        Job {
            body,
            requirements,
            overrides,
            volume: None,
            shape: None,
            up: [0.0, 0.0, 1.0],
            loads: &[],
        }
    }
}

/// A value a target exposes as `target.<name>`.
#[derive(Clone, Debug, PartialEq)]
pub enum Quantity {
    /// mm.
    Length(f64),
    /// Degrees.
    Angle(f64),
    Number(f64),
    Bool(bool),
    Word(&'static str),
}

/// A manufacturing process with its machine values: what a target is.
/// FDM is the first one; laser cutting (phase 2) proves the interface.
pub trait Process: std::fmt::Debug {
    /// The process name: `target.process`.
    fn name(&self) -> &'static str;
    /// Where the machine values come from, for the report.
    fn source(&self) -> String;
    /// `target.<name>`: `None` for a name the process doesn't have,
    /// `Some(Err)` for one this target can't answer (a laser with several
    /// stocks has no single `thickness`).
    fn value(&self, name: &str) -> Option<Result<Quantity, String>>;
    /// Every name [`Process::value`] answers, for messages.
    fn value_names(&self) -> Vec<String>;
    /// The machine profile the target was made from (`via:`).
    fn profile(&self) -> Option<&Profile> {
        None
    }
    /// The overrides `make` takes for this process, besides `with:`.
    fn make_labels(&self) -> &'static [&'static str];
    /// Whether `material: <id>` (or `stock:`) names one this target has.
    fn check_material(&self, id: &str) -> Result<(), String>;
    /// Whether `make … finish: <id>` names a finish this target offers:
    /// only services have finishes.
    fn check_finish(&self, id: &str) -> Result<(), String> {
        Err(format!(
            "`{id}`: a {} target has no finishes; a service profile lists them",
            self.name()
        ))
    }
    /// Derives the choices for one `make`, checks the requirements and runs
    /// the design rules on [`Job::shape`].
    fn derive(&self, job: &Job) -> Derivation;
    /// The files `make` writes, by extension.
    fn outputs(&self) -> Vec<Output>;
    /// Writes one [`Output::File`] for a job.
    fn write(&self, ext: &str, job: &Job) -> Result<Vec<u8>, String>;
}

/// A file `make` writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    /// The body's mesh in this format, oriented and on the bed; the caller
    /// writes it (it has the exporters).
    Mesh(&'static str),
    /// A file the process writes itself ([`Process::write`]).
    File(&'static str),
    /// The body's B-rep as STEP, oriented and on the bed; the caller writes
    /// it.
    Step,
}

impl Output {
    pub fn ext(self) -> &'static str {
        match self {
            Output::Mesh(e) | Output::File(e) => e,
            Output::Step => "step",
        }
    }
}

/// What kind of value a target label takes, for processes that read their
/// labels through [`Configure`]. The evaluator converts the source value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabelKind {
    Length,
    Angle,
    Number,
    Bool,
    /// Material or stock ids: one word or a list (`materials: [pla, petg]`).
    Words,
    /// A size of two values, `(600, 300)`.
    Size2,
    /// A size of three values, `(250, 210, 220)`.
    Size3,
}

/// A target label's value, converted by [`LabelKind`]: mm, degrees.
#[derive(Clone, Debug, PartialEq)]
pub enum LabelValue {
    Length(f64),
    Angle(f64),
    Number(f64),
    Bool(bool),
    Words(Vec<String>),
    Size(Vec<f64>),
}

/// A process target that reads its own labels: the evaluator builds it from
/// a profile or generic values, then sets each label written on the target
/// command (they win over the profile).
pub trait Configure: Process + Sized {
    /// The labels the command takes besides `via:`, in canonical order.
    fn labels() -> &'static [(&'static str, LabelKind)];
    /// Generic machine values, without a profile.
    fn generic() -> Self;
    /// The target a profile describes, before the target's labels.
    fn from_profile(p: std::sync::Arc<Profile>) -> Result<Self, String>;
    /// Sets one label. An error is reported at the label's value.
    fn set(&mut self, label: &str, v: LabelValue) -> Result<(), String>;
}

/// One design rule's result for a body (spec §16.5).
#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    /// `fdm/min_wall`.
    pub rule: &'static str,
    /// What it checks: `min wall ≥ 1.2mm`.
    pub title: String,
    pub outcome: CheckOutcome,
    /// A summary: `thinnest 3.5mm`.
    pub note: Option<String>,
    pub findings: Vec<Finding>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckOutcome {
    Pass,
    Fail,
    /// It can't be decided: no geometry, or a value the target lacks.
    NotChecked,
}

/// What a rule found wrong, at the faces that show it.
#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub rule: &'static str,
    pub message: String,
    /// The B-rep faces it is about, most telling first; the evaluator
    /// blames the statement that made the first one.
    pub faces: Vec<u32>,
    pub help: Option<String>,
    /// What a remedy could change.
    pub fix: Option<Fix>,
}

/// The kind of change that could fix a finding (spec §16.6). The evaluator
/// turns it into rewrites of the source and verifies each.
#[derive(Clone, Debug, PartialEq)]
pub enum Fix {
    /// A wall is `measured` thick and must be `needed`.
    Thicken { measured: f64, needed: f64 },
    /// Turning the body for making could fix it (`make … rotate:`); for
    /// `fdm/overhang` a hole drawn as a `circle` can also become a
    /// `teardrop`.
    Orient,
    /// An inner corner has radius `measured` (0: sharp) and needs `needed`
    /// (a router's tool radius): a fillet of `value` (a target value,
    /// `tool_r`) on the corner's edge, or a larger radius literal.
    Radius {
        measured: f64,
        needed: f64,
        value: Option<&'static str>,
    },
    /// A closed void (its faces are the finding's): drain or escape holes
    /// of diameter `d`, the target value `value` (`drain_d`, `escape_d`),
    /// from the outside face lowest as made.
    Drain { d: f64, value: &'static str },
    /// The plate is `measured` thick; the stock is `stock`. `value` is the
    /// target value that states it, when the target has one stock.
    Thickness {
        measured: f64,
        stock: f64,
        value: Option<&'static str>,
    },
    /// A load's estimate falls short (§16.9) at a cut `thickness` thick
    /// (mean): at the sharp inner corner between `corner`'s faces, which a
    /// gusset or a fillet reinforces; or at a rounded one of `radius`.
    /// `layered`: the cut lies along the layers, so turning the body helps.
    Strength {
        /// The load's name, for `for:`.
        load: String,
        thickness: f64,
        /// About how thick the cut would have to be.
        thicker: f64,
        corner: Option<[u32; 2]>,
        radius: Option<f64>,
        layered: bool,
    },
}

/// What a requirement's check found (spec §16.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Met,
    /// A load whose strength estimate holds (§16.9): an estimate, not a
    /// check.
    Estimated,
    Violated,
    /// No rule can decide it (strength, mostly): P4, be honest.
    Unverified,
    /// A soft preference that a requirement written before it outranked.
    TradedOff,
    /// The body has no `make`, so there is no process to check against.
    NotChecked,
}

impl Status {
    pub fn word(self) -> &'static str {
        match self {
            Status::Met => "met",
            Status::Estimated => "estimated",
            Status::Violated => "violated",
            Status::Unverified => "unverified",
            Status::TradedOff => "traded off",
            Status::NotChecked => "not checked",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReqStatus {
    pub name: String,
    pub line: u32,
    pub status: Status,
    /// The first note is the reason; more lines follow it.
    pub notes: Vec<String>,
}

/// A derived or overridden choice.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub name: &'static str,
    pub value: String,
    /// Set by a `make` label rather than derived.
    pub overridden: bool,
    /// Why: the requirement(s) that set it, or what derivation would have
    /// chosen for an override.
    pub why: Option<String>,
}

/// The result of one `make`.
#[derive(Clone, Debug, PartialEq)]
pub struct Derivation {
    pub process: &'static str,
    pub source: String,
    /// `None` when no material meets the hard requirements.
    pub material: Option<Choice>,
    /// How the material was chosen, one line each.
    pub reasons: Vec<String>,
    /// Other materials that meet the hard requirements.
    pub also: Vec<String>,
    pub settings: Vec<Choice>,
    /// What the profile says about the material or stock: the spool, the
    /// sheet, a price estimate. One line each.
    pub details: Vec<String>,
    pub statuses: Vec<ReqStatus>,
    /// The design rules, in the process's order.
    pub checks: Vec<Check>,
    /// The `make` labels that would fix the derived choices, as source
    /// text (`material: petg`), for `makeshift make --pin`: only the ones
    /// the `make` doesn't set already.
    pub pins: Vec<(&'static str, String)>,
    /// The settings a 3MF carries for the slicer, as made (overrides
    /// applied). Empty for processes without a slicer.
    pub slicer: Vec<slicer::Setting>,
    /// The profile's slicer preset for the chosen material.
    pub slicer_filament: Option<String>,
}

impl Derivation {
    pub fn findings(&self) -> impl Iterator<Item = &Finding> {
        self.checks.iter().flat_map(|c| &c.findings)
    }
}

/// The intent report of a file: one entry per body with requirements or a
/// `make`, in source order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub bodies: Vec<BodyReport>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BodyReport {
    pub body: String,
    /// `None` without a `make`: every requirement is then not checked.
    pub derivation: Option<Derivation>,
    /// Without a `make`, the statuses (all [`Status::NotChecked`]).
    pub statuses: Vec<ReqStatus>,
}

impl BodyReport {
    /// A body with requirements and no `make`.
    pub fn unchecked(body: &str, reqs: &[Requirement]) -> BodyReport {
        BodyReport {
            body: body.to_string(),
            derivation: None,
            statuses: reqs
                .iter()
                .map(|r| ReqStatus {
                    name: r.name.clone(),
                    line: r.line,
                    status: Status::NotChecked,
                    notes: vec!["no target".into()],
                })
                .collect(),
        }
    }

    pub fn statuses(&self) -> &[ReqStatus] {
        match &self.derivation {
            Some(d) => &d.statuses,
            None => &self.statuses,
        }
    }
}

/// A number as the language writes it: no trailing zeros.
pub fn num(v: f64) -> String {
    if v == v.trunc() && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        let s = format!("{v:.4}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// `a, b and c`.
pub(crate) fn and_list(items: &[String]) -> String {
    match items.len() {
        0 => String::new(),
        1 => items[0].clone(),
        n => format!("{} and {}", items[..n - 1].join(", "), items[n - 1]),
    }
}
