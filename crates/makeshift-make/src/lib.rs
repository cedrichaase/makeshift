//! Manufacturing intent (ADR 0006, `docs/research/manufacturing-intent.md`):
//! the requirement vocabulary, process targets, the bundled material table
//! and the derivation of the choices that don't change geometry (material,
//! print settings), with an explanation and a status per requirement.
//!
//! The evaluator turns the source into plain data ([`Requirement`],
//! [`Overrides`], a [`Process`]) and calls [`Process::derive`]. Nothing here
//! touches geometry: P1 of the note, a process never moves a face.

pub mod fdm;
pub mod materials;
mod report;

pub use fdm::Fdm;
pub use report::render;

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
}

/// One `make`: the body, its requirements and the explicit choices.
#[derive(Clone, Debug)]
pub struct Job<'a> {
    pub body: &'a str,
    pub requirements: &'a [Requirement],
    pub overrides: &'a Overrides,
    /// The body's volume in mm³, for `weight`.
    pub volume: Option<f64>,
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
    /// `target.<name>`.
    fn value(&self, name: &str) -> Option<Quantity>;
    /// Every name [`Process::value`] answers, for messages.
    fn value_names(&self) -> &'static [&'static str];
    /// Whether `material: <id>` names a material this target has.
    fn check_material(&self, id: &str) -> Result<(), String>;
    /// Derives the choices for one `make` and checks the requirements.
    fn derive(&self, job: &Job) -> Derivation;
}

/// What a requirement's check found (spec §16.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Met,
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
    pub statuses: Vec<ReqStatus>,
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
