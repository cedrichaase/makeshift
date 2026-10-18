//! Easter eggs, switched on by hand in `makeshift.ini` in the app's config
//! directory (on macOS `~/Library/Application Support/com.cedrichaase.makeshift/`).
//! Deliberately not reachable from the UI:
//!
//! ```ini
//! Clippy=1   ; the Simplify panel as told by a paperclip
//! ```

use serde::Serialize;
use tauri::Manager;

#[derive(Debug, Default, PartialEq, Serialize)]
pub struct EasterEggs {
    pub clippy: bool,
}

/// Parse the ini text: `key=value` lines, keys case-insensitive, `;` and `#`
/// start comments, `[sections]` are ignored. `1`, `true`, `yes` and `on`
/// switch a key on.
pub fn parse(text: &str) -> EasterEggs {
    let mut eggs = EasterEggs::default();
    for line in text.lines() {
        let line = line.split([';', '#']).next().unwrap_or("").trim();
        let Some((key, value)) = line.split_once('=') else { continue };
        let on = matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on");
        if key.trim().eq_ignore_ascii_case("clippy") {
            eggs.clippy = on;
        }
    }
    eggs
}

/// The easter eggs switched on in `makeshift.ini`; none if it is missing.
#[tauri::command]
pub fn easter_eggs(app: tauri::AppHandle) -> EasterEggs {
    app.path()
        .app_config_dir()
        .ok()
        .and_then(|dir| std::fs::read_to_string(dir.join("makeshift.ini")).ok())
        .map(|text| parse(&text))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clippy_is_off_unless_switched_on() {
        assert!(!parse("").clippy);
        assert!(!parse("Clippy=0").clippy);
        assert!(!parse("; Clippy=1").clippy);
        assert!(!parse("Clippy").clippy);
        assert!(parse("Clippy=1").clippy);
        assert!(parse("[makeshift]\n  clippy = yes  ; hi\n").clippy);
        assert!(!parse("Clippy=1\nClippy=off").clippy);
    }
}
