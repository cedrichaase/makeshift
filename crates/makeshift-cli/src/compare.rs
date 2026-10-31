//! `makeshift compare MODEL [--body NAME | --model-solid N] [--ref REF
//! [--solid N | --ref-body NAME]] [--ref-frame rx,ry,rz] [--ref-move x,y,z]
//! [--summary] [--deviation [--tol L] [--except REF]...] [--faces]
//! [--heatmap OUT.3mf] [--json] [-D name=value]...`
//!
//! Concept `docs/design/reverse-engineering.md` §3.5 (T3, T4) and §3.6
//! (T5). A `.shift` model's `reference` statements say what each body is
//! compared with: the body's state at the statement, against the solid of
//! the file turned by `rotate:` and moved by `move:` (spec §7.2). Without a
//! statement, `--ref` names the file and the final body is compared (the
//! phase 1 form); `--ref`, `--solid`, `--ref-frame`, `--ref-move` and
//! `--tol` override what a statement says.
//!
//! The summary always prints. `--deviation` samples both surfaces and
//! measures each sample's signed distance to the other (both directions),
//! re-measures the worst samples exactly on the B-rep, and names each region
//! over `tol` by the model face's stable reference and the statement that
//! made it; it fails (exit 1) when a region outside the `except` faces is
//! over `tol`. `--faces` matches faces by type and parameters.
//! `--heatmap` writes the model's mesh coloured by deviation as a separate
//! debug 3MF.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use makeshift_eval::{Probe, ProbeValue, ReferenceDecl, evaluate, evaluate_probe};
use makeshift_kernel::{Kernel, OcctKernel, ShapeId};
use makeshift_reverse::deviation::{Deviation, DeviationOptions, Direction};
use makeshift_reverse::facematch::{FaceMatch, surface_desc};
use makeshift_reverse::fmt::{f3, v3c};
use makeshift_reverse::{Bvh, Frame, Json, Solid, compare_summary, match_faces};

use crate::reference::{self as r, CliError, CliResult, Loaded, Select, ShiftModel};
use crate::report::Reporter;

/// What to compute besides the summary.
#[derive(Debug, Clone, Default)]
pub struct Want {
    pub deviation: bool,
    pub faces: bool,
    pub heatmap: Option<PathBuf>,
}

/// One comparison: a model state against a reference solid.
#[derive(Debug, Clone)]
pub struct Job {
    /// Body name, or `solid N` of a STEP model.
    pub label: String,
    /// Index into the model's outcome bodies (`.shift`).
    pub body: Option<usize>,
    /// The model state compared.
    pub shape: ShapeId,
    /// The body's timeline step of that state (`.shift`).
    pub step: Option<usize>,
    /// The `reference` statement's line, if one gave the job.
    pub line: Option<u32>,
    /// The statement, for resolving `--except` there.
    pub decl: Option<usize>,
    /// The reference file as written and as resolved.
    pub ref_name: String,
    pub ref_path: Option<PathBuf>,
    pub solid: Option<usize>,
    pub product: Option<String>,
    pub ref_body: Option<String>,
    pub frame: Frame,
    pub move_by: [f64; 3],
    pub tol: f64,
    /// Model faces (of `shape`) whose deviation doesn't count, and how
    /// they were written.
    pub except: Vec<u32>,
    pub except_text: Vec<String>,
}

/// What one job gave.
pub struct Outcome {
    pub job: Job,
    pub ref_label: String,
    pub ref_index: usize,
    pub summary: makeshift_reverse::CompareSummary,
    pub deviation: Option<Deviation>,
    pub faces: Option<FaceMatch>,
    /// The meshes' linear deflection (mm).
    pub deflection: f64,
    /// The reference solid, turned and moved into the model's frame.
    pub ref_shape: ShapeId,
}

impl Outcome {
    /// Whether the job passes: only a deviation can fail.
    pub fn pass(&self) -> bool {
        self.deviation.as_ref().is_none_or(|d| d.pass)
    }
}

pub fn compare(args: &[String], reporter: &mut Reporter) -> CliResult<bool> {
    let mut model = None::<PathBuf>;
    let mut model_sel = Select::default();
    let mut reference = None::<PathBuf>;
    let mut ref_sel = Select::default();
    let mut ref_frame = None::<Frame>;
    let mut ref_move = None::<[f64; 3]>;
    let mut tol = None::<f64>;
    let mut except = Vec::<String>::new();
    let mut want = Want::default();
    let mut json = false;
    let mut overrides = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--body" => model_sel.body = Some(r::value(&mut it, a)?),
            "--model-solid" => model_sel.solid = Some(r::parse_index(a, &r::value(&mut it, a)?)?),
            "--ref" => reference = Some(PathBuf::from(r::value(&mut it, a)?)),
            "--solid" => ref_sel.solid = Some(r::parse_index(a, &r::value(&mut it, a)?)?),
            "--ref-body" => ref_sel.body = Some(r::value(&mut it, a)?),
            "--ref-frame" => {
                let v = r::value(&mut it, a)?;
                if v.trim() == "auto" || v.trim() == "ref" {
                    return r::usage(format!(
                        "unsupported: `--ref-frame {}` (the reference statement gives the frame; `align` is to come)",
                        v.trim()
                    ));
                }
                ref_frame = Some(Frame::parse(&v).map_err(CliError::Usage)?);
            }
            "--ref-move" => ref_move = Some(r::parse_triple(a, &r::value(&mut it, a)?)?),
            "--summary" => {}
            "--deviation" => want.deviation = true,
            "--tol" => {
                tol = Some(parse_length(a, &r::value(&mut it, a)?)?);
                want.deviation = true;
            }
            "--except" => {
                except.push(r::value(&mut it, a)?);
                want.deviation = true;
            }
            "--faces" => want.faces = true,
            "--heatmap" => {
                want.heatmap = Some(PathBuf::from(r::value(&mut it, a)?));
                want.deviation = true;
            }
            "--json" => json = true,
            s => {
                if r::define(s, &mut it, &mut overrides)? {
                    continue;
                }
                if s.starts_with('-') {
                    return r::usage(format!("unknown option `{s}`"));
                }
                r::file_arg(&mut model, "compare", s)?;
            }
        }
    }
    let Some(model_path) = model else {
        return r::usage("no model file");
    };
    let mut kernel = OcctKernel::new();
    // the model: every body when statements are used, else as selected
    let statements = !r::is_step(&model_path) && model_sel.solid.is_none();
    let m = if statements {
        let all = Select {
            solid: None,
            body: model_sel.body.clone(),
        };
        r::load(&mut kernel, &model_path, &all, &overrides, reporter)?
    } else {
        r::load(&mut kernel, &model_path, &model_sel, &overrides, reporter)?
    };
    let decls: Vec<(usize, ReferenceDecl)> = m
        .shift
        .as_ref()
        .map(|s| {
            s.outcome
                .references
                .iter()
                .cloned()
                .enumerate()
                .filter(|(_, d)| model_sel.body.as_ref().is_none_or(|b| *b == d.body_name))
                .collect()
        })
        .unwrap_or_default();
    let overrides_given = Overrides {
        reference: reference.clone(),
        ref_sel: ref_sel.clone(),
        frame: ref_frame,
        move_by: ref_move,
        tol,
    };
    let mut jobs: Vec<Job> = if !decls.is_empty() {
        decls
            .iter()
            .map(|(i, d)| statement_job(*i, d, &overrides_given))
            .collect()
    } else {
        let Some(ref_path) = &reference else {
            return r::usage(match &model_sel.body {
                Some(b) => format!(
                    "body `{b}` has no `reference` statement; give the reference with `--ref REF.step`"
                ),
                None => "the model has no `reference` statement; give the reference with `--ref REF.step` (and `--body NAME`)".to_string(),
            });
        };
        let item = one(
            &m,
            if m.is_step() {
                "--model-solid N"
            } else {
                "--body NAME"
            },
        )?;
        let mut label = item.label.clone();
        if m.is_step() {
            label = format!("{} {}", m.name, item.label);
        }
        let step = item.body.and_then(|b| {
            m.shift
                .as_ref()
                .and_then(|s| s.outcome.bodies.get(b))
                .and_then(|b| b.timeline.steps.len().checked_sub(1))
        });
        vec![Job {
            label,
            body: item.body,
            shape: item.shape,
            step,
            line: None,
            decl: None,
            ref_name: ref_path.display().to_string(),
            ref_path: Some(ref_path.clone()),
            solid: ref_sel.solid,
            product: None,
            ref_body: ref_sel.body.clone(),
            frame: ref_frame.unwrap_or(Frame::identity()),
            move_by: ref_move.unwrap_or([0.0; 3]),
            tol: tol.unwrap_or(makeshift_eval::reference::DEFAULT_TOL),
            except: Vec::new(),
            except_text: Vec::new(),
        }]
    };
    if want.heatmap.is_some() && jobs.len() > 1 {
        return r::usage(format!(
            "`--heatmap` writes one comparison, and there are {}; choose a body with `--body NAME`",
            jobs.len()
        ));
    }
    if !except.is_empty() {
        for job in &mut jobs {
            resolve_except(&model_path, &m, &overrides, job, &except)?;
        }
    }
    let mut refs: BTreeMap<PathBuf, Loaded> = BTreeMap::new();
    let mut outs = Vec::new();
    for job in jobs {
        outs.push(run_job(
            &mut kernel,
            &m,
            &model_path,
            job,
            &want,
            &mut refs,
            &overrides,
            reporter,
        )?);
    }
    if let (Some(path), Some(o)) = (&want.heatmap, outs.first()) {
        heatmap(&mut kernel, o, path)?;
    }
    let pass = outs.iter().all(Outcome::pass);
    if json {
        let j = Json::obj(vec![
            ("schema", Json::str("makeshift.compare/2")),
            ("model", Json::str(m.name.clone())),
            ("pass", Json::Bool(pass)),
            ("comparisons", Json::Arr(outs.iter().map(to_json).collect())),
        ]);
        print!("{}", j.render());
    } else {
        for (i, o) in outs.iter().enumerate() {
            if i > 0 {
                println!();
            }
            print!("{}", render_text(o));
        }
    }
    Ok(pass)
}

/// The flags that override a statement.
pub(crate) struct Overrides {
    pub reference: Option<PathBuf>,
    pub ref_sel: Select,
    pub frame: Option<Frame>,
    pub move_by: Option<[f64; 3]>,
    pub tol: Option<f64>,
}

pub(crate) fn statement_job(i: usize, d: &ReferenceDecl, o: &Overrides) -> Job {
    let deg = |x: f64| {
        let v = x.to_degrees();
        // `30deg` comes back as 29.999999999999996: keep what was written
        let r = (v * 1e9).round() / 1e9;
        if r == 0.0 { 0.0 } else { r }
    };
    let (ref_name, ref_path) = match &o.reference {
        Some(p) => (p.display().to_string(), Some(p.clone())),
        None => (d.file.clone(), d.path.clone()),
    };
    let (solid, product) = if o.ref_sel.solid.is_some() || o.reference.is_some() {
        (o.ref_sel.solid, None)
    } else {
        (d.solid, d.product.clone())
    };
    Job {
        label: d.body_name.clone(),
        body: Some(d.body),
        shape: d.shape,
        step: Some(d.step),
        line: Some(d.line),
        decl: Some(i),
        ref_name,
        ref_path,
        solid,
        product,
        ref_body: o.ref_sel.body.clone(),
        frame: o.frame.unwrap_or(Frame {
            rx: deg(d.rotate[0]),
            ry: deg(d.rotate[1]),
            rz: deg(d.rotate[2]),
        }),
        move_by: o.move_by.unwrap_or(d.move_by),
        tol: o.tol.unwrap_or(d.tol),
        except: d.except_faces(),
        except_text: d.except.iter().map(|e| e.text.clone()).collect(),
    }
}

/// `0.02mm`, `0.02` (mm), `20um` is not a unit here.
fn parse_length(flag: &str, s: &str) -> CliResult<f64> {
    let t = s.trim();
    let n = t.strip_suffix("mm").unwrap_or(t).trim();
    match n.parse::<f64>() {
        Ok(v) if v > 0.0 && v.is_finite() => Ok(v),
        _ => r::usage(format!("`{flag}` takes a positive length in mm, got `{s}`")),
    }
}

/// The one solid or body to compare.
pub(crate) fn one<'a>(l: &'a Loaded, flag: &str) -> CliResult<&'a r::Item> {
    match l.items.as_slice() {
        [one] => Ok(one),
        many => r::io(format!(
            "{}: {} {}; choose one with `{flag}` ({})",
            l.name,
            many.len(),
            if l.is_step() {
                "solids"
            } else {
                "exported bodies"
            },
            many.iter()
                .map(|i| i.label.clone())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// The file name of the statements `--except` inserts to resolve faces.
const EXCEPT_FILE: &str = "__makeshift_except__";

/// `--except` values: face indices of the compared state, or face
/// references of the body, resolved at the statement (or, without one, at
/// the end of the body).
fn resolve_except(
    model_path: &Path,
    m: &Loaded,
    overrides: &[(String, String)],
    job: &mut Job,
    except: &[String],
) -> CliResult<()> {
    let mut exprs = Vec::new();
    for e in except {
        match e.trim().parse::<u32>() {
            Ok(n) => {
                job.except.push(n);
                job.except_text.push(format!("face {n}"));
            }
            Err(_) => exprs.push(e.trim().to_string()),
        }
    }
    job.except.sort_unstable();
    job.except.dedup();
    if exprs.is_empty() {
        return Ok(());
    }
    let (Some(shift), Some(body)) = (&m.shift, job.body) else {
        return r::usage(format!(
            "`--except {}`: a STEP model's faces are given by index (`--except 12`)",
            exprs[0]
        ));
    };
    let opts = makeshift_eval::Options {
        overrides: overrides.to_vec(),
        base_dir: Some(crate::base_dir(model_path)),
        profile_dir: crate::user_profiles(),
        ..Default::default()
    };
    let mut k = OcctKernel::new();
    let body_name = shift.outcome.bodies[body].name.clone();
    let faces: Vec<Vec<u32>> = match job.decl.map(|i| &shift.outcome.references[i]) {
        Some(d) => {
            // a copy of the statement right after it, with the faces: it
            // sees the same state
            let src = &shift.src;
            let start = usize::from(d.range.start());
            let line_start = src[..start].rfind('\n').map_or(0, |i| i + 1);
            let indent: String = src[line_start..start]
                .chars()
                .take_while(|c| c.is_whitespace())
                .collect();
            let end = usize::from(d.range.end());
            let line_end = src[end..].find('\n').map_or(src.len(), |i| end + i);
            let mut probed = src[..line_end].to_string();
            probed.push('\n');
            for e in &exprs {
                probed.push_str(&format!(
                    "{indent}reference \"{EXCEPT_FILE}\" except: [{e}]\n"
                ));
            }
            probed.push_str(
                src[line_end..]
                    .strip_prefix('\n')
                    .unwrap_or(&src[line_end..]),
            );
            let o = evaluate(&mut k, &probed, &opts).map_err(|f| {
                CliError::Io(format!(
                    "`--except`: {}",
                    f.diagnostics
                        .iter()
                        .find(|d| d.is_error())
                        .map(|d| d.message.clone())
                        .unwrap_or_default()
                ))
            })?;
            let mine: Vec<&ReferenceDecl> = o
                .references
                .iter()
                .filter(|r| r.file == EXCEPT_FILE && r.body == body)
                .collect();
            mine.iter()
                .take(exprs.len())
                .map(|r| r.except_faces())
                .collect()
        }
        None => {
            let probe = Probe {
                body: body_name.clone(),
                bindings: Vec::new(),
                exprs: exprs.clone(),
            };
            let (_, results) = evaluate_probe(&mut k, &shift.src, &opts, probe)
                .map_err(|f| CliError::Io(format!("`--except`: {f}")))?;
            let mut v = Vec::new();
            for (e, res) in exprs.iter().zip(results) {
                match res {
                    Ok(ProbeValue::Faces(f)) => v.push(f),
                    Ok(ProbeValue::Edges(_)) | Ok(ProbeValue::Other(_)) => {
                        return r::usage(format!(
                            "`--except {e}`: not faces of body `{body_name}`"
                        ));
                    }
                    Err(msg) => return r::usage(format!("`--except {e}`: {msg}")),
                }
            }
            v
        }
    };
    if faces.len() != exprs.len() {
        return r::io(format!(
            "`--except {}`: not resolved in body `{body_name}`",
            exprs.join(" ")
        ));
    }
    for (e, f) in exprs.iter().zip(faces) {
        job.except.extend(f);
        job.except_text.push(e.clone());
    }
    job.except.sort_unstable();
    job.except.dedup();
    Ok(())
}

/// Load the reference file of a job (once per file) and pick its solid.
pub(crate) fn reference_shape(
    kernel: &mut OcctKernel,
    refs: &mut BTreeMap<PathBuf, Loaded>,
    model_path: &Path,
    job: &Job,
    overrides: &[(String, String)],
    reporter: &mut Reporter,
) -> CliResult<(r::Item, String)> {
    let at = match job.line {
        Some(l) => format!("{}:{l}: ", model_path.display()),
        None => String::new(),
    };
    let Some(path) = job.ref_path.clone() else {
        return r::io(format!(
            "{at}reference \"{}\": a relative file name needs the model's directory",
            job.ref_name
        ));
    };
    if !path.exists() {
        return r::io(format!(
            "{at}reference file \"{}\" not found ({})",
            job.ref_name,
            path.display()
        ));
    }
    if !refs.contains_key(&path) {
        let sel = Select {
            solid: None,
            body: job.ref_body.clone(),
        };
        let l = r::load(kernel, &path, &sel, overrides, reporter).map_err(|e| match e {
            CliError::Io(m) => CliError::Io(format!("{at}{m}")),
            o => o,
        })?;
        for w in &l.warnings {
            reporter.note(&format!("warning: {}: {w}", l.name));
        }
        refs.insert(path.clone(), l);
    }
    let l = &refs[&path];
    let name = job.ref_name.clone();
    let item = if let Some(p) = &job.product {
        let found: Vec<&r::Item> = l
            .items
            .iter()
            .filter(|i| i.product.as_deref() == Some(p.as_str()))
            .collect();
        match found.as_slice() {
            [one] => (*one).clone(),
            [] => {
                return r::io(format!(
                    "{at}\"{name}\" has no product \"{p}\"; products: {}",
                    l.items
                        .iter()
                        .filter_map(|i| i.product.clone())
                        .map(|p| format!("\"{p}\""))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            many => {
                return r::io(format!(
                    "{at}\"{name}\" has {} solids of product \"{p}\"; pick one with `solid:`",
                    many.len()
                ));
            }
        }
    } else if l.is_step() {
        let n = job.solid.unwrap_or(1);
        match l.items.iter().find(|i| i.index == n) {
            Some(i) => i.clone(),
            None => {
                return r::io(format!(
                    "{at}\"{name}\": no solid {n}; the file has {} solid{}",
                    l.total,
                    if l.total == 1 { "" } else { "s" }
                ));
            }
        }
    } else {
        one(l, "--ref-body NAME")?.clone()
    };
    let label = format!("{name} {}", item.label);
    Ok((item, label))
}

#[allow(clippy::too_many_arguments)]
pub fn run_job(
    kernel: &mut OcctKernel,
    m: &Loaded,
    model_path: &Path,
    job: Job,
    want: &Want,
    refs: &mut BTreeMap<PathBuf, Loaded>,
    overrides: &[(String, String)],
    reporter: &mut Reporter,
) -> CliResult<Outcome> {
    let (r_item, ref_label) = reference_shape(kernel, refs, model_path, &job, overrides, reporter)?;
    let rs = r::rotate(kernel, r_item.shape, &job.frame)?;
    let rs = r::translate(kernel, rs, job.move_by)?;
    let mut ri = r_item.clone();
    ri.label = ref_label.clone();
    let ref_solid = r::to_solid(kernel, &ri, rs)?;
    let mi = r::Item {
        label: job.label.clone(),
        index: 0,
        product: None,
        placed: false,
        shape: job.shape,
        body: job.body,
    };
    let model_solid = r::to_solid(kernel, &mi, job.shape)?;
    let common = match r::common_volume(kernel, job.shape, rs) {
        Ok(v) => Some(v),
        Err(e) => {
            reporter.note(&format!("warning: common volume: {e}"));
            None
        }
    };
    let summary = compare_summary(&ref_solid, &model_solid, common);
    let deflection = deflection(job.tol);
    let fm = if want.faces || want.deviation {
        Some(match_faces(
            &ref_solid,
            &model_solid,
            makeshift_reverse::group::DEFAULT_TOL,
        ))
    } else {
        None
    };
    let deviation = if want.deviation {
        let mut d = measure(kernel, job.shape, rs, job.tol, &job.except, deflection)?;
        describe(
            kernel,
            m,
            &job,
            &ref_solid,
            fm.as_ref(),
            r_item.index,
            &mut d,
        );
        Some(d)
    } else {
        None
    };
    Ok(Outcome {
        job,
        ref_label,
        ref_index: r_item.index,
        summary,
        deviation,
        faces: if want.faces { fm } else { None },
        deflection,
        ref_shape: rs,
    })
}

/// Linear mesh deflection for a tolerance: a tenth of it, within
/// 0.001..0.01 mm, so the chord error stays well below `tol`.
pub fn deflection(tol: f64) -> f64 {
    (tol / 10.0).clamp(0.001, 0.01)
}

/// Angular deflection of the comparison meshes (radians); the linear one
/// is usually the limit.
pub(crate) const ANGULAR: f64 = 0.1;

pub(crate) fn to_mesh(m: &makeshift_kernel::Mesh) -> CliResult<makeshift_reverse::Mesh> {
    makeshift_reverse::Mesh::new(
        m.positions.clone(),
        m.triangles.clone(),
        m.face_of_tri.clone(),
    )
    .map_err(|e| CliError::Io(format!("mesh: {e}")))
}

/// The two-way deviation of `model` against `reference`, with the worst
/// samples and every region's worst sample re-measured exactly.
fn measure(
    kernel: &mut OcctKernel,
    model: ShapeId,
    reference: ShapeId,
    tol: f64,
    except: &[u32],
    lin: f64,
) -> CliResult<Deviation> {
    let kfail = |e: makeshift_kernel::KernelError| CliError::Io(format!("deviation: {e}"));
    let mm = to_mesh(&kernel.mesh_with(model, lin, ANGULAR).map_err(kfail)?)?;
    let rm = to_mesh(&kernel.mesh_with(reference, lin, ANGULAR).map_err(kfail)?)?;
    let mut opts = DeviationOptions::new(tol);
    opts.except_faces = except.to_vec();
    let mut d = makeshift_reverse::deviation::deviation(&mm, &rm, &opts)
        .map_err(|e| CliError::Io(format!("deviation: {e}")))?;
    // exact distances to the other B-rep, signed as the mesh says
    let exact = |k: &OcctKernel, other: ShapeId, pts: &[[f64; 3]], signs: &[f64]| match k
        .nearest(other, pts)
    {
        Ok(v) => v
            .iter()
            .zip(signs)
            .map(|((dist, _), s)| if *s < 0.0 { -dist } else { *dist })
            .collect::<Vec<f64>>(),
        Err(_) => Vec::new(),
    };
    for (dir, other) in [
        (Direction::ModelToRef, reference),
        (Direction::RefToModel, model),
    ] {
        let st = d.stats(dir);
        let pts = d.worst_points(dir);
        let signs: Vec<f64> = st.worst.iter().map(|w| w.distance).collect();
        let ex = exact(kernel, other, &pts, &signs);
        d.refine_max(dir, &ex);
        // each region's worst sample (the max it prints)
        let idx: Vec<usize> = (0..d.clusters.len())
            .filter(|&i| d.clusters[i].direction == dir)
            .collect();
        let pts: Vec<[f64; 3]> = idx.iter().map(|&i| d.clusters[i].point).collect();
        let signs: Vec<f64> = idx.iter().map(|&i| d.clusters[i].max).collect();
        let ex = exact(kernel, other, &pts, &signs);
        for (&i, v) in idx.iter().zip(ex) {
            if v.is_finite() {
                d.clusters[i].max = v;
            }
        }
    }
    Ok(d)
}

/// Fill each region's model face name, statement line, reference face and
/// hint.
fn describe(
    kernel: &mut OcctKernel,
    m: &Loaded,
    job: &Job,
    ref_solid: &Solid,
    fm: Option<&FaceMatch>,
    ref_index: usize,
    d: &mut Deviation,
) {
    let mut faces: Vec<u32> = d.clusters.iter().map(|c| c.model_face).collect();
    faces.sort_unstable();
    faces.dedup();
    let names: BTreeMap<u32, makeshift_eval::reference::FaceName> =
        match (&m.shift, job.body, job.step) {
            (Some(ShiftModel { src, outcome }), Some(b), Some(step)) => {
                let sets: Vec<Vec<u32>> = faces.iter().map(|&f| vec![f]).collect();
                faces
                    .iter()
                    .copied()
                    .zip(makeshift_eval::reference::name_faces(
                        kernel, src, outcome, b, step, &sets,
                    ))
                    .collect()
            }
            _ => BTreeMap::new(),
        };
    for c in &mut d.clusters {
        if let Some(n) = names.get(&c.model_face) {
            let mut text = match &n.reference {
                Some(r) => format!("`{r}`"),
                None => format!("face {}", c.model_face),
            };
            for (line, t) in &n.needs {
                text.push_str(&format!(" (name it: `{}` at line {line})", t.trim_end()));
            }
            if let Some((op, line)) = n.made_by {
                let stmt = m
                    .shift
                    .as_ref()
                    .and_then(|s| s.src.lines().nth(line.saturating_sub(1) as usize))
                    .map(|l| l.trim())
                    .filter(|l| !l.is_empty())
                    .map(|l| {
                        if l.chars().count() > 60 {
                            format!("{}…", l.chars().take(59).collect::<String>())
                        } else {
                            l.to_string()
                        }
                    })
                    .unwrap_or_else(|| op.to_string());
                text.push_str(&format!(", made by `{stmt}`"));
            }
            if n.final_faces.is_empty() {
                text.push_str(", removed after the statement");
            }
            c.model_ref = Some(text);
            c.statement_line = n.made_by.map(|(_, l)| l);
        }
        c.ref_face_desc = ref_solid.faces.get(c.ref_face as usize).map(|f| {
            format!(
                "solid {ref_index} face {}, {}",
                c.ref_face,
                surface_desc(&f.surface)
            )
        });
        c.hint = fm
            .and_then(|fm| fm.hint_for_model_face(c.model_face))
            .map(|h| h.text.clone());
    }
}

/// `--heatmap OUT.3mf`: the model mesh coloured by its signed distance to
/// the reference (blue -tol, white 0, red +tol).
fn heatmap(kernel: &mut OcctKernel, o: &Outcome, path: &Path) -> CliResult<()> {
    let rs = o.ref_shape;
    let kfail = |e: makeshift_kernel::KernelError| CliError::Io(format!("heatmap: {e}"));
    let lin = o.deflection;
    let km = kernel.mesh_with(o.job.shape, lin, ANGULAR).map_err(kfail)?;
    let rm = to_mesh(&kernel.mesh_with(rs, lin, ANGULAR).map_err(kfail)?)?;
    let bvh = Bvh::new(&rm).map_err(|e| CliError::Io(format!("heatmap: {e}")))?;
    let tol = o.job.tol;
    let colors: Vec<[u8; 3]> = km
        .positions
        .iter()
        .map(|&p| {
            let d = bvh.signed_nearest(p).map_or(0.0, |n| n.distance);
            heat_color(d, tol)
        })
        .collect();
    let mut buf = Vec::new();
    makeshift_kernel::export::write_3mf_vertex_colors(
        &km,
        &format!("{} deviation", o.job.label),
        &colors,
        &mut buf,
    )
    .map_err(|e| CliError::Io(format!("{}: {e}", path.display())))?;
    std::fs::write(path, buf).map_err(|e| CliError::Io(format!("{}: {e}", path.display())))
}

/// Blue at -tol, white at 0, red at +tol.
pub fn heat_color(d: f64, tol: f64) -> [u8; 3] {
    let t = if tol > 0.0 && d.is_finite() {
        (d / tol).clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let c = |x: f64| (255.0 * x).round().clamp(0.0, 255.0) as u8;
    if t < 0.0 {
        [c(1.0 + t), c(1.0 + t), 255]
    } else {
        [255, c(1.0 - t), c(1.0 - t)]
    }
}

fn frame_line(o: &Outcome) -> String {
    let place = format!(
        "reference turned by {} then moved by {}",
        r::frame_text(&o.job.frame),
        v3c(o.job.move_by)
    );
    match o.job.line {
        Some(l) => format!(
            "  (reference statement, line {l}: {place}; compared with the body at line {l})\n"
        ),
        None => format!("  ({place})\n"),
    }
}

pub fn render_text(o: &Outcome) -> String {
    let mut out = o.summary.render_text();
    out.push_str(&frame_line(o));
    if let Some(d) = &o.deviation {
        out.push_str(&format!(
            "  meshes: linear deflection {}mm; worst samples re-measured on the B-rep\n",
            f3(o.deflection)
        ));
        if !o.job.except_text.is_empty() {
            out.push_str(&format!("  except: {}\n", o.job.except_text.join(", ")));
        }
        out.push_str(&d.render_text());
    }
    if let Some(f) = &o.faces {
        out.push_str(&f.render_text());
    }
    out
}

pub fn to_json(o: &Outcome) -> Json {
    Json::obj(vec![
        ("body", Json::str(o.job.label.clone())),
        (
            "line",
            Json::opt(o.job.line.map(|l| Json::Int(i64::from(l)))),
        ),
        ("reference", Json::str(o.job.ref_name.clone())),
        ("solid", Json::int(o.ref_index)),
        ("product", Json::opt(o.job.product.clone().map(Json::Str))),
        ("ref_frame", r::frame_json(&o.job.frame)),
        ("ref_move", Json::vec3(o.job.move_by)),
        ("tol", Json::num(o.job.tol)),
        (
            "except",
            Json::Arr(
                o.job
                    .except_text
                    .iter()
                    .map(|t| Json::str(t.clone()))
                    .collect(),
            ),
        ),
        (
            "except_faces",
            Json::Arr(
                o.job
                    .except
                    .iter()
                    .map(|&f| Json::int(f as usize))
                    .collect(),
            ),
        ),
        ("summary", o.summary.to_json()),
        (
            "deviation",
            Json::opt(o.deviation.as_ref().map(|d| {
                let mut j = d.to_json();
                if let Json::Obj(v) = &mut j {
                    v.insert(0, ("deflection".to_string(), Json::num(o.deflection)));
                }
                j
            })),
        ),
        ("faces", Json::opt(o.faces.as_ref().map(FaceMatch::to_json))),
        ("pass", Json::Bool(o.pass())),
    ])
}

/// `check --references` for one file (concept §3.6): every `reference`
/// whose file is there is compared (summary and deviation) and fails on its
/// `tol:`; a missing file is a warning. Returns (errors, warnings).
pub fn check_references(
    path: &Path,
    name: &str,
    src: &str,
    base_dir: PathBuf,
    reporter: &mut Reporter,
) -> (usize, usize) {
    let mut kernel = OcctKernel::new();
    let opts = makeshift_eval::Options {
        base_dir: Some(base_dir),
        profile_dir: crate::user_profiles(),
        ..Default::default()
    };
    let outcome = match evaluate(&mut kernel, src, &opts) {
        Ok(o) => o,
        Err(f) => {
            reporter.eval_diagnostics(name, src, &f.diagnostics);
            let e = f.diagnostics.iter().filter(|d| d.is_error()).count();
            return (e.max(1), 0);
        }
    };
    let decls = outcome.references.clone();
    let m = Loaded {
        name: name.to_string(),
        header: None,
        total: 0,
        warnings: Vec::new(),
        items: Vec::new(),
        shift: Some(ShiftModel {
            src: src.to_string(),
            outcome,
        }),
    };
    let none = Overrides {
        reference: None,
        ref_sel: Select::default(),
        frame: None,
        move_by: None,
        tol: None,
    };
    let want = Want {
        deviation: true,
        ..Default::default()
    };
    let mut refs = BTreeMap::new();
    let (mut errors, mut warnings) = (0, 0);
    let mut out = String::new();
    for (i, d) in decls.iter().enumerate() {
        let job = statement_job(i, d, &none);
        let present = d.path.as_ref().is_some_and(|p| p.exists());
        if !present {
            warnings += 1;
            reporter.note(&format!(
                "warning: {name}:{}: reference file \"{}\" not found; body `{}` not compared",
                d.line, d.file, d.body_name
            ));
            continue;
        }
        match run_job(&mut kernel, &m, path, job, &want, &mut refs, &[], reporter) {
            Ok(o) => {
                let dev = o.deviation.as_ref();
                let worst = dev.map_or(0.0, |d| {
                    d.model_to_ref.counted_max.max(d.ref_to_model.counted_max)
                });
                out.push_str(&format!(
                    "{name}:{}: `{}` vs {}: volume {} ({}), max deviation {} (tol {}mm): {}\n",
                    d.line,
                    d.body_name,
                    o.ref_label,
                    f3(o.summary.volume.model),
                    signed_delta(o.summary.volume.delta),
                    f3(worst),
                    f3(d.tol),
                    if o.pass() { "PASS" } else { "FAIL" }
                ));
                if !o.pass() {
                    errors += 1;
                    if let Some(dv) = dev {
                        for l in dv.render_text().lines() {
                            out.push_str(&format!("  {l}\n"));
                        }
                    }
                }
            }
            Err(CliError::Io(msg) | CliError::Usage(msg)) => {
                errors += 1;
                reporter.plain_error(&format!("{name}:{}: {msg}", d.line));
            }
            Err(CliError::Failed) => errors += 1,
        }
    }
    print!("{out}");
    (errors, warnings)
}

fn signed_delta(v: f64) -> String {
    let s = f3(v);
    if s.starts_with('-') || s == "0.000" {
        s
    } else {
        format!("+{s}")
    }
}
