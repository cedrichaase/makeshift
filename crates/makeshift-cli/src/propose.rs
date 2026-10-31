//! `makeshift propose REF.step [--solid N | all] [--frame auto|rx,ry,rz]
//! [--name NAME] [-o DRAFT.shift | --append MODEL.shift] [--json]`
//! (concept `docs/design/reverse-engineering.md` §3.12, T13): a **draft**
//! `.shift` from what `inspect` finds, formatted, evaluated and compared
//! with the reference. It never claims to be the design.
//!
//! Per solid, in the chosen frame:
//! - a `reference` statement (`rotate:` the frame), at the end of the body,
//!   so the finished draft is compared;
//! - the best prism candidate along a frame axis (T11) as one or more
//!   extrudes: the solid is cut into slabs at the planes normal to the
//!   axis, each slab's section is taken at a station clear of the faces
//!   that don't run along the axis, neighbouring slabs with the same
//!   section are merged, and each section becomes a sketch verified as
//!   `section --sketch` does (T12);
//! - full holes across the axis as tool bodies (`cylinder`) subtracted;
//! - round and fillet families across the axis as `fillet` statements on
//!   the edges of the draft that join the faces they join, named by the
//!   reference writer (largest radius first, before the cuts: log 2.1);
//!   a family it cannot name stably stays a `# TODO`;
//! - params for values that occur in more than one place (role names
//!   where the feature gives one: `width`, `hole_d`, `fillet_r`; else
//!   `p1`, …);
//! - `# TODO` comments for every candidate not expressed, with its faces.
//!
//! Every addition is kept only while the draft still evaluates. The
//! comparison (volume, common volume, max deviation both ways at the
//! statement's `tol:`) goes to stderr; `--json` gives `makeshift.propose/1`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use makeshift_eval::{Options, evaluate};
use makeshift_kernel::{Kernel, OcctKernel, Plane, ShapeId};
use makeshift_reverse::features::{self, Feature, FeatureData, FeatureKind};
use makeshift_reverse::fmt::f3;
use makeshift_reverse::group::{self, same_surface};
use makeshift_reverse::sketchfit::{loops_distance, num};
use makeshift_reverse::{Frame, Json, Seg, Solid, Surface};
use makeshift_syntax::SyntaxKind;
use makeshift_syntax::ast::{self, AstNode};

use crate::compare;
use crate::reference::{self as r, CliError, CliResult, FrameArg, Loaded, Select, ShiftModel};
use crate::report::Reporter;
use crate::section_sketch;

/// Slabs per prism at most (more: the prism is drafted from its middle
/// section only).
const MAX_SLABS: usize = 12;
/// Distance under which two plane offsets are one, mm.
const POS_TOL: f64 = 1e-3;
/// Two slab sections are the same within this, mm.
const SAME_SECTION: f64 = 1e-3;

/// One solid's draft, in pieces, so additions can be dropped.
struct Draft {
    name: String,
    solid_index: usize,
    reference: String,
    /// Top-level sketch blocks.
    sketches: Vec<String>,
    /// Extrude statements of the body.
    extrudes: Vec<String>,
    /// `(radius, statement, family text, faces)`.
    fillets: Vec<(f64, String, String, Vec<u32>)>,
    /// `(tool body text, subtract statement, feature text, faces)`.
    holes: Vec<(String, String, String, Vec<u32>)>,
    todos: Vec<String>,
    /// What the prism became, for the report.
    prism: Option<String>,
}

impl Draft {
    fn body_text(&self, fillets: &[bool], holes: &[bool]) -> String {
        let mut s = String::new();
        for (i, h) in self.holes.iter().enumerate() {
            if holes[i] {
                s.push_str(&h.0);
                s.push('\n');
            }
        }
        s.push_str(&format!("body {}\n", self.name));
        for e in &self.extrudes {
            s.push_str(&format!("  {e}\n"));
        }
        for (i, f) in self.fillets.iter().enumerate() {
            if fillets[i] {
                s.push_str(&format!("  {}\n", f.1));
            }
        }
        for (i, h) in self.holes.iter().enumerate() {
            if holes[i] {
                s.push_str(&format!("  {}\n", h.1));
            }
        }
        let mut todos = self.todos.clone();
        for (i, f) in self.fillets.iter().enumerate() {
            if !fillets[i] {
                todos.push(format!(
                    "{} (faces {}): its fillet does not evaluate on this draft",
                    f.2,
                    list(&f.3)
                ));
            }
        }
        for (i, h) in self.holes.iter().enumerate() {
            if !holes[i] {
                todos.push(format!(
                    "{} (faces {}): its cut does not evaluate on this draft",
                    h.2,
                    list(&h.3)
                ));
            }
        }
        for t in &todos {
            for (i, l) in t.lines().enumerate() {
                if i == 0 {
                    s.push_str(&format!("  # TODO {l}\n"));
                } else {
                    s.push_str(&format!("  #   {l}\n"));
                }
            }
        }
        s.push_str(&format!("  {}\n", self.reference));
        s
    }
}

fn list(f: &[u32]) -> String {
    f.iter().map(u32::to_string).collect::<Vec<_>>().join(", ")
}

/// The draft source of `drafts`, each with its kept fillets and holes.
fn assemble(header: &str, drafts: &[Draft], keep: &[(Vec<bool>, Vec<bool>)]) -> String {
    let mut s = header.to_string();
    for d in drafts {
        for sk in &d.sketches {
            s.push('\n');
            s.push_str(sk);
        }
    }
    for (d, (f, h)) in drafts.iter().zip(keep) {
        s.push('\n');
        s.push_str(&d.body_text(f, h));
    }
    s.push('\n');
    for d in drafts {
        s.push_str(&format!("export {}\n", d.name));
    }
    s
}

fn deg(v: f64) -> String {
    format!("{}deg", num(v))
}

fn mm(v: f64) -> String {
    format!("{}mm", num(v))
}

/// A valid identifier from a product name, if it gives one.
fn ident(s: &str) -> Option<String> {
    let t: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    let t = t.trim_matches('_').to_string();
    let reserved = [
        "body",
        "sketch",
        "param",
        "export",
        "def",
        "for",
        "if",
        "else",
        "in",
        "true",
        "false",
        "reference",
        "make",
        "require",
    ];
    (!t.is_empty()
        && t.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && !reserved.contains(&t.as_str()))
    .then_some(t)
}

/// The file as the draft's `reference` statement names it: relative to
/// the draft's directory when it lies under it, else absolute.
fn ref_path(step: &Path, base: &Path) -> String {
    let s = step.canonicalize().unwrap_or_else(|_| step.to_path_buf());
    let b = base.canonicalize().unwrap_or_else(|_| base.to_path_buf());
    match s.strip_prefix(&b) {
        Ok(rel) => rel.display().to_string(),
        Err(_) => s.display().to_string(),
    }
}

/// The standard plane across axis `k`: name, normal, u axis.
fn plane_of_axis(k: usize) -> (&'static str, [f64; 3], [f64; 3]) {
    match k {
        0 => ("yz", [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        1 => ("xz", [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]),
        _ => ("xy", [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
    }
}

fn axis_index(c: char) -> usize {
    match c {
        'x' => 0,
        'y' => 1,
        _ => 2,
    }
}

/// Whether a face runs along axis `k` (it shows in every section across
/// it) or is a plane across it (a slab boundary).
fn along(s: &Surface, k: usize) -> bool {
    match s {
        Surface::Plane { normal, .. } => {
            let n = norm3(*normal);
            n[k].abs() < 1e-6 || n[k].abs() > 1.0 - 1e-6
        }
        Surface::Cylinder { axis, .. } => norm3(*axis)[k].abs() > 1.0 - 1e-6,
        _ => false,
    }
}

fn norm3(v: [f64; 3]) -> [f64; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l == 0.0 {
        v
    } else {
        [v[0] / l, v[1] / l, v[2] / l]
    }
}

fn section_at(kernel: &OcctKernel, shape: ShapeId, k: usize, t: f64) -> CliResult<Vec<Vec<Seg>>> {
    let (_, normal, u) = plane_of_axis(k);
    let mut origin = [0.0; 3];
    origin[k] = t;
    let plane = Plane {
        origin,
        normal,
        u_axis: u,
    };
    let raw = kernel
        .section(shape, &plane)
        .map_err(|e| CliError::Io(format!("section: {e}")))?;
    Ok(raw
        .into_iter()
        .map(|l| {
            l.into_iter()
                .flat_map(crate::section::convert_seg)
                .collect()
        })
        .collect())
}

/// The plane `xz.offset(at)` etc. for a sketch at position `t` along `k`.
fn plane_at(k: usize, t: f64) -> (String, f64, Plane) {
    let (name, normal, u) = plane_of_axis(k);
    let at = if k == 1 { -t } else { t } + 0.0;
    let plane = Plane {
        origin: [normal[0] * at, normal[1] * at, normal[2] * at],
        normal,
        u_axis: u,
    };
    (name.to_string(), at, plane)
}

pub fn propose(args: &[String], reporter: &mut Reporter) -> CliResult<bool> {
    let mut file = None::<PathBuf>;
    let mut solid_arg: Option<usize> = None;
    let mut frame = FrameArg::Auto;
    let mut name = None::<String>;
    let mut out = None::<PathBuf>;
    let mut append = None::<PathBuf>;
    let mut json = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--solid" => {
                let v = r::value(&mut it, a)?;
                solid_arg = if v == "all" {
                    None
                } else {
                    Some(r::parse_index(a, &v)?)
                };
            }
            "--frame" => {
                frame = FrameArg::parse(&r::value(&mut it, a)?)?;
                if frame == FrameArg::Ref {
                    return r::usage("`propose --frame` takes `auto` or `rx,ry,rz`");
                }
            }
            "--name" => name = Some(r::value(&mut it, a)?),
            "-o" => out = Some(PathBuf::from(r::value(&mut it, a)?)),
            "--append" => append = Some(PathBuf::from(r::value(&mut it, a)?)),
            "--json" => json = true,
            s => {
                if s.starts_with('-') && s != "-" {
                    return r::usage(format!("unknown option `{s}`"));
                }
                r::file_arg(&mut file, "propose", s)?;
            }
        }
    }
    let Some(path) = file else {
        return r::usage("no input file");
    };
    if !r::is_step(&path) {
        return r::usage(format!(
            "{}: `propose` drafts from a STEP file (.step, .stp)",
            path.display()
        ));
    }
    if out.is_some() && append.is_some() {
        return r::usage("`-o` and `--append` exclude each other");
    }
    if let Some(n) = &name
        && ident(n).as_deref() != Some(n.as_str())
    {
        return r::usage(format!("`--name {n}`: not a valid body name"));
    }
    let mut kernel = OcctKernel::new();
    let sel = Select {
        solid: solid_arg,
        body: None,
    };
    let loaded = r::load(&mut kernel, &path, &sel, &[], reporter)?;
    for w in &loaded.warnings {
        reporter.note(&format!("warning: {}: {w}", loaded.name));
    }
    if loaded.items.is_empty() {
        return r::io(format!("{}: no solids", loaded.name));
    }

    // the frame per solid (each body has its own `reference` statement):
    // given, or proposed from the solid's faces; then squared exactly on
    // its near-axis directions, since the frame as written is rounded
    // (three decimals) and sections must be true lines and circles
    let mut frames: Vec<Frame> = Vec::new();
    for item in &loaded.items {
        let f = match frame {
            FrameArg::Given(f) => f,
            _ => {
                let world = r::to_solid(&kernel, item, item.shape)?;
                makeshift_reverse::propose_frames_solids(std::slice::from_ref(&world))
                    .first()
                    .map(|c| c.frame)
                    .unwrap_or(Frame::identity())
            }
        };
        let s = r::rotate(&mut kernel, item.shape, &f)?;
        let turned = r::to_solid(&kernel, item, s)?;
        if s != item.shape {
            kernel.release(s);
        }
        frames.push(refine_frame(std::slice::from_ref(&turned), f));
    }

    // where the draft lives: its directory resolves the reference
    let (base_dir, existing) = match (&out, &append) {
        (Some(o), _) => (crate::base_dir(o), None),
        (_, Some(m)) => {
            let src = std::fs::read_to_string(m)
                .map_err(|e| CliError::Io(format!("{}: {e}", m.display())))?;
            (crate::base_dir(m), Some(src))
        }
        _ => (
            std::env::current_dir().map_err(|e| CliError::Io(e.to_string()))?,
            None,
        ),
    };
    let file_text = ref_path(&path, &base_dir);
    let mut taken: Vec<String> = Vec::new();
    if let Some(src) = &existing {
        taken.extend(top_level_names(src));
    }

    let mut drafts: Vec<Draft> = Vec::new();
    let mut solids: Vec<Solid> = Vec::new();
    let many = loaded.items.len() > 1;
    for (n, item) in loaded.items.iter().enumerate() {
        let chosen = frames[n];
        let shape = r::rotate(&mut kernel, item.shape, &chosen)?;
        let solid = r::to_solid(&kernel, item, shape)?;
        let mut bname = match (&name, many) {
            (Some(nm), false) => nm.clone(),
            (Some(nm), true) => format!("{nm}_{}", n + 1),
            _ => item
                .product
                .as_deref()
                .and_then(ident)
                .unwrap_or_else(|| "part".to_string()),
        };
        let stem = bname.clone();
        let mut i = 2;
        while taken.contains(&bname) {
            bname = format!("{stem}_{i}");
            i += 1;
        }
        taken.push(bname.clone());
        let draft = draft_solid(
            &mut kernel,
            &bname,
            item.index,
            &solid,
            shape,
            &chosen,
            &file_text,
            &base_dir,
            reporter,
        )?;
        drafts.push(draft);
        solids.push(solid);
    }

    let frame_text = |f: &Frame| {
        if f.is_identity() {
            "the file's frame".to_string()
        } else {
            format!("frame rotate ({}, {}, {})", deg(f.rx), deg(f.ry), deg(f.rz))
        }
    };
    let mut where_ = frames.iter().map(frame_text).collect::<Vec<_>>();
    where_.dedup();
    let header = format!(
        "makeshift 0.1\n\n# Draft by makeshift propose: {}, in {}.\n# A starting point, not the design: names, structure and params are the author's to fix.\n",
        loaded.name.rsplit('/').next().unwrap_or(&loaded.name),
        where_.join(" / ")
    );
    let opts = Options {
        base_dir: Some(base_dir.clone()),
        profile_dir: crate::user_profiles(),
        ..Default::default()
    };

    // keep each fillet and hole only while the draft evaluates
    let mut keep: Vec<(Vec<bool>, Vec<bool>)> = drafts
        .iter()
        .map(|d| (vec![false; d.fillets.len()], vec![false; d.holes.len()]))
        .collect();
    let base = assemble(&header, &drafts, &keep);
    if let Err(f) = evaluate(&mut kernel, &base, &opts) {
        let msg = f
            .diagnostics
            .iter()
            .find(|d| d.is_error())
            .map(|d| d.message.clone())
            .unwrap_or_default();
        return r::io(format!(
            "{}: the draft does not evaluate ({msg}); this is a bug in propose:\n{base}",
            loaded.name
        ));
    }
    for di in 0..drafts.len() {
        for hi in 0..drafts[di].holes.len() {
            keep[di].1[hi] = true;
            if evaluate(&mut kernel, &assemble(&header, &drafts, &keep), &opts).is_err() {
                keep[di].1[hi] = false;
            }
        }
        for fi in 0..drafts[di].fillets.len() {
            keep[di].0[fi] = true;
            if evaluate(&mut kernel, &assemble(&header, &drafts, &keep), &opts).is_err() {
                keep[di].0[fi] = false;
            }
        }
    }
    let text = assemble(&header, &drafts, &keep);
    let text = with_params(&text, &drafts);
    let text = match makeshift_fmt::format(&text) {
        Ok(t) => t,
        Err(_) => text,
    };
    // the whole output: the draft alone, or the model with it appended
    let (full, model_name) = match &existing {
        Some(src) => {
            let body = strip_header(&text);
            let mut s = src.clone();
            if !s.ends_with('\n') {
                s.push('\n');
            }
            s.push('\n');
            s.push_str(&body);
            let s = makeshift_fmt::format(&s).unwrap_or(s);
            (s, append.as_ref().map(|p| p.display().to_string()))
        }
        None => (text.clone(), out.as_ref().map(|p| p.display().to_string())),
    };
    let outcome = match evaluate(&mut kernel, &full, &opts) {
        Ok(o) => o,
        Err(f) => {
            reporter.eval_diagnostics("draft", &full, &f.diagnostics);
            return r::io(format!(
                "{}: the draft does not evaluate{}; not written",
                loaded.name,
                if existing.is_some() {
                    " appended to the model"
                } else {
                    ""
                }
            ));
        }
    };

    // compare every drafted body with its reference
    let decls = outcome.references.clone();
    let model_path = match (&out, &append) {
        (Some(o), _) => o.clone(),
        (_, Some(m)) => m.clone(),
        _ => base_dir.join("draft.shift"),
    };
    let m = Loaded {
        name: model_name.clone().unwrap_or_else(|| "draft".into()),
        header: None,
        total: 0,
        warnings: Vec::new(),
        items: Vec::new(),
        shift: Some(ShiftModel {
            src: full.clone(),
            outcome,
        }),
    };
    let none = compare::Overrides {
        reference: None,
        ref_sel: Select::default(),
        frame: None,
        move_by: None,
        tol: None,
    };
    let want = compare::Want {
        deviation: true,
        ..Default::default()
    };
    let mut refs = BTreeMap::new();
    let mut reports: Vec<Report> = Vec::new();
    for (i, d) in decls.iter().enumerate() {
        let Some(di) = drafts.iter().position(|x| x.name == d.body_name) else {
            continue;
        };
        let job = compare::statement_job(i, d, &none);
        let o = compare::run_job(
            &mut kernel,
            &m,
            &model_path,
            job,
            &want,
            &mut refs,
            &[],
            reporter,
        )?;
        let dev = o.deviation.as_ref();
        reports.push(Report {
            body: drafts[di].name.clone(),
            solid: drafts[di].solid_index,
            prism: drafts[di].prism.clone(),
            reference_volume: o.summary.volume.reference,
            draft_volume: o.summary.volume.model,
            common: o.summary.common,
            max_deviation: dev.map_or(f64::NAN, |d| {
                d.model_to_ref.counted_max.max(d.ref_to_model.counted_max)
            }),
            tol: d.tol,
            pass: o.pass(),
            fillets: keep[di].0.iter().filter(|k| **k).count(),
            holes: keep[di].1.iter().filter(|k| **k).count(),
            todos: full_todos(&drafts[di], &keep[di]),
        });
    }

    // write
    match (&out, &append) {
        (Some(o), _) => {
            std::fs::write(o, &full).map_err(|e| CliError::Io(format!("{}: {e}", o.display())))?
        }
        (_, Some(mp)) => {
            std::fs::write(mp, &full).map_err(|e| CliError::Io(format!("{}: {e}", mp.display())))?
        }
        _ => {
            if !json {
                print!("{full}");
            }
        }
    }
    if json {
        let j = Json::obj(vec![
            ("schema", Json::str("makeshift.propose/1")),
            ("file", Json::str(loaded.name.clone())),
            (
                "frames",
                Json::Arr(frames.iter().map(r::frame_json).collect()),
            ),
            (
                "output",
                match &model_name {
                    Some(n) => Json::str(n.clone()),
                    None => Json::Null,
                },
            ),
            ("text", Json::str(full.clone())),
            (
                "bodies",
                Json::Arr(reports.iter().map(Report::to_json).collect()),
            ),
        ]);
        print!("{}", j.render());
    } else {
        for rp in &reports {
            reporter.note(&rp.text());
        }
        if let Some(n) = &model_name {
            reporter.note(&format!(
                "{n}: {} the draft",
                if append.is_some() {
                    "appended"
                } else {
                    "wrote"
                }
            ));
        }
    }
    Ok(true)
}

fn full_todos(d: &Draft, keep: &(Vec<bool>, Vec<bool>)) -> usize {
    d.todos.len() + keep.0.iter().filter(|k| !**k).count() + keep.1.iter().filter(|k| !**k).count()
}

/// The comparison of one drafted body.
struct Report {
    body: String,
    solid: usize,
    prism: Option<String>,
    reference_volume: f64,
    draft_volume: f64,
    common: Option<f64>,
    max_deviation: f64,
    tol: f64,
    pass: bool,
    fillets: usize,
    holes: usize,
    todos: usize,
}

impl Report {
    fn delta_percent(&self) -> f64 {
        if self.reference_volume.abs() < 1e-12 {
            0.0
        } else {
            (self.draft_volume - self.reference_volume) / self.reference_volume * 100.0
        }
    }

    fn text(&self) -> String {
        format!(
            "draft `{}` vs solid {}: {}; {} fillet(s), {} hole(s), {} TODO(s); volume {} vs {} mm3 ({}%), common {} mm3, max deviation {} mm (tol {} mm): {}",
            self.body,
            self.solid,
            self.prism.as_deref().unwrap_or("no prism"),
            self.fillets,
            self.holes,
            self.todos,
            f3(self.draft_volume),
            f3(self.reference_volume),
            signed(self.delta_percent()),
            self.common.map_or("-".into(), f3),
            if self.max_deviation.is_finite() {
                f3(self.max_deviation)
            } else {
                "-".into()
            },
            f3(self.tol),
            if self.pass { "within tol" } else { "over tol" }
        )
    }

    fn to_json(&self) -> Json {
        Json::obj(vec![
            ("body", Json::str(self.body.clone())),
            ("solid", Json::int(self.solid)),
            (
                "prism",
                match &self.prism {
                    Some(p) => Json::str(p.clone()),
                    None => Json::Null,
                },
            ),
            ("fillets", Json::int(self.fillets)),
            ("holes", Json::int(self.holes)),
            ("todos", Json::int(self.todos)),
            ("reference_volume", Json::num(self.reference_volume)),
            ("draft_volume", Json::num(self.draft_volume)),
            ("volume_delta_percent", Json::num(self.delta_percent())),
            (
                "common",
                match self.common {
                    Some(c) => Json::num(c),
                    None => Json::Null,
                },
            ),
            (
                "max_deviation",
                if self.max_deviation.is_finite() {
                    Json::num(self.max_deviation)
                } else {
                    Json::Null
                },
            ),
            ("tol", Json::num(self.tol)),
            ("pass", Json::Bool(self.pass)),
        ])
    }
}

fn signed(v: f64) -> String {
    let s = f3(v);
    if s.starts_with('-') {
        s
    } else {
        format!("+{s}")
    }
}

/// The draft without its `makeshift` line and header comment (to append).
fn strip_header(text: &str) -> String {
    let mut lines = text.lines().peekable();
    let mut out = String::new();
    let mut started = false;
    for l in lines.by_ref() {
        if !started && (l.starts_with("makeshift ") || l.trim().is_empty()) {
            continue;
        }
        started = true;
        out.push_str(l);
        out.push('\n');
    }
    out
}

/// Names bound at the top level of `src` (bodies, sketches, params).
fn top_level_names(src: &str) -> Vec<String> {
    let parse = makeshift_syntax::parse(src);
    let mut v = Vec::new();
    for n in parse.syntax().children() {
        if let Some(b) = ast::Body::cast(n.clone())
            && let Some(t) = b.name()
        {
            v.push(t.text().to_string());
        } else if let Some(s) = ast::Sketch::cast(n.clone())
            && let Some(t) = s.name()
        {
            v.push(t.text().to_string());
        } else if n.kind() == SyntaxKind::PARAM_STMT
            && let Some(t) = n
                .children_with_tokens()
                .filter_map(|e| e.into_token())
                .find(|t| t.kind() == SyntaxKind::IDENT)
        {
            v.push(t.text().to_string());
        }
    }
    v
}

#[allow(clippy::too_many_arguments)]
fn draft_solid(
    kernel: &mut OcctKernel,
    name: &str,
    solid_index: usize,
    solid: &Solid,
    shape: ShapeId,
    frame: &Frame,
    file_text: &str,
    base_dir: &Path,
    reporter: &mut Reporter,
) -> CliResult<Draft> {
    let mut reference = format!("reference \"{file_text}\" solid: {solid_index}");
    if !frame.is_identity() {
        reference.push_str(&format!(
            " rotate: ({}, {}, {})",
            deg(frame.rx),
            deg(frame.ry),
            deg(frame.rz)
        ));
    }
    let feats = features::features(solid);
    let mut d = Draft {
        name: name.to_string(),
        solid_index,
        reference,
        sketches: Vec::new(),
        extrudes: Vec::new(),
        fillets: Vec::new(),
        holes: Vec::new(),
        todos: Vec::new(),
        prism: None,
    };
    // the axis whose slabs come closest to the solid's volume (ties: the
    // best prism candidate's)
    let ranked: Vec<usize> = {
        let mut v: Vec<usize> = feats
            .candidates
            .iter()
            .filter_map(|f| match f.data {
                FeatureData::Prism { axis: Some(a), .. } => Some(axis_index(a)),
                _ => None,
            })
            .collect();
        v.extend([2, 0, 1]);
        let mut seen = Vec::new();
        v.retain(|k| {
            let new = !seen.contains(k);
            seen.push(*k);
            new
        });
        v
    };
    let mut best: Option<(f64, usize, Vec<Slab>, Vec<String>)> = None;
    for k in ranked {
        let (slabs, todos) = plan_slabs(kernel, shape, solid, k)?;
        if slabs.is_empty() {
            continue;
        }
        let err = (slab_volume(&slabs) - solid.volume).abs();
        if best
            .as_ref()
            .is_none_or(|b| err < b.0 - 1e-6 * solid.volume.abs().max(1.0))
        {
            best = Some((err, k, slabs, todos));
        }
    }
    let usable = best
        .as_ref()
        .is_some_and(|b| b.0 <= 0.5 * solid.volume.abs());
    let Some((_, k, slabs, todos)) = best.filter(|_| usable) else {
        d.todos.push(
            "no prism along a frame axis was found; model this solid by hand (the box is a stand-in: the bounding box)".into(),
        );
        for f in &feats.candidates {
            d.todos.push(todo_text(f));
        }
        // a body needs material to evaluate: the bounding box, as a stand-in
        let (lo, hi) = solid.bbox;
        d.extrudes.push(format!(
            "box size: ({}, {}, {}) at: ({}, {}, {})",
            mm(hi[0] - lo[0]),
            mm(hi[1] - lo[1]),
            mm(hi[2] - lo[2]),
            mm((lo[0] + hi[0]) / 2.0),
            mm((lo[1] + hi[1]) / 2.0),
            mm(lo[2])
        ));
        return Ok(d);
    };
    d.todos.extend(todos);
    let axis = ['x', 'y', 'z'][k];
    let (from, to) = (solid.bbox.0[k], solid.bbox.1[k]);
    let mut made = 0;
    let n_slabs = slabs.len();
    for (si, (a, b, loops)) in slabs.iter().enumerate() {
        let sname = if n_slabs == 1 {
            format!("{name}_profile")
        } else {
            format!("{name}_profile{}", si + 1)
        };
        let symmetric = (a + b).abs() < POS_TOL;
        // the sketch plane: the middle for a symmetric slab, else the end
        // the extrude starts from (it goes along the plane's normal)
        let start = if symmetric {
            0.0
        } else if k == 1 {
            *b
        } else {
            *a
        };
        let (pname, at, kplane) = plane_at(k, start);
        let v = section_sketch::fit_and_verify(
            kernel,
            &sname,
            &pname,
            at,
            &kplane,
            loops,
            section_sketch::DEFAULT_TOL,
        )?;
        let v = match v {
            Ok(v) => v,
            Err(msg) => {
                d.todos.push(format!(
                    "slab {} .. {} along {axis}: the section does not fit a sketch: {}",
                    num(*a),
                    num(*b),
                    msg.lines().next().unwrap_or("")
                ));
                continue;
            }
        };
        d.sketches.push(v.text.clone());
        let ename = if n_slabs == 1 {
            "prism".to_string()
        } else {
            format!("prism{}", si + 1)
        };
        let len = b - a;
        d.extrudes.push(if symmetric {
            format!("{ename} = extrude {sname} by: {} symmetric: true", mm(len))
        } else {
            format!("{ename} = extrude {sname} by: {}", mm(len))
        });
        made += 1;
    }
    let _ = base_dir;
    if made == 0 {
        d.todos
            .push("no slab of the prism gave a sketch; model this solid by hand (the box is a stand-in: the bounding box)".into());
        let (lo, hi) = solid.bbox;
        d.extrudes.push(format!(
            "box size: ({}, {}, {}) at: ({}, {}, {})",
            mm(hi[0] - lo[0]),
            mm(hi[1] - lo[1]),
            mm(hi[2] - lo[2]),
            mm((lo[0] + hi[0]) / 2.0),
            mm((lo[1] + hi[1]) / 2.0),
            mm(lo[2])
        ));
        return Ok(d);
    }
    d.prism = Some(format!(
        "{} slab{} along {axis}, {} mm",
        made,
        if made == 1 { "" } else { "s" },
        num(to - from)
    ));

    // what the profile covers: faces along the axis; the rest is a hole, a
    // fillet, or a TODO
    let covered = |faces: &[u32]| {
        faces.iter().all(|&f| {
            solid
                .faces
                .iter()
                .find(|x| x.index == f)
                .is_some_and(|x| along(&x.surface, k))
        })
    };
    let mut blends: Vec<&Feature> = Vec::new();
    for f in &feats.candidates {
        match (&f.kind, &f.data) {
            (FeatureKind::Prism, _) | (FeatureKind::Mirror, _) | (FeatureKind::Pattern, _) => {}
            _ if covered(&f.faces) => {}
            (
                FeatureKind::Hole,
                FeatureData::Hole {
                    radius,
                    dir,
                    point,
                    through,
                    floor,
                    ..
                },
            ) => match hole_tool(
                name,
                d.holes.len() + 1,
                solid,
                f,
                *radius,
                *dir,
                *point,
                *through,
                floor,
            ) {
                Some((tool, sub, note)) => {
                    d.holes.push((tool, sub, f.text.clone(), f.faces.clone()));
                    d.todos.extend(note);
                }
                None => d.todos.push(todo_text(f)),
            },
            (FeatureKind::Round | FeatureKind::Fillet, FeatureData::Blend { .. }) => {
                blends.push(f);
            }
            _ => d.todos.push(todo_text(f)),
        }
    }
    for p in &feats.plain_faces {
        if !covered(&[*p]) {
            d.todos
                .push(format!("face {p} is not covered by any feature"));
        }
    }

    // fillets: named on the draft prism (they go before the cuts)
    if !blends.is_empty() {
        let src0 = format!(
            "makeshift 0.1\n\n{}\nbody {name}\n{}",
            d.sketches.join("\n"),
            d.extrudes
                .iter()
                .map(|e| format!("  {e}\n"))
                .collect::<String>()
        );
        let opts = Options {
            base_dir: Some(base_dir.to_path_buf()),
            ..Default::default()
        };
        match evaluate(kernel, &src0, &opts) {
            Ok(outcome) => {
                let named = name_blends(kernel, &src0, &outcome, name, solid, &blends, reporter);
                for (f, n) in blends.iter().zip(named) {
                    let FeatureData::Blend { radius, .. } = f.data else {
                        continue;
                    };
                    match n {
                        Some(refn) => d.fillets.push((
                            radius,
                            format!("fillet {refn} r: {}", mm(radius)),
                            f.text.clone(),
                            f.faces.clone(),
                        )),
                        None => d.todos.push(format!(
                            "{} (faces {}): its edges have no stable name on the draft",
                            f.text,
                            list(&f.faces)
                        )),
                    }
                }
            }
            Err(_) => {
                for f in blends {
                    d.todos.push(todo_text(f));
                }
            }
        }
        // largest radius first (log 2.1)
        d.fillets.sort_by(|a, b| b.0.total_cmp(&a.0));
    }
    Ok(d)
}

/// Net area of section loops: outer loops minus holes.
fn net_area(loops: &[Vec<Seg>]) -> f64 {
    makeshift_reverse::section::analyse_loops(loops)
        .iter()
        .map(|l| if l.depth % 2 == 0 { l.area } else { -l.area })
        .sum()
}

type Slab = (f64, f64, Vec<Vec<Seg>>);

/// The slabs of the solid along axis `k`: cut at the planes across it,
/// each with its section (taken clear of the faces that don't run along
/// it), unfittable ones given a neighbour's section, equal neighbours
/// merged. With the notes for what was approximated.
fn plan_slabs(
    kernel: &OcctKernel,
    shape: ShapeId,
    solid: &Solid,
    k: usize,
) -> CliResult<(Vec<Slab>, Vec<String>)> {
    let axis = ['x', 'y', 'z'][k];
    let (from, to) = (solid.bbox.0[k], solid.bbox.1[k]);
    let mut todos: Vec<String> = Vec::new();
    // slab boundaries: the planes across the axis
    let mut cuts: Vec<f64> = vec![from, to];
    for f in &solid.faces {
        if let Surface::Plane { normal, .. } = &f.surface {
            let n = norm3(*normal);
            if n[k].abs() > 1.0 - 1e-6 {
                let t = (f.bbox.0[k] + f.bbox.1[k]) / 2.0;
                if t > from + POS_TOL && t < to - POS_TOL {
                    cuts.push(t);
                }
            }
        }
    }
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() < POS_TOL);
    // excluded ranges: faces that don't run along the axis
    let excluded: Vec<(f64, f64)> = solid
        .faces
        .iter()
        .filter(|f| !along(&f.surface, k))
        .map(|f| (f.bbox.0[k], f.bbox.1[k]))
        .collect();
    let station = |a: f64, b: f64| -> f64 {
        for frac in [0.5, 0.25, 0.75, 0.1, 0.9, 0.4, 0.6, 0.02, 0.98] {
            let t = a + (b - a) * frac;
            if excluded
                .iter()
                .all(|(lo, hi)| !(t > lo - POS_TOL && t < hi + POS_TOL))
            {
                return t;
            }
        }
        a + (b - a) * 0.5
    };
    let mut raw: Vec<(f64, f64, Vec<Vec<Seg>>)> = Vec::new();
    if cuts.len() - 1 > MAX_SLABS {
        let t = station(from, to);
        let l = chorded(section_at(kernel, shape, k, t)?, &mut todos, axis, from, to);
        raw.push((from, to, l));
    } else {
        for w in cuts.windows(2) {
            let t = station(w[0], w[1]);
            let l = chorded(
                section_at(kernel, shape, k, t)?,
                &mut todos,
                axis,
                w[0],
                w[1],
            );
            raw.push((w[0], w[1], l));
        }
    }
    // a slab whose section doesn't fit a sketch (a countersink's cone, a
    // B-spline) is drafted with its neighbour's section
    let fits = |l: &Vec<Vec<Seg>>| {
        !l.is_empty() && makeshift_reverse::sketchfit::sketch_fit("s", "xy", l).is_ok()
    };
    let ok: Vec<bool> = raw.iter().map(|s| fits(&s.2)).collect();
    if ok.iter().any(|o| *o) {
        for i in 0..raw.len() {
            if ok[i] {
                continue;
            }
            let why = match makeshift_reverse::sketchfit::sketch_fit("s", "xy", &raw[i].2) {
                Err(e) => e.to_string(),
                Ok(_) => "empty".into(),
            };
            // of the two neighbours, the one with less material: the
            // draft errs on the side of too little
            let prev = (0..i).rev().find(|&j| ok[j]);
            let next = (i + 1..raw.len()).find(|&j| ok[j]);
            let src = match (prev, next) {
                (Some(p), Some(n)) => {
                    if net_area(&raw[n].2) < net_area(&raw[p].2) - 1e-9 {
                        Some(n)
                    } else {
                        Some(p)
                    }
                }
                (p, n) => p.or(n),
            };
            if let Some(j) = src {
                todos.push(format!(
                    "slab {} .. {} along {axis} is drafted with the section of slab {} .. {}: its own does not fit a sketch ({})",
                    num(raw[i].0),
                    num(raw[i].1),
                    num(raw[j].0),
                    num(raw[j].1),
                    why.lines().next().unwrap_or("")
                ));
                raw[i].2 = raw[j].2.clone();
            }
        }
    }
    let mut slabs: Vec<(f64, f64, Vec<Vec<Seg>>)> = Vec::new();
    for s in raw {
        if let Some(last) = slabs.last_mut()
            && !last.2.is_empty()
            && !s.2.is_empty()
            && loops_distance(&last.2, &s.2) <= SAME_SECTION
        {
            last.1 = s.1;
            continue;
        }
        slabs.push(s);
    }
    slabs.retain(|s| !s.2.is_empty());
    Ok((slabs, todos))
}

/// `frame` composed with the small rotation that turns the solids'
/// near-axis directions (plane normals, cylinder axes within 1e-3 rad of a
/// frame axis, weighted by area) exactly onto the axes. Unchanged when they
/// already are, or when fewer than two axes have any.
fn refine_frame(solids: &[Solid], frame: Frame) -> Frame {
    let cos_tol = (1e-3f64).cos();
    let mut acc = [[0.0f64; 3]; 3];
    let mut weight = [0.0f64; 3];
    for s in solids {
        for f in &s.faces {
            let d = match &f.surface {
                Surface::Plane { normal, .. } => *normal,
                Surface::Cylinder { axis, .. } => *axis,
                _ => continue,
            };
            let d = norm3(d);
            for k in 0..3 {
                if d[k].abs() >= cos_tol {
                    let sg = d[k].signum();
                    for c in 0..3 {
                        acc[k][c] += sg * d[c] * f.area;
                    }
                    weight[k] += f.area;
                }
            }
        }
    }
    let mut order: Vec<usize> = (0..3).filter(|&k| weight[k] > 0.0).collect();
    if order.is_empty() {
        return frame;
    }
    if order.len() == 1 {
        // one axis: the smallest rotation taking it onto its frame axis
        let k = order[0];
        let v = norm3(acc[k]);
        let mut e = [0.0; 3];
        e[k] = 1.0;
        let w = [
            v[1] * e[2] - v[2] * e[1],
            v[2] * e[0] - v[0] * e[2],
            v[0] * e[1] - v[1] * e[0],
        ];
        let c = v[0] * e[0] + v[1] * e[1] + v[2] * e[2];
        if w.iter().all(|x| x.abs() < 1e-15) || c <= 0.0 {
            return frame;
        }
        let kx = [[0.0, -w[2], w[1]], [w[2], 0.0, -w[0]], [-w[1], w[0], 0.0]];
        let k2 = makeshift_reverse::vec::mat_mul(&kx, &kx);
        let mut m = [[0.0f64; 3]; 3];
        for a in 0..3 {
            for b in 0..3 {
                m[a][b] = if a == b { 1.0 } else { 0.0 } + kx[a][b] + k2[a][b] / (1.0 + c);
            }
        }
        return Frame::from_matrix(&makeshift_reverse::vec::mat_mul(&m, &frame.matrix()));
    }
    order.sort_by(|a, b| weight[*b].total_cmp(&weight[*a]).then(a.cmp(b)));
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let mut rows = [[0.0f64; 3]; 3];
    let (k0, k1) = (order[0], order[1]);
    let v0 = norm3(acc[k0]);
    let a1 = acc[k1];
    let p = dot(a1, v0);
    let v1 = norm3([a1[0] - p * v0[0], a1[1] - p * v0[1], a1[2] - p * v0[2]]);
    rows[k0] = v0;
    rows[k1] = v1;
    let k2 = 3 - k0 - k1;
    // a right-handed basis: e_k2 = e_k0 x e_k1 up to the cyclic order
    let c = [
        v0[1] * v1[2] - v0[2] * v1[1],
        v0[2] * v1[0] - v0[0] * v1[2],
        v0[0] * v1[1] - v0[1] * v1[0],
    ];
    let cyclic = (k0 + 1) % 3 == k1;
    rows[k2] = if cyclic { c } else { [-c[0], -c[1], -c[2]] };
    let exact =
        (0..3).all(|k| (0..3).all(|c| (rows[k][c] - if k == c { 1.0 } else { 0.0 }).abs() < 1e-15));
    if exact {
        return frame;
    }
    let total = makeshift_reverse::vec::mat_mul(&rows, &frame.matrix());
    Frame::from_matrix(&total)
}

/// Section loops with each run of sampled pieces (a B-spline) replaced by
/// one straight line from its start to its end, so the section fits a
/// sketch; each replacement is noted as a TODO.
fn chorded(
    loops: Vec<Vec<Seg>>,
    todos: &mut Vec<String>,
    axis: char,
    a: f64,
    b: f64,
) -> Vec<Vec<Seg>> {
    let mut out = Vec::new();
    for l in loops {
        let mut v: Vec<Seg> = Vec::new();
        let mut run: Option<([f64; 2], [f64; 2])> = None;
        let flush = |v: &mut Vec<Seg>,
                     run: &mut Option<([f64; 2], [f64; 2])>,
                     todos: &mut Vec<String>| {
            if let Some((p, q)) = run.take() {
                todos.push(format!(
                    "slab {} .. {} along {axis}: a B-spline from ({}, {}) to ({}, {}) is drafted as a straight line",
                    num(a),
                    num(b),
                    num(p[0]),
                    num(p[1]),
                    num(q[0]),
                    num(q[1])
                ));
                v.push(Seg::Line {
                    a: p,
                    b: q,
                    sampled: false,
                });
            }
        };
        for sg in l {
            match sg {
                Seg::Line {
                    a: p,
                    b: q,
                    sampled: true,
                } => {
                    run = Some(match run {
                        Some((s0, _)) => (s0, q),
                        None => (p, q),
                    });
                }
                other => {
                    flush(&mut v, &mut run, todos);
                    v.push(other);
                }
            }
        }
        flush(&mut v, &mut run, todos);
        out.push(v);
    }
    out
}

/// Volume the slabs give: each section's net area times its thickness.
fn slab_volume(slabs: &[Slab]) -> f64 {
    slabs.iter().map(|(a, b, l)| net_area(l) * (b - a)).sum()
}

fn todo_text(f: &Feature) -> String {
    format!("{} {} (faces {})", f.kind.name(), f.text, list(&f.faces))
}

/// A full hole across the prism as a tool body: a cylinder over the hole's
/// extent (1 mm past each open end).
#[allow(clippy::too_many_arguments)]
fn hole_tool(
    body: &str,
    n: usize,
    solid: &Solid,
    f: &Feature,
    radius: f64,
    dir: [f64; 3],
    point: [f64; 3],
    through: bool,
    floor: &[u32],
) -> Option<(String, String, Option<String>)> {
    let j = (0..3).find(|&i| dir[i].abs() > 1.0 - 1e-6)?;
    let axis = ['x', 'y', 'z'][j];
    let cyl: Vec<&makeshift_reverse::Face> = solid
        .faces
        .iter()
        .filter(|x| f.faces.contains(&x.index) && matches!(x.surface, Surface::Cylinder { .. }))
        .collect();
    if cyl.is_empty() {
        return None;
    }
    let mut lo = cyl.iter().map(|x| x.bbox.0[j]).fold(f64::MAX, f64::min);
    let mut hi = cyl.iter().map(|x| x.bbox.1[j]).fold(f64::MIN, f64::max);
    // a cone wider than the hole is a countersink, not a floor: the hole
    // goes through it (the cone itself is left to the author)
    let width = |x: &makeshift_reverse::Face| {
        (0..3)
            .filter(|&i| i != j)
            .map(|i| x.bbox.1[i] - x.bbox.0[i])
            .fold(0.0, f64::max)
    };
    let sinks: Vec<&makeshift_reverse::Face> = solid
        .faces
        .iter()
        .filter(|x| {
            f.faces.contains(&x.index)
                && matches!(x.surface, Surface::Cone { .. })
                && width(x) > 2.0 * radius + 1e-3
        })
        .collect();
    let mut note = None;
    let mut through = through;
    // a "floor" much larger than the hole is a face the hole ends on (a
    // plate's far side), not a floor: the hole goes through
    let floor_area: f64 = solid
        .faces
        .iter()
        .filter(|x| floor.contains(&x.index) && matches!(x.surface, Surface::Plane { .. }))
        .map(|x| x.area)
        .sum();
    let cone_floor = solid
        .faces
        .iter()
        .any(|x| floor.contains(&x.index) && matches!(x.surface, Surface::Cone { .. }));
    if !through
        && ((floor_area == 0.0 && !cone_floor)
            || floor_area > 1.1 * std::f64::consts::PI * radius * radius)
    {
        through = true;
    }
    if !sinks.is_empty() {
        for c in &sinks {
            lo = lo.min(c.bbox.0[j]);
            hi = hi.max(c.bbox.1[j]);
        }
        if floor.iter().all(|fl| sinks.iter().any(|c| c.index == *fl)) {
            through = true;
        }
        note = Some(format!(
            "the countersink of {} (faces {}) is not drafted",
            f.text,
            list(&sinks.iter().map(|c| c.index).collect::<Vec<_>>())
        ));
    } else if solid
        .faces
        .iter()
        .any(|x| f.faces.contains(&x.index) && matches!(x.surface, Surface::Cone { .. }))
    {
        note = Some(format!("the drill point of {} is not drafted", f.text));
    }
    let (a, b) = if through {
        (lo - 1.0, hi + 1.0)
    } else {
        // the floor is at one end; open past the other
        let fl: Vec<f64> = solid
            .faces
            .iter()
            .filter(|x| floor.contains(&x.index))
            .map(|x| x.centroid[j])
            .collect();
        let at_lo = fl.first().is_some_and(|&c| (c - lo).abs() < (c - hi).abs());
        if at_lo {
            (lo, hi + 1.0)
        } else {
            (lo - 1.0, hi)
        }
    };
    let mut at = point;
    at[j] = a;
    let tool = format!("{body}_hole{n}");
    let text = format!(
        "body {tool}\n  cylinder d: {} h: {} at: ({}, {}, {}) axis: {axis}\n",
        mm(2.0 * radius),
        mm(b - a),
        mm(at[0]),
        mm(at[1]),
        mm(at[2])
    );
    Some((text, format!("subtract {tool}"), note))
}

/// For each blend family: the draft's edges between the faces it joins,
/// named by the reference writer (`None`: none found, or no stable name).
fn name_blends(
    kernel: &mut OcctKernel,
    src: &str,
    outcome: &makeshift_eval::Outcome,
    body: &str,
    solid: &Solid,
    blends: &[&Feature],
    reporter: &mut Reporter,
) -> Vec<Option<String>> {
    let none = vec![None; blends.len()];
    let Some(bi) = outcome.bodies.iter().position(|b| b.name == body) else {
        return none;
    };
    let Some(shape) = outcome.bodies[bi].shape else {
        return none;
    };
    let item = r::Item {
        label: body.to_string(),
        index: 0,
        product: None,
        placed: false,
        shape,
        body: Some(bi),
    };
    let Ok(draft) = r::to_solid(kernel, &item, shape) else {
        return none;
    };
    let face_edges: Vec<Vec<u32>> = (0..draft.faces.len() as u32)
        .map(|f| kernel.face_edges(shape, f).unwrap_or_default())
        .collect();
    let matches = |rf: u32| -> Vec<u32> {
        let Some(r) = solid.faces.iter().find(|x| x.index == rf) else {
            return Vec::new();
        };
        draft
            .faces
            .iter()
            .filter(|x| same_surface(&r.surface, &x.surface, group::DEFAULT_TOL))
            .map(|x| x.index)
            .collect()
    };
    let mut sets: Vec<Vec<u32>> = Vec::new();
    for f in blends {
        let FeatureData::Blend { joins, .. } = &f.data else {
            sets.push(Vec::new());
            continue;
        };
        let mut edges: Vec<u32> = Vec::new();
        for (a, b) in joins {
            for fa in matches(*a) {
                for fb in matches(*b) {
                    if fa == fb {
                        continue;
                    }
                    let (ea, eb) = (&face_edges[fa as usize], &face_edges[fb as usize]);
                    for e in ea {
                        if eb.contains(e) && !edges.contains(e) {
                            edges.push(*e);
                        }
                    }
                }
            }
        }
        edges.sort_unstable();
        sets.push(edges);
    }
    let nonempty: Vec<usize> = (0..sets.len()).filter(|&i| !sets[i].is_empty()).collect();
    if nonempty.is_empty() {
        return none;
    }
    let want: Vec<Vec<u32>> = nonempty.iter().map(|&i| sets[i].clone()).collect();
    let written = match makeshift_eval::refwriter::write_references(kernel, src, outcome, bi, &want)
    {
        Ok(w) => w,
        Err(e) => {
            reporter.note(&format!("note: naming the fillet edges: {e}"));
            return none;
        }
    };
    let mut out = none;
    for (i, w) in nonempty.into_iter().zip(written) {
        if let Ok(w) = w
            && w.stability != makeshift_eval::refwriter::Stability::Pick
            && w.bindings.is_empty()
        {
            out[i] = Some(w.reference);
        }
    }
    out
}

/// Params for round values (0.05mm steps, at least 1mm) that occur in
/// more than one place: role places
/// (`extrude … by:`, `cylinder d:`, `fillet r:`) count one each, a sketch
/// counts once however often it uses the value. Named by role, else
/// `p1`, ….
fn with_params(text: &str, drafts: &[Draft]) -> String {
    let _ = drafts;
    let parse = makeshift_syntax::parse(text);
    if !parse.errors().is_empty() {
        return text.to_string();
    }
    let root = parse.syntax();
    // (value, role, place id, range)
    let mut occ: Vec<(
        f64,
        Option<&'static str>,
        usize,
        makeshift_syntax::TextRange,
    )> = Vec::new();
    let mut place = 0usize;
    // an extrude's length is the part's `width` only when it is the only one
    let extrudes = root
        .descendants()
        .filter_map(ast::Command::cast)
        .filter(|c| c.head().is_some_and(|h| h.text() == "extrude"))
        .count();
    let value_of = |s: &str| -> Option<f64> {
        let t = s.trim();
        let n = t.strip_suffix("mm").unwrap_or(t);
        if n.ends_with(|c: char| c.is_ascii_alphabetic()) {
            return None;
        }
        // round values only (0.05mm steps, decode's rule), from 1mm: the
        // rest are measured and stay literals
        n.parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v >= 1.0 && ((v / 0.05).round() * 0.05 - v).abs() <= 1e-3)
    };
    for node in root.descendants() {
        if let Some(sk) = ast::Sketch::cast(node.clone()) {
            place += 1;
            for lit in sk
                .syntax()
                .descendants()
                .filter(|n| n.kind() == SyntaxKind::LITERAL)
            {
                // not the plane's offset
                if lit.ancestors().any(|a| a.kind() == SyntaxKind::LABEL)
                    && lit
                        .ancestors()
                        .find(|a| a.kind() == SyntaxKind::LABEL)
                        .and_then(ast::Label::cast)
                        .and_then(|l| l.name())
                        .is_some_and(|n| n.text() == "on")
                {
                    continue;
                }
                if let Some(v) = value_of(&lit.text().to_string()) {
                    occ.push((v, None, place, lit.text_range()));
                }
            }
        } else if let Some(c) = ast::Command::cast(node.clone()) {
            let head = c.head().map(|h| h.text().to_string()).unwrap_or_default();
            let role_label: &[(&str, &str, &'static str)] = &[
                ("extrude", "by", "width"),
                ("cylinder", "d", "hole_d"),
                ("fillet", "r", "fillet_r"),
            ];
            for l in c.labels() {
                let ln = l.name().map(|n| n.text().to_string()).unwrap_or_default();
                let Some((_, _, role)) = role_label.iter().find(|(h, n, _)| *h == head && *n == ln)
                else {
                    continue;
                };
                let Some(ast::Expr::Literal(lit)) = l.value() else {
                    continue;
                };
                if let Some(v) = value_of(&lit.syntax().text().to_string()) {
                    place += 1;
                    let role = (head != "extrude" || extrudes == 1).then_some(*role);
                    occ.push((v, role, place, lit.syntax().text_range()));
                }
            }
        }
    }
    // values by first appearance; places per value
    let mut values: Vec<f64> = Vec::new();
    for o in &occ {
        if !values.iter().any(|v| (v - o.0).abs() < 1e-9) {
            values.push(o.0);
        }
    }
    let taken = top_level_names(text);
    let mut params: Vec<(String, f64)> = Vec::new();
    let mut edits: Vec<(makeshift_syntax::TextRange, String)> = Vec::new();
    let mut pn = 0;
    for v in values {
        let mine: Vec<&(
            f64,
            Option<&'static str>,
            usize,
            makeshift_syntax::TextRange,
        )> = occ.iter().filter(|o| (o.0 - v).abs() < 1e-9).collect();
        let mut places: Vec<usize> = mine.iter().map(|o| o.2).collect();
        places.dedup();
        if places.len() < 2 {
            continue;
        }
        let role = mine.iter().find_map(|o| o.1);
        let stem = match role {
            Some(r) => r.to_string(),
            None => {
                pn += 1;
                format!("p{pn}")
            }
        };
        let mut nm = stem.clone();
        let mut i = 2;
        while taken.contains(&nm) || params.iter().any(|(p, _)| *p == nm) {
            nm = format!("{stem}{i}");
            i += 1;
        }
        for o in mine {
            edits.push((o.3, nm.clone()));
        }
        params.push((nm, v));
    }
    if params.is_empty() {
        return text.to_string();
    }
    edits.sort_by_key(|e| e.0.start());
    let mut out = String::new();
    let mut at = 0usize;
    for (r, s) in &edits {
        let (a, b) = (usize::from(r.start()), usize::from(r.end()));
        if a < at {
            continue;
        }
        out.push_str(&text[at..a]);
        out.push_str(s);
        at = b;
    }
    out.push_str(&text[at..]);
    // the params after the header comment
    let block: String = params
        .iter()
        .map(|(n, v)| format!("param {n} = {}\n", mm(*v)))
        .collect();
    let insert = out
        .find("\nsketch ")
        .or_else(|| out.find("\nbody "))
        .map_or(out.len(), |i| i + 1);
    format!("{}{block}\n{}", &out[..insert], &out[insert..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_from_product_names() {
        assert_eq!(ident("Bracket 2").as_deref(), Some("bracket_2"));
        assert_eq!(ident("body"), None);
        assert_eq!(ident("2x"), None);
        assert_eq!(ident("--"), None);
    }

    #[test]
    fn params_for_values_in_two_places() {
        let src = "makeshift 0.1\n\nsketch s on: xy\n  rect at: (0, 0) size: (4, 4)\n\nbody b\n  p = extrude s by: 4mm\n  fillet p.end.edges r: 1mm\n";
        let out = with_params(src, &[]);
        assert!(out.contains("param width = 4mm\n"), "{out}");
        assert!(out.contains("size: (width, width)"), "{out}");
        assert!(out.contains("by: width"), "{out}");
        assert!(!out.contains("fillet_r"), "{out}");
    }
}
