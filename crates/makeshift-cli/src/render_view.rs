//! `makeshift render FILE --png OUT.png [--view iso|front|…] [--width W]
//! [--height H] [--body NAME] [--ghost] [--heatmap] [--highlight REF]
//! [-D name=value]...` (concept §3.13, T16): a picture of a body for
//! agents, drawn by [`makeshift_reverse::view::render_png`] (software,
//! deterministic bytes). No export is written.
//!
//! - `--ghost` draws the body's `reference` solid translucent, placed by the
//!   statement's `rotate:`/`move:` and then the rigid steps after it (spec
//!   §7.2), as the app's ghost.
//! - `--heatmap` colours the body by its signed distance to that placed
//!   reference (blue −tol, white 0, red +tol; the statement's `tol:`), as
//!   `compare --heatmap` does.
//! - `--highlight REF` draws the faces or edges a reference expression
//!   names on the finished body (resolved as `explain` does).

use std::collections::BTreeMap;
use std::path::PathBuf;

use makeshift_eval::Options;
use makeshift_eval::explain::{Kind, explain_final};
use makeshift_kernel::{Kernel, OcctKernel, ShapeId};
use makeshift_reverse::Bvh;
use makeshift_reverse::view::{ViewDir, ViewMesh, ViewOptions, render_png};

use crate::compare::{self, ANGULAR, Overrides};
use crate::reference::{self as r, CliError, CliResult, Select};
use crate::report::Reporter;

pub fn render(args: &[String], reporter: &mut Reporter) -> CliResult<bool> {
    let mut file = None::<PathBuf>;
    let mut png = None::<PathBuf>;
    let mut view = ViewDir::Iso;
    let mut width = 800u32;
    let mut height = None::<u32>;
    let mut body = None::<String>;
    let mut ghost = false;
    let mut heat = false;
    let mut highlight = None::<String>;
    let mut overrides = Vec::new();
    let mut it = args.iter();
    let side = |flag: &str, v: &str| -> CliResult<u32> {
        match v.trim().parse::<u32>() {
            Ok(n) if (16..=makeshift_reverse::view::MAX_SIDE).contains(&n) => Ok(n),
            _ => r::usage(format!(
                "`{flag}` takes 16..={} pixels, got `{v}`",
                makeshift_reverse::view::MAX_SIDE
            )),
        }
    };
    while let Some(a) = it.next() {
        match a.as_str() {
            "--png" => png = Some(PathBuf::from(r::value(&mut it, a)?)),
            "--view" => view = ViewDir::parse(&r::value(&mut it, a)?).map_err(CliError::Usage)?,
            "--width" => width = side(a, &r::value(&mut it, a)?)?,
            "--height" => height = Some(side(a, &r::value(&mut it, a)?)?),
            "--body" => body = Some(r::value(&mut it, a)?),
            "--ghost" => ghost = true,
            "--heatmap" => heat = true,
            "--highlight" => highlight = Some(r::value(&mut it, a)?),
            "-o" | "--output" | "--out-dir" | "--tolerance" => {
                return r::usage(format!(
                    "`{a}` writes exports; `--png` draws a picture only"
                ));
            }
            "-q" | "--quiet" => {}
            s => {
                if r::define(s, &mut it, &mut overrides)? {
                    continue;
                }
                if s.starts_with('-') {
                    return r::usage(format!("unknown option `{s}`"));
                }
                r::file_arg(&mut file, "render", s)?;
            }
        }
    }
    let Some(path) = file else {
        return r::usage("no input file");
    };
    let Some(png) = png else {
        return r::usage("`render --png` needs an output path");
    };
    if r::is_step(&path) {
        return r::usage("`render --png` draws a .shift file's body");
    }
    let mut kernel = OcctKernel::new();
    let sel = Select {
        solid: None,
        body: body.clone(),
    };
    let loaded = r::load(&mut kernel, &path, &sel, &overrides, reporter)?;
    let one_body = ghost || heat || highlight.is_some();
    if one_body && loaded.items.len() > 1 {
        let names: Vec<&str> = loaded.items.iter().map(|i| i.label.as_str()).collect();
        return r::usage(format!(
            "`--ghost`, `--heatmap` and `--highlight` draw one body; choose one with `--body NAME` ({})",
            names.join(", ")
        ));
    }
    let Some(shift) = &loaded.shift else {
        return r::usage("`render --png` draws a .shift file's body");
    };

    // the body (or every exported body), or for --highlight the finished
    // body the reference was resolved on
    let mut shapes: Vec<ShapeId> = loaded.items.iter().map(|i| i.shape).collect();
    let mut faces: Vec<u32> = Vec::new();
    let mut edges: Vec<u32> = Vec::new();
    if let Some(expr) = &highlight {
        let item = &loaded.items[0];
        let opts = Options {
            overrides: overrides.clone(),
            base_dir: Some(crate::base_dir(&path)),
            profile_dir: crate::user_profiles(),
            ..Default::default()
        };
        let ex = explain_final(&mut kernel, &shift.src, &opts, &item.label, expr)
            .map_err(|m| CliError::Io(format!("{}: --highlight: {m}", loaded.name)))?;
        let Ok(res) = ex.result else {
            return r::io(format!("{}: --highlight: nothing resolved", loaded.name));
        };
        shapes = vec![res.shape];
        let ids = res.elements.iter().map(|e| e.index);
        match res.kind {
            Kind::Faces => faces.extend(ids),
            Kind::Edges => edges.extend(ids),
        }
    }

    // the reference, placed as the statement says and carried by the
    // rigid steps after it
    let mut placed_ref = None::<(ShapeId, f64)>;
    if ghost || heat {
        let item = &loaded.items[0];
        let decls: Vec<(usize, &makeshift_eval::ReferenceDecl)> = shift
            .outcome
            .references
            .iter()
            .enumerate()
            .filter(|(_, d)| Some(d.body) == item.body)
            .collect();
        let Some(&(i, d)) = decls.first() else {
            return r::io(format!(
                "{}: body `{}` has no `reference` statement (--ghost, --heatmap)",
                loaded.name, item.label
            ));
        };
        if decls.len() > 1 {
            reporter.note(&format!(
                "note: body `{}` has {} `reference` statements; drawing the one at line {}",
                item.label,
                decls.len(),
                d.line
            ));
        }
        let none = Overrides {
            reference: None,
            ref_sel: Select::default(),
            frame: None,
            move_by: None,
            tol: None,
        };
        let job = compare::statement_job(i, d, &none);
        let mut refs = BTreeMap::new();
        let (r_item, _) =
            compare::reference_shape(&mut kernel, &mut refs, &path, &job, &overrides, reporter)?;
        let mut s = r::rotate(&mut kernel, r_item.shape, &job.frame)?;
        s = r::translate(&mut kernel, s, job.move_by)?;
        for t in d.carried() {
            s = kernel
                .transform(s, t)
                .map_err(|e| CliError::Io(format!("placing the reference: {e}")))?
                .shape;
        }
        for a in &d.after {
            if let makeshift_eval::AfterStep::Other { op, line } = a
                && matches!(*op, "scale" | "mirror")
            {
                reporter.note(&format!(
                    "note: the reference doesn't follow `{op}` (line {line})"
                ));
            }
        }
        placed_ref = Some((s, job.tol));
    }

    let kfail = |e: makeshift_kernel::KernelError| CliError::Io(format!("--png: {e}"));
    let mut vm = ViewMesh::default();
    let mut diag = 0.0f64;
    for &s in &shapes {
        let (lo, hi) = kernel.bbox(s).map_err(kfail)?;
        diag = diag.max(
            ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt(),
        );
    }
    let lin = (diag / 1000.0).clamp(0.01, 0.2);
    for &s in &shapes {
        let m = kernel.mesh_with(s, lin, 0.2).map_err(kfail)?;
        let base = vm.positions.len() as u32;
        vm.positions.extend_from_slice(&m.positions);
        vm.triangles.extend(
            m.triangles
                .iter()
                .map(|t| [t[0] + base, t[1] + base, t[2] + base]),
        );
        vm.highlight_tris
            .extend(m.face_of_tri.iter().map(|f| faces.contains(f)));
    }
    if faces.is_empty() {
        vm.highlight_tris.clear();
    }
    let mut tol = ViewOptions::default().tol;
    let mut ghost_mesh = None;
    if let Some((rs, t)) = placed_ref {
        tol = t;
        if heat {
            let lin_ref = compare::deflection(t);
            let rm = compare::to_mesh(&kernel.mesh_with(rs, lin_ref, ANGULAR).map_err(kfail)?)?;
            let bvh = Bvh::new(&rm).map_err(|e| CliError::Io(format!("--heatmap: {e}")))?;
            // values are per vertex: split long triangles (a plane is two)
            // so a colour doesn't smear across a whole face
            refine(&mut vm, diag / REFINE_DIVISIONS);
            vm.vertex_values = Some(
                vm.positions
                    .iter()
                    .map(|&p| bvh.signed_nearest(p).map_or(0.0, |n| n.distance))
                    .collect(),
            );
        }
        if ghost {
            let g = kernel.mesh_with(rs, lin, 0.2).map_err(kfail)?;
            ghost_mesh = Some(ViewMesh {
                positions: g.positions,
                triangles: g.triangles,
                vertex_values: None,
                highlight_tris: Vec::new(),
            });
        }
    }
    if !edges.is_empty() {
        let w = (diag * 0.004).max(0.05);
        let lines = kernel.edge_polylines(shapes[0], lin, 0.2).map_err(kfail)?;
        let had = vm.triangles.len();
        if vm.highlight_tris.is_empty() {
            vm.highlight_tris = vec![false; had];
        }
        for &e in &edges {
            if let Some(pl) = lines.get(e as usize) {
                for seg in pl.windows(2) {
                    crate::explain::tube(&mut vm, seg[0], seg[1], w);
                }
            }
        }
        if let Some(v) = &mut vm.vertex_values {
            v.resize(vm.positions.len(), 0.0);
        }
    }
    let opts = ViewOptions {
        width,
        height: height.unwrap_or((width * 3 / 4).max(16)),
        view,
        tol,
        ..Default::default()
    };
    let bytes = render_png(&vm, ghost_mesh.as_ref(), &opts)
        .map_err(|e| CliError::Io(format!("--png: {e}")))?;
    std::fs::write(&png, bytes).map_err(|e| CliError::Io(format!("{}: {e}", png.display())))?;
    let what: Vec<&str> = loaded.items.iter().map(|i| i.label.as_str()).collect();
    reporter.note(&format!(
        "wrote {} ({}; {}x{}, {} view{}{}{})",
        png.display(),
        what.join(", "),
        opts.width,
        opts.height,
        format!("{view:?}").to_lowercase(),
        if ghost { ", ghost" } else { "" },
        if heat {
            format!(", heatmap +-{}mm", makeshift_reverse::fmt::f3(tol))
        } else {
            String::new()
        },
        match &highlight {
            Some(h) => format!(
                ", highlight `{h}`: {} faces, {} edges",
                faces.len(),
                edges.len()
            ),
            None => String::new(),
        }
    ));
    Ok(true)
}

/// `--heatmap` splits triangle edges longer than the body's diagonal over
/// this.
const REFINE_DIVISIONS: f64 = 150.0;
/// At most this many split passes, and triangles.
const REFINE_PASSES: usize = 8;
const REFINE_MAX_TRIS: usize = 2_000_000;

/// Split every edge longer than `target` at its midpoint, conformingly
/// (a triangle splits into 2, 3 or 4 by how many of its edges split), until
/// none is or a cap is reached. Midpoints are shared through an ordered map,
/// so the result is deterministic. Highlight flags follow their triangles.
fn refine(vm: &mut ViewMesh, target: f64) {
    if !(target.is_finite() && target > 0.0) {
        return;
    }
    let t2 = target * target;
    let len2 = |p: [f64; 3], q: [f64; 3]| {
        (p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)
    };
    for _ in 0..REFINE_PASSES {
        let mut mids: BTreeMap<(u32, u32), u32> = BTreeMap::new();
        for t in &vm.triangles {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                let key = (a.min(b), a.max(b));
                if !mids.contains_key(&key)
                    && len2(vm.positions[a as usize], vm.positions[b as usize]) > t2
                {
                    mids.insert(key, u32::MAX);
                }
            }
        }
        if mids.is_empty() || vm.triangles.len() * 4 > REFINE_MAX_TRIS {
            return;
        }
        for (&(a, b), m) in mids.iter_mut() {
            let (p, q) = (vm.positions[a as usize], vm.positions[b as usize]);
            *m = vm.positions.len() as u32;
            vm.positions.push([
                (p[0] + q[0]) / 2.0,
                (p[1] + q[1]) / 2.0,
                (p[2] + q[2]) / 2.0,
            ]);
        }
        let flags = !vm.highlight_tris.is_empty();
        let mut tris = Vec::with_capacity(vm.triangles.len() * 2);
        let mut hl = Vec::new();
        for (i, t) in vm.triangles.iter().enumerate() {
            let mid = |k: usize| {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                mids.get(&(a.min(b), a.max(b))).copied()
            };
            let m = [mid(0), mid(1), mid(2)];
            let before = tris.len();
            match m {
                [None, None, None] => tris.push(*t),
                [Some(x), Some(y), Some(z)] => {
                    tris.push([t[0], x, z]);
                    tris.push([x, t[1], y]);
                    tris.push([z, y, t[2]]);
                    tris.push([x, y, z]);
                }
                _ => {
                    // rotate so that edge 0 (t[r], t[r+1]) is split and,
                    // with two splits, edge 1 is the other one
                    let r = (0..3)
                        .find(|&r| m[r].is_some() && (m[(r + 2) % 3].is_none()))
                        .unwrap_or(0);
                    let (a, b, c) = (t[r], t[(r + 1) % 3], t[(r + 2) % 3]);
                    let (m0, m1) = (m[r], m[(r + 1) % 3]);
                    match (m0, m1) {
                        (Some(x), None) => {
                            tris.push([a, x, c]);
                            tris.push([x, b, c]);
                        }
                        (Some(x), Some(y)) => {
                            tris.push([a, x, c]);
                            tris.push([x, b, y]);
                            tris.push([x, y, c]);
                        }
                        _ => tris.push(*t),
                    }
                }
            }
            if flags {
                let f = vm.highlight_tris.get(i).copied().unwrap_or(false);
                hl.extend(std::iter::repeat_n(f, tris.len() - before));
            }
        }
        vm.triangles = tris;
        if flags {
            vm.highlight_tris = hl;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refine_splits_long_edges_conformingly() {
        let mut vm = ViewMesh {
            positions: vec![
                [0.0, 0.0, 0.0],
                [10.0, 0.0, 0.0],
                [10.0, 10.0, 0.0],
                [0.0, 10.0, 0.0],
            ],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
            vertex_values: None,
            highlight_tris: vec![true, false],
        };
        refine(&mut vm, 3.0);
        assert_eq!(vm.highlight_tris.len(), vm.triangles.len());
        // every edge is short, and the area is kept
        let mut area = 0.0;
        for t in &vm.triangles {
            let p = t.map(|i| vm.positions[i as usize]);
            for k in 0..3 {
                let (a, b) = (p[k], p[(k + 1) % 3]);
                assert!(((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt() <= 3.0);
            }
            area += ((p[1][0] - p[0][0]) * (p[2][1] - p[0][1])
                - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]))
                .abs()
                / 2.0;
        }
        assert!((area - 100.0).abs() < 1e-9);
        let lit = vm.highlight_tris.iter().filter(|f| **f).count();
        assert_eq!(lit * 2, vm.triangles.len());
    }
}
