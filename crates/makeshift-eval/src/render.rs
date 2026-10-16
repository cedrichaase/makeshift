//! Export planning and writing (spec §11): which bodies go into which
//! file, in which orientation, resting on z = 0. `make` statements add
//! their process's files (spec §16.3): a 3MF for `fdm`, SVG and DXF for
//! `laser`.

use std::path::{Path, PathBuf};

use makeshift_kernel::export::{write_3mf_objects, write_3mf_package, write_stl};
use makeshift_kernel::{Kernel, Mesh, ShapeId, Transform};
use makeshift_syntax::TextRange;

use crate::Outcome;
use crate::diag::Diagnostic;
use crate::geom::{add, rotate_xyz};

/// Tessellation settings: linear deflection (mm), angular (radians).
#[derive(Clone, Copy, Debug)]
pub struct MeshQuality {
    pub linear: f64,
    pub angular: f64,
}

impl Default for MeshQuality {
    fn default() -> Self {
        MeshQuality {
            linear: 0.02,
            angular: 0.15,
        }
    }
}

/// Bodies that share one orientation and rest on the bed together.
#[derive(Clone, Debug)]
pub struct Group {
    pub bodies: Vec<usize>,
    pub rotate: [f64; 3],
    pub move_by: [f64; 3],
    pub on_bed: bool,
}

#[derive(Clone, Debug)]
pub struct PlannedFile {
    pub path: PathBuf,
    pub groups: Vec<Group>,
    pub range: Option<TextRange>,
    /// Written for this `make` (index into [`Outcome::makes`]): by its
    /// process, or as a mesh with the process's slicer settings.
    pub make: Option<usize>,
}

/// Which bodies are exported, by body index: those named by an `export`
/// statement or, without any, every body with material (§5, §11). The GUI
/// shows these by default.
pub fn exported(outcome: &Outcome) -> Vec<bool> {
    let mut out = vec![outcome.exports.is_empty(); outcome.bodies.len()];
    if outcome.exports.is_empty() {
        for (o, b) in out.iter_mut().zip(&outcome.bodies) {
            *o = b.shape.is_some();
        }
    }
    for e in &outcome.exports {
        for &b in &e.bodies {
            out[b] = true;
        }
    }
    out
}

/// Where each export goes. `output` (`-o`) puts everything into one file;
/// otherwise `export` statements name the files (default `<body>.3mf`),
/// written into `out_dir` or next to the source. Without any `export`,
/// every body is exported (§5).
pub fn plan(
    outcome: &Outcome,
    source: &Path,
    output: Option<&Path>,
    out_dir: Option<&Path>,
) -> Result<Vec<PlannedFile>, Diagnostic> {
    let mut reqs: Vec<(Option<String>, Group, Option<TextRange>)> = outcome
        .exports
        .iter()
        .map(|e| {
            (
                e.file.clone(),
                Group {
                    bodies: e.bodies.clone(),
                    rotate: e.rotate,
                    move_by: e.move_by,
                    on_bed: e.on_bed,
                },
                Some(e.range),
            )
        })
        .collect();
    let made = |i: usize| output.is_none() && outcome.makes.iter().any(|m| m.body == i);
    if reqs.is_empty() {
        for (i, b) in outcome.bodies.iter().enumerate() {
            // a body with a `make` gets its process's files instead
            if b.shape.is_some() && !made(i) {
                // in one file (`-o`) a made body lies as its `make` prints it
                let rotate = outcome
                    .makes
                    .iter()
                    .find(|m| m.body == i)
                    .and_then(|m| m.overrides.rotate)
                    .unwrap_or([0.0; 3]);
                reqs.push((
                    None,
                    Group {
                        bodies: vec![i],
                        rotate,
                        move_by: [0.0; 3],
                        on_bed: true,
                    },
                    None,
                ));
            }
        }
    }
    if reqs.is_empty() && (output.is_some() || outcome.makes.is_empty()) {
        return Err(Diagnostic::error(
            "nothing to export: no body has material",
            TextRange::empty(0.into()),
        ));
    }
    if let Some(out) = output {
        return Ok(vec![PlannedFile {
            path: out.to_path_buf(),
            groups: reqs.into_iter().map(|(_, g, _)| g).collect(),
            range: None,
            make: None,
        }]);
    }
    let dir = out_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(|| source.parent().map(Path::to_path_buf).unwrap_or_default());
    let mut files: Vec<PlannedFile> = Vec::new();
    for (file, g, range) in reqs {
        let name = file.unwrap_or_else(|| {
            let names: Vec<&str> = g
                .bodies
                .iter()
                .map(|&b| outcome.bodies[b].name.as_str())
                .collect();
            format!("{}.3mf", names.join("_"))
        });
        let path = dir.join(&name);
        if files.iter().any(|f| f.path == path) {
            return Err(Diagnostic::error(
                format!("two exports write the same file `{name}`"),
                range.unwrap_or(TextRange::empty(0.into())),
            ));
        }
        files.push(PlannedFile {
            path,
            groups: vec![g],
            range,
            make: None,
        });
    }
    for (i, m) in outcome.makes.iter().enumerate() {
        let body = &outcome.bodies[m.body];
        let mut outputs = m.process.outputs();
        if m.process.profile().is_some_and(|p| p.order_sheet) {
            outputs.push(makeshift_make::Output::File(ORDER_SHEET));
        }
        for o in outputs {
            let name = format!("{}.{}", body.name, o.ext());
            let path = dir.join(&name);
            if let Some(f) = files.iter().find(|f| f.path == path) {
                return Err(Diagnostic::error(
                    format!("an `export` and this `make` both write `{name}`"),
                    m.range,
                )
                .with_secondary(f.range.unwrap_or(TextRange::empty(0.into())), "the export"));
            }
            files.push(PlannedFile {
                path,
                groups: vec![Group {
                    bodies: vec![m.body],
                    rotate: m.overrides.rotate.unwrap_or([0.0; 3]),
                    move_by: [0.0; 3],
                    on_bed: true,
                }],
                range: Some(m.range),
                make: Some(i),
            });
        }
    }
    Ok(files)
}

/// Tessellates the file's bodies in export orientation, on the bed.
pub fn meshes(
    k: &dyn Kernel,
    outcome: &Outcome,
    file: &PlannedFile,
    q: MeshQuality,
) -> Result<Vec<(String, Mesh)>, Diagnostic> {
    let mut out = Vec::new();
    let r = file.range.unwrap_or(TextRange::empty(0.into()));
    for g in &file.groups {
        let mut group: Vec<(String, Mesh)> = Vec::new();
        for &b in &g.bodies {
            let body = &outcome.bodies[b];
            let Some(s) = body.shape else {
                return Err(Diagnostic::error(
                    format!("cannot export `{}`: the body has no material", body.name),
                    r,
                ));
            };
            let mut m = k.mesh_with(s, q.linear, q.angular).map_err(|e| {
                Diagnostic::error(format!("meshing `{}` failed: {}", body.name, e.message), r)
            })?;
            for p in m.positions.iter_mut() {
                *p = add(rotate_xyz(*p, g.rotate), g.move_by);
            }
            group.push((body.name.clone(), m));
        }
        if g.on_bed {
            let zmin = group
                .iter()
                .flat_map(|(_, m)| m.positions.iter().map(|p| p[2]))
                .fold(f64::INFINITY, f64::min);
            if zmin.is_finite() {
                for (_, m) in group.iter_mut() {
                    for p in m.positions.iter_mut() {
                        p[2] = (p[2] - zmin) + 0.0;
                    }
                }
            }
        }
        out.extend(group);
    }
    Ok(out)
}

/// Whether `path` names a STEP file (`.step` / `.stp`), which is written
/// from the B-rep, not from meshes.
pub fn is_step(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("step") || e.eq_ignore_ascii_case("stp"))
}

/// The file's bodies as one STEP file (§11): each body's B-rep, rotated and
/// moved by its export orientation and resting on the bed, as one product
/// named after the body. Deterministic.
pub fn step(
    k: &mut dyn Kernel,
    outcome: &Outcome,
    file: &PlannedFile,
) -> Result<Vec<u8>, Diagnostic> {
    let r = file.range.unwrap_or(TextRange::empty(0.into()));
    let fail = |what: &str, e: makeshift_kernel::KernelError| {
        Diagnostic::error(format!("STEP export failed: {what}: {}", e.message), r)
    };
    let mut parts: Vec<(String, ShapeId)> = Vec::new();
    for g in &file.groups {
        let mut group: Vec<(String, ShapeId)> = Vec::new();
        for &b in &g.bodies {
            let body = &outcome.bodies[b];
            let Some(mut s) = body.shape else {
                return Err(Diagnostic::error(
                    format!("cannot export `{}`: the body has no material", body.name),
                    r,
                ));
            };
            // the same orientation as the meshes: x, then y, then z, then move
            for (i, &a) in g.rotate.iter().enumerate() {
                if a != 0.0 {
                    let mut axis = [0.0; 3];
                    axis[i] = 1.0;
                    let t = Transform::Rotate {
                        origin: [0.0; 3],
                        axis,
                        angle: a,
                    };
                    s = k.transform(s, t).map_err(|e| fail(&body.name, e))?.shape;
                }
            }
            if g.move_by != [0.0; 3] {
                s = k
                    .transform(s, Transform::Translate(g.move_by))
                    .map_err(|e| fail(&body.name, e))?
                    .shape;
            }
            group.push((body.name.clone(), s));
        }
        if g.on_bed {
            let mut zmin = f64::INFINITY;
            for (n, s) in &group {
                zmin = zmin.min(k.bbox(*s).map_err(|e| fail(n, e))?.0[2]);
            }
            if zmin.is_finite() && zmin != 0.0 {
                for (n, s) in group.iter_mut() {
                    *s = k
                        .transform(*s, Transform::Translate([0.0, 0.0, -zmin]))
                        .map_err(|e| fail(n, e))?
                        .shape;
                }
            }
        }
        parts.extend(group);
    }
    k.write_step(&parts).map_err(|e| fail("writing", e))
}

/// The order sheet's extension: `<body>.order.md` (§16.7).
const ORDER_SHEET: &str = "order.md";

/// What [`write_file`] wrote.
#[derive(Clone, Debug)]
pub struct Written {
    /// The exported bodies, in file order.
    pub bodies: Vec<String>,
    /// Triangles and watertightness of mesh formats; `None` for STEP.
    pub mesh: Option<(usize, bool)>,
}

/// Writes one planned file by its extension: `.3mf`, `.stl` (tessellated
/// at `q`) or `.step` (B-rep). Errors point at the `export` statement.
pub fn write_file(
    k: &mut dyn Kernel,
    outcome: &Outcome,
    file: &PlannedFile,
    q: MeshQuality,
) -> Result<Written, Diagnostic> {
    let r = file.range.unwrap_or(TextRange::empty(0.into()));
    let names = || {
        file.groups
            .iter()
            .flat_map(|g| g.bodies.iter().map(|&b| outcome.bodies[b].name.clone()))
            .collect::<Vec<_>>()
    };
    if let Some(i) = file.make {
        let m = &outcome.makes[i];
        let body = &outcome.bodies[m.body];
        if is_step(&file.path) {
            // `Output::Step`: the B-rep, as made
            let buf = step(k, outcome, file)?;
            write_bytes(&file.path, &buf).map_err(|e| Diagnostic::error(e, r))?;
            return Ok(Written {
                bodies: names(),
                mesh: None,
            });
        }
        let objects = meshes(k, outcome, file, q)?;
        let derivation = outcome
            .intent
            .bodies
            .iter()
            .find(|b| b.body == body.name)
            .and_then(|b| b.derivation.as_ref());
        let fname = file.path.file_name().and_then(|f| f.to_str()).unwrap_or("");
        let ext = fname.split_once('.').map_or("", |(_, e)| e);
        if m.process
            .outputs()
            .contains(&makeshift_make::Output::Mesh("3mf"))
            && ext == "3mf"
        {
            // the slicer settings and presets ride along
            write_3mf(&file.path, &objects, &slicer_configs(outcome, &objects))
                .map_err(|e| Diagnostic::error(e, r))?;
            return Ok(Written {
                bodies: names(),
                mesh: Some((
                    objects.iter().map(|(_, m)| m.triangles.len()).sum(),
                    objects.iter().all(|(_, m)| m.report().watertight()),
                )),
            });
        }
        if m.process
            .outputs()
            .iter()
            .any(|o| matches!(o, makeshift_make::Output::Mesh(e) if *e == ext))
        {
            // another mesh format (resin's STL): as `export` writes it
            write(&file.path, &objects).map_err(|e| Diagnostic::error(e, r))?;
            return Ok(Written {
                bodies: names(),
                mesh: Some((
                    objects.iter().map(|(_, m)| m.triangles.len()).sum(),
                    objects.iter().all(|(_, m)| m.report().watertight()),
                )),
            });
        }
        let shape = crate::manufacture::shape_of(objects.into_iter().next().map(|(_, m)| m));
        let job = makeshift_make::Job {
            shape: Some(&shape),
            ..makeshift_make::Job::new(&body.name, &m.requirements, &m.overrides)
        };
        let buf = if ext == ORDER_SHEET {
            let d = derivation.ok_or_else(|| {
                Diagnostic::error(format!("body `{}` has no derivation", body.name), r)
            })?;
            let files: Vec<String> = m
                .process
                .outputs()
                .iter()
                .map(|o| format!("{}.{}", body.name, o.ext()))
                .collect();
            makeshift_make::order::sheet(&*m.process, &job, d, &files).into_bytes()
        } else {
            m.process
                .write(ext, &job)
                .map_err(|e| Diagnostic::error(e, r))?
        };
        write_bytes(&file.path, &buf).map_err(|e| Diagnostic::error(e, r))?;
        return Ok(Written {
            bodies: names(),
            mesh: None,
        });
    }
    if is_step(&file.path) {
        let buf = step(k, outcome, file)?;
        write_bytes(&file.path, &buf).map_err(|e| Diagnostic::error(e, r))?;
        return Ok(Written {
            bodies: names(),
            mesh: None,
        });
    }
    let objects = meshes(k, outcome, file, q)?;
    let ext = file.path.extension().and_then(|e| e.to_str()).unwrap_or("");
    if ext.eq_ignore_ascii_case("3mf") {
        // made bodies take their `make`'s slicer settings and presets along
        write_3mf(&file.path, &objects, &slicer_configs(outcome, &objects))
    } else {
        write(&file.path, &objects)
    }
    .map_err(|e| Diagnostic::error(e, r))?;
    Ok(Written {
        bodies: names(),
        mesh: Some((
            objects.iter().map(|(_, m)| m.triangles.len()).sum(),
            objects.iter().all(|(_, m)| m.report().watertight()),
        )),
    })
}

/// The 3MF's slicer configs for `objects` (by body name): each body with
/// an fdm `make` gets its made settings, and the file selects the
/// profile's OrcaSlicer presets when every made body names the same
/// printer, print and bed, and a filament preset of its own (§16.7).
/// Bodies without a `make` print with the first filament.
pub fn slicer_configs(
    outcome: &Outcome,
    objects: &[(String, Mesh)],
) -> Vec<(&'static str, Vec<u8>)> {
    use makeshift_make::profile::Slicer;
    use makeshift_make::slicer::{self, Object, Project};
    // per object: the made settings, and the profile's presets with the
    // material's filament
    let made: Vec<Option<(&[slicer::Setting], Option<(&Slicer, &str)>)>> = objects
        .iter()
        .map(|(name, _)| {
            let b = outcome.bodies.iter().position(|b| &b.name == name)?;
            let m = outcome.makes.iter().find(|m| m.body == b)?;
            let d = outcome
                .intent
                .bodies
                .iter()
                .find(|r| &r.body == name)?
                .derivation
                .as_ref()?;
            // only processes with a slicer (fdm) have settings
            if d.slicer.is_empty() {
                return None;
            }
            let presets = m
                .process
                .profile()
                .map(|p| &p.slicer)
                .zip(d.slicer_filament.as_deref());
            Some((&d.slicer[..], presets))
        })
        .collect();
    let mut project: Option<Project> = None;
    let mut filament_of = vec![None; objects.len()];
    for (i, (_, presets)) in made
        .iter()
        .enumerate()
        .filter_map(|(i, m)| Some((i, m.as_ref()?)))
    {
        let Some((
            Slicer {
                printer: Some(printer),
                print: Some(print),
                bed,
            },
            filament,
        )) = presets
        else {
            project = None;
            break;
        };
        let p = project.get_or_insert_with(|| Project {
            printer: printer.clone(),
            print: print.clone(),
            filaments: Vec::new(),
            bed: bed.clone(),
        });
        if p.printer != *printer || p.print != *print || p.bed != *bed {
            // one project has one printer: settings only
            project = None;
            break;
        }
        filament_of[i] = Some(match p.filaments.iter().position(|f| f == filament) {
            Some(j) => j,
            None => {
                p.filaments.push(filament.to_string());
                p.filaments.len() - 1
            }
        });
    }
    let objs: Vec<Object> = objects
        .iter()
        .zip(&made)
        .zip(&filament_of)
        .map(|(((name, mesh), m), &filament)| Object {
            name,
            triangles: mesh.triangles.len(),
            settings: m.map_or(&[][..], |(s, _)| s),
            filament,
        })
        .collect();
    slicer::model_configs(&objs, project.as_ref())
}

/// A 3MF of `objects` with `extra` entries (slicer configs).
fn write_3mf(
    path: &Path,
    objects: &[(String, Mesh)],
    extra: &[(&'static str, Vec<u8>)],
) -> Result<(), String> {
    let objs: Vec<(&str, &Mesh)> = objects.iter().map(|(n, m)| (n.as_str(), m)).collect();
    let extra: Vec<(&str, &[u8])> = extra.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    let mut buf = Vec::new();
    write_3mf_package(&objs, &extra, &mut buf).map_err(|e| e.to_string())?;
    write_bytes(path, &buf)
}

fn write_bytes(path: &Path, buf: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent()
        && !dir.as_os_str().is_empty()
    {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(path, buf).map_err(|e| format!("{}: {e}", path.display()))
}

/// Writes meshes by the file's extension: `.3mf` (one object per body) or
/// `.stl` (all bodies merged). STEP goes through [`write_file`].
pub fn write(path: &Path, objects: &[(String, Mesh)]) -> Result<(), String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut buf = Vec::new();
    match ext.as_str() {
        "3mf" => {
            let objs: Vec<(&str, &Mesh)> = objects.iter().map(|(n, m)| (n.as_str(), m)).collect();
            write_3mf_objects(&objs, &mut buf).map_err(|e| e.to_string())?;
        }
        "stl" => {
            let mut all = Mesh::default();
            for (_, m) in objects {
                let base = all.positions.len() as u32;
                all.positions.extend(m.positions.iter().copied());
                all.triangles
                    .extend(m.triangles.iter().map(|t| t.map(|i| i + base)));
                all.face_of_tri.extend(m.face_of_tri.iter().copied());
            }
            let name: Vec<&str> = objects.iter().map(|(n, _)| n.as_str()).collect();
            write_stl(&all, &name.join("+"), &mut buf).map_err(|e| e.to_string())?;
        }
        "step" | "stp" => {
            return Err(
                "STEP is written from the B-rep, not from meshes (use `write_file`)".into(),
            );
        }
        other => {
            return Err(format!(
                "unknown export format `.{other}` (use .3mf, .stl or .step)"
            ));
        }
    }
    write_bytes(path, &buf)
}
