//! Manufacturing intent in the evaluator (spec §16, ADR 0006): requirement
//! values, `require`, process targets, `make`, and `for:` links.
//!
//! The evaluator only collects plain data here; derivation (material,
//! settings, statuses) is `makeshift_make`'s. Nothing in this module
//! changes geometry (P1): a file without these statements evaluates
//! exactly as before (P0).

use std::rc::Rc;

use makeshift_make::{
    Cost, Duty, Environment, Fdm, Finish, FlexKind, Job, Link, Overrides, Process, Quantity,
    ReqKind, Requirement, Status,
};
use makeshift_syntax::ast::{self, Expr};
use makeshift_syntax::signatures::{FOR_LABEL, Words, signature, words};
use makeshift_syntax::{TextRange, did_you_mean};

use crate::diag::{Diagnostic, EResult, err};
use crate::eval::{Args, Evaluator, erange};
use crate::value::{Dim, Num, Value};

/// A requirement made by a requirement command.
#[derive(Clone, Debug)]
pub(crate) struct ReqRec {
    pub kind: ReqKind,
    /// The first name it was bound to.
    pub name: Option<String>,
    pub range: TextRange,
    pub line: u32,
    pub links: Vec<Link>,
}

/// A target made by a process command.
#[derive(Clone, Debug)]
pub(crate) struct TargetRec {
    pub process: Rc<dyn Process>,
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
                let known = match w {
                    Words::Fixed(ws) => ws.contains(&name),
                    Words::Materials => makeshift_make::materials::lookup(name).is_some(),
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
            Some(Quantity::Length(v)) => Ok(Value::len(v)),
            Some(Quantity::Angle(v)) => Ok(Value::Num(Num::angle(v.to_radians()))),
            Some(Quantity::Number(v)) => Ok(Value::num(v)),
            Some(Quantity::Bool(b)) => Ok(Value::Bool(b)),
            Some(Quantity::Word(w)) => Ok(Value::Symbol(w.into())),
            None => {
                let names = p.value_names();
                let mut d = Diagnostic::error(
                    format!("a {} target has no value `{name}`", p.name()),
                    range,
                );
                d = match did_you_mean(name, names.iter().copied()) {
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
                if let Some((d, r)) = args.get("dir") {
                    self.to_dir(d, r)?;
                }
                let duty = match args.get("duty") {
                    None => Duty::Static,
                    Some((d, r)) => {
                        Duty::from_word(&word(self, d, r, fixed(Some("duty")))?).expect("word")
                    }
                };
                ReqKind::Load {
                    force,
                    duty,
                    on: on.is_some(),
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
        let mut t = Fdm::default();
        for l in &args.labels {
            let (v, r) = (&l.value, l.range);
            match l.name.as_str() {
                "via" => {
                    return Err(Box::new(
                        Diagnostic::error("unsupported: machine profiles (`via:`)", l.name_range)
                            .with_help("profiles come later (ADR 0006); until then set the machine's values with labels: `nozzle:` `enclosure:` `materials:` `hole_fit:` `press_fit:` `xy_tolerance:`"),
                    ));
                }
                "nozzle" => {
                    t.nozzle = self.to_length(v, r)?;
                    if t.nozzle <= 0.0 {
                        return err("`nozzle:` must be positive", r);
                    }
                }
                "enclosure" => t.enclosure = self.to_bool(v, r)?,
                "hardened_nozzle" => t.hardened_nozzle = self.to_bool(v, r)?,
                "materials" => {
                    let Value::List(items) = v else {
                        return err(
                            format!(
                                "`materials:` takes a list, e.g. `[pla, petg]`, found {}",
                                v.type_name()
                            ),
                            r,
                        );
                    };
                    let mut ids = Vec::new();
                    for it in items.iter() {
                        let id = self.to_symbol(it, r, &[])?.to_string();
                        if let Err(e) = Fdm::default().check_material(&id) {
                            return err(e, r);
                        }
                        ids.push(id);
                    }
                    t.materials = Some(ids);
                }
                "hole_fit" | "press_fit" | "xy_tolerance" => {
                    let x = self.to_length(v, r)?;
                    if x < 0.0 {
                        return err(format!("`{}:` can't be negative", l.name), r);
                    }
                    match l.name.as_str() {
                        "hole_fit" => t.hole_fit = x,
                        "press_fit" => t.press_fit = x,
                        _ => t.xy_tolerance = x,
                    }
                }
                other => return self.unknown_label(other, &args.head, l.name_range),
            }
        }
        let id = self.targets.len();
        self.targets.push(TargetRec {
            process: Rc::new(t),
            name: None,
        });
        Ok(Value::Target(id))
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
        for l in &args.labels {
            let (v, r) = (&l.value, l.range);
            match l.name.as_str() {
                "with" => {}
                "material" => {
                    let id = self.to_symbol(v, r, &[])?.to_string();
                    if let Err(e) = self.targets[target].process.check_material(&id) {
                        return err(e, r);
                    }
                    ov.material = Some(id);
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

    /// The intent report (§16.4), and a warning per violated requirement.
    /// Bodies with neither requirements nor a `make` don't appear (P0).
    pub(crate) fn intent_report(&mut self) -> makeshift_make::Report {
        let mut report = makeshift_make::Report::default();
        for b in 0..self.bodies.len() {
            let make = self.makes.iter().find(|m| m.body == b).cloned();
            let ids = self.bodies[b].reqs.clone();
            if ids.is_empty() && make.is_none() {
                continue;
            }
            let reqs: Vec<Requirement> = ids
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
                    }
                })
                .collect();
            let body = self.bodies[b].name.clone();
            let entry = match make {
                None => makeshift_make::BodyReport::unchecked(&body, &reqs),
                Some(m) => {
                    let weighs = reqs
                        .iter()
                        .any(|r| matches!(r.kind, ReqKind::Weight { .. }));
                    let volume = match self.bodies[b].timeline.current() {
                        Some(s) if weighs => self.k.volume(s).ok(),
                        _ => None,
                    };
                    let d = self.targets[m.target].process.derive(&Job {
                        body: &body,
                        requirements: &reqs,
                        overrides: &m.overrides,
                        volume,
                    });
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
