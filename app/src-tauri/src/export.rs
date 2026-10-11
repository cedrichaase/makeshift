//! File → Export…: the editor's text, evaluated and written to one `.3mf`
//! or `.stl` file chosen in a native save dialog.
//!
//! This is `makeshift render -o FILE`: the same plan, export orientation
//! (`rotate:` / `move:`, resting on the bed) and print tessellation as the
//! CLI.

use std::path::{Path, PathBuf};

/// What an export wrote.
#[derive(Debug, serde::Serialize)]
pub struct Exported {
    pub path: String,
    pub name: String,
    /// The exported bodies, in file order.
    pub bodies: Vec<String>,
    pub triangles: usize,
    pub watertight: bool,
}

/// Ask where to export (suggesting `suggested_name`, a stem without
/// extension), then evaluate `source` and write the file. `Ok(None)` when
/// the user cancels. Evaluation errors come back as the first diagnostic's
/// message; the viewport already shows them all.
#[tauri::command]
pub async fn export_file(
    app: tauri::AppHandle,
    source: String,
    suggested_name: String,
) -> Result<Option<Exported>, String> {
    let Some(path) = pick_export_path(&app, &suggested_name)? else {
        return Ok(None);
    };
    tauri::async_runtime::spawn_blocking(move || {
        let _turn = crate::EVAL.lock().unwrap_or_else(|e| e.into_inner());
        export_to(&source, &path).map(Some)
    })
    .await
    .map_err(|e| format!("export worker failed: {e}"))?
}

#[cfg(desktop)]
fn pick_export_path(app: &tauri::AppHandle, suggested: &str) -> Result<Option<PathBuf>, String> {
    use tauri_plugin_dialog::DialogExt;
    let stem = match suggested.trim() {
        "" => "untitled",
        s => s,
    };
    let mut dialog = app
        .dialog()
        .file()
        .set_title("Export the model")
        .add_filter("3MF", &["3mf"])
        .add_filter("STL", &["stl"])
        .set_file_name(format!("{stem}.3mf"));
    if let Some(dir) = crate::files::current_path().as_deref().and_then(Path::parent) {
        dialog = dialog.set_directory(dir);
    }
    let Some(picked) = dialog.blocking_save_file() else {
        return Ok(None);
    };
    let mut path = picked.into_path().map_err(|e| format!("cannot export there: {e}"))?;
    if path.extension().is_none() {
        path.set_extension("3mf");
    }
    Ok(Some(path))
}

#[cfg(not(desktop))]
fn pick_export_path(_app: &tauri::AppHandle, _suggested: &str) -> Result<Option<PathBuf>, String> {
    Err("unsupported: exporting on iPadOS is not implemented yet".into())
}

/// Evaluate `source` and write every exported body into `path` (`.3mf`: one
/// object per body; `.stl`: merged).
#[cfg(not(target_os = "ios"))]
pub fn export_to(source: &str, path: &Path) -> Result<Exported, String> {
    use makeshift_eval::render::{self, MeshQuality};
    use makeshift_eval::{Options, evaluate};
    use makeshift_kernel::OcctKernel;

    let mut k = OcctKernel::new();
    let outcome = evaluate(&mut k, source, &Options { overrides: Vec::new() }).map_err(|f| {
        f.diagnostics
            .first()
            .map_or_else(|| "evaluation failed".to_string(), |d| format!("the model has errors: {}", d.message))
    })?;
    // `-o` semantics: one planned file, so the source path is never used.
    let plan = render::plan(&outcome, Path::new(""), Some(path), None).map_err(|d| d.message)?;
    let mut objects = Vec::new();
    for f in &plan {
        objects.extend(render::meshes(&k, &outcome, f, MeshQuality::default()).map_err(|d| d.message)?);
    }
    render::write(path, &objects)?;
    Ok(Exported {
        path: path.display().to_string(),
        name: crate::files::name_of(path),
        bodies: objects.iter().map(|(n, _)| n.clone()).collect(),
        triangles: objects.iter().map(|(_, m)| m.triangles.len()).sum(),
        watertight: objects.iter().all(|(_, m)| m.report().watertight()),
    })
}

#[cfg(target_os = "ios")]
pub fn export_to(_source: &str, _path: &Path) -> Result<Exported, String> {
    Err("unsupported: evaluation on iPadOS (the OCCT kernel is not built for iOS yet, ADR 0001)".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO: &str = "makeshift 0.1\n\nbody a\n  box size: (10, 10, 10)\n\nbody b\n  box size: (5, 5, 5) at: (20, 0, 0)\n";

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("makeshift-export-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn exports_3mf_and_stl() {
        let dir = scratch("ok");
        let three = export_to(TWO, &dir.join("two.3mf")).unwrap();
        assert_eq!(three.bodies, ["a", "b"]);
        assert_eq!(three.name, "two.3mf");
        assert!(three.watertight);
        assert_eq!(three.triangles, 24);
        let zip = std::fs::read(dir.join("two.3mf")).unwrap();
        assert!(zip.starts_with(b"PK"));
        let stl = export_to(TWO, &dir.join("two.stl")).unwrap();
        assert_eq!(stl.triangles, 24);
        // binary STL: 80-byte header, u32 count, 50 bytes per triangle
        assert_eq!(std::fs::metadata(dir.join("two.stl")).unwrap().len(), 84 + 50 * 24);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn same_source_same_bytes() {
        let dir = scratch("same");
        let src = include_str!("../../../examples/01_spacer.shift");
        export_to(src, &dir.join("app.3mf")).unwrap();
        export_to(src, &dir.join("again.3mf")).unwrap();
        assert_eq!(std::fs::read(dir.join("app.3mf")).unwrap(), std::fs::read(dir.join("again.3mf")).unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn errors_are_messages_and_write_nothing() {
        let dir = scratch("err");
        let p = dir.join("bad.3mf");
        let e = export_to("makeshift 0.1\n\nbody a\n  box size: (10, 10)\n", &p).unwrap_err();
        assert!(e.starts_with("the model has errors: "), "{e}");
        assert!(export_to(TWO, &dir.join("x.step")).unwrap_err().starts_with("unsupported: STEP"));
        assert!(!p.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
