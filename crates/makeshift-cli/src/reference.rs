//! Loading the inputs of the reverse-engineering commands (`inspect`,
//! `section`, `compare`; concept `docs/design/reverse-engineering.md` §3):
//! a STEP file (read through [`Kernel::read_step`]) or a `.shift` file
//! (evaluated, its exported bodies taken), turned into a frame, and
//! converted into the plain data of `makeshift-reverse`.

use std::path::{Path, PathBuf};

use makeshift_eval::render::exported;
use makeshift_eval::{Options, evaluate};
use makeshift_kernel::{Kernel, OcctKernel, ShapeId, StepHeader, Transform};
use makeshift_reverse::{Face, Frame, Solid, Surface};

use crate::report::Reporter;

/// Why a reverse-engineering command stopped.
#[derive(Debug)]
pub enum CliError {
    /// Bad arguments: the message and the usage are printed, exit 2.
    Usage(String),
    /// A file could not be read or used (missing, unreadable, not STEP, no
    /// such solid or body): the message is printed, exit 2.
    Io(String),
    /// The `.shift` file has errors, already printed as diagnostics: exit 1.
    Failed,
}

pub type CliResult<T> = Result<T, CliError>;

pub fn usage<T>(m: impl Into<String>) -> CliResult<T> {
    Err(CliError::Usage(m.into()))
}

pub fn io<T>(m: impl Into<String>) -> CliResult<T> {
    Err(CliError::Io(m.into()))
}

/// Which solids or bodies of a file to take.
#[derive(Debug, Clone, Default)]
pub struct Select {
    /// `--solid N`, 1-based (STEP).
    pub solid: Option<usize>,
    /// `--body NAME` (`.shift`).
    pub body: Option<String>,
}

/// The frame a command puts its input in (`--frame`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FrameArg {
    Given(Frame),
    Auto,
    /// The frame of a `reference` statement ([`apply_ref_frame`]).
    Ref,
}

impl FrameArg {
    pub fn parse(s: &str) -> CliResult<FrameArg> {
        match s.trim() {
            "auto" => Ok(FrameArg::Auto),
            "ref" => Ok(FrameArg::Ref),
            t => Frame::parse(t)
                .map(FrameArg::Given)
                .map_err(CliError::Usage),
        }
    }
}

/// A rotation in degrees as `rx,ry,rz`, or a move as `x,y,z` (mm).
pub fn parse_triple(flag: &str, s: &str) -> CliResult<[f64; 3]> {
    let parts: Vec<&str> = s.split(',').collect();
    if parts.len() != 3 {
        return usage(format!(
            "`{flag}` takes three comma-separated numbers, got `{s}`"
        ));
    }
    let mut v = [0.0; 3];
    for (i, p) in parts.iter().enumerate() {
        let t = p.trim().trim_end_matches("mm").trim_end_matches("deg");
        match t.parse::<f64>() {
            Ok(x) if x.is_finite() => v[i] = x,
            _ => return usage(format!("`{flag}`: `{}` is not a number", p.trim())),
        }
    }
    Ok(v)
}

/// One solid (STEP) or body (`.shift`) taken from a file.
#[derive(Debug, Clone)]
pub struct Item {
    /// `solid N` or the body's name.
    pub label: String,
    /// 1-based index in the file (STEP solids) or among the exported bodies.
    pub index: usize,
    pub product: Option<String>,
    /// Whether the STEP file placed the solid (assembly transform).
    pub placed: bool,
    pub shape: ShapeId,
    /// The body's index in the evaluation outcome (`.shift`).
    pub body: Option<usize>,
}

/// An evaluated `.shift` file: its source and outcome, for what needs more
/// than the bodies' shapes (`reference` statements, face names).
pub struct ShiftModel {
    pub src: String,
    pub outcome: makeshift_eval::Outcome,
}

/// What a file gave.
pub struct Loaded {
    /// The path as given.
    pub name: String,
    /// The STEP header, for a STEP file.
    pub header: Option<StepHeader>,
    /// How many solids the STEP file has in all (before `--solid`).
    pub total: usize,
    /// Import warnings (STEP) or evaluation warnings already printed.
    pub warnings: Vec<String>,
    pub items: Vec<Item>,
    /// The evaluation, for a `.shift` file.
    pub shift: Option<ShiftModel>,
}

impl Loaded {
    pub fn is_step(&self) -> bool {
        self.header.is_some()
    }
}

/// Whether `path` names a STEP file (`.step` / `.stp`, any case).
pub fn is_step(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("step") || e.eq_ignore_ascii_case("stp"))
}

/// Read and select. `overrides` (`-D`) apply to a `.shift` file only.
pub fn load(
    kernel: &mut OcctKernel,
    path: &Path,
    sel: &Select,
    overrides: &[(String, String)],
    reporter: &mut Reporter,
) -> CliResult<Loaded> {
    let name = path.display().to_string();
    if is_step(path) {
        if sel.body.is_some() {
            return usage(format!(
                "{name}: `--body` selects a body of a .shift file; use `--solid N` for a STEP file"
            ));
        }
        load_step(kernel, path, &name, sel.solid)
    } else {
        if sel.solid.is_some() {
            return usage(format!(
                "{name}: `--solid` selects a solid of a STEP file; use `--body NAME` for a .shift file"
            ));
        }
        load_shift(
            kernel,
            path,
            &name,
            sel.body.as_deref(),
            overrides,
            reporter,
        )
    }
}

fn load_step(
    kernel: &mut OcctKernel,
    path: &Path,
    name: &str,
    solid: Option<usize>,
) -> CliResult<Loaded> {
    let meta = std::fs::metadata(path).map_err(|e| CliError::Io(format!("{name}: {e}")))?;
    if meta.len() > makeshift_kernel::STEP_SIZE_LIMIT as u64 {
        return io(format!(
            "{name}: STEP file too large: {} bytes (limit {} MB)",
            meta.len(),
            makeshift_kernel::STEP_SIZE_LIMIT >> 20
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| CliError::Io(format!("{name}: {e}")))?;
    let imp = kernel
        .read_step(&bytes)
        .map_err(|e| CliError::Io(format!("{name}: {e}")))?;
    let total = imp.solids.len();
    let mut items = Vec::new();
    for (i, s) in imp.solids.iter().enumerate() {
        if solid.is_some_and(|n| n != i + 1) {
            continue;
        }
        items.push(Item {
            label: format!("solid {}", i + 1),
            index: i + 1,
            product: s.product.clone(),
            placed: s.placed,
            shape: s.result.shape,
            body: None,
        });
    }
    if let Some(n) = solid
        && items.is_empty()
    {
        return io(format!(
            "{name}: no solid {n}; the file has {total} solid{} (--solid 1..{total})",
            if total == 1 { "" } else { "s" }
        ));
    }
    Ok(Loaded {
        name: name.to_string(),
        header: Some(imp.header),
        total,
        warnings: imp.warnings,
        items,
        shift: None,
    })
}

fn load_shift(
    kernel: &mut OcctKernel,
    path: &Path,
    name: &str,
    body: Option<&str>,
    overrides: &[(String, String)],
    reporter: &mut Reporter,
) -> CliResult<Loaded> {
    let src = std::fs::read_to_string(path).map_err(|e| CliError::Io(format!("{name}: {e}")))?;
    let opts = Options {
        overrides: overrides.to_vec(),
        base_dir: Some(crate::base_dir(path)),
        profile_dir: crate::user_profiles(),
        ..Default::default()
    };
    let outcome = match evaluate(kernel, &src, &opts) {
        Ok(o) => o,
        Err(f) => {
            reporter.eval_diagnostics(name, &src, &f.diagnostics);
            return Err(CliError::Failed);
        }
    };
    reporter.eval_diagnostics(name, &src, &outcome.warnings);
    let mut items = Vec::new();
    let mut available = Vec::new();
    for (i, (b, on)) in outcome.bodies.iter().zip(exported(&outcome)).enumerate() {
        let Some(shape) = b.shape else {
            continue;
        };
        // `--body` may name any body with material, exported or not (a
        // helper body is worth inspecting too); without it, every exported
        // body is taken.
        let wanted = match body {
            Some(n) => b.name == n,
            None => on,
        };
        available.push(b.name.clone());
        if wanted {
            items.push(Item {
                label: b.name.clone(),
                index: i + 1,
                product: None,
                placed: false,
                shape,
                body: Some(i),
            });
        }
    }
    if items.is_empty() {
        return io(match body {
            Some(n) => format!(
                "{name}: no body `{n}` with material; bodies: {}",
                if available.is_empty() {
                    "none".to_string()
                } else {
                    available.join(", ")
                }
            ),
            None => format!("{name}: no exported body with material"),
        });
    }
    Ok(Loaded {
        name: name.to_string(),
        header: None,
        total: items.len(),
        warnings: Vec::new(),
        items,
        shift: Some(ShiftModel { src, outcome }),
    })
}

/// Turn `shape` by `frame` exactly as `rotate by: (rx, ry, rz)`: about world
/// X, then Y, then Z, through the origin.
pub fn rotate(kernel: &mut OcctKernel, shape: ShapeId, frame: &Frame) -> CliResult<ShapeId> {
    let mut s = shape;
    for (i, a) in [frame.rx, frame.ry, frame.rz].into_iter().enumerate() {
        if a != 0.0 {
            let mut axis = [0.0; 3];
            axis[i] = 1.0;
            s = kernel
                .transform(
                    s,
                    Transform::Rotate {
                        origin: [0.0; 3],
                        axis,
                        angle: a.to_radians(),
                    },
                )
                .map_err(|e| CliError::Io(format!("rotate: {e}")))?
                .shape;
        }
    }
    Ok(s)
}

pub fn translate(kernel: &mut OcctKernel, shape: ShapeId, by: [f64; 3]) -> CliResult<ShapeId> {
    if by == [0.0; 3] {
        return Ok(shape);
    }
    Ok(kernel
        .transform(shape, Transform::Translate(by))
        .map_err(|e| CliError::Io(format!("move: {e}")))?
        .shape)
}

/// Convert a kernel shape into the plain data of `makeshift-reverse`.
pub fn to_solid(kernel: &OcctKernel, item: &Item, shape: ShapeId) -> CliResult<Solid> {
    let fail = |e: makeshift_kernel::KernelError| CliError::Io(format!("{}: {e}", item.label));
    let infos = kernel.faces(shape).map_err(fail)?;
    let surfaces = kernel.surfaces(shape).map_err(fail)?;
    let adjacency = kernel.face_adjacency(shape).map_err(fail)?;
    let inertia = kernel.inertia(shape).map_err(fail)?;
    let faces = infos
        .iter()
        .enumerate()
        .map(|(i, f)| Face {
            index: i as u32,
            surface: surfaces
                .get(i)
                .map(convert_surface)
                .unwrap_or(Surface::Other { kind: -1 }),
            area: f.area,
            centroid: f.centroid,
            bbox: f.bbox,
            neighbours: adjacency.get(i).cloned().unwrap_or_default(),
        })
        .collect();
    Ok(Solid {
        label: item.label.clone(),
        product: item.product.clone(),
        volume: kernel.volume(shape).map_err(fail)?,
        area: kernel.surface_area(shape).map_err(fail)?,
        bbox: kernel.bbox(shape).map_err(fail)?,
        center_of_mass: inertia.center,
        principal_axes: principal_axes(&inertia),
        faces,
        edge_count: kernel.edges(shape).map_err(fail)?.len(),
        shell_count: kernel.shell_count(shape).map_err(fail)? as usize,
        valid: kernel.is_valid(shape).map_err(fail)?,
    })
}

/// The principal axes, with the arbitrary ones of equal moments (a body of
/// revolution, a cube) replaced by frame axes, so the output doesn't depend
/// on numerical noise.
pub fn principal_axes(i: &makeshift_kernel::Inertia) -> [[f64; 3]; 3] {
    let m = i.moments;
    let scale = m.iter().fold(0.0f64, |a, b| a.max(b.abs())).max(1e-300);
    let eq = |a: f64, b: f64| (a - b).abs() <= 1e-6 * scale;
    let frame = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let (e01, e12) = (eq(m[0], m[1]), eq(m[1], m[2]));
    if e01 && e12 {
        return frame;
    }
    if !e01 && !e12 {
        return i.axes;
    }
    // one distinct axis; the other two span its normal plane
    let distinct = if e01 { i.axes[2] } else { i.axes[0] };
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let unit = |a: [f64; 3]| {
        let n = dot(a, a).sqrt();
        if n < 1e-300 { a } else { a.map(|c| c / n) }
    };
    // the frame axis least parallel to the distinct one, projected
    let f = frame
        .iter()
        .copied()
        .min_by(|a, b| dot(*a, distinct).abs().total_cmp(&dot(*b, distinct).abs()))
        .unwrap_or(frame[0]);
    let d = dot(f, distinct);
    let u = unit([
        f[0] - d * distinct[0],
        f[1] - d * distinct[1],
        f[2] - d * distinct[2],
    ]);
    let v = unit(cross(distinct, u));
    let clean = |a: [f64; 3]| a.map(|c| if c.abs() < 1e-12 { 0.0 } else { c });
    if e01 {
        [clean(u), clean(v), distinct]
    } else {
        [distinct, clean(u), clean(v)]
    }
}

fn convert_surface(s: &makeshift_kernel::Surface) -> Surface {
    use makeshift_kernel::Surface as K;
    match *s {
        K::Plane { origin, normal } => Surface::Plane { origin, normal },
        K::Cylinder {
            origin,
            axis,
            radius,
            sweep,
            concave,
        } => Surface::Cylinder {
            origin,
            axis,
            radius,
            sweep,
            concave,
        },
        K::Cone {
            apex,
            axis,
            half_angle,
            concave,
        } => Surface::Cone {
            apex,
            axis,
            half_angle,
            concave,
        },
        K::Sphere {
            center,
            radius,
            concave,
        } => Surface::Sphere {
            center,
            radius,
            concave,
        },
        K::Torus {
            center,
            axis,
            major,
            minor,
            concave,
        } => Surface::Torus {
            center,
            axis,
            major,
            minor,
            concave,
        },
        K::Other { kind } => Surface::Other { kind },
    }
}

/// The common volume of two shapes (boolean Common), or `None` with the
/// reason when the boolean fails.
pub fn common_volume(kernel: &mut OcctKernel, a: ShapeId, b: ShapeId) -> Result<f64, String> {
    let r = kernel
        .boolean(makeshift_kernel::BoolOp::Common, a, b)
        .map_err(|e| e.to_string())?;
    let v = kernel.volume(r.shape).map_err(|e| e.to_string());
    kernel.release(r.shape);
    v.map(|v| v.max(0.0))
}

/// Pull the value of a flag that takes one.
pub fn value<'a>(it: &mut impl Iterator<Item = &'a String>, flag: &str) -> CliResult<String> {
    it.next()
        .cloned()
        .ok_or_else(|| CliError::Usage(format!("`{flag}` needs a value")))
}

pub fn parse_index(flag: &str, s: &str) -> CliResult<usize> {
    match s.trim().parse::<usize>() {
        Ok(n) if n >= 1 => Ok(n),
        _ => usage(format!("`{flag}` takes a number from 1, got `{s}`")),
    }
}

/// `-D name=value` and `-Dname=value`; returns whether `a` was one.
pub fn define<'a>(
    a: &str,
    it: &mut impl Iterator<Item = &'a String>,
    out: &mut Vec<(String, String)>,
) -> CliResult<bool> {
    if a == "-D" {
        let kv = value(it, "-D")?;
        out.push(crate::render::split_define(&kv).map_err(CliError::Usage)?);
        Ok(true)
    } else if let Some(kv) = a.strip_prefix("-D")
        && !kv.is_empty()
    {
        out.push(crate::render::split_define(kv).map_err(CliError::Usage)?);
        Ok(true)
    } else {
        Ok(false)
    }
}

/// A file argument.
pub fn file_arg(slot: &mut Option<PathBuf>, cmd: &str, a: &str) -> CliResult<()> {
    if slot.is_some() {
        return usage(format!("`{cmd}` takes one file"));
    }
    *slot = Some(PathBuf::from(a));
    Ok(())
}

/// The STEP header line: `NAME: STEP AP214 (schema), units mm, 2 solids, no placements`.
pub fn header_text(l: &Loaded) -> String {
    let Some(h) = &l.header else {
        return String::new();
    };
    let placed = l.items.iter().filter(|i| i.placed).count();
    let mut s = format!(
        "{}: STEP, schema {}, units {}, {} solid{}, {}\n",
        l.name,
        or_none(&h.schema),
        or_none(&h.units),
        l.total,
        if l.total == 1 { "" } else { "s" },
        if placed == 0 {
            "no placements".to_string()
        } else {
            format!("{placed} placed")
        }
    );
    s.push_str(&format!(
        "  system \"{}\"  file name \"{}\"  date \"{}\"\n",
        h.originating_system, h.file_name, h.file_date
    ));
    let products: Vec<String> = l
        .items
        .iter()
        .filter_map(|i| i.product.as_ref().map(|p| format!("{} \"{p}\"", i.label)))
        .collect();
    if !products.is_empty() {
        s.push_str(&format!("  products: {}\n", products.join(", ")));
    }
    for w in &l.warnings {
        s.push_str(&format!("  warning: {w}\n"));
    }
    s
}

fn or_none(s: &str) -> &str {
    if s.is_empty() { "(none)" } else { s }
}

pub fn header_json(l: &Loaded) -> makeshift_reverse::Json {
    use makeshift_reverse::Json;
    match &l.header {
        None => Json::Null,
        Some(h) => Json::obj(vec![
            ("schema", Json::str(h.schema.clone())),
            (
                "originating_system",
                Json::str(h.originating_system.clone()),
            ),
            ("units", Json::str(h.units.clone())),
            ("file_name", Json::str(h.file_name.clone())),
            ("file_date", Json::str(h.file_date.clone())),
            ("solids", Json::int(l.total)),
            (
                "warnings",
                Json::Arr(l.warnings.iter().map(|w| Json::str(w.clone())).collect()),
            ),
        ]),
    }
}

/// `(0deg, -30deg, 0deg)`.
pub fn frame_text(f: &Frame) -> String {
    let t = f.to_string();
    let p: Vec<String> = t
        .split(',')
        .map(|x| {
            if x == "0" {
                "0".into()
            } else {
                format!("{x}deg")
            }
        })
        .collect();
    format!("({})", p.join(", "))
}

pub fn frame_json(f: &Frame) -> makeshift_reverse::Json {
    use makeshift_reverse::Json;
    Json::Arr(vec![Json::num(f.rx), Json::num(f.ry), Json::num(f.rz)])
}

/// Where `--frame ref` takes its `reference` statement from for a STEP
/// input: `--ref-of MODEL.shift` and, when the model has several, the body
/// (`--ref-body NAME`).
#[derive(Debug, Clone, Default)]
pub struct RefOf {
    pub model: Option<PathBuf>,
    pub body: Option<String>,
}

/// `--frame ref` (concept §3.6, spec §7.2): put `loaded` in the frame its
/// `reference` statement compares in.
/// - a `.shift` input: each body is replaced by its state at its (first)
///   `reference` statement, the modelling frame the reference is turned
///   into;
/// - a STEP input: the solid the statement of `--ref-of MODEL.shift` names
///   (unless `--solid` chose one) is turned by its `rotate:` and moved by
///   its `move:`, as `compare` does.
///
/// Returns a note per item saying which statement was used.
pub fn apply_ref_frame(
    kernel: &mut OcctKernel,
    loaded: &mut Loaded,
    solid_given: bool,
    ref_of: &RefOf,
    overrides: &[(String, String)],
    reporter: &mut Reporter,
) -> CliResult<Vec<String>> {
    let mut notes = Vec::new();
    if let Some(shift) = &loaded.shift {
        if ref_of.model.is_some() {
            return usage("`--ref-of` is for a STEP input; a .shift input uses its own statements");
        }
        for item in &mut loaded.items {
            let decls: Vec<&makeshift_eval::ReferenceDecl> = shift
                .outcome
                .references
                .iter()
                .filter(|d| Some(d.body) == item.body)
                .collect();
            let Some(d) = decls.first() else {
                return io(format!(
                    "{}: body `{}` has no `reference` statement (--frame ref)",
                    loaded.name, item.label
                ));
            };
            item.shape = d.shape;
            notes.push(format!(
                "{}: `{}` at its reference statement, line {}{}",
                loaded.name,
                item.label,
                d.line,
                if decls.len() > 1 {
                    format!(" (the first of {})", decls.len())
                } else {
                    String::new()
                }
            ));
        }
        return Ok(notes);
    }
    let Some(model) = &ref_of.model else {
        return usage(
            "`--frame ref` on a STEP file needs the model whose `reference` statement places it: `--ref-of MODEL.shift [--ref-body NAME]`",
        );
    };
    let src = std::fs::read_to_string(model)
        .map_err(|e| CliError::Io(format!("{}: {e}", model.display())))?;
    let opts = Options {
        overrides: overrides.to_vec(),
        base_dir: Some(crate::base_dir(model)),
        profile_dir: crate::user_profiles(),
        ..Default::default()
    };
    let mname = model.display().to_string();
    let outcome = match evaluate(kernel, &src, &opts) {
        Ok(o) => o,
        Err(f) => {
            reporter.eval_diagnostics(&mname, &src, &f.diagnostics);
            return Err(CliError::Failed);
        }
    };
    let decls: Vec<&makeshift_eval::ReferenceDecl> = outcome
        .references
        .iter()
        .filter(|d| ref_of.body.as_ref().is_none_or(|b| *b == d.body_name))
        .collect();
    let d = match decls.as_slice() {
        [one] => *one,
        [] => {
            return io(format!(
                "{mname}: no `reference` statement{}",
                ref_of
                    .body
                    .as_ref()
                    .map(|b| format!(" in body `{b}`"))
                    .unwrap_or_default()
            ));
        }
        many => {
            return usage(format!(
                "{mname} has {} `reference` statements; choose with `--ref-body NAME` ({})",
                many.len(),
                many.iter()
                    .map(|d| format!("{} at line {}", d.body_name, d.line))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    };
    if !solid_given {
        let keep: Vec<Item> = loaded
            .items
            .iter()
            .filter(|i| match (&d.product, d.solid) {
                (Some(p), _) => i.product.as_deref() == Some(p.as_str()),
                (None, n) => i.index == n.unwrap_or(1),
            })
            .cloned()
            .collect();
        if keep.is_empty() {
            return io(format!(
                "{}: no solid {} (the reference statement at {mname}:{})",
                loaded.name,
                d.product
                    .as_ref()
                    .map(|p| format!("of product \"{p}\""))
                    .unwrap_or_else(|| d.solid.unwrap_or(1).to_string()),
                d.line
            ));
        }
        loaded.items = keep;
    }
    let frame = Frame {
        rx: d.rotate[0].to_degrees(),
        ry: d.rotate[1].to_degrees(),
        rz: d.rotate[2].to_degrees(),
    };
    for item in &mut loaded.items {
        let s = rotate(kernel, item.shape, &frame)?;
        item.shape = translate(kernel, s, d.move_by)?;
        notes.push(format!(
            "{}: {} placed by the reference statement of `{}` ({mname}:{})",
            loaded.name, item.label, d.body_name, d.line
        ));
    }
    Ok(notes)
}
