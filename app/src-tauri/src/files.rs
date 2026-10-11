//! File → New / Open… / Save / Save As… for `.shift` sources.
//!
//! The path of the current document lives here, not in the webview: Open
//! and Save As set it from a native dialog, and Save writes only there, so
//! the frontend never hands the Rust side a path to write to.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The file the editor's text belongs to (`None`: an example or a new text).
static CURRENT: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The current document's path, if it is a file.
pub fn current_path() -> Option<PathBuf> {
    CURRENT.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn set_current(p: Option<PathBuf>) {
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
/// As… (⇧⌘S) and Export… (⇧⌘E) at the top of the File menu. Choosing one
/// emits `menu-file` with the item id (`new`, `open`, `save`, `save-as`,
/// `export`); the
/// frontend does the rest.
#[cfg(desktop)]
pub fn menu(app: &tauri::AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{Menu, MenuItem, MenuItemKind, PredefinedMenuItem, Submenu};
    let menu = Menu::default(app)?;
    let new = MenuItem::with_id(app, "new", "New", true, Some("CmdOrCtrl+N"))?;
    let open = MenuItem::with_id(app, "open", "Open…", true, Some("CmdOrCtrl+O"))?;
    let save = MenuItem::with_id(app, "save", "Save", true, Some("CmdOrCtrl+S"))?;
    let save_as = MenuItem::with_id(app, "save-as", "Save As…", true, Some("CmdOrCtrl+Shift+S"))?;
    let export = MenuItem::with_id(app, "export", "Export…", true, Some("CmdOrCtrl+Shift+E"))?;
    let file = menu.items()?.into_iter().find_map(|item| match item {
        MenuItemKind::Submenu(s) if s.text().is_ok_and(|t| t == "File") => Some(s),
        _ => None,
    });
    match file {
        Some(file) => {
            file.prepend(&PredefinedMenuItem::separator(app)?)?;
            file.prepend(&export)?;
            file.prepend(&PredefinedMenuItem::separator(app)?)?;
            file.prepend(&save_as)?;
            file.prepend(&save)?;
            file.prepend(&open)?;
            file.prepend(&new)?;
        }
        // no File menu on this platform's default: add one after the app menu
        None => menu.insert(&Submenu::with_items(app, "File", true, &[&new, &open, &save, &save_as, &PredefinedMenuItem::separator(app)?, &export])?, 1)?,
    }
    Ok(menu)
}

/// Forward File menu choices to the frontend.
#[cfg(desktop)]
pub fn on_menu_event(app: &tauri::AppHandle, event: tauri::menu::MenuEvent) {
    use tauri::Emitter;
    let id = event.id().as_ref();
    if matches!(id, "new" | "open" | "save" | "save-as" | "export") {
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
