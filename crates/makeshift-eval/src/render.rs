//! Export planning and writing (spec §11): which bodies go into which
//! file, in which orientation, resting on z = 0.

use std::path::{Path, PathBuf};

use makeshift_kernel::export::{write_3mf_objects, write_stl};
use makeshift_kernel::{Kernel, Mesh};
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
    if reqs.is_empty() {
        for (i, b) in outcome.bodies.iter().enumerate() {
            if b.shape.is_some() {
                reqs.push((
                    None,
                    Group {
                        bodies: vec![i],
                        rotate: [0.0; 3],
                        move_by: [0.0; 3],
                        on_bed: true,
                    },
                    None,
                ));
            }
        }
    }
    if reqs.is_empty() {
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
        });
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

/// Writes meshes by the file's extension: `.3mf` (one object per body) or
/// `.stl` (all bodies merged).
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
        "step" | "stp" => return Err("unsupported: STEP export is not implemented yet".into()),
        other => {
            return Err(format!(
                "unknown export format `.{other}` (use .3mf or .stl)"
            ));
        }
    }
    if let Some(dir) = path.parent()
        && !dir.as_os_str().is_empty()
    {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(path, buf).map_err(|e| format!("{}: {e}", path.display()))
}
