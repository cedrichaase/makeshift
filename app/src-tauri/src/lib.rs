//! makeshift desktop shell (Tauri 2). The frontend lives in `app/src/`.
//!
//! Commands:
//! - `render(source)` → binary mesh payload (see `mesh.rs`). Stubbed by
//!   `stub.rs` until the evaluator and kernel exist.
//! - `render_json(source)` → the same mesh as JSON arrays (benchmark only).
//! - `log`, `bench_config`, `app_ready`, `quit`: spike instrumentation, so
//!   measurements can be collected from the terminal without looking at the
//!   window.

pub mod mesh;
pub mod stub;

use std::sync::OnceLock;
use std::time::Instant;

use tauri::ipc::Response;

static START: OnceLock<Instant> = OnceLock::new();

/// Render the source and return the binary mesh payload.
///
/// `async` so it runs on Tauri's thread pool instead of the main (UI) thread.
#[tauri::command]
async fn render(source: String) -> Response {
    Response::new(render_bytes(&source))
}

pub fn render_bytes(source: &str) -> Vec<u8> {
    let (mesh, meta) = stub::render(source);
    mesh.encode(&meta)
}

/// The same mesh as JSON number arrays, to compare against the binary path.
#[tauri::command]
async fn render_json(source: String) -> mesh::MeshJson {
    let (mesh, meta) = stub::render(&source);
    mesh::MeshJson {
        positions: mesh.positions,
        normals: mesh.normals,
        indices: mesh.indices,
        face_ids: mesh.face_ids,
        meta,
    }
}

#[tauri::command]
fn log(msg: String) {
    emit(&format!("[frontend] {msg}"));
}

/// Print to stderr; on iOS also append to `$TMPDIR/makeshift.log` inside the
/// app container, because stderr does not reach `simctl launch --console`.
/// Read it with `cat "$(xcrun simctl get_app_container booted org.makeshift.app data)/tmp/makeshift.log"`.
fn emit(line: &str) {
    eprintln!("{line}");
    #[cfg(target_os = "ios")]
    {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(std::env::temp_dir().join("makeshift.log"))
        {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// `MAKESHIFT_BENCH=1` makes the frontend run its benchmark, log the results
/// and quit.
#[tauri::command]
fn bench_config() -> Option<String> {
    std::env::var("MAKESHIFT_BENCH").ok()
}

/// Called by the frontend after its first rendered frame.
#[tauri::command]
fn app_ready() -> f64 {
    let ms = START.get().map(|s| s.elapsed().as_secs_f64() * 1000.0).unwrap_or(0.0);
    emit(&format!("[startup] process start → first frame: {ms:.0} ms (pid {})", std::process::id()));
    ms
}

#[tauri::command]
fn quit(app: tauri::AppHandle) {
    app.exit(0);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    START.get_or_init(Instant::now);
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![render, render_json, log, bench_config, app_ready, quit])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
