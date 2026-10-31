//! `makeshift explain MODEL.shift (--line N | --ref 'EXPR' --at LINE)
//! [--json] [--png OUT.png [--view iso] [--width PX]] [-D name=value]...`
//!
//! Concept `docs/design/reverse-engineering.md` §3.8 (T7): for each face
//! or edge reference on a line (or the one given), evaluated at its point
//! of use, how many faces or edges it resolves to, each with its type,
//! centre and area or length, and the reference writer's most stable name,
//! and whether that differs from what is written
//! ([`makeshift_eval::explain`]). `--png` draws the body at the point of
//! use with the selection highlighted ([`makeshift_reverse::view`]).

use std::path::PathBuf;

use makeshift_eval::Options;
use makeshift_eval::explain::{Explained, Kind, explain_expr, explain_line};
use makeshift_kernel::{Kernel, OcctKernel, ShapeId};
use makeshift_reverse::Json;
use makeshift_reverse::fmt::{f3, v3c};
use makeshift_reverse::view::{ViewDir, ViewMesh, ViewOptions, render_png};

use crate::reference::{self as r, CliError, CliResult};
use crate::report::Reporter;

pub fn explain(args: &[String], reporter: &mut Reporter) -> CliResult<bool> {
    let mut model = None::<PathBuf>;
    let mut line = None::<u32>;
    let mut expr = None::<String>;
    let mut at = None::<u32>;
    let mut json = false;
    let mut png = None::<PathBuf>;
    let mut view = ViewDir::Iso;
    let mut width = 800u32;
    let mut overrides = Vec::new();
    let mut it = args.iter();
    let parse_line = |flag: &str, v: &str| -> CliResult<u32> {
        match v.trim().parse::<u32>() {
            Ok(n) if n >= 1 => Ok(n),
            _ => r::usage(format!("`{flag}` takes a line number from 1, got `{v}`")),
        }
    };
    while let Some(a) = it.next() {
        match a.as_str() {
            "--line" => line = Some(parse_line(a, &r::value(&mut it, a)?)?),
            "--ref" => expr = Some(r::value(&mut it, a)?),
            "--at" => at = Some(parse_line(a, &r::value(&mut it, a)?)?),
            "--json" => json = true,
            "--png" => png = Some(PathBuf::from(r::value(&mut it, a)?)),
            "--view" => view = ViewDir::parse(&r::value(&mut it, a)?).map_err(CliError::Usage)?,
            "--width" => {
                let v = r::value(&mut it, a)?;
                width = match v.trim().parse::<u32>() {
                    Ok(n) if (16..=makeshift_reverse::view::MAX_SIDE).contains(&n) => n,
                    _ => {
                        return r::usage(format!(
                            "`--width` takes 16..={} pixels, got `{v}`",
                            makeshift_reverse::view::MAX_SIDE
                        ));
                    }
                }
            }
            s => {
                if r::define(s, &mut it, &mut overrides)? {
                    continue;
                }
                if s.starts_with('-') {
                    return r::usage(format!("unknown option `{s}`"));
                }
                r::file_arg(&mut model, "explain", s)?;
            }
        }
    }
    let Some(path) = model else {
        return r::usage("no model file");
    };
    if r::is_step(&path) {
        return r::usage("`explain` reads a .shift file's references");
    }
    let name = path.display().to_string();
    let src = std::fs::read_to_string(&path).map_err(|e| CliError::Io(format!("{name}: {e}")))?;
    let opts = Options {
        overrides,
        base_dir: Some(crate::base_dir(&path)),
        profile_dir: crate::user_profiles(),
        ..Default::default()
    };
    let mut k = OcctKernel::new();
    // the file must evaluate as a whole first
    if let Err(f) = makeshift_eval::evaluate(&mut k, &src, &opts) {
        reporter.eval_diagnostics(&name, &src, &f.diagnostics);
        return Err(CliError::Failed);
    }
    let found: Vec<Explained> = match (line, expr, at) {
        (Some(l), None, None) => {
            let v = explain_line(&mut k, &src, &opts, l)
                .map_err(|e| CliError::Io(format!("{name}:{l}: {e}")))?;
            if v.is_empty() {
                return r::io(format!(
                    "{name}:{l}: no face or edge reference of a body on this line"
                ));
            }
            v
        }
        (None, Some(e), Some(l)) => vec![
            explain_expr(&mut k, &src, &opts, &e, l)
                .map_err(|m| CliError::Io(format!("{name}:{l}: {m}")))?,
        ],
        (None, Some(_), None) => return r::usage("`--ref EXPR` needs `--at LINE`"),
        _ => return r::usage("give `--line N`, or `--ref EXPR --at LINE`"),
    };
    if let Some(p) = &png {
        let bytes = picture(&k, &found, view, width)?;
        std::fs::write(p, bytes).map_err(|e| CliError::Io(format!("{}: {e}", p.display())))?;
    }
    if json {
        let j = Json::obj(vec![
            ("schema", Json::str("makeshift.explain/1")),
            ("model", Json::str(name.clone())),
            ("references", Json::Arr(found.iter().map(to_json).collect())),
        ]);
        print!("{}", j.render());
    } else {
        for (i, e) in found.iter().enumerate() {
            if i > 0 {
                println!();
            }
            print!("{}", render_text(&name, e));
        }
    }
    Ok(found.iter().all(|e| e.result.is_ok()))
}

fn size_text(kind: Kind, size: f64) -> String {
    match kind {
        Kind::Faces => format!("area {}mm2", f3(size)),
        Kind::Edges => format!("length {}mm", f3(size)),
    }
}

fn render_text(model: &str, e: &Explained) -> String {
    let mut out = format!(
        "{model}:{}: `{}` (body `{}`, evaluated before line {})\n",
        e.line, e.expr, e.body, e.before_line
    );
    let r = match &e.result {
        Ok(r) => r,
        Err(m) => {
            out.push_str(&format!("  error: {m}\n"));
            return out;
        }
    };
    let n = r.elements.len();
    let what = match (r.kind, n) {
        (Kind::Faces, 1) => "face",
        (Kind::Faces, _) => "faces",
        (Kind::Edges, 1) => "edge",
        (Kind::Edges, _) => "edges",
    };
    out.push_str(&format!("  {n} {what}\n"));
    for el in &r.elements {
        let kind = match el.radius {
            Some(rad) => format!("{} R{}", el.kind, f3(rad)),
            None => el.kind.to_string(),
        };
        out.push_str(&format!(
            "    {} {:<4} {:<14} {}  centre {}",
            &what[..4],
            el.index,
            kind,
            size_text(r.kind, el.size),
            v3c(el.centre)
        ));
        if n > 1 {
            match &el.name {
                Some(nm) => out.push_str(&format!("  `{nm}`")),
                None if n <= makeshift_eval::explain::MAX_NAMED => {
                    out.push_str("  (only a pick names it alone)")
                }
                None => {}
            }
        }
        out.push('\n');
    }
    match &r.name {
        Ok((nm, st)) => {
            out.push_str(&format!("  most stable name: `{nm}` ({})\n", st.as_str()));
            for (l, t) in &r.needs {
                out.push_str(&format!("    (name it: `{}` at line {l})\n", t.trim_end()));
            }
        }
        Err(m) => out.push_str(&format!("  most stable name: none ({m})\n")),
    }
    out.push_str(&format!("  {}\n", e.verdict()));
    out
}

fn to_json(e: &Explained) -> Json {
    let mut fields = vec![
        ("expr", Json::str(e.expr.clone())),
        ("line", Json::Int(i64::from(e.line))),
        ("body", Json::str(e.body.clone())),
        ("before_line", Json::Int(i64::from(e.before_line))),
    ];
    match &e.result {
        Err(m) => {
            fields.push(("error", Json::str(m.clone())));
        }
        Ok(r) => {
            fields.push(("kind", Json::str(r.kind.as_str())));
            fields.push(("count", Json::int(r.elements.len())));
            fields.push((
                "items",
                Json::Arr(
                    r.elements
                        .iter()
                        .map(|el| {
                            Json::obj(vec![
                                ("index", Json::int(el.index as usize)),
                                ("type", Json::str(el.kind)),
                                ("radius", Json::opt(el.radius.map(Json::num))),
                                ("centre", Json::vec3(el.centre)),
                                (
                                    match r.kind {
                                        Kind::Faces => "area",
                                        Kind::Edges => "length",
                                    },
                                    Json::num(el.size),
                                ),
                                ("name", Json::opt(el.name.clone().map(Json::Str))),
                                (
                                    "stability",
                                    Json::opt(el.stability.map(|s| Json::str(s.as_str()))),
                                ),
                            ])
                        })
                        .collect(),
                ),
            ));
            match &r.name {
                Ok((n, st)) => {
                    fields.push(("name", Json::str(n.clone())));
                    fields.push(("stability", Json::str(st.as_str())));
                }
                Err(m) => {
                    fields.push(("name", Json::Null));
                    fields.push(("stability", Json::Null));
                    fields.push(("name_error", Json::str(m.clone())));
                }
            }
            fields.push((
                "needs",
                Json::Arr(
                    r.needs
                        .iter()
                        .map(|(l, t)| {
                            Json::obj(vec![
                                ("line", Json::Int(i64::from(*l))),
                                ("insert", Json::str(t.clone())),
                            ])
                        })
                        .collect(),
                ),
            ));
            fields.push(("same_as_written", Json::Bool(r.same)));
            fields.push(("pick", Json::Bool(r.pick)));
            fields.push(("verdict", Json::str(e.verdict())));
        }
    }
    Json::obj(fields)
}

/// The body at the point of use with every selection highlighted: faces
/// in the accent colour, edges as thin accent tubes.
fn picture(k: &OcctKernel, found: &[Explained], view: ViewDir, width: u32) -> CliResult<Vec<u8>> {
    let resolved: Vec<_> = found
        .iter()
        .filter_map(|e| e.result.as_ref().ok())
        .collect();
    let Some(first) = resolved.first() else {
        return r::io("--png: nothing resolved to draw");
    };
    let shape: ShapeId = first.shape;
    let kfail = |e: makeshift_kernel::KernelError| CliError::Io(format!("--png: {e}"));
    let (lo, hi) = k.bbox(shape).map_err(kfail)?;
    let diag = ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt();
    let lin = (diag / 1000.0).clamp(0.01, 0.2);
    let m = k.mesh_with(shape, lin, 0.2).map_err(kfail)?;
    let mut faces: Vec<u32> = Vec::new();
    let mut edges: Vec<u32> = Vec::new();
    for r in resolved.iter().filter(|r| r.shape == shape) {
        let ids = r.elements.iter().map(|e| e.index);
        match r.kind {
            Kind::Faces => faces.extend(ids),
            Kind::Edges => edges.extend(ids),
        }
    }
    let mut vm = ViewMesh {
        highlight_tris: m.face_of_tri.iter().map(|f| faces.contains(f)).collect(),
        positions: m.positions.clone(),
        triangles: m.triangles.clone(),
        vertex_values: None,
    };
    if !edges.is_empty() {
        let lines = k.edge_polylines(shape, lin, 0.2).map_err(kfail)?;
        let w = (diag * 0.004).max(0.05);
        for &e in &edges {
            if let Some(pl) = lines.get(e as usize) {
                for seg in pl.windows(2) {
                    tube(&mut vm, seg[0], seg[1], w);
                }
            }
        }
    }
    let opts = ViewOptions {
        width,
        height: (width * 3 / 4).max(16),
        view,
        ..Default::default()
    };
    render_png(&vm, None, &opts).map_err(|e| CliError::Io(format!("--png: {e}")))
}

/// A square tube of half-width `w` from `a` to `b`, highlighted.
pub(crate) fn tube(vm: &mut ViewMesh, a: [f64; 3], b: [f64; 3], w: f64) {
    let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    if len < 1e-12 {
        return;
    }
    let d = d.map(|c| c / len);
    let helper = if d[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let cross = |p: [f64; 3], q: [f64; 3]| {
        [
            p[1] * q[2] - p[2] * q[1],
            p[2] * q[0] - p[0] * q[2],
            p[0] * q[1] - p[1] * q[0],
        ]
    };
    let unit = |p: [f64; 3]| {
        let n = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
        p.map(|c| c / n)
    };
    let u = unit(cross(d, helper));
    let v = cross(d, u);
    let base = vm.positions.len() as u32;
    for p in [a, b] {
        for (su, sv) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)] {
            vm.positions.push([
                p[0] + w * (su * u[0] + sv * v[0]),
                p[1] + w * (su * u[1] + sv * v[1]),
                p[2] + w * (su * u[2] + sv * v[2]),
            ]);
        }
    }
    for i in 0..4u32 {
        let j = (i + 1) % 4;
        let (a0, a1, b0, b1) = (base + i, base + j, base + 4 + i, base + 4 + j);
        vm.triangles.push([a0, a1, b1]);
        vm.triangles.push([a0, b1, b0]);
        vm.highlight_tris.push(true);
        vm.highlight_tris.push(true);
    }
}
