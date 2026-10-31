//! `makeshift section FILE [--solid N | --body NAME] [--frame rx,ry,rz|auto]
//! --plane xy|xz|yz --at OFFSET [--against FILE2 [--against-solid M |
//! --against-body B] [--against-frame ..]] [--svg OUT.svg] [--png OUT.png
//! [--width PX]] [--json] [-D name=value]...`
//!
//! A planar section as closed loops of lines and arcs (concept §3.4, T2).
//! The plane is a standard plane of spec §6.2 offset along its normal, as
//! `xz.offset(OFFSET)`, and coordinates are its (u, v), so they paste into a
//! sketch `on:` that plane.

use std::path::PathBuf;

use makeshift_kernel::{Kernel, OcctKernel, Plane, ShapeId};
use makeshift_reverse::fmt::f3;
use makeshift_reverse::{Frame, Json, Seg, SvgOptions, frame as rframe, section as rsection};

use crate::reference::{self as r, CliError, CliResult, FrameArg, Select};
use crate::report::Reporter;

/// A standard plane: name, normal, u axis, v axis (spec §6.2).
fn standard_plane(name: &str) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
    match name {
        "xy" => Some(([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0])),
        "xz" => Some(([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0])),
        "yz" => Some(([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0])),
        _ => None,
    }
}

fn axis_name(v: [f64; 3]) -> &'static str {
    match v {
        [x, _, _] if x > 0.5 => "+x",
        [x, _, _] if x < -0.5 => "-x",
        [_, y, _] if y > 0.5 => "+y",
        [_, y, _] if y < -0.5 => "-y",
        [_, _, z] if z > 0.5 => "+z",
        _ => "-z",
    }
}

/// One side of the section: a file, its selection and frame.
struct Side {
    file: Option<PathBuf>,
    sel: Select,
    frame: FrameArg,
    ref_of: r::RefOf,
}

/// The section of one side, in the plane's (u, v).
struct Cut {
    name: String,
    what: String,
    frame: Frame,
    loops: Vec<Vec<Seg>>,
}

pub fn section(args: &[String], reporter: &mut Reporter) -> CliResult<bool> {
    let mut main = Side {
        file: None,
        sel: Select::default(),
        frame: FrameArg::Given(Frame::identity()),
        ref_of: r::RefOf::default(),
    };
    let mut other = Side {
        file: None,
        sel: Select::default(),
        frame: FrameArg::Given(Frame::identity()),
        ref_of: r::RefOf::default(),
    };
    let mut plane = None::<String>;
    let mut at = None::<f64>;
    let mut svg = None::<PathBuf>;
    let mut png = None::<PathBuf>;
    let mut width: u32 = 800;
    let mut json = false;
    let mut overrides = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--solid" => main.sel.solid = Some(r::parse_index(a, &r::value(&mut it, a)?)?),
            "--body" => main.sel.body = Some(r::value(&mut it, a)?),
            "--frame" => main.frame = FrameArg::parse(&r::value(&mut it, a)?)?,
            "--ref-of" => main.ref_of.model = Some(PathBuf::from(r::value(&mut it, a)?)),
            "--ref-body" => main.ref_of.body = Some(r::value(&mut it, a)?),
            "--against-ref-of" => other.ref_of.model = Some(PathBuf::from(r::value(&mut it, a)?)),
            "--against-ref-body" => other.ref_of.body = Some(r::value(&mut it, a)?),
            "--against" => other.file = Some(PathBuf::from(r::value(&mut it, a)?)),
            "--against-solid" => other.sel.solid = Some(r::parse_index(a, &r::value(&mut it, a)?)?),
            "--against-body" => other.sel.body = Some(r::value(&mut it, a)?),
            "--against-frame" => other.frame = FrameArg::parse(&r::value(&mut it, a)?)?,
            "--plane" => plane = Some(r::value(&mut it, a)?),
            "--at" => {
                let v = r::value(&mut it, a)?;
                match v.trim().trim_end_matches("mm").parse::<f64>() {
                    Ok(x) if x.is_finite() => at = Some(x),
                    _ => return r::usage(format!("`--at` takes a length in mm, got `{v}`")),
                }
            }
            "--svg" => svg = Some(PathBuf::from(r::value(&mut it, a)?)),
            "--png" => png = Some(PathBuf::from(r::value(&mut it, a)?)),
            "--width" => {
                let v = r::value(&mut it, a)?;
                match v.trim().parse::<u32>() {
                    Ok(w) if (1..=rsection::MAX_PNG_WIDTH).contains(&w) => width = w,
                    _ => {
                        return r::usage(format!(
                            "`--width` takes 1..={} pixels, got `{v}`",
                            rsection::MAX_PNG_WIDTH
                        ));
                    }
                }
            }
            "--json" => json = true,
            "--sketch" | "--into" => {
                return r::usage(format!("unsupported: `section {a}` (phase 3)"));
            }
            s => {
                if r::define(s, &mut it, &mut overrides)? {
                    continue;
                }
                if s.starts_with('-') {
                    return r::usage(format!("unknown option `{s}`"));
                }
                r::file_arg(&mut main.file, "section", s)?;
            }
        }
    }
    if main.file.is_none() {
        return r::usage("no input file");
    }
    let Some(plane_name) = plane else {
        return r::usage("`section` needs `--plane xy|xz|yz`");
    };
    let Some((normal, u, v)) = standard_plane(plane_name.trim()) else {
        return r::usage(format!("`--plane` is xy, xz or yz, got `{plane_name}`"));
    };
    let Some(at) = at else {
        return r::usage("`section` needs `--at OFFSET` (mm along the plane's normal)");
    };
    if other.file.is_none()
        && (other.sel.solid.is_some()
            || other.sel.body.is_some()
            || other.frame != FrameArg::Given(Frame::identity()))
    {
        return r::usage(
            "`--against-solid`, `--against-body` and `--against-frame` need `--against FILE`",
        );
    }
    let kplane = Plane {
        origin: [normal[0] * at, normal[1] * at, normal[2] * at],
        normal,
        u_axis: u,
    };
    let mut kernel = OcctKernel::new();
    let first = cut(&mut kernel, &main, &kplane, &overrides, reporter)?;
    let second = match &other.file {
        Some(_) => Some(cut(&mut kernel, &other, &kplane, &overrides, reporter)?),
        None => None,
    };
    let infos = rsection::analyse_loops(&first.loops);
    let other_infos = second.as_ref().map(|c| rsection::analyse_loops(&c.loops));

    let want_svg = svg.is_some() || png.is_some();
    let svg_text = want_svg.then(|| {
        rsection::section_svg(
            &first.loops,
            second.as_ref().map(|c| c.loops.as_slice()),
            &SvgOptions::default(),
        )
    });
    if let (Some(path), Some(text)) = (&svg, &svg_text) {
        std::fs::write(path, text).map_err(|e| CliError::Io(format!("{}: {e}", path.display())))?;
    }
    if let (Some(path), Some(text)) = (&png, &svg_text) {
        let bytes = rsection::section_png(text, width).map_err(CliError::Io)?;
        std::fs::write(path, bytes)
            .map_err(|e| CliError::Io(format!("{}: {e}", path.display())))?;
    }

    let plane_text = format!(
        "{plane_name}.offset({}) (u = {}, v = {}, normal {})",
        f3(at),
        axis_name(u),
        axis_name(v),
        axis_name(normal)
    );
    if json {
        let side = |c: &Cut, infos: &[rsection::LoopInfo]| {
            Json::obj(vec![
                ("file", Json::str(c.name.clone())),
                ("of", Json::str(c.what.clone())),
                ("frame", r::frame_json(&c.frame)),
                ("loops", rsection::to_json(infos)),
            ])
        };
        let j = Json::obj(vec![
            ("schema", Json::str("makeshift.section/1")),
            ("plane", Json::str(plane_name.clone())),
            ("at", Json::num(at)),
            ("normal", Json::unit3(normal)),
            ("u_axis", Json::unit3(u)),
            ("v_axis", Json::unit3(v)),
            ("section", side(&first, &infos)),
            (
                "against",
                match (&second, &other_infos) {
                    (Some(c), Some(i)) => side(c, i),
                    _ => Json::Null,
                },
            ),
        ]);
        print!("{}", j.render());
    } else {
        let mut out = String::new();
        let head = |c: &Cut| {
            let f = if c.frame.is_identity() {
                "in the file's frame".to_string()
            } else {
                format!("in frame {}", r::frame_text(&c.frame))
            };
            format!("{} {}, {f}\n", c.name, c.what)
        };
        out.push_str(&format!("section {plane_text}\n"));
        out.push_str(&head(&first));
        out.push_str(&indent(&rsection::render_text(&infos)));
        if let (Some(c), Some(i)) = (&second, &other_infos) {
            out.push_str(&format!("against {}", head(c)));
            out.push_str(&indent(&rsection::render_text(i)));
        }
        if first.loops.is_empty() {
            out.push_str("  (the plane misses the shape)\n");
        }
        print!("{out}");
    }
    Ok(true)
}

fn indent(s: &str) -> String {
    s.lines().map(|l| format!("  {l}\n")).collect()
}

fn cut(
    kernel: &mut OcctKernel,
    side: &Side,
    plane: &Plane,
    overrides: &[(String, String)],
    reporter: &mut Reporter,
) -> CliResult<Cut> {
    let Some(path) = &side.file else {
        return r::usage("no input file");
    };
    let mut loaded = r::load(kernel, path, &side.sel, overrides, reporter)?;
    if side.frame == FrameArg::Ref {
        for n in r::apply_ref_frame(
            kernel,
            &mut loaded,
            side.sel.solid.is_some(),
            &side.ref_of,
            overrides,
            reporter,
        )? {
            reporter.note(&n);
        }
    } else if side.ref_of.model.is_some() || side.ref_of.body.is_some() {
        return r::usage("`--ref-of` and `--ref-body` go with `--frame ref`");
    }
    if loaded.is_step() && !loaded.warnings.is_empty() {
        for w in &loaded.warnings {
            reporter.note(&format!("warning: {}: {w}", loaded.name));
        }
    }
    let frame = match side.frame {
        FrameArg::Given(f) => f,
        FrameArg::Ref => Frame::identity(),
        FrameArg::Auto => {
            let mut world = Vec::new();
            for item in &loaded.items {
                world.push(r::to_solid(kernel, item, item.shape)?);
            }
            let c = rframe::propose_frames_solids(&world);
            let f = c.first().map(|c| c.frame).unwrap_or(Frame::identity());
            reporter.note(&format!(
                "{}: frame auto: rotate {}",
                loaded.name,
                r::frame_text(&f)
            ));
            f
        }
    };
    let mut shapes: Vec<ShapeId> = Vec::new();
    for item in &loaded.items {
        shapes.push(r::rotate(kernel, item.shape, &frame)?);
    }
    let shape = if shapes.len() == 1 {
        shapes[0]
    } else {
        kernel
            .compound(&shapes)
            .map_err(|e| CliError::Io(format!("{}: {e}", loaded.name)))?
            .shape
    };
    let raw = kernel
        .section(shape, plane)
        .map_err(|e| CliError::Io(format!("{}: {e}", loaded.name)))?;
    let loops = raw
        .into_iter()
        .map(|l| l.into_iter().flat_map(convert_seg).collect())
        .collect();
    let what = loaded
        .items
        .iter()
        .map(|i| i.label.clone())
        .collect::<Vec<_>>()
        .join(", ");
    Ok(Cut {
        name: loaded.name,
        what,
        frame,
        loops,
    })
}

/// Kernel segments to plain ones; a Bézier (never made by a section, but
/// part of the type) becomes eight sampled lines.
fn convert_seg(s: makeshift_kernel::Seg) -> Vec<Seg> {
    use makeshift_kernel::Seg as K;
    match s {
        K::Line { a, b, tag } => vec![Seg::Line {
            a,
            b,
            sampled: tag == "sampled",
        }],
        K::Arc { a, m, b, .. } => vec![Seg::Arc { a, m, b }],
        K::Bezier { a, c1, c2, b, .. } => {
            let at = |t: f64| {
                let mt = 1.0 - t;
                let w = [mt * mt * mt, 3.0 * mt * mt * t, 3.0 * mt * t * t, t * t * t];
                [
                    w[0] * a[0] + w[1] * c1[0] + w[2] * c2[0] + w[3] * b[0],
                    w[0] * a[1] + w[1] * c1[1] + w[2] * c2[1] + w[3] * b[1],
                ]
            };
            (0..8)
                .map(|i| Seg::Line {
                    a: if i == 0 { a } else { at(i as f64 / 8.0) },
                    b: if i == 7 { b } else { at((i + 1) as f64 / 8.0) },
                    sampled: true,
                })
                .collect()
        }
    }
}
