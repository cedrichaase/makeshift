//! File → New / Open… / Save / Save As… for `.shift` sources.
//!
//! The path of the current document lives here, not in the webview: Open
//! and Save As set it from a native dialog, and Save writes only there, so
//! the frontend never hands the Rust side a path to write to.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The file the editor's text belongs to (`None`: an example or a new text).
static CURRENT: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The editor's text is a bundled example (what it shows at start).
static EXAMPLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// The corpus the bundled examples come from, for the files they name
/// (`examples/emblem.svg`). Only there when the app runs from the repo.
const EXAMPLES_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");

/// The current document's path, if it is a file.
pub fn current_path() -> Option<PathBuf> {
    CURRENT.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The directory relative file names in the source (`svg "logo.svg"`) are
/// relative to: the current document's, or the corpus for an example.
/// `None` for a new text that is not a file yet.
pub fn base_dir() -> Option<PathBuf> {
    match current_path() {
        Some(p) => p.parent().map(Path::to_path_buf),
        None if EXAMPLE.load(std::sync::atomic::Ordering::Relaxed) => {
            Some(PathBuf::from(EXAMPLES_DIR)).filter(|d| d.is_dir())
        }
        None => None,
    }
}

/// Options for evaluating the editor's text: relative file names resolve
/// next to the current document.
#[cfg(not(target_os = "ios"))]
pub fn eval_options() -> makeshift_eval::Options {
    makeshift_eval::Options { base_dir: base_dir(), ..Default::default() }
}

fn set_current(p: Option<PathBuf>) {
    EXAMPLE.store(false, std::sync::atomic::Ordering::Relaxed);
    *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = p;
}

/// A `.shift` file the user opened.
#[derive(Debug, serde::Serialize)]
pub struct OpenedFile {
    pub path: String,
    pub name: String,
    pub text: String,
}

/// Where a save went.
#[derive(Debug, serde::Serialize)]
pub struct SavedFile {
    pub path: String,
    pub name: String,
}

pub fn name_of(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// File → Open…: a native file picker, then read the file. `Ok(None)` when
/// the user cancels. The file becomes the current document.
///
/// `async` so the blocking picker runs on a worker thread, not the main one.
#[tauri::command]
pub async fn open_file(app: tauri::AppHandle) -> Result<Option<OpenedFile>, String> {
    #[cfg(desktop)]
    {
        use tauri_plugin_dialog::DialogExt;
        let Some(picked) = app
            .dialog()
            .file()
            .set_title("Open a makeshift file")
            .add_filter("makeshift", &["shift"])
            .blocking_pick_file()
        else {
            return Ok(None);
        };
        let path = picked.into_path().map_err(|e| format!("cannot open this file: {e}"))?;
        let f = read_source(&path)?;
        set_current(Some(path));
        Ok(Some(f))
    }
    #[cfg(not(desktop))]
    {
        let _ = app;
        Err("unsupported: opening files on iPadOS is not implemented yet".into())
    }
}

/// File → Save / Save As…: write `text` to the current document, or, for
/// Save As or when there is none yet, to a path from a native save dialog
/// (suggesting `suggested_name`). `Ok(None)` when the user cancels.
#[tauri::command]
pub async fn save_file(
    app: tauri::AppHandle,
    text: String,
    save_as: bool,
    suggested_name: String,
) -> Result<Option<SavedFile>, String> {
    let path = match current_path() {
        Some(p) if !save_as => p,
        _ => match pick_save_path(&app, &suggested_name)? {
            Some(p) => p,
            None => return Ok(None),
        },
    };
    write_source(&path, &text)?;
    set_current(Some(path.clone()));
    Ok(Some(SavedFile { path: path.display().to_string(), name: name_of(&path) }))
}

/// An SVG file picked for import, as the `svg` entity should name it.
#[derive(Debug, serde::Serialize)]
pub struct PickedSvg {
    /// The file name as a string literal: relative to the document when the
    /// file is in its directory or below, otherwise absolute.
    pub literal: String,
    pub name: String,
    /// Width and height (mm) of its filled shapes at the file's own size.
    pub size: (f64, f64),
}

/// File → Import SVG…: a native file picker for an `.svg`. `Ok(None)` when
/// the user cancels. The file must import (it has filled shapes), so a bad
/// file is reported here rather than as an error in the new text.
#[tauri::command]
pub async fn pick_svg(app: tauri::AppHandle) -> Result<Option<PickedSvg>, String> {
    #[cfg(desktop)]
    {
        use tauri_plugin_dialog::DialogExt;
        let mut dialog = app.dialog().file().set_title("Import an SVG drawing").add_filter("SVG", &["svg"]);
        if let Some(dir) = base_dir() {
            dialog = dialog.set_directory(dir);
        }
        let Some(picked) = dialog.blocking_pick_file() else {
            return Ok(None);
        };
        let path = picked.into_path().map_err(|e| format!("cannot open this file: {e}"))?;
        let size = makeshift_eval::svg::natural_size(&path)?;
        Ok(Some(PickedSvg { literal: svg_literal(&path, base_dir().as_deref()), name: name_of(&path), size }))
    }
    #[cfg(not(desktop))]
    {
        let _ = app;
        Err("unsupported: importing files on iPadOS is not implemented yet".into())
    }
}

/// How the source names `path`: relative to `base` when it is inside it
/// (with `/` separators), otherwise absolute.
#[cfg(not(target_os = "ios"))]
pub fn svg_literal(path: &Path, base: Option<&Path>) -> String {
    let rel = base.and_then(|b| path.strip_prefix(b).ok()).map(|r| {
        r.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
    });
    makeshift_eval::svg::string_literal(&rel.unwrap_or_else(|| path.display().to_string()))
}

/// File → New: the text of a new, empty document, which is only the
/// version header. It is not a file yet, so Save asks where.
#[tauri::command]
pub fn new_file() -> String {
    set_current(None);
    new_source()
}

pub fn new_source() -> String {
    format!("makeshift {}\n", makeshift_syntax::LANGUAGE_VERSION)
}

/// The editor switched to text that is not a file (an example).
#[tauri::command]
pub fn forget_file() {
    set_current(None);
    EXAMPLE.store(true, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(desktop)]
fn pick_save_path(app: &tauri::AppHandle, suggested: &str) -> Result<Option<PathBuf>, String> {
    use tauri_plugin_dialog::DialogExt;
    let mut name = suggested.trim().to_string();
    if name.is_empty() {
        name = "untitled".into();
    }
    if !name.ends_with(".shift") {
        name.push_str(".shift");
    }
    let mut dialog = app
        .dialog()
        .file()
        .set_title("Save the makeshift file")
        .add_filter("makeshift", &["shift"])
        .set_file_name(&name);
    if let Some(dir) = current_path().as_deref().and_then(Path::parent) {
        dialog = dialog.set_directory(dir);
    }
    let Some(picked) = dialog.blocking_save_file() else {
        return Ok(None);
    };
    let mut path = picked.into_path().map_err(|e| format!("cannot save there: {e}"))?;
    if path.extension().is_none() {
        path.set_extension("shift");
    }
    Ok(Some(path))
}

#[cfg(not(desktop))]
fn pick_save_path(_app: &tauri::AppHandle, _suggested: &str) -> Result<Option<PathBuf>, String> {
    Err("unsupported: saving files on iPadOS is not implemented yet".into())
}

pub fn read_source(path: &Path) -> Result<OpenedFile, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = String::from_utf8(bytes).map_err(|_| format!("{}: not UTF-8 text", path.display()))?;
    Ok(OpenedFile { path: path.display().to_string(), name: name_of(path), text })
}

/// Write via a temporary file in the same directory and a rename, so a
/// crash or a full disk never leaves a half-written source behind.
pub fn write_source(path: &Path, text: &str) -> Result<(), String> {
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let tmp = dir.join(format!(".{}.{}.tmp", name_of(path), std::process::id()));
    std::fs::write(&tmp, text).map_err(err)?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        err(e)
    })
}

/// The platform's default menu, with New (⌘N), Open… (⌘O), Save (⌘S), Save
/// As… (⇧⌘S), Import SVG… (⇧⌘I) and Export… (⇧⌘E) at the top of the File
/// menu. Choosing one emits `menu-file` with the item id (`new`, `open`,
/// `save`, `save-as`, `import-svg`, `export`); the frontend does the rest.
#[cfg(desktop)]
pub fn menu(app: &tauri::AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    build_menu(app, &[])
}

/// `menu`, plus File → Open Example with one item per name when there are
/// any. Choosing an example emits `menu-file` with `example:<name>`.
#[cfg(desktop)]
fn build_menu(app: &tauri::AppHandle, examples: &[String]) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{IsMenuItem, Menu, MenuItem, MenuItemKind, PredefinedMenuItem, Submenu};
    let menu = Menu::default(app)?;
    let new = MenuItem::with_id(app, "new", "New", true, Some("CmdOrCtrl+N"))?;
    let open = MenuItem::with_id(app, "open", "Open…", true, Some("CmdOrCtrl+O"))?;
    let example_items = examples
        .iter()
        .map(|name| MenuItem::with_id(app, format!("example:{name}"), name, true, None::<&str>))
        .collect::<tauri::Result<Vec<_>>>()?;
    let example_refs: Vec<&dyn IsMenuItem<tauri::Wry>> = example_items.iter().map(|i| i as _).collect();
    let open_example = Submenu::with_items(app, "Open Example", !examples.is_empty(), &example_refs)?;
    let save = MenuItem::with_id(app, "save", "Save", true, Some("CmdOrCtrl+S"))?;
    let save_as = MenuItem::with_id(app, "save-as", "Save As…", true, Some("CmdOrCtrl+Shift+S"))?;
    let import_svg = MenuItem::with_id(app, "import-svg", "Import SVG…", true, Some("CmdOrCtrl+Shift+I"))?;
    let export = MenuItem::with_id(app, "export", "Export…", true, Some("CmdOrCtrl+Shift+E"))?;
    let file = menu.items()?.into_iter().find_map(|item| match item {
        MenuItemKind::Submenu(s) if s.text().is_ok_and(|t| t == "File") => Some(s),
        _ => None,
    });
    match file {
        Some(file) => {
            file.prepend(&PredefinedMenuItem::separator(app)?)?;
            file.prepend(&export)?;
            file.prepend(&import_svg)?;
            file.prepend(&PredefinedMenuItem::separator(app)?)?;
            file.prepend(&save_as)?;
            file.prepend(&save)?;
            file.prepend(&open_example)?;
            file.prepend(&open)?;
            file.prepend(&new)?;
        }
        // no File menu on this platform's default: add one after the app menu
        None => menu.insert(
            &Submenu::with_items(
                app,
                "File",
                true,
                &[&new, &open, &open_example, &save, &save_as, &PredefinedMenuItem::separator(app)?, &import_svg, &export],
            )?,
            1,
        )?,
    }
    Ok(menu)
}

/// Fill File → Open Example (the examples live in the frontend). Items can't
/// be added to the installed macOS menu, so this rebuilds and replaces it.
/// Without a menu (iPadOS) this does nothing.
#[tauri::command]
pub fn set_examples(app: tauri::AppHandle, names: Vec<String>) -> Result<(), String> {
    #[cfg(desktop)]
    app.set_menu(build_menu(&app, &names).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    #[cfg(not(desktop))]
    let _ = (app, names);
    Ok(())
}

/// Forward File menu choices to the frontend.
#[cfg(desktop)]
pub fn on_menu_event(app: &tauri::AppHandle, event: tauri::menu::MenuEvent) {
    use tauri::Emitter;
    let id = event.id().as_ref();
    if matches!(id, "new" | "open" | "save" | "save-as" | "import-svg" | "export") || id.starts_with("example:") {
        let _ = app.emit("menu-file", id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("makeshift-files-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn svg_literal_is_relative_inside_the_document_dir() {
        let base = Path::new("/work/parts");
        assert_eq!(svg_literal(Path::new("/work/parts/art/logo.svg"), Some(base)), "\"art/logo.svg\"");
        assert_eq!(svg_literal(Path::new("/work/other/logo.svg"), Some(base)), "\"/work/other/logo.svg\"");
        assert_eq!(svg_literal(Path::new("/tmp/{a}.svg"), None), "\"/tmp/{{a}}.svg\"");
    }

    #[test]
    fn new_source_is_only_the_header() {
        assert_eq!(new_source(), "makeshift 0.1\n");
    }

    #[test]
    fn read_source_returns_name_and_text() {
        let path = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/01_spacer.shift"));
        let f = read_source(path).unwrap();
        assert_eq!(f.name, "01_spacer.shift");
        assert!(f.text.starts_with("makeshift 0.1"));
        let dir = scratch("read");
        let bad = dir.join("bad.shift");
        std::fs::write(&bad, [0xff, 0xfe, 0x00]).unwrap();
        assert!(read_source(&bad).unwrap_err().ends_with("not UTF-8 text"));
        assert!(read_source(&dir.join("missing.shift")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn write_source_replaces_the_file_and_leaves_no_temp() {
        let dir = scratch("write");
        let p = dir.join("part ä.shift");
        std::fs::write(&p, "old\n").unwrap();
        write_source(&p, "makeshift 0.1\n\n# ä😀\n").unwrap();
        assert_eq!(read_source(&p).unwrap().text, "makeshift 0.1\n\n# ä😀\n");
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, vec![std::ffi::OsString::from("part ä.shift")]);
        // a directory that does not exist fails without creating anything
        assert!(write_source(&dir.join("nope/x.shift"), "x").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
