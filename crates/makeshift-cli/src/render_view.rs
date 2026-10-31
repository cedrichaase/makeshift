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
use makeshift_eval::reverse;
use makeshift_kernel::{Kernel, OcctKernel, ShapeId};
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
        s = reverse::carry(&mut kernel, s, d)
            .map_err(|e| CliError::Io(format!("placing the reference: {e}")))?;
        for (op, line) in reverse::not_followed(d) {
            reporter.note(&format!(
                "note: the reference doesn't follow `{op}` (line {line})"
            ));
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
            let rm = kernel.mesh_with(rs, lin_ref, ANGULAR).map_err(kfail)?;
            // values are per vertex: split long triangles (a plane is two)
            // so a colour doesn't smear across a whole face
            reverse::refine(
                &mut vm.positions,
                &mut vm.triangles,
                &mut vm.highlight_tris,
                diag / reverse::REFINE_DIVISIONS,
                REFINE_MAX_TRIS,
            );
            vm.vertex_values = Some(
                reverse::vertex_deviation(&rm, &vm.positions)
                    .map_err(|e| CliError::Io(format!("--heatmap: {e}")))?,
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

/// At most this many triangles after `--heatmap`'s refinement.
const REFINE_MAX_TRIS: usize = 2_000_000;
