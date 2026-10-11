//! makeshift desktop shell (Tauri 2). The frontend lives in `app/src/`.
//!
//! Commands:
//! - `render(source)` → binary mesh payload (see `mesh.rs`): the source
//!   evaluated by `makeshift-eval` on the OCCT kernel (`model.rs`).
//! - `select_reference(source, body, edges, expand, face)` → `RefResult`:
//!   the most stable reference text for viewport-selected edges (global
//!   edge ids of a render of exactly `source`), optionally widened by an
//!   expansion (`"loop"`, `"parallel"`), verified by re-evaluation
//!   (`model.rs`, `makeshift_eval::refwriter`).
//! - `bench_mesh(triangles)` / `bench_mesh_json(triangles)` → a synthetic
//!   torus as the binary payload or as JSON arrays (IPC benchmark only).
//! - `new_file`, `open_file`, `save_file`, `forget_file`: File → New /
//!   Open… / Save / Save As… (`files.rs`). The File menu's items emit `menu-file`.
//! - `export_file(source, suggested_name)`: File → Export… to `.3mf` /
//!   `.stl`, like `makeshift render -o` (`export.rs`).
//! - `log`, `bench_config`, `app_ready`, `quit`: spike instrumentation, so
//!   measurements can be collected from the terminal without looking at the
//!   window.

pub mod bench_mesh;
pub mod export;
pub mod files;
pub mod mesh;
#[cfg(not(target_os = "ios"))]
pub mod model;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use tauri::ipc::Response;

static START: OnceLock<Instant> = OnceLock::new();

/// The newest render request. Evaluation can take a second (06_knob), so
/// requests queue behind [`EVAL`]; one that is no longer the newest when
/// its turn comes is skipped instead of evaluated.
static LATEST: AtomicU64 = AtomicU64::new(0);
/// One evaluation at a time: they are CPU-bound, and the machine has 8 GB.
static EVAL: Mutex<()> = Mutex::new(());

/// Evaluate the source and return the binary mesh payload.
///
/// The work runs on a blocking worker thread, never on the main (UI) thread.
#[tauri::command]
async fn render(source: String) -> Response {
    let generation = LATEST.fetch_add(1, Ordering::SeqCst) + 1;
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        let _turn = EVAL.lock().unwrap_or_else(|e| e.into_inner());
        if LATEST.load(Ordering::SeqCst) != generation {
            return stale_bytes();
        }
        render_bytes(&source)
    })
    .await
    .unwrap_or_else(|e| failed_bytes(&format!("render worker failed: {e}")));
    Response::new(bytes)
}

#[cfg(not(target_os = "ios"))]
pub fn render_bytes(source: &str) -> Vec<u8> {
    let (mesh, meta) = model::render(source);
    mesh.encode(&meta)
}

#[cfg(target_os = "ios")]
pub fn render_bytes(_source: &str) -> Vec<u8> {
    failed_bytes("unsupported: evaluation on iPadOS (the OCCT kernel is not built for iOS yet, ADR 0001)")
}

fn stale_bytes() -> Vec<u8> {
    let meta = mesh::Meta { source_kind: "eval".into(), stale: true, ..Default::default() };
    mesh::Mesh::default().encode(&meta)
}

fn failed_bytes(msg: &str) -> Vec<u8> {
    let meta = mesh::Meta {
        source_kind: "eval".into(),
        diagnostics: vec![mesh::DiagInfo {
            severity: "error".into(),
            from: 0,
            to: 0,
            message: msg.into(),
            label: None,
            help: None,
        }],
        ..Default::default()
    };
    mesh::Mesh::default().encode(&meta)
}

/// The reference for edges selected in the viewport (design doc §3.4).
/// Waits for its turn behind [`EVAL`] like a render, on a worker thread.
#[tauri::command]
async fn select_reference(
    source: String,
    body: String,
    edges: Vec<u32>,
    expand: Option<String>,
    face: Option<u32>,
) -> mesh::RefResult {
    tauri::async_runtime::spawn_blocking(move || {
        let _turn = EVAL.lock().unwrap_or_else(|e| e.into_inner());
        select_reference_now(&source, &body, &edges, expand.as_deref(), face)
    })
    .await
    .unwrap_or_else(|e| mesh::RefResult {
        message: Some(format!("reference worker failed: {e}")),
        ..Default::default()
    })
}

#[cfg(not(target_os = "ios"))]
fn select_reference_now(
    source: &str,
    body: &str,
    edges: &[u32],
    expand: Option<&str>,
    face: Option<u32>,
) -> mesh::RefResult {
    model::select_reference(source, body, edges, expand, face)
}

#[cfg(target_os = "ios")]
fn select_reference_now(
    _source: &str,
    _body: &str,
    _edges: &[u32],
    _expand: Option<&str>,
    _face: Option<u32>,
) -> mesh::RefResult {
    mesh::RefResult {
        message: Some("unsupported: evaluation on iPadOS (the OCCT kernel is not built for iOS yet, ADR 0001)".into()),
        ..Default::default()
    }
}

/// A synthetic mesh of about `triangles` triangles (benchmark).
#[tauri::command]
async fn bench_mesh(triangles: usize) -> Response {
    let (mesh, meta) = bench_mesh::render(triangles);
    Response::new(mesh.encode(&meta))
}

/// The same mesh as JSON number arrays, to compare against the binary path.
#[tauri::command]
async fn bench_mesh_json(triangles: usize) -> mesh::MeshJson {
    let (mesh, meta) = bench_mesh::render(triangles);
    mesh::MeshJson {
        positions: mesh.positions,
        normals: mesh.normals,
        indices: mesh.indices,
        face_ids: mesh.face_ids,
        edge_points: mesh.edge_points,
        edge_ids: mesh.edge_ids,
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
    let builder = tauri::Builder::default().plugin(tauri_plugin_dialog::init());
    #[cfg(desktop)]
    let builder = builder.menu(files::menu).on_menu_event(files::on_menu_event);
    builder
        .invoke_handler(tauri::generate_handler![
            render,
            select_reference,
            files::new_file,
            files::open_file,
            files::save_file,
            files::forget_file,
            export::export_file,
            bench_mesh,
            bench_mesh_json,
            log,
            bench_config,
            app_ready,
            quit
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
