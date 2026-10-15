//! Manufacturing intent in the evaluator (spec §16, ADR 0006): requirement
//! values, `require`, process targets, `make`, and `for:` links.
//!
//! The evaluator only collects plain data here; derivation (material,
//! settings, statuses) is `makeshift_make`'s. Nothing in this module
//! changes geometry (P1): a file without these statements evaluates
//! exactly as before (P0).

use std::sync::Arc;

use makeshift_make::geometry::{Face, Shape};
use makeshift_make::profile::Kind;
use makeshift_make::{
    Configure, Cost, Duty, Environment, Fdm, Finish, FlexKind, Job, LabelKind, LabelValue, Laser,
    Link, Overrides, Powder, Process, Profile, Quantity, ReqKind, Requirement, Resin, Router,
    Service, Status,
};
use makeshift_syntax::ast::{self, Expr};
use makeshift_syntax::signatures::{FOR_LABEL, Words, signature, words};
use makeshift_syntax::{TextRange, did_you_mean};

use crate::diag::{Diagnostic, EResult, err};
use crate::eval::{Args, Evaluator, erange};
use crate::value::{Dim, FaceSet, Num, Value};

/// Applies a service's `materials:` or `stock:` ids through a setter.
type Narrow<'a> = dyn Fn(&mut dyn FnMut(Vec<String>) -> Result<(), String>) -> EResult<()> + 'a;

/// A requirement made by a requirement command.
#[derive(Clone, Debug)]
pub(crate) struct ReqRec {
    pub kind: ReqKind,
    /// The first name it was bound to.
    pub name: Option<String>,
    pub range: TextRange,
    pub line: u32,
    pub links: Vec<Link>,
    /// The source text of `on:`.
    pub on: Option<String>,
    /// `on:` and `held:` of a `load`, for the strength estimate (§16.9).
    pub on_faces: Option<FaceSet>,
    pub held_faces: Option<FaceSet>,
}

/// A target made by a process command.
#[derive(Clone, Debug)]
pub(crate) struct TargetRec {
    pub process: Arc<dyn Process>,
    pub name: Option<String>,
}

/// A `make` statement.
#[derive(Clone, Debug)]
pub(crate) struct MakeRec {
    pub body: usize,
    pub target: usize,
    pub overrides: Overrides,
    pub range: TextRange,
}

/// One element of a `for:` link that could not be resolved yet: it names
/// something bound later (§16.2: links resolve after evaluation).
#[derive(Clone, Debug)]
pub(crate) struct PendingLink {
    pub expr: Expr,
    pub line: u32,
    pub what: String,
    /// The body the linking statement is in.
    pub body: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LinkTo {
    Req(usize),
    Target(usize),
    /// A name whose statement failed: its error was already reported.
    Poisoned,
}

/// Whether `head` is a requirement or process command, `require` or `make`:
/// statements that make a file an intent file.
pub fn is_intent_command(head: &str) -> bool {
    head == "require"
        || head == "make"
        || head == "bear"
        || signature(head).is_some_and(|s| {
            matches!(
                s.kind,
                makeshift_syntax::signatures::SignatureKind::Requirement
                    | makeshift_syntax::signatures::SignatureKind::Process
            )
        })
}

impl Evaluator<'_> {
    // ----------------------------------------------------------- values --

    /// A label value (or the subject, `label == None`) of `cmd`, where the
    /// command's vocabulary words (`indoor`, `cyclic`, `petg`) stand for
    /// themselves unless a binding of that name is visible (§16.1).
    pub(crate) fn word_expr(&mut self, cmd: &str, label: Option<&str>, e: &Expr) -> EResult<Value> {
        match words(cmd, label) {
            None => self.expr(e),
            Some(w) => self.word_value(cmd, w, e),
        }
    }

    fn word_value(&mut self, cmd: &str, w: Words, e: &Expr) -> EResult<Value> {
        match e {
            Expr::NameRef(n) => {
                let Some(t) = n.ident() else {
                    return self.expr(e);
                };
                let name = t.text();
                if self.lookup(name).is_some() {
                    return self.expr(e);
                }
                // a profile can add materials and stock (§16.7): the
                // target checks those ids against what it has
                let known = match w {
                    Words::Fixed(ws) => ws.contains(&name),
                    Words::Materials | Words::Stock => true,
                };
                if known {
                    return Ok(Value::Symbol(name.into()));
                }
                let all: Vec<&str> = match w {
                    Words::Fixed(ws) => ws.to_vec(),
                    Words::Materials => makeshift_make::materials::table()
                        .iter()
                        .map(|m| m.id.as_str())
                        .collect(),
                    Words::Stock => makeshift_make::materials::stock_table()
                        .iter()
                        .map(|m| m.id.as_str())
                        .collect(),
                };
                let mut d = Diagnostic::error(
                    format!("`{name}` is neither bound nor a word `{cmd}` knows"),
                    t.text_range(),
                );
                d = match did_you_mean(name, all.iter().copied()) {
                    Some(s) => d.with_help(format!("did you mean `{s}`?")),
                    None => d.with_help(format!("`{cmd}` knows {}", all.join(" "))),
                };
                Err(Box::new(d))
            }
            Expr::List(l) => {
                let mut out = Vec::new();
                for x in l.elements() {
                    out.push(self.word_value(cmd, w, &x)?);
                }
                Ok(Value::list(out))
            }
            _ => self.expr(e),
        }
    }

    /// `target.<name>` (§16.3).
    pub(crate) fn target_member(&self, t: usize, name: &str, range: TextRange) -> EResult<Value> {
        let p = &self.targets[t].process;
        match p.value(name) {
            Some(Ok(Quantity::Length(v))) => Ok(Value::len(v)),
            Some(Ok(Quantity::Angle(v))) => Ok(Value::Num(Num::angle(v.to_radians()))),
            Some(Ok(Quantity::Number(v))) => Ok(Value::num(v)),
            Some(Ok(Quantity::Bool(b))) => Ok(Value::Bool(b)),
            Some(Ok(Quantity::Word(w))) => Ok(Value::Symbol(w.into())),
            Some(Err(why)) => Err(Box::new(Diagnostic::error(
                format!("`{name}`: {why}"),
                range,
            ))),
            None => {
                let names = p.value_names();
                let mut d = Diagnostic::error(
                    format!("a {} target has no value `{name}`", p.name()),
                    range,
                );
                d = match did_you_mean(name, names.iter().map(String::as_str)) {
                    Some(s) => d.with_help(format!("did you mean `{s}`?")),
                    None => d.with_help(format!("it has {}", names.join(" "))),
                };
                Err(Box::new(d))
            }
        }
    }

    // ------------------------------------------------------- requirements --

    /// A requirement command (§16.1). In a body block it applies to the
    /// body, bound or not.
    pub(crate) fn requirement(&mut self, args: Args) -> EResult<Value> {
        if self.sketch_mut().is_some() {
            return err(
                format!(
                    "`{}` is a requirement; write it in a body block or at top level",
                    args.head
                ),
                args.head_range,
            );
        }
        let cmd = args.head.as_str();
        let subject = |want: &str| -> EResult<(&Value, TextRange)> {
            match &args.subject {
                Some((v, r)) => Ok((v, *r)),
                None => err(
                    format!("`{cmd}` takes {want}: `{cmd} <{want}>`"),
                    args.head_range,
                ),
            }
        };
        let no_subject = || -> EResult<()> {
            match &args.subject {
                Some((_, r)) => err(format!("`{cmd}` takes labels only"), *r),
                None => Ok(()),
            }
        };
        let word = |ev: &Self, v: &Value, r: TextRange, ws: &[&str]| -> EResult<String> {
            ev.to_symbol(v, r, ws).map(str::to_string)
        };
        let fixed = |label: Option<&str>| match words(cmd, label) {
            Some(Words::Fixed(w)) => w,
            _ => &[],
        };
        let on = self.req_on(&args)?;
        let mut faces = (None, None);
        let kind = match cmd {
            "environment" => {
                let (v, r) = subject("an environment")?;
                let w = word(self, v, r, fixed(None))?;
                ReqKind::Environment(Environment::from_word(&w).expect("word"))
            }
            "temperature" => {
                no_subject()?;
                let temp = |ev: &Self, l: &str| -> EResult<Option<f64>> {
                    match args.get(l) {
                        None => Ok(None),
                        Some((v, r)) => ev.quantity(v, r, Dim::TEMPERATURE, "degC").map(Some),
                    }
                };
                let (min, max) = (temp(self, "min")?, temp(self, "max")?);
                if min.is_none() && max.is_none() {
                    return err(
                        "`temperature` takes `min:` and/or `max:`, e.g. `temperature min: 5degC max: 45degC`",
                        args.head_range,
                    );
                }
                if let (Some(a), Some(b)) = (min, max)
                    && a > b
                {
                    return err("`min:` is above `max:`", args.range);
                }
                ReqKind::Temperature { min, max }
            }
            "chemical" => {
                let (v, r) = subject("a chemical")?;
                ReqKind::Chemical(word(self, v, r, fixed(None))?)
            }
            "contact" => {
                let (v, r) = subject("a contact")?;
                ReqKind::Contact(word(self, v, r, fixed(None))?)
            }
            "load" => {
                let (v, r) = subject("a force")?;
                let force = self.quantity(v, r, Dim::FORCE, "N")?;
                if force <= 0.0 {
                    return err("a load must be positive", r);
                }
                let dir = match args.get("dir") {
                    Some((d, r)) => Some(self.to_dir(d, r)?),
                    None => None,
                };
                let duty = match args.get("duty") {
                    None => Duty::Static,
                    Some((d, r)) => {
                        Duty::from_word(&word(self, d, r, fixed(Some("duty")))?).expect("word")
                    }
                };
                let held = match args.get("held") {
                    None => None,
                    Some((v, r)) => match v {
                        _ if self.current_body().is_none() => {
                            return err(
                                "`load … held:` points at faces, so it must be written in their body block",
                                r,
                            );
                        }
                        Value::Faces(fs) if Some(fs.body) == self.current_body() => {
                            Some((**fs).clone())
                        }
                        Value::Faces(_) => {
                            return err("`held:` takes faces of the body it is written in", r);
                        }
                        o => {
                            return err(format!("`held:` takes faces, found {}", o.type_name()), r);
                        }
                    },
                };
                let on_faces = match args.get("on") {
                    Some((Value::Faces(fs), _)) => Some((**fs).clone()),
                    _ => None,
                };
                if let (Some(_), None, Some((_, r))) = (&held, on, args.get("held")) {
                    return err(
                        "`held:` needs `on:`, the faces the load acts on, e.g. `load 40N on: shelf.top held: back.back`",
                        r,
                    );
                }
                let held_given = held.is_some();
                faces = (on_faces, held);
                ReqKind::Load {
                    force,
                    duty,
                    on: on.is_some(),
                    dir,
                    held: held_given,
                }
            }
            "flex" => {
                no_subject()?;
                let Some((k, r)) = args.get("kind") else {
                    return err(
                        "`flex` takes `kind: snap`, `hinge` or `spring`",
                        args.head_range,
                    );
                };
                ReqKind::Flex(
                    FlexKind::from_word(&word(self, k, r, fixed(Some("kind")))?).expect("word"),
                )
            }
            "accuracy" => {
                no_subject()?;
                let Some((t, r)) = args.get("tol") else {
                    return err(
                        "`accuracy` takes `tol:`, e.g. `accuracy on: seat tol: 0.05mm`",
                        args.head_range,
                    );
                };
                let tol = self.to_length(t, r)?;
                if tol <= 0.0 {
                    return err("`tol:` must be positive", r);
                }
                ReqKind::Accuracy { tol }
            }
            "finish" => {
                let (v, r) = subject("a finish")?;
                ReqKind::Finish(Finish::from_word(&word(self, v, r, fixed(None))?).expect("word"))
            }
            "weight" => {
                no_subject()?;
                let Some((m, r)) = args.get("max") else {
                    return err(
                        "`weight` takes `max:`, e.g. `weight max: 40g`",
                        args.head_range,
                    );
                };
                ReqKind::Weight {
                    max: self.quantity(m, r, Dim::MASS, "g")?,
                }
            }
            "cost" => {
                let (v, r) = subject("`low` or `any`")?;
                ReqKind::Cost(Cost::from_word(&word(self, v, r, fixed(None))?).expect("word"))
            }
            "quantity" => {
                let (v, r) = subject("a count")?;
                let n = self.to_count(v, r)?;
                if n == 0 {
                    return err("a quantity must be at least 1", r);
                }
                ReqKind::Quantity(n as u32)
            }
            _ => unreachable!("requirement command {cmd}"),
        };
        let id = self.reqs.len();
        self.reqs.push(ReqRec {
            kind,
            name: None,
            range: args.range,
            line: self.line_of(args.range),
            links: Vec::new(),
            on: on.map(|r| self.text(r).to_string()),
            on_faces: faces.0,
            held_faces: faces.1,
        });
        if let Some(b) = self.current_body() {
            self.adopt(b, id);
        }
        Ok(Value::Requirement(id))
    }

    /// `on:` of a requirement: faces of the body it is written in.
    fn req_on(&self, args: &Args) -> EResult<Option<TextRange>> {
        let Some((v, r)) = args.get("on") else {
            return Ok(None);
        };
        if self.current_body().is_none() {
            return err(
                format!(
                    "`{} … on:` points at faces, so it must be written in their body block",
                    args.head
                ),
                r,
            );
        }
        match v {
            Value::Faces(_) => Ok(Some(r)),
            o => err(format!("`on:` takes faces, found {}", o.type_name()), r),
        }
    }

    /// A number of the given dimension (§16.1: force, mass, temperature
    /// have no default unit, so a bare number is an error).
    fn quantity(&self, v: &Value, r: TextRange, dim: Dim, unit: &str) -> EResult<f64> {
        let n = self.num_of(v, r, &dim.name())?;
        if n.dim != dim {
            let mut d = Diagnostic::error(
                format!(
                    "unit error: expected {}, found {}",
                    dim.name(),
                    n.dim.name()
                ),
                r,
            );
            if n.dim == Dim::NUMBER {
                d = d.with_help(format!(
                    "write the unit: `{}{unit}` ({} has no default unit)",
                    makeshift_make::num(n.v),
                    dim.name()
                ));
            }
            return Err(Box::new(d));
        }
        Ok(n.v)
    }

    fn adopt(&mut self, body: usize, id: usize) {
        let reqs = &mut self.bodies[body].reqs;
        if !reqs.contains(&id) {
            reqs.push(id);
        }
    }

    /// `require <requirement or list>` in a body block (§16.1).
    pub(crate) fn require(&mut self, args: Args) -> EResult<Value> {
        let Some(b) = self.current_body().filter(|_| self.sketch_mut().is_none()) else {
            return Err(Box::new(
                Diagnostic::error("`require` is only allowed in a body block", args.head_range)
                    .with_help("a requirement written at top level is a value; a body adopts it with `require <name>`"),
            ));
        };
        if let Some(l) = args.labels.first() {
            return self.unknown_label(&l.name, "require", l.name_range);
        }
        let Some((v, r)) = args.subject.clone() else {
            return err(
                "`require` takes a requirement: `require outdoor`",
                args.head_range,
            );
        };
        let items = match &v {
            Value::List(l) => l.as_ref().clone(),
            o => vec![o.clone()],
        };
        for it in items {
            match it {
                Value::Requirement(id) => self.adopt(b, id),
                o => {
                    return err(
                        format!("`require` takes requirements, found {}", o.type_name()),
                        r,
                    );
                }
            }
        }
        Ok(Value::None)
    }

    /// `bear <faces> on: <faces>` in a body block (§16.9): the faces touch
    /// under load, so the strength estimate takes the pieces they are on
    /// as one (a gate's nose in the frame's notch).
    pub(crate) fn bear(&mut self, args: Args) -> EResult<Value> {
        let Some(b) = self.current_body().filter(|_| self.sketch_mut().is_none()) else {
            return err(
                "`bear` points at faces, so it must be written in their body block",
                args.head_range,
            );
        };
        let faces = |v: &Value, r: TextRange, what: &str| -> EResult<FaceSet> {
            match v {
                Value::Faces(fs) if fs.body == b => Ok((**fs).clone()),
                Value::Faces(_) => err(
                    format!("`bear` takes {what} of the body it is written in"),
                    r,
                ),
                o => err(format!("`bear` takes faces, found {}", o.type_name()), r),
            }
        };
        let Some((v, r)) = args.subject.clone() else {
            return err(
                "`bear` takes faces: `bear gate.end on: nose.side`",
                args.head_range,
            );
        };
        let a = faces(&v, r, "faces")?;
        let Some((v, r)) = args.get("on").map(|(v, r)| (v.clone(), r)) else {
            return err(
                "`bear` needs `on:`, the faces it bears on: `bear gate.end on: nose.side`",
                args.head_range,
            );
        };
        let on = faces(&v, r, "`on:` faces")?;
        self.bodies[b].bears.push((a, on, args.range));
        Ok(Value::None)
    }

    /// Whether body `b`'s `bear` joints join all of its solids into one.
    pub(crate) fn bears_join_all(&self, b: usize) -> bool {
        let body = &self.bodies[b];
        if body.bears.is_empty() {
            return false;
        }
        let Some(s) = body.timeline.current() else {
            return false;
        };
        let q = crate::render::MeshQuality::default();
        let Ok(mesh) = self.k.mesh_with(s, q.linear, q.angular) else {
            return false;
        };
        // the solids: triangles joined by their shared vertices
        let mut up: Vec<usize> = (0..mesh.positions.len()).collect();
        fn find(up: &mut [usize], mut x: usize) -> usize {
            while up[x] != x {
                up[x] = up[up[x]];
                x = up[x];
            }
            x
        }
        let join = |up: &mut Vec<usize>, a: usize, b: usize| {
            let (a, b) = (find(up, a), find(up, b));
            up[a.max(b)] = a.min(b);
        };
        for t in &mesh.triangles {
            join(&mut up, t[0] as usize, t[1] as usize);
            join(&mut up, t[0] as usize, t[2] as usize);
        }
        let mut vertex_of_face = std::collections::BTreeMap::new();
        for (t, &f) in mesh.triangles.iter().zip(&mesh.face_of_tri) {
            vertex_of_face.entry(f).or_insert(t[0] as usize);
        }
        for (a, on, range) in &body.bears {
            let (Ok(a), Ok(on)) = (self.faces_now(a, *range), self.faces_now(on, *range)) else {
                return false;
            };
            let vs: Vec<usize> = a
                .faces
                .iter()
                .chain(&on.faces)
                .filter_map(|f| vertex_of_face.get(f).copied())
                .collect();
            for w in vs.windows(2) {
                join(&mut up, w[0], w[1]);
            }
        }
        let roots: std::collections::BTreeSet<usize> = mesh
            .triangles
            .iter()
            .map(|t| find(&mut up, t[0] as usize))
            .collect();
        roots.len() == 1
    }

    // ------------------------------------------------------------ targets --

    /// A process command (§16.3): `fdm nozzle: 0.6 enclosure: true`.
    pub(crate) fn target(&mut self, args: Args) -> EResult<Value> {
        if self.scopes.len() != 1 || self.current_body().is_some() {
            return err(
                format!(
                    "a target is a top-level value: bind it before the bodies, `printer = {}`",
                    args.head
                ),
                args.head_range,
            );
        }
        if let Some((_, r)) = &args.subject {
            return err(format!("`{}` takes labels only", args.head), *r);
        }
        let profile = match args.labels.iter().find(|l| l.name == "via") {
            Some(l) => Some(Arc::new(
                self.machine_profile(&args.head, &l.value, l.range)?,
            )),
            None => None,
        };
        let process: Arc<dyn Process> = match args.head.as_str() {
            "service" => {
                let Some(p) = profile else {
                    return err(
                        "`service` takes a service profile: `shop = service via: \"generic/sls-pa12\"`",
                        args.head_range,
                    );
                };
                // a target is shared within one evaluation, never across threads
                #[allow(clippy::arc_with_non_send_sync)]
                let s = Arc::new(self.service(&args, p)?);
                s
            }
            "resin" => Arc::new(self.configured(&args, profile, Resin::generic)?),
            "cnc_router" => Arc::new(self.configured(&args, profile, Router::generic)?),
            "sls" => Arc::new(self.configured(&args, profile, || {
                Powder::generic_for("sls").unwrap_or_else(Powder::generic)
            })?),
            "mjf" => Arc::new(self.configured(&args, profile, || {
                Powder::generic_for("mjf").unwrap_or_else(Powder::generic)
            })?),
            "laser" => {
                let base = match profile {
                    Some(p) => Laser::from_profile(p).map_err(|e| self.profile_err(&args, e))?,
                    None => Laser::default(),
                };
                Arc::new(self.laser(&args, base)?)
            }
            _ => {
                let base = match profile {
                    Some(p) => Fdm::from_profile(p).map_err(|e| self.profile_err(&args, e))?,
                    None => Fdm::default(),
                };
                Arc::new(self.fdm(&args, base)?)
            }
        };
        let id = self.targets.len();
        self.targets.push(TargetRec {
            process,
            name: None,
        });
        Ok(Value::Target(id))
    }

    /// Finds and parses the profile `via:` names (§16.7): `profiles/<id>.toml`
    /// next to the source, then the user's profiles, then the bundled ones.
    fn machine_profile(&self, process: &str, v: &Value, r: TextRange) -> EResult<Profile> {
        use makeshift_make::profile::{self, Origin};
        let Value::Str(id) = v else {
            return err(
                format!(
                    "`via:` takes a profile name in quotes, `via: \"creality/k1\"`, found {}",
                    v.type_name()
                ),
                r,
            );
        };
        let id = id.strip_suffix(".toml").unwrap_or(id);
        if !profile::valid_id(id) {
            return err(
                format!(
                    "`{id}` is not a profile name: lowercase words separated by `/`, `\"creality/k1\"`"
                ),
                r,
            );
        }
        let file = format!("{id}.toml");
        let mut looked = Vec::new();
        let mut found = None;
        if let Some(b) = &self.base_dir {
            let p = b.join("profiles").join(&file);
            looked.push(format!("profiles/{file}"));
            if p.is_file() {
                found = Some((p, Origin::Project(format!("profiles/{file}"))));
            }
        }
        if found.is_none()
            && let Some(d) = &self.profile_dir
        {
            let p = d.join(&file);
            looked.push(p.display().to_string());
            if p.is_file() {
                found = Some((p.clone(), Origin::User(p.display().to_string())));
            }
        }
        let (src, origin) = match found {
            Some((p, o)) => match std::fs::read_to_string(&p) {
                Ok(s) => (s, o),
                Err(e) => return err(format!("cannot read {}: {e}", p.display()), r),
            },
            None => match profile::bundled(id) {
                Some(s) => (s.to_string(), Origin::Bundled),
                None => {
                    let bundled: Vec<&str> = profile::BUNDLED.iter().map(|(i, _)| *i).collect();
                    let mut d =
                        Diagnostic::error(format!("no profile `{id}`"), r).with_help(format!(
                            "looked in {}{}; bundled: {}",
                            looked.join(", "),
                            if looked.is_empty() {
                                ""
                            } else {
                                " and the bundled ones"
                            },
                            bundled.join(" ")
                        ));
                    if let Some(s) = did_you_mean(id, bundled.iter().copied()) {
                        d = d.with_help(format!("did you mean `{s}`?"));
                    }
                    return Err(Box::new(d));
                }
            },
        };
        let where_ = match &origin {
            Origin::Project(p) | Origin::User(p) => p.clone(),
            Origin::Bundled => "bundled".into(),
        };
        let p = Profile::parse(id, &src, origin)
            .map_err(|e| Diagnostic::error(format!("profile `{id}` ({where_}): {e}"), r))?;
        match (p.kind == Kind::Service, process == "service") {
            (true, false) => {
                return err(
                    format!(
                        "profile `{id}` is a service: someone else makes the part, so write `service via: \"{id}\"`"
                    ),
                    r,
                );
            }
            (false, true) => {
                return err(
                    format!(
                        "profile `{id}` is a machine, not a service: write `{} via: \"{id}\"`",
                        p.process
                    ),
                    r,
                );
            }
            (true, true) => return Ok(p),
            (false, false) => {}
        }
        if p.process != process {
            return err(
                format!(
                    "profile `{id}` is for {}, not {process}: write `{} via: \"{id}\"`",
                    p.process, p.process
                ),
                r,
            );
        }
        Ok(p)
    }

    /// A profile that parsed but doesn't make a target, at its `via:`.
    fn profile_err(&self, args: &Args, e: String) -> Box<Diagnostic> {
        let l = args.labels.iter().find(|l| l.name == "via").expect("via:");
        let id = match &l.value {
            Value::Str(s) => s.to_string(),
            _ => String::new(),
        };
        Box::new(Diagnostic::error(format!("profile `{id}`: {e}"), l.range))
    }

    /// A target of a process that reads its own labels (§16.8): a profile's
    /// values or generic ones, then each label over them.
    fn configured<T: Configure>(
        &mut self,
        args: &Args,
        profile: Option<Arc<Profile>>,
        generic: impl FnOnce() -> T,
    ) -> EResult<T> {
        let mut t = match profile {
            Some(p) => T::from_profile(p).map_err(|e| self.profile_err(args, e))?,
            None => generic(),
        };
        for l in &args.labels {
            if l.name == "via" {
                continue;
            }
            let Some((_, kind)) = T::labels().iter().find(|(n, _)| *n == l.name) else {
                return self.unknown_label(&l.name, &args.head, l.name_range);
            };
            let v = self.label_value(*kind, &l.name, &l.value, l.range)?;
            t.set(&l.name, v)
                .map_err(|e| Diagnostic::error(e, l.range))?;
        }
        Ok(t)
    }

    /// A target label's value as its process wants it.
    fn label_value(
        &self,
        kind: LabelKind,
        label: &str,
        v: &Value,
        r: TextRange,
    ) -> EResult<LabelValue> {
        Ok(match kind {
            LabelKind::Length => LabelValue::Length(self.to_length(v, r)?),
            LabelKind::Angle => LabelValue::Angle(self.to_angle(v, r)?),
            LabelKind::Number => LabelValue::Number(self.to_number(v, r)?),
            LabelKind::Bool => LabelValue::Bool(self.to_bool(v, r)?),
            LabelKind::Words => {
                let eg = if label == "stock" {
                    "plywood_12mm"
                } else {
                    "[pla, petg]"
                };
                LabelValue::Words(self.symbols(v, r, label, eg)?)
            }
            LabelKind::Size2 => {
                let b = self.to_vec3(v, r)?;
                if b[2] != 0.0 {
                    return err(format!("`{label}:` takes two values, `(600, 300)`"), r);
                }
                LabelValue::Size(vec![b[0], b[1]])
            }
            LabelKind::Size3 => LabelValue::Size(self.to_vec3(v, r)?.to_vec()),
        })
    }

    /// `service via: "<id>"` (§16.8): the profile's process, made by
    /// someone else. `materials:` and `stock:` narrow what it offers.
    fn service(&mut self, args: &Args, p: Arc<Profile>) -> EResult<Service> {
        let label = |n: &str| args.labels.iter().find(|l| l.name == n);
        let materials = match label("materials") {
            Some(l) => Some((self.symbols(&l.value, l.range, "materials", "[pa12]")?, l)),
            None => None,
        };
        let stock = match label("stock") {
            Some(l) => Some((self.symbols(&l.value, l.range, "stock", "al5052_3_2mm")?, l)),
            None => None,
        };
        let process = p.process.clone();
        let takes_stock = matches!(process.as_str(), "laser" | "cnc_router");
        for (l, wrong) in [
            (materials.as_ref(), takes_stock),
            (stock.as_ref(), !takes_stock),
        ] {
            if let Some((_, l)) = l
                && wrong
            {
                return err(
                    format!(
                        "`{}:` doesn't apply to this service: it {} ({process})",
                        l.name,
                        if takes_stock {
                            "cuts stock, so it takes `stock:`"
                        } else {
                            "prints materials, so it takes `materials:`"
                        }
                    ),
                    l.name_range,
                );
            }
        }
        let narrow = |set: &mut dyn FnMut(Vec<String>) -> Result<(), String>| -> EResult<()> {
            if let Some((ids, l)) = materials.as_ref().or(stock.as_ref()) {
                set(ids.clone()).map_err(|e| Diagnostic::error(e, l.range))?;
            }
            Ok(())
        };
        let compensated = p.service.as_ref().is_some_and(|s| s.kerf_compensated);
        let inner: Arc<dyn Process> = match process.as_str() {
            "fdm" => {
                let mut t = Fdm::from_profile(p.clone()).map_err(|e| self.profile_err(args, e))?;
                narrow(&mut |ids| {
                    for id in &ids {
                        t.check_material(id)?;
                    }
                    t.materials = Some(ids);
                    Ok(())
                })?;
                Arc::new(t)
            }
            "laser" => {
                let mut t =
                    Laser::from_profile(p.clone()).map_err(|e| self.profile_err(args, e))?;
                t.kerf_compensated = compensated;
                narrow(&mut |ids| {
                    for id in &ids {
                        t.check_material(id)?;
                    }
                    t.stock = Some(ids);
                    Ok(())
                })?;
                Arc::new(t)
            }
            "resin" => Arc::new(self.narrowed::<Resin>(args, &p, &narrow, "materials")?),
            "sls" | "mjf" => Arc::new(self.narrowed::<Powder>(args, &p, &narrow, "materials")?),
            "cnc_router" => Arc::new(self.narrowed::<Router>(args, &p, &narrow, "stock")?),
            other => {
                return Err(self.profile_err(
                    args,
                    format!(
                        "profile.process: `{other}`; a service runs fdm, resin, sls, mjf, laser or cnc_router"
                    ),
                ));
            }
        };
        Service::new(inner, p).map_err(|e| self.profile_err(args, e))
    }

    /// A service's inner target of a [`Configure`] process, narrowed by
    /// `materials:` or `stock:`.
    fn narrowed<T: Configure>(
        &self,
        args: &Args,
        p: &Arc<Profile>,
        narrow: &Narrow,
        label: &str,
    ) -> EResult<T> {
        let mut t = T::from_profile(p.clone()).map_err(|e| self.profile_err(args, e))?;
        narrow(&mut |ids| t.set(label, LabelValue::Words(ids)))?;
        Ok(t)
    }

    /// The `fdm` labels, over `t` (generic values or a profile's).
    fn fdm(&mut self, args: &Args, mut t: Fdm) -> EResult<Fdm> {
        for l in &args.labels {
            let (v, r) = (&l.value, l.range);
            match l.name.as_str() {
                "via" => {}
                "nozzle" => {
                    t.nozzle = self.to_length(v, r)?;
                    if t.nozzle <= 0.0 {
                        return err("`nozzle:` must be positive", r);
                    }
                }
                "enclosure" => t.enclosure = self.to_bool(v, r)?,
                "hardened_nozzle" => t.hardened_nozzle = self.to_bool(v, r)?,
                "materials" => {
                    let mut ids = Vec::new();
                    for id in self.symbols(v, r, "materials", "[pla, petg]")? {
                        if let Err(e) = t.check_material(&id) {
                            return err(e, r);
                        }
                        ids.push(id);
                    }
                    t.materials = Some(ids);
                }
                "hole_fit" | "press_fit" | "xy_tolerance" | "max_bridge" => {
                    let x = self.to_length(v, r)?;
                    if x < 0.0 {
                        return err(format!("`{}:` can't be negative", l.name), r);
                    }
                    match l.name.as_str() {
                        "hole_fit" => t.hole_fit = x,
                        "press_fit" => t.press_fit = x,
                        "max_bridge" => t.max_bridge = x,
                        _ => t.xy_tolerance = x,
                    }
                }
                "bed" => {
                    let b = self.to_vec3(v, r)?;
                    if b.iter().any(|x| *x <= 0.0) {
                        return err("`bed:` takes the build volume, `(250, 210, 220)`", r);
                    }
                    t.bed = Some(b);
                }
                other => return self.unknown_label(other, &args.head, l.name_range),
            }
        }
        Ok(t)
    }

    /// The `laser` labels, over `t`.
    fn laser(&mut self, args: &Args, mut t: Laser) -> EResult<Laser> {
        for l in &args.labels {
            let (v, r) = (&l.value, l.range);
            match l.name.as_str() {
                "via" => {}
                "stock" => {
                    let mut ids = Vec::new();
                    for id in self.symbols(v, r, "stock", "plywood_6mm")? {
                        if let Err(e) = t.check_material(&id) {
                            return err(e, r);
                        }
                        ids.push(id);
                    }
                    t.stock = Some(ids);
                }
                "kerf" | "xy_tolerance" => {
                    let x = self.to_length(v, r)?;
                    if x < 0.0 {
                        return err(format!("`{}:` can't be negative", l.name), r);
                    }
                    if l.name == "kerf" {
                        t.kerf = Some(x);
                    } else {
                        t.xy_tolerance = x;
                    }
                }
                "bed" => {
                    let b = self.to_vec3(v, r)?;
                    if b[0] <= 0.0 || b[1] <= 0.0 || b[2] != 0.0 {
                        return err("`bed:` takes the bed's size, `(600, 300)`", r);
                    }
                    t.bed = Some([b[0], b[1]]);
                }
                other => return self.unknown_label(other, &args.head, l.name_range),
            }
        }
        Ok(t)
    }

    /// A word or a list of words (`materials: [pla, petg]`, `stock:
    /// plywood_6mm`).
    fn symbols(&self, v: &Value, r: TextRange, label: &str, eg: &str) -> EResult<Vec<String>> {
        let items: Vec<Value> = match v {
            Value::List(items) => items.as_ref().clone(),
            Value::Symbol(_) if label == "stock" || label == "materials" => vec![v.clone()],
            o => {
                return err(
                    format!(
                        "`{label}:` takes {}, e.g. `{eg}`, found {}",
                        if label == "stock" {
                            "a stock or a list"
                        } else {
                            "a list"
                        },
                        o.type_name()
                    ),
                    r,
                );
            }
        };
        items
            .iter()
            .map(|it| self.to_symbol(it, r, &[]).map(str::to_string))
            .collect()
    }

    /// `make <body> with: <target> …overrides` (§16.3).
    pub(crate) fn make(&mut self, args: Args) -> EResult<Value> {
        if self.scopes.len() != 1 || self.current_body().is_some() {
            return err(
                "`make` is only allowed at top level, after the body",
                args.head_range,
            );
        }
        let Some((v, r)) = args.subject.clone() else {
            return err(
                "`make` takes a body: `make bracket with: printer`",
                args.head_range,
            );
        };
        let Value::Body(body) = v else {
            return err(format!("`make` takes a body, found {}", v.type_name()), r);
        };
        let Some((t, tr)) = args.get("with") else {
            return err(
                "`make` takes `with: <target>`, e.g. `printer = fdm` then `make bracket with: printer`",
                args.head_range,
            );
        };
        let Value::Target(target) = t else {
            return err(
                format!("`with:` takes a target, found {}", t.type_name()),
                tr,
            );
        };
        let target = *target;
        if let Some(prev) = self.makes.iter().find(|m| m.body == body) {
            return Err(Box::new(
                Diagnostic::error(
                    format!("body `{}` is already made", self.bodies[body].name),
                    args.range,
                )
                .with_secondary(prev.range, "first `make` here"),
            ));
        }
        let mut ov = Overrides::default();
        let process = self.targets[target].process.clone();
        for l in &args.labels {
            let (v, r) = (&l.value, l.range);
            if l.name != "with"
                && l.name != FOR_LABEL
                && !process.make_labels().contains(&l.name.as_str())
                && signature("make").is_some_and(|s| s.labels.contains(&l.name.as_str()))
            {
                let takes: Vec<String> = process
                    .make_labels()
                    .iter()
                    .map(|l| format!("`{l}:`"))
                    .collect();
                return err(
                    format!(
                        "`{}:` doesn't apply to a {} target; `make` with it takes {}",
                        l.name,
                        process.name(),
                        takes.join(" ")
                    ),
                    l.name_range,
                );
            }
            match l.name.as_str() {
                "with" => {}
                "material" | "stock" => {
                    let id = self.to_symbol(v, r, &[])?.to_string();
                    if let Err(e) = process.check_material(&id) {
                        return err(e, r);
                    }
                    if l.name == "stock" {
                        ov.stock = Some(id);
                    } else {
                        ov.material = Some(id);
                    }
                }
                "finish" => {
                    let id = self.to_symbol(v, r, &[])?.to_string();
                    if let Err(e) = process.check_finish(&id) {
                        return err(e, r);
                    }
                    ov.finish = Some(id);
                }
                "perimeters" => {
                    let n = self.to_count(v, r)?;
                    if !(1..=50).contains(&n) {
                        return err("`perimeters:` takes 1 to 50", r);
                    }
                    ov.perimeters = Some(n as u32);
                }
                "infill" => {
                    let p = self.to_number(v, r)?;
                    if !(0.0..=100.0).contains(&p) {
                        return err("`infill:` is a percentage, 0 to 100", r);
                    }
                    ov.infill = Some(p);
                }
                "layer" => {
                    let l = self.to_length(v, r)?;
                    if l <= 0.0 {
                        return err("`layer:` must be positive", r);
                    }
                    ov.layer = Some(l);
                }
                "rotate" => {
                    let t = self.tuple_n(v, 3, r, "rotate:")?;
                    let mut a = [0.0; 3];
                    for i in 0..3 {
                        a[i] = self.to_angle(&t[i], r)?;
                    }
                    ov.rotate = Some(a);
                }
                other => return self.unknown_label(other, "make", l.name_range),
            }
        }
        self.makes.push(MakeRec {
            body,
            target,
            overrides: ov,
            range: args.range,
        });
        Ok(Value::None)
    }

    // -------------------------------------------------------------- links --

    /// Records the `for:` label of a statement (§16.2). Elements that name
    /// something bound already resolve now; the rest wait for the end of
    /// the body, then of the file.
    pub(crate) fn link(&mut self, e: &Expr, what: String) -> EResult<()> {
        if !self.record_refs {
            return Ok(());
        }
        let line = self.line_of(erange(e));
        let body = self.current_body();
        let elems: Vec<Expr> = match e {
            Expr::List(l) => l.elements().collect(),
            _ => vec![e.clone()],
        };
        for x in elems {
            match self.resolve_link(&x, false)? {
                Some(to) => self.add_link(to, line, &what),
                None => self.links.push(PendingLink {
                    expr: x,
                    line,
                    what: what.clone(),
                    body,
                }),
            }
        }
        Ok(())
    }

    /// The `for:` labels of a statement's labels; the rest are returned.
    pub(crate) fn split_for(
        &mut self,
        labels: impl Iterator<Item = ast::Label>,
        what: &str,
    ) -> EResult<Vec<ast::Label>> {
        let mut rest = Vec::new();
        for l in labels {
            if l.name().is_some_and(|n| n.text() == FOR_LABEL) {
                if let Some(e) = l.value() {
                    self.link(&e, what.to_string())?;
                }
            } else {
                rest.push(l);
            }
        }
        Ok(rest)
    }

    fn add_link(&mut self, to: LinkTo, line: u32, what: &str) {
        if let LinkTo::Req(id) = to {
            let link = Link {
                line,
                what: what.to_string(),
            };
            let links = &mut self.reqs[id].links;
            if !links.contains(&link) {
                links.push(link);
            }
        }
    }

    /// What one link element names. `Ok(None)`: not bound yet, and not
    /// `last` (the end of the file), so it may still be.
    fn resolve_link(&self, e: &Expr, last: bool) -> EResult<Option<LinkTo>> {
        let r = erange(e);
        let what = |v: &Value, n: &str| -> EResult<Option<LinkTo>> {
            match v {
                Value::Requirement(id) => Ok(Some(LinkTo::Req(*id))),
                Value::Target(id) => Ok(Some(LinkTo::Target(*id))),
                o => Err(Box::new(
                    Diagnostic::error(
                        format!(
                            "`for:` links to requirements and targets; `{n}` is {}",
                            o.type_name()
                        ),
                        r,
                    )
                    .with_help("name the requirement this statement is for, e.g. `for: shelf`"),
                )),
            }
        };
        match e {
            Expr::NameRef(n) => {
                let Some(t) = n.ident() else { return Ok(None) };
                let name = t.text();
                if let Some(slot) = self.lookup(name) {
                    return what(&slot.value, name);
                }
                if self.poisoned.contains(name) {
                    return Ok(Some(LinkTo::Poisoned));
                }
                if !last {
                    return Ok(None);
                }
                let mut d = Diagnostic::error(
                    format!(
                        "`for:` names `{name}`, which is not a requirement or target of this file"
                    ),
                    r,
                );
                if let Some(s) = did_you_mean(name, self.link_candidates()) {
                    d = d.with_help(format!("did you mean `{s}`?"));
                }
                Err(Box::new(d))
            }
            Expr::Member(m) => {
                let (Some(Expr::NameRef(recv)), Some(field)) = (m.receiver(), m.name()) else {
                    return self.bad_link(r);
                };
                let Some(rt) = recv.ident() else {
                    return Ok(None);
                };
                let Some(slot) = self.lookup(rt.text()) else {
                    if self.poisoned.contains(rt.text()) {
                        return Ok(Some(LinkTo::Poisoned));
                    }
                    if !last {
                        return Ok(None);
                    }
                    return err(
                        format!("`for:` names `{}`, which is not bound", rt.text()),
                        r,
                    );
                };
                let Value::Body(b) = slot.value else {
                    return self.bad_link(r);
                };
                let body = &self.bodies[b];
                if let Some((_, v)) = body.req_names.iter().find(|(n, _)| n == field.text()) {
                    return what(v, field.text());
                }
                if !last {
                    return Ok(None);
                }
                let names: Vec<&str> = body.req_names.iter().map(|(n, _)| n.as_str()).collect();
                let mut d = Diagnostic::error(
                    format!("body `{}` has no requirement `{}`", body.name, field.text()),
                    r,
                );
                if let Some(s) = did_you_mean(field.text(), names.iter().copied()) {
                    d = d.with_help(format!("did you mean `{s}`?"));
                }
                Err(Box::new(d))
            }
            _ => self.bad_link(r),
        }
    }

    fn bad_link<T>(&self, r: TextRange) -> EResult<T> {
        Err(Box::new(
            Diagnostic::error(
                "`for:` takes a requirement or target name, `body.requirement`, or a list of them",
                r,
            )
            .with_help("e.g. `for: shelf`, `for: bracket.shelf` or `for: [fit, printer]`"),
        ))
    }

    fn link_candidates(&self) -> Vec<&str> {
        self.reqs
            .iter()
            .filter_map(|r| r.name.as_deref())
            .chain(self.targets.iter().filter_map(|t| t.name.as_deref()))
            .collect()
    }

    /// At the end of body `b`: remember its requirement names (for
    /// `b.name` links) and resolve the links its statements made.
    pub(crate) fn end_body_links(&mut self, b: usize) {
        let scope = self.scopes.last().expect("scope");
        let names: Vec<(String, Value)> = scope
            .names
            .iter()
            .filter(|(_, s)| matches!(s.value, Value::Requirement(_) | Value::Target(_)))
            .map(|(n, s)| (n.clone(), s.value.clone()))
            .collect();
        self.bodies[b].req_names = names;
        self.flush_links(Some(b), false);
    }

    /// Resolves pending links, of body `b` only unless `last`.
    pub(crate) fn flush_links(&mut self, b: Option<usize>, last: bool) {
        let pending = std::mem::take(&mut self.links);
        for p in pending {
            if !last && p.body != b {
                self.links.push(p);
                continue;
            }
            match self.resolve_link(&p.expr, last) {
                Ok(Some(to)) => self.add_link(to, p.line, &p.what),
                Ok(None) => self.links.push(p),
                Err(d) => self.link_errors.push(*d),
            }
        }
    }

    // ------------------------------------------------------------- report --

    /// The intent report (§16.4), a warning per violated requirement, and
    /// one per design-rule finding (§16.5), at the statement that made the
    /// face it is about. Bodies with neither requirements nor a `make`
    /// don't appear (P0).
    pub(crate) fn intent_report(&mut self) -> makeshift_make::Report {
        let mut report = makeshift_make::Report::default();
        for b in 0..self.bodies.len() {
            let make = self.makes.iter().find(|m| m.body == b).cloned();
            let ids = self.bodies[b].reqs.clone();
            if ids.is_empty() && make.is_none() {
                continue;
            }
            let reqs = self.requirements_of(b);
            let body = self.bodies[b].name.clone();
            let entry = match make {
                None => makeshift_make::BodyReport::unchecked(&body, &reqs),
                Some(m) => {
                    let rotate = m.overrides.rotate.unwrap_or([0.0; 3]);
                    let shape = self.made_shape(b, rotate);
                    // for `weight` and the price estimate
                    let volume = match self.bodies[b].timeline.current() {
                        Some(s) => self.k.volume(s).ok(),
                        None => None,
                    };
                    let process = self.targets[m.target].process.clone();
                    let loads = self.load_faces(b);
                    let d = process.derive(&Job {
                        volume,
                        shape: shape.as_ref().map(|(s, _)| s),
                        up: up_of(rotate),
                        loads: &loads,
                        ..Job::new(&body, &reqs, &m.overrides)
                    });
                    let ranges = shape.map(|(_, r)| r).unwrap_or_default();
                    for f in d.findings() {
                        let at = f
                            .faces
                            .first()
                            .and_then(|&i| ranges.get(i as usize).copied().flatten())
                            .unwrap_or(m.range);
                        let mut diag =
                            Diagnostic::warning(format!("{}: {}", f.rule, f.message), at);
                        if at != m.range {
                            diag = diag.with_secondary(m.range, "checked for this `make`");
                        }
                        if let Some(h) = &f.help {
                            diag = diag.with_help(h.clone());
                        }
                        self.warn(diag);
                    }
                    makeshift_make::BodyReport {
                        body: body.clone(),
                        derivation: Some(d),
                        statuses: Vec::new(),
                    }
                }
            };
            for (s, &id) in entry.statuses().iter().zip(&ids) {
                if s.status == Status::Violated {
                    let mut d = Diagnostic::warning(
                        format!(
                            "requirement `{}` of body `{body}` is violated: {}",
                            s.name,
                            s.notes.first().map(String::as_str).unwrap_or("")
                        ),
                        self.reqs[id].range,
                    );
                    if s.notes.len() > 1 {
                        d = d.with_help(s.notes[1..].join("; "));
                    }
                    self.warn(d);
                }
            }
            report.bodies.push(entry);
        }
        report
    }

    /// The faces of body `b`'s loads on its final state, by the index of
    /// the load among its requirements (§16.9).
    fn load_faces(&self, b: usize) -> Vec<makeshift_make::strength::LoadFaces> {
        let mut out = Vec::new();
        for (i, &id) in self.bodies[b].reqs.iter().enumerate() {
            let r = &self.reqs[id];
            let (Some(on), Some(held)) = (&r.on_faces, &r.held_faces) else {
                continue;
            };
            let now = |fs: &FaceSet, what: &str| {
                if fs.body != b {
                    return Err(format!("its `{what}` faces are of another body"));
                }
                self.faces_now(fs, r.range).map(|f| f.faces).map_err(|_| {
                    format!(
                        "its `{what}` faces `{}` are gone from the body as made",
                        fs.desc
                    )
                })
            };
            let mut lf = makeshift_make::strength::LoadFaces {
                req: i,
                ..Default::default()
            };
            match (now(on, "on:"), now(held, "held:")) {
                (Ok(a), Ok(h)) => {
                    lf.on = a;
                    lf.held = h;
                }
                (Err(e), _) | (_, Err(e)) => lf.missing = Some(e),
            }
            for (a, on, range) in &self.bodies[b].bears {
                let now = |fs: &FaceSet| {
                    self.faces_now(fs, *range).map(|f| f.faces).map_err(|_| {
                        format!(
                            "the faces `{}` of `bear` (line {}) are gone from the body as made",
                            fs.desc,
                            self.line_of(*range)
                        )
                    })
                };
                match (now(a), now(on)) {
                    (Ok(a), Ok(on)) => lf.bears.push([a, on]),
                    (Err(e), _) | (_, Err(e)) => lf.missing = lf.missing.or(Some(e)),
                }
            }
            out.push(lf);
        }
        out
    }

    /// A body's requirements as the report and the processes see them.
    fn requirements_of(&self, b: usize) -> Vec<Requirement> {
        self.bodies[b]
            .reqs
            .iter()
            .map(|&i| {
                let r = &self.reqs[i];
                let mut links = r.links.clone();
                links.sort_by_key(|l| l.line);
                Requirement {
                    name: r.name.clone().unwrap_or_else(|| r.kind.describe()),
                    kind: r.kind.clone(),
                    line: r.line,
                    links,
                    on: r.on.clone(),
                }
            })
            .collect()
    }

    /// The `make`s for the outcome: what `render` writes and remedies
    /// rewrite.
    pub(crate) fn make_reqs(&self) -> Vec<MakeReq> {
        self.makes
            .iter()
            .map(|m| MakeReq {
                body: m.body,
                process: self.targets[m.target].process.clone(),
                target: self.targets[m.target].name.clone(),
                overrides: m.overrides.clone(),
                requirements: self.requirements_of(m.body),
                range: m.range,
                size: self.bodies[m.body]
                    .timeline
                    .current()
                    .and_then(|s| self.k.bbox(s).ok())
                    .map(|(lo, hi)| [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]]),
            })
            .collect()
    }

    /// The body as it is made: its mesh turned by `rotate:` and resting on
    /// z = 0, each face named by its generator reference; and per face the
    /// statement that made it. `None` without material or if meshing fails.
    fn made_shape(&self, b: usize, rotate: [f64; 3]) -> Option<(Shape, Vec<Option<TextRange>>)> {
        let body = &self.bodies[b];
        let s = body.timeline.current()?;
        let q = crate::render::MeshQuality::default();
        let mesh = self.k.mesh_with(s, q.linear, q.angular).ok()?;
        let origins = body.timeline.face_origins(&*self.k).unwrap_or_default();
        let mut faces = Vec::new();
        let mut ranges = Vec::new();
        for o in &origins {
            match o.first() {
                Some(first) if first.step < body.meta.len() => {
                    let m = &body.meta[first.step];
                    let feature = m
                        .name
                        .clone()
                        .unwrap_or_else(|| format!("{}@{}", m.op, m.line));
                    faces.push(Face {
                        reference: Some(crate::provenance::generator_text(
                            &feature,
                            &first.key,
                            &self.entity_names,
                        )),
                        line: Some(m.line),
                    });
                    ranges.push(Some(m.range));
                }
                _ => {
                    faces.push(Face::default());
                    ranges.push(None);
                }
            }
        }
        let mut positions: Vec<[f64; 3]> = mesh
            .positions
            .iter()
            .map(|p| crate::geom::rotate_xyz(*p, rotate))
            .collect();
        let zmin = positions.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
        if zmin.is_finite() {
            for p in &mut positions {
                p[2] -= zmin;
            }
        }
        Some((
            Shape {
                positions,
                triangles: mesh.triangles,
                face_of_tri: mesh.face_of_tri,
                faces,
            },
            ranges,
        ))
    }

    /// An unbound requirement command at top level applies to nothing.
    pub(crate) fn lint_loose_requirement(&self, head: &str, range: TextRange) {
        if self.scopes.len() == 1 && self.record_refs {
            self.warn(
                Diagnostic::warning(format!("this `{head}` applies to no body"), range).with_help(
                    "at top level a requirement is a value: bind it (`name = …`) and `require name` in a body",
                ),
            );
        }
    }
}

/// A mesh as a process sees it, without face names (for writing files).
pub(crate) fn shape_of(m: Option<makeshift_kernel::Mesh>) -> Shape {
    let Some(m) = m else {
        return Shape::default();
    };
    let n = m.face_of_tri.iter().max().map_or(0, |f| *f as usize + 1);
    Shape {
        positions: m.positions,
        triangles: m.triangles,
        face_of_tri: m.face_of_tri,
        faces: vec![Face::default(); n],
    }
}

/// The model direction that points up once the body is turned by
/// `rotate` (x, then y, then z, as `export … rotate:`): the inverse turn
/// applied to +z.
pub(crate) fn up_of(r: [f64; 3]) -> [f64; 3] {
    let p = [0.0, 0.0, 1.0];
    let (s, c) = (-r[2]).sin_cos();
    let p = [p[0] * c - p[1] * s, p[0] * s + p[1] * c, p[2]];
    let (s, c) = (-r[1]).sin_cos();
    let p = [p[0] * c + p[2] * s, p[1], -p[0] * s + p[2] * c];
    let (s, c) = (-r[0]).sin_cos();
    [p[0], p[1] * c - p[2] * s, p[1] * s + p[2] * c]
}

/// A `make` statement, evaluated (spec §16.3): what `render` writes for it
/// and what remedies rewrite.
#[derive(Clone, Debug)]
pub struct MakeReq {
    pub body: usize,
    pub process: Arc<dyn Process>,
    /// The name the target is bound to.
    pub target: Option<String>,
    pub overrides: Overrides,
    pub requirements: Vec<Requirement>,
    /// The whole statement.
    pub range: TextRange,
    /// The body's bounding box size, model coordinates.
    pub size: Option<[f64; 3]>,
}

#[cfg(test)]
mod tests {
    use super::up_of;

    #[test]
    fn up_inverts_the_turn() {
        let r = [30f64.to_radians(), -50f64.to_radians(), 70f64.to_radians()];
        let u = up_of(r);
        let z = crate::geom::rotate_xyz(u, r);
        assert!((z[0]).abs() < 1e-12 && (z[1]).abs() < 1e-12 && (z[2] - 1.0).abs() < 1e-12);
    }
}
