//! `makeshift align MODEL.shift [--body NAME] [--ref REF [--solid N]]
//! [--json] [--apply ID] [-D name=value]...`
//!
//! Concept `docs/design/reverse-engineering.md` §3.7 (T6): the `rotate:` and
//! `move:` that lay a reference onto the body at its `reference` statement.
//! Initial guesses come from the principal axes of both solids
//! (`Kernel::inertia`, 24 axis permutations and signs), from the
//! statement's current pose and from `inspect`'s frame proposals (each
//! with the 24 axis maps); then iterative closest point on samples of the
//! reference's mesh against the body's mesh
//! ([`makeshift_reverse::align::fit_rigid`]), snapped to round values
//! within the fit's noise ([`makeshift_reverse::align::snap_pose`]).
//!
//! The result is a verified rewrite of the statement (`align@LINE`): the
//! deviation (the largest distance both ways, outside `except:`, as
//! `compare --deviation` measures it) with the new pose must not be worse
//! than with the current one. A mirrored fit (determinant -1) is reported
//! and never offered. Without a statement (`--ref`), the pose is printed
//! as `compare` flags and as a `reference` statement to paste.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use makeshift_eval::reference::{PoseRewrite, pose_rewrite};
use makeshift_eval::{Options, ReferenceDecl, evaluate};
use makeshift_kernel::{Kernel, OcctKernel, ShapeId};
use makeshift_reverse::align::{
    AlignOptions, AlignResult, Guess, Pose, Snapped, fit_rigid, inertia_guesses, snap_pose,
};
use makeshift_reverse::fmt::{f3, r3};
use makeshift_reverse::{Bvh, Frame, Json, propose_frames_solids, sample_surface};

use crate::compare::{self, Job, Overrides, Want};
use crate::reference::{self as r, CliError, CliResult, Loaded, Select};
use crate::report::Reporter;

/// Reference samples fitted (vertices plus area samples, capped).
const SAMPLES: usize = 20_000;
/// Points the snapping residual is measured on.
const SNAP_POINTS: usize = 4000;
/// Frame proposals used as guesses.
const FRAME_GUESSES: usize = 3;

/// One alignment: a statement (or the `--ref` job) and what it gave.
struct Aligned {
    job: Job,
    ref_label: String,
    fit: AlignResult,
    snapped: Option<Snapped>,
    /// Deviation max before and after (mm), both ways, outside `except:`.
    before: Option<f64>,
    after: Option<f64>,
    /// The rewrite, when there is a statement, the fit is proper, the pose
    /// changes and the deviation isn't worse.
    rewrite: Option<(String, PoseRewrite)>,
    /// Why there is no rewrite.
    why_not: Option<String>,
    /// The fit was refined on this many samples near the body.
    trimmed: Option<usize>,
    /// Median distance of the fitted pose's samples (mm).
    median: Option<f64>,
}

impl Aligned {
    fn verified(&self) -> bool {
        matches!((self.before, self.after), (Some(b), Some(a)) if a <= b + 1e-6)
    }
}

pub fn align(args: &[String], reporter: &mut Reporter) -> CliResult<bool> {
    let mut model = None::<PathBuf>;
    let mut body = None::<String>;
    let mut reference = None::<PathBuf>;
    let mut ref_sel = Select::default();
    let mut json = false;
    let mut apply = None::<String>;
    let mut overrides = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--body" => body = Some(r::value(&mut it, a)?),
            "--ref" => reference = Some(PathBuf::from(r::value(&mut it, a)?)),
            "--solid" => ref_sel.solid = Some(r::parse_index(a, &r::value(&mut it, a)?)?),
            "--ref-body" => ref_sel.body = Some(r::value(&mut it, a)?),
            "--json" => json = true,
            "--apply" => apply = Some(r::value(&mut it, a)?),
            s => {
                if r::define(s, &mut it, &mut overrides)? {
                    continue;
                }
                if s.starts_with('-') {
                    return r::usage(format!("unknown option `{s}`"));
                }
                r::file_arg(&mut model, "align", s)?;
            }
        }
    }
    let Some(model_path) = model else {
        return r::usage("no model file");
    };
    if r::is_step(&model_path) {
        return r::usage(
            "`align` places a reference onto a .shift model; give the model first and the STEP file with `--ref` or a `reference` statement",
        );
    }
    let apply_line = match &apply {
        Some(id) => Some(
            id.strip_prefix("align@")
                .and_then(|l| l.parse::<u32>().ok())
                .ok_or_else(|| {
                    CliError::Usage(format!("`--apply` takes an id `align@LINE`, got `{id}`"))
                })?,
        ),
        None => None,
    };
    let mut kernel = OcctKernel::new();
    let sel = Select {
        solid: None,
        body: body.clone(),
    };
    let m = r::load(&mut kernel, &model_path, &sel, &overrides, reporter)?;
    let Some(shift) = &m.shift else {
        return r::io("the model is not a .shift file");
    };
    let decls: Vec<(usize, ReferenceDecl)> = shift
        .outcome
        .references
        .iter()
        .cloned()
        .enumerate()
        .filter(|(_, d)| body.as_ref().is_none_or(|b| *b == d.body_name))
        .filter(|(_, d)| apply_line.is_none_or(|l| l == d.line))
        .collect();
    let given = Overrides {
        reference: reference.clone(),
        ref_sel: ref_sel.clone(),
        frame: None,
        move_by: None,
        tol: None,
    };
    let jobs: Vec<Job> = if !decls.is_empty() {
        decls
            .iter()
            .map(|(i, d)| compare::statement_job(*i, d, &given))
            .collect()
    } else if let Some(line) = apply_line {
        return r::io(format!(
            "{}: no `reference` statement at line {line}",
            model_path.display()
        ));
    } else {
        let Some(ref_path) = &reference else {
            return r::usage(match &body {
                Some(b) => format!(
                    "body `{b}` has no `reference` statement; give the reference with `--ref REF.step`"
                ),
                None => "the model has no `reference` statement; give the reference with `--ref REF.step` (and `--body NAME`)".to_string(),
            });
        };
        let item = compare::one(&m, "--body NAME")?;
        let step = item.body.and_then(|b| {
            shift
                .outcome
                .bodies
                .get(b)
                .and_then(|b| b.timeline.steps.len().checked_sub(1))
        });
        vec![Job {
            label: item.label.clone(),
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
            frame: Frame::identity(),
            move_by: [0.0; 3],
            tol: makeshift_eval::reference::DEFAULT_TOL,
            except: Vec::new(),
            except_text: Vec::new(),
        }]
    };
    let mut refs: BTreeMap<PathBuf, Loaded> = BTreeMap::new();
    let mut out = Vec::new();
    for job in jobs {
        out.push(align_job(
            &mut kernel,
            &m,
            &model_path,
            job,
            &mut refs,
            &overrides,
            reporter,
        )?);
    }
    if let Some(id) = &apply {
        let Some(a) = out.first() else {
            return r::io(format!("{}: nothing to align", model_path.display()));
        };
        let Some((_, rw)) = &a.rewrite else {
            return r::io(format!(
                "{}: `{id}` is not offered: {}",
                model_path.display(),
                a.why_not.clone().unwrap_or_default()
            ));
        };
        std::fs::write(&model_path, &rw.text)
            .map_err(|e| CliError::Io(format!("{}: {e}", model_path.display())))?;
        reporter.note(&format!(
            "{}: applied {id} ({})",
            model_path.display(),
            title(a)
        ));
        return Ok(true);
    }
    let ok = out.iter().all(|a| !a.fit.mirrored && a.why_not.is_none());
    if json {
        let j = Json::obj(vec![
            ("schema", Json::str("makeshift.align/1")),
            ("model", Json::str(m.name.clone())),
            (
                "alignments",
                Json::Arr(out.iter().map(|a| to_json(&m.name, a)).collect()),
            ),
        ]);
        print!("{}", j.render());
    } else {
        for (i, a) in out.iter().enumerate() {
            if i > 0 {
                println!();
            }
            print!("{}", render_text(&m.name, a));
        }
        let ids: Vec<&str> = out
            .iter()
            .filter_map(|a| a.rewrite.as_ref().map(|(id, _)| id.as_str()))
            .collect();
        if let Some(id) = ids.first() {
            reporter.note(&format!(
                "{}: {} alignment(s); apply one with `makeshift align {} --apply {id}`",
                m.name,
                ids.len(),
                m.name
            ));
        }
    }
    Ok(ok)
}

#[allow(clippy::too_many_arguments)]
fn align_job(
    kernel: &mut OcctKernel,
    m: &Loaded,
    model_path: &Path,
    job: Job,
    refs: &mut BTreeMap<PathBuf, Loaded>,
    overrides: &[(String, String)],
    reporter: &mut Reporter,
) -> CliResult<Aligned> {
    let (r_item, ref_label) =
        compare::reference_shape(kernel, refs, model_path, &job, overrides, reporter)?;
    let raw = r_item.shape;
    let lin = compare::deflection(job.tol);
    let kfail = |e: makeshift_kernel::KernelError| CliError::Io(format!("align: {e}"));
    let rm = compare::to_mesh(
        &kernel
            .mesh_with(raw, lin, compare::ANGULAR)
            .map_err(kfail)?,
    )?;
    let mm = compare::to_mesh(
        &kernel
            .mesh_with(job.shape, lin, compare::ANGULAR)
            .map_err(kfail)?,
    )?;
    let bvh = Bvh::new(&mm).map_err(|e| CliError::Io(format!("align: {e}")))?;
    let points: Vec<[f64; 3]> = sample_surface(&rm, SAMPLES)
        .map_err(|e| CliError::Io(format!("align: {e}")))?
        .samples
        .iter()
        .map(|s| s.point)
        .collect();
    let guesses = guesses(kernel, &r_item, raw, job.shape, &job)?;
    let fit = fit_rigid(&points, &bvh, &guesses, &AlignOptions::default())
        .map_err(|e| CliError::Io(format!("align: {e}")))?;
    let mut a = Aligned {
        job,
        ref_label,
        fit,
        snapped: None,
        before: None,
        after: None,
        rewrite: None,
        why_not: None,
        trimmed: None,
        median: None,
    };
    if a.fit.mirrored {
        a.why_not = Some("the reference is a mirror image of the body".into());
        return Ok(a);
    }
    // Trimmed refinement: where the body departs from the reference (a
    // re-modelled fillet, a moved pocket), those samples pull a least
    // squares fit off; refit on the samples within three medians.
    let med = median_distance(&points, &bvh, &a.fit.pose);
    let thr = (3.0 * med).max(2.0 * lin);
    let inliers: Vec<[f64; 3]> = points
        .iter()
        .copied()
        .filter(|&p| {
            bvh.nearest(a.fit.pose.apply(p))
                .is_some_and(|n| n.distance <= thr)
        })
        .collect();
    if inliers.len() >= 100 && inliers.len() < points.len() {
        let opts = AlignOptions {
            coarse_iterations: 0,
            ..AlignOptions::default()
        };
        if let Ok(f) = fit_rigid(&inliers, &bvh, &[Guess::proper(a.fit.pose)], &opts)
            && f.rms <= a.fit.rms
        {
            a.trimmed = Some(inliers.len());
            a.fit.pose = f.pose;
            a.fit.frame = f.frame;
            a.fit.translation = f.translation;
            a.fit.rms = f.rms;
            a.fit.max = f.max;
        }
    }
    // Snap on the median distance (robust against the same departures):
    // the roundest pose within twice the fit's median plus the mesh
    // deflection.
    let snap_pts = pick(&points, SNAP_POINTS);
    let fit_median = median_distance(&snap_pts, &bvh, &a.fit.pose);
    a.median = Some(fit_median);
    let noise = 2.0 * fit_median + lin;
    let mut snapped = snap_pose(&a.fit.pose, noise, |p: &Pose| {
        median_distance(&snap_pts, &bvh, p)
    });
    // what is written: three decimals
    snapped.frame = Frame {
        rx: r3(snapped.frame.rx),
        ry: r3(snapped.frame.ry),
        rz: r3(snapped.frame.rz),
    };
    snapped.translation = snapped.translation.map(r3);
    snapped.pose = Pose::from_frame(snapped.frame, snapped.translation);
    snapped.residual = median_distance(&snap_pts, &bvh, &snapped.pose);
    // verify: the deviation with the new pose against the current one
    let want = Want {
        deviation: true,
        ..Default::default()
    };
    let mut measure = |frame: Frame, move_by: [f64; 3], k: &mut OcctKernel| {
        let mut j = a.job.clone();
        j.frame = frame;
        j.move_by = move_by;
        compare::run_job(k, m, model_path, j, &want, refs, overrides, reporter).map(|o| {
            o.deviation.map_or(f64::INFINITY, |d| {
                d.model_to_ref.counted_max.max(d.ref_to_model.counted_max)
            })
        })
    };
    let before = measure(a.job.frame, a.job.move_by, kernel)?;
    let unchanged = same_pose(&snapped.frame, snapped.translation, &a.job);
    let after = if unchanged {
        before
    } else {
        measure(snapped.frame, snapped.translation, kernel)?
    };
    a.before = Some(before);
    a.after = Some(after);
    a.snapped = Some(snapped.clone());
    if unchanged {
        a.why_not = None;
        return Ok(a);
    }
    if after > before + 1e-6 {
        a.why_not = Some(format!(
            "the fitted pose deviates more ({} mm) than the current one ({} mm)",
            f3(after),
            f3(before)
        ));
        return Ok(a);
    }
    let (Some(decl), Some(shift)) = (a.job.decl, &m.shift) else {
        return Ok(a);
    };
    let d = &shift.outcome.references[decl];
    let rot = (!is_zero3([snapped.frame.rx, snapped.frame.ry, snapped.frame.rz]))
        .then(|| r::frame_text(&snapped.frame));
    let mv = (!is_zero3(snapped.translation)).then(|| move_text(snapped.translation));
    let rw = pose_rewrite(&shift.src, d.range, rot.as_deref(), mv.as_deref())
        .map_err(|e| CliError::Io(format!("{}:{}: {e}", m.name, d.line)))?;
    // the rewrite must evaluate and give the statement that pose
    match check_rewrite(model_path, &rw.text, overrides, d, &snapped) {
        Ok(()) => a.rewrite = Some((format!("align@{}", d.line), rw)),
        Err(e) => a.why_not = Some(e),
    }
    Ok(a)
}

/// Guesses: principal axes of both solids (24 axis maps, and mirrored),
/// the current pose, and the best frame proposals for the reference, each
/// followed by the 24 axis maps with centres matched.
fn guesses(
    kernel: &mut OcctKernel,
    r_item: &r::Item,
    raw: ShapeId,
    model: ShapeId,
    job: &Job,
) -> CliResult<Vec<Guess>> {
    let kfail = |e: makeshift_kernel::KernelError| CliError::Io(format!("align: {e}"));
    let ri = kernel.inertia(raw).map_err(kfail)?;
    let mi = kernel.inertia(model).map_err(kfail)?;
    let mut out = vec![Guess::proper(Pose::from_frame(job.frame, job.move_by))];
    out.extend(inertia_guesses(
        ri.center,
        r::principal_axes(&ri),
        mi.center,
        r::principal_axes(&mi),
    ));
    let solid = r::to_solid(kernel, r_item, raw)?;
    for cand in propose_frames_solids(std::slice::from_ref(&solid))
        .iter()
        .take(FRAME_GUESSES)
    {
        let f = cand.frame.matrix();
        for p in signed_permutations() {
            let rot = mat_mul(&p, &f);
            let rc = mat_vec(&rot, ri.center);
            out.push(Guess::proper(Pose {
                rotation: rot,
                translation: [
                    mi.center[0] - rc[0],
                    mi.center[1] - rc[1],
                    mi.center[2] - rc[2],
                ],
            }));
        }
    }
    Ok(out)
}

/// The 24 proper rotations that permute the axes with signs.
fn signed_permutations() -> Vec<[[f64; 3]; 3]> {
    let perms = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    let mut out = Vec::new();
    for p in perms {
        for signs in 0..8u32 {
            let mut m = [[0.0; 3]; 3];
            for (row, &col) in p.iter().enumerate() {
                m[row][col] = if signs & (1 << row) != 0 { -1.0 } else { 1.0 };
            }
            if det(&m) > 0.0 {
                out.push(m);
            }
        }
    }
    out
}

fn det(m: &[[f64; 3]; 3]) -> f64 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

fn mat_mul(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut m = [[0.0; 3]; 3];
    for (i, row) in m.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    m
}

fn mat_vec(a: &[[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| (0..3).map(|k| a[i][k] * v[k]).sum())
}

/// Median distance of `pose(pts)` to the target (mm).
fn median_distance(pts: &[[f64; 3]], target: &Bvh, pose: &Pose) -> f64 {
    let mut d: Vec<f64> = pts
        .iter()
        .filter_map(|&p| target.nearest(pose.apply(p)).map(|n| n.distance))
        .collect();
    if d.is_empty() {
        return f64::INFINITY;
    }
    d.sort_by(f64::total_cmp);
    d[d.len() / 2]
}

/// `k` evenly spread points.
fn pick(src: &[[f64; 3]], k: usize) -> Vec<[f64; 3]> {
    if src.len() <= k {
        return src.to_vec();
    }
    (0..k).map(|i| src[i * src.len() / k]).collect()
}

fn is_zero3(v: [f64; 3]) -> bool {
    v.iter().all(|x| r3(*x) == 0.0)
}

fn same_pose(f: &Frame, t: [f64; 3], job: &Job) -> bool {
    let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
    close(f.rx, job.frame.rx)
        && close(f.ry, job.frame.ry)
        && close(f.rz, job.frame.rz)
        && (0..3).all(|i| close(t[i], job.move_by[i]))
}

/// A number at up to three decimals, trailing zeros dropped, never `-0`.
fn num(v: f64) -> String {
    let s = f3(v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() {
        "0".into()
    } else {
        s.to_string()
    }
}

/// `(5, -3, 2.5)` (mm).
fn move_text(t: [f64; 3]) -> String {
    format!("({}, {}, {})", num(t[0]), num(t[1]), num(t[2]))
}

fn flags(f: &Frame, t: [f64; 3]) -> String {
    format!(
        "--ref-frame {},{},{} --ref-move {},{},{}",
        num(f.rx),
        num(f.ry),
        num(f.rz),
        num(t[0]),
        num(t[1]),
        num(t[2])
    )
}

/// The `reference` statement to paste when the body has none.
fn statement(job: &Job, f: &Frame, t: [f64; 3]) -> String {
    let mut s = format!("reference \"{}\"", job.ref_name);
    if let Some(n) = job.solid {
        s.push_str(&format!(" solid: {n}"));
    }
    if !is_zero3([f.rx, f.ry, f.rz]) {
        s.push_str(&format!(" rotate: {}", r::frame_text(f)));
    }
    if !is_zero3(t) {
        s.push_str(&format!(" move: {}", move_text(t)));
    }
    s
}

/// Evaluate the rewritten source; the statement (the same one among the
/// body's statements) must have the snapped pose.
fn check_rewrite(
    model_path: &Path,
    text: &str,
    overrides: &[(String, String)],
    d: &ReferenceDecl,
    s: &Snapped,
) -> Result<(), String> {
    let opts = Options {
        overrides: overrides.to_vec(),
        base_dir: Some(crate::base_dir(model_path)),
        profile_dir: crate::user_profiles(),
        ..Default::default()
    };
    let mut k = OcctKernel::new();
    let o = evaluate(&mut k, text, &opts).map_err(|f| {
        format!(
            "the rewrite doesn't evaluate: {}",
            f.diagnostics
                .iter()
                .find(|d| d.is_error())
                .map(|d| d.message.clone())
                .unwrap_or_default()
        )
    })?;
    let mine: Vec<&ReferenceDecl> = o.references.iter().filter(|x| x.body == d.body).collect();
    // the statement keeps its place among the body's statements
    let found = mine
        .iter()
        .find(|x| x.file == d.file && x.line >= d.line.saturating_sub(2) && x.line <= d.line + 2)
        .ok_or("the rewritten statement is gone")?;
    let deg = |v: f64| v.to_degrees();
    let ok = (deg(found.rotate[0]) - s.frame.rx).abs() < 1e-6
        && (deg(found.rotate[1]) - s.frame.ry).abs() < 1e-6
        && (deg(found.rotate[2]) - s.frame.rz).abs() < 1e-6
        && (0..3).all(|i| (found.move_by[i] - s.translation[i]).abs() < 1e-6);
    if ok {
        Ok(())
    } else {
        Err("the rewritten statement doesn't evaluate to the fitted pose".into())
    }
}

fn title(a: &Aligned) -> String {
    match &a.snapped {
        Some(s) => format!(
            "place the reference by rotate: {} move: {}",
            r::frame_text(&s.frame),
            move_text(s.translation)
        ),
        None => "place the reference".into(),
    }
}

fn steps_text(s: &Snapped) -> String {
    match (s.angle_step, s.offset_step) {
        (Some(a), Some(o)) => format!(
            "snapped to {}deg and {}mm steps, within the noise: the median may grow to twice the fit's plus the mesh deflection",
            num(a),
            num(o)
        ),
        _ => "not snapped: nothing round is within the fit's noise".into(),
    }
}

fn render_text(model: &str, a: &Aligned) -> String {
    let j = &a.job;
    let mut out = format!("{}: `{}` vs {}", model, j.label, a.ref_label);
    match j.line {
        Some(l) => out.push_str(&format!(" (reference statement, line {l})\n")),
        None => out.push_str(" (no reference statement)\n"),
    }
    let f = &a.fit;
    if f.mirrored {
        out.push_str(&format!(
            "  MIRRORED: the reference is a mirror image of the body (the best map has determinant -1: rms {}mm mirrored vs {}mm for the best rotation); not applied\n",
            f3(f.mirrored_rms.unwrap_or(f64::NAN)),
            f3(f.rms)
        ));
        return out;
    }
    out.push_str(&format!(
        "  current  rotate: {}  move: {}\n",
        r::frame_text(&j.frame),
        move_text(j.move_by)
    ));
    out.push_str(&format!(
        "  fit      rotate: {}  move: {}  rms {}mm  median {}mm  max {}mm  ({} points{}{})\n",
        r::frame_text(&f.frame),
        move_text(f.translation),
        f3(f.rms),
        f3(a.median.unwrap_or(f64::NAN)),
        f3(f.max),
        f.points,
        match a.trimmed {
            Some(n) => format!(", refined on the {n} samples near the body"),
            None => String::new(),
        },
        match f.guess {
            Some(g) => format!(", from guess {g}"),
            None => ", from the identity".into(),
        }
    ));
    if let Some(s) = &a.snapped {
        out.push_str(&format!(
            "  snapped  rotate: {}  move: {}  median {}mm  ({})\n",
            r::frame_text(&s.frame),
            move_text(s.translation),
            f3(s.residual),
            steps_text(s)
        ));
    }
    if let (Some(b), Some(af)) = (a.before, a.after) {
        out.push_str(&format!(
            "  deviation max (both ways, outside except:, tol {}mm): {}mm with the new pose, {}mm with the current one\n",
            num(j.tol),
            f3(af),
            f3(b)
        ));
    }
    if let Some(s) = &a.snapped
        && same_pose(&s.frame, s.translation, j)
        && j.line.is_some()
    {
        out.push_str("  the statement's pose is already the best fit\n");
    }
    if let Some(w) = &a.why_not {
        out.push_str(&format!("  not offered: {w}\n"));
    }
    if let Some((id, rw)) = &a.rewrite {
        out.push_str(&format!("  [{id}] {}\n", title(a)));
        for l in rw.code.lines() {
            out.push_str(&format!("      │ {l}\n"));
        }
    }
    if j.line.is_none()
        && let Some(s) = &a.snapped
    {
        out.push_str(&format!(
            "  flags:     {}\n  statement: {}\n",
            flags(&s.frame, s.translation),
            statement(j, &s.frame, s.translation)
        ));
    }
    out
}

fn to_json(_model: &str, a: &Aligned) -> Json {
    let j = &a.job;
    let pose = |f: &Frame, t: [f64; 3]| {
        Json::obj(vec![("rotate", r::frame_json(f)), ("move", Json::vec3(t))])
    };
    Json::obj(vec![
        ("body", Json::str(j.label.clone())),
        ("line", Json::opt(j.line.map(|l| Json::Int(i64::from(l))))),
        ("reference", Json::str(j.ref_name.clone())),
        ("ref_label", Json::str(a.ref_label.clone())),
        ("tol", Json::num(j.tol)),
        ("current", pose(&j.frame, j.move_by)),
        ("mirrored", Json::Bool(a.fit.mirrored)),
        ("fit", a.fit.to_json()),
        ("fit_median", Json::opt(a.median.map(|m| Json::Num(m, 6)))),
        ("trimmed", Json::opt(a.trimmed.map(Json::int))),
        (
            "snapped",
            Json::opt(a.snapped.as_ref().map(Snapped::to_json)),
        ),
        (
            "deviation",
            Json::obj(vec![
                ("metric", Json::str("max")),
                ("current", Json::opt(a.before.map(Json::num))),
                ("new", Json::opt(a.after.map(Json::num))),
                ("verified", Json::Bool(a.verified())),
            ]),
        ),
        (
            "rewrite",
            Json::opt(a.rewrite.as_ref().map(|(id, rw)| {
                Json::obj(vec![
                    ("id", Json::str(id.clone())),
                    ("title", Json::str(title(a))),
                    ("code", Json::str(rw.code.clone())),
                    (
                        "edits",
                        Json::Arr(
                            rw.edits
                                .iter()
                                .map(|e| {
                                    Json::obj(vec![
                                        ("from", Json::int(u32::from(e.range.start()) as usize)),
                                        ("to", Json::int(u32::from(e.range.end()) as usize)),
                                        ("insert", Json::str(e.insert.clone())),
                                    ])
                                })
                                .collect(),
                        ),
                    ),
                ])
            })),
        ),
        ("why_not", Json::opt(a.why_not.clone().map(Json::Str))),
        (
            "flags",
            Json::opt(
                a.snapped
                    .as_ref()
                    .filter(|_| j.line.is_none())
                    .map(|s| Json::str(flags(&s.frame, s.translation))),
            ),
        ),
        (
            "statement",
            Json::opt(
                a.snapped
                    .as_ref()
                    .filter(|_| j.line.is_none())
                    .map(|s| Json::str(statement(j, &s.frame, s.translation))),
            ),
        ),
    ])
}
