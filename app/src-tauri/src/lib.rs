//! makeshift desktop shell (Tauri 2). The frontend lives in `app/src/`.
//!
//! Commands:
//! - `render(source, on_progress)` → binary mesh payload (see `mesh.rs`):
//!   the source evaluated by `makeshift-eval` on the OCCT kernel
//!   (`model.rs`). A new request cancels the one running. `on_progress`, a
//!   channel, hears how far the render has got (0–1) while it runs.
//! - `cancel_render()`: cancel the running render (the source changed, so
//!   its result is stale; the debounced `render` follows).
//! - `select_reference(source, body, edges, expand, face)` → `RefResult`:
//!   the most stable reference text for viewport-selected edges (global
//!   edge ids of a render of exactly `source`), optionally widened by an
//!   expansion (`"loop"`, `"parallel"`), verified by re-evaluation
//!   (`model.rs`, `makeshift_eval::refwriter`).
//! - `select_faces(source, body, faces, expand)` → `RefResult`: Whole
//!   feature (`"feature"`), Edges between (`"shared"`) or Face edges
//!   (`"edges"`) for selected faces, or `"exact"`: a reference naming
//!   just them (⌘C, Copy reference).
//! - `intents(source)` → `IntentsResult`: the Simplify panel's verified
//!   intent suggestions (ADR 0003, `makeshift_eval::intent`), computed as
//!   the lowest-priority job on the engine (a render cancels it).
//! - `remedies(source)` → `RemediesResult`: the Fix panel's verified
//!   rewrites for the design-rule findings of the file's `make`s (spec
//!   §16.6, `makeshift_eval::remedy`), scheduled like `intents`.
//! - `reference_view(source, body, heat)` → binary payload: the reference
//!   ghost, its face rows and (with `heat`) the body with its signed deviation
//!   per vertex (`reference_view.rs`, concept §3.13).
//! - `bench_mesh(triangles)` / `bench_mesh_json(triangles)` → a synthetic
//!   torus as the binary payload or as JSON arrays (IPC benchmark only).
//! - `new_file`, `open_file`, `save_file`, `forget_file`: File → New /
//!   Open… / Open Example / Save / Save As… (`files.rs`). The File menu's items emit `menu-file`.
//! - `export_file(source, suggested_name)`: File → Export… to `.3mf` /
//!   `.stl`, like `makeshift render -o` (`export.rs`).
//! - `rename_target`, `rename_symbol`, `delete_statement`,
//!   `delete_dependants`, `unresolved_uses`, `format_touched`,
//!   `param_list`: text-only editor services (`edit.rs`): rename, delete a
//!   feature and its dependants, formatting GUI-written statements, the
//!   customizer's params (spec §13).
//! - `freehand(points, grid, source)` → `FreehandRow`s: what a stroke drawn
//!   with the Freehand tool could be written as, best first
//!   (`makeshift-freehand`, ADR 0005). No kernel, so it works on iOS too.
//! - `easter_eggs()` → which easter eggs `makeshift.ini` in the app config
//!   directory switches on (`easter_eggs.rs`).
//! - `log`, `bench_config`, `app_ready`, `quit`: spike instrumentation, so
//!   measurements can be collected from the terminal without looking at the
//!   window.

pub mod bench_mesh;
pub mod easter_eggs;
pub mod edit;
pub mod export;
pub mod files;
pub mod mesh;
#[cfg(not(target_os = "ios"))]
pub mod model;
#[cfg(not(target_os = "ios"))]
pub mod reference_view;

use std::sync::{Mutex, OnceLock};
use std::time::Instant;

#[cfg(not(target_os = "ios"))]
use makeshift_kernel::Cancel;
use tauri::ipc::{Channel, Response};

/// iOS has no evaluator yet (no OCCT), so there is nothing to cancel.
#[cfg(target_os = "ios")]
#[derive(Clone)]
struct Cancel;

#[cfg(target_os = "ios")]
impl Cancel {
    fn new() -> Self {
        Cancel
    }
    fn cancel(&self) {}
}

static START: OnceLock<Instant> = OnceLock::new();

/// Render requests. Evaluation can take seconds (13_gridfinity_baseplate
/// with many cells), so requests queue behind [`EVAL`], and one that is no
/// longer the newest when its turn comes is skipped instead of evaluated.
/// A new request also cancels the render that is running: its result
/// would be stale.
struct Renders {
    /// Generation of the newest request.
    latest: u64,
    /// The render evaluating now: its generation and how to stop it.
    running: Option<(u64, Cancel)>,
}

impl Renders {
    fn cancel_running(&self) {
        if let Some((_, c)) = &self.running {
            c.cancel();
        }
    }
}

static RENDERS: Mutex<Renders> = Mutex::new(Renders { latest: 0, running: None });
/// One evaluation at a time: they are CPU-bound, and the machine has 8 GB.
static EVAL: Mutex<()> = Mutex::new(());

fn renders() -> std::sync::MutexGuard<'static, Renders> {
    RENDERS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Evaluate the source and return the binary mesh payload.
///
/// The work runs on a blocking worker thread, never on the main (UI) thread;
/// the evaluation itself runs on the persistent engine's own thread
/// (`model::on_engine`), which reuses what earlier renders computed.
///
/// `session: true` marks a render of the document itself (not a drag
/// candidate): it is compared with the previous one for the spec §8.1
/// stability warning. `reset: true` starts a new session first (another
/// document was loaded). `on_progress` gets the render's progress (0–1),
/// in whole percents, for a progress bar.
#[tauri::command]
async fn render(
    source: String,
    session: Option<bool>,
    reset: Option<bool>,
    on_progress: Channel<f32>,
) -> Response {
    let generation = {
        let mut r = renders();
        r.latest += 1;
        r.cancel_running();
        r.latest
    };
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        let _turn = EVAL.lock().unwrap_or_else(|e| e.into_inner());
        let cancel = {
            let mut r = renders();
            if r.latest != generation {
                return stale_bytes();
            }
            let c = Cancel::new();
            r.running = Some((generation, c.clone()));
            c
        };
        let doc = session.unwrap_or(false).then(|| reset.unwrap_or(false));
        let bytes = render_bytes(&source, &cancel, doc, Some(on_progress));
        let mut r = renders();
        if r.running.as_ref().is_some_and(|(g, _)| *g == generation) {
            r.running = None;
        }
        bytes
    })
    .await
    .unwrap_or_else(|e| failed_bytes(&format!("render worker failed: {e}")));
    Response::new(bytes)
}

/// Cancel the running render, if any. The frontend calls this as soon as
/// the source changes, before its debounced `render`, so the worker stops
/// evaluating text that is already out of date.
#[tauri::command]
fn cancel_render() {
    renders().cancel_running();
}

/// The editing session of the open document (spec §8.1): the reference
/// counts of its last successful render.
#[cfg(not(target_os = "ios"))]
static SESSION: Mutex<makeshift_eval::Session> = Mutex::new(makeshift_eval::Session::new());

/// `session`: `Some(reset)` for a render of the document itself, which takes
/// part in the editing session (reset first when another document was
/// loaded); `None` for a candidate render.
#[cfg(not(target_os = "ios"))]
pub fn render_bytes(
    source: &str,
    cancel: &Cancel,
    session: Option<bool>,
    progress: Option<Channel<f32>>,
) -> Vec<u8> {
    use std::sync::atomic::{AtomicU32, Ordering};
    let (source, cancel) = (source.to_owned(), cancel.clone());
    // whole percents only: a loop of small statements would flood the IPC
    let progress = progress.map(|ch| -> makeshift_eval::Progress {
        let sent = AtomicU32::new(0);
        std::sync::Arc::new(move |p: f32| {
            let pct = (p.clamp(0.0, 1.0) * 100.0) as u32;
            if sent.fetch_max(pct, Ordering::Relaxed) < pct {
                let _ = ch.send(pct as f32 / 100.0);
            }
        })
    });
    model::on_engine(move |k| {
        let (mesh, meta) = match session {
            Some(reset) => {
                let mut s = SESSION.lock().unwrap_or_else(|e| e.into_inner());
                if reset {
                    s.reset();
                }
                model::render_with(k, &source, &cancel, Some(&mut s), progress)
            }
            None => model::render_with(k, &source, &cancel, None, progress),
        };
        mesh.encode(&meta)
    })
    .unwrap_or_else(|e| failed_bytes(&e))
}

#[cfg(target_os = "ios")]
pub fn render_bytes(
    _source: &str,
    _cancel: &Cancel,
    _session: Option<bool>,
    _progress: Option<Channel<f32>>,
) -> Vec<u8> {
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

/// The reference ghost, and with `heat` the deviation heatmap, of `body`'s
/// first `reference` statement (concept §3.13, `reference_view.rs`): a binary
/// payload `app/src/reference-view.ts` decodes. Runs on the engine thread, so
/// the STEP file is read once per content (memo kernel) and the ghost is
/// meshed by the cached shape. Not a render: it never cancels one.
///
/// UNCOMPILED: new in T15.
#[cfg(not(target_os = "ios"))]
#[tauri::command]
async fn reference_view(source: String, body: String, heat: bool) -> Response {
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        let _turn = EVAL.lock().unwrap_or_else(|e| e.into_inner());
        model::on_engine(move |k| reference_view::view(k, &source, &body, heat))
            .unwrap_or_else(|e| reference_view::failed(&e))
    })
    .await
    .unwrap_or_default();
    Response::new(bytes)
}

#[cfg(target_os = "ios")]
#[tauri::command]
async fn reference_view(_source: String, _body: String, _heat: bool) -> Response {
    Response::new(Vec::new())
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
    let (source, body, edges) = (source.to_owned(), body.to_owned(), edges.to_vec());
    let expand = expand.map(str::to_owned);
    model::on_engine(move |k| model::select_reference_with(k, &source, &body, &edges, expand.as_deref(), face))
        .unwrap_or_else(|e| mesh::RefResult { message: Some(e), ..Default::default() })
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

/// Widen viewport-selected faces (design doc §3.3): `expand` is `"feature"`
/// (Whole feature: the faces of one face's feature) or `"shared"` (the edges
/// between two face sets), or `"exact"` (a reference naming exactly these
/// faces). Waits for its turn behind [`EVAL`].
#[tauri::command]
async fn select_faces(source: String, body: String, faces: Vec<u32>, expand: String) -> mesh::RefResult {
    tauri::async_runtime::spawn_blocking(move || {
        let _turn = EVAL.lock().unwrap_or_else(|e| e.into_inner());
        select_faces_now(&source, &body, &faces, &expand)
    })
    .await
    .unwrap_or_else(|e| mesh::RefResult {
        message: Some(format!("reference worker failed: {e}")),
        ..Default::default()
    })
}

#[cfg(not(target_os = "ios"))]
fn select_faces_now(source: &str, body: &str, faces: &[u32], expand: &str) -> mesh::RefResult {
    let (source, body, faces, expand) = (source.to_owned(), body.to_owned(), faces.to_vec(), expand.to_owned());
    model::on_engine(move |k| model::select_faces_with(k, &source, &body, &faces, &expand))
        .unwrap_or_else(|e| mesh::RefResult { message: Some(e), ..Default::default() })
}

#[cfg(target_os = "ios")]
fn select_faces_now(_source: &str, _body: &str, _faces: &[u32], _expand: &str) -> mesh::RefResult {
    mesh::RefResult {
        message: Some("unsupported: evaluation on iPadOS (the OCCT kernel is not built for iOS yet, ADR 0001)".into()),
        ..Default::default()
    }
}

/// The Simplify panel's intents (ADR 0003): what the viewport-written
/// literals of `source` probably mean, verified by re-evaluation. The
/// lowest-priority job on the engine: it is skipped if a render was
/// requested since, and a render requested while it runs cancels it
/// (`stale` in the result).
#[tauri::command]
async fn intents(source: String) -> edit::IntentsResult {
    lowest_priority(
        move |cancel| intents_now(&source, cancel),
        || edit::IntentsResult { stale: true, ..Default::default() },
        |e| edit::IntentsResult { message: Some(format!("intents worker failed: {e}")), ..Default::default() },
    )
    .await
}

/// The Fix panel's remedies (spec §16.6, ADR 0006): verified rewrites that
/// fix the design-rule findings of the file's `make`s. Scheduled like
/// [`intents`]: skipped if a render was requested since, cancelled by one.
#[tauri::command]
async fn remedies(source: String) -> edit::RemediesResult {
    lowest_priority(
        move |cancel| remedies_now(&source, cancel),
        || edit::RemediesResult { stale: true, ..Default::default() },
        |e| edit::RemediesResult { message: Some(format!("remedies worker failed: {e}")), ..Default::default() },
    )
    .await
}

/// Run `job` on a worker thread as the lowest-priority job on the engine:
/// `stale()` if a render was requested before its turn came. A render
/// requested while it runs cancels it (the job then reports stale itself).
async fn lowest_priority<T: Send + 'static>(
    job: impl FnOnce(&Cancel) -> T + Send + 'static,
    stale: impl FnOnce() -> T + Send + 'static,
    failed: impl FnOnce(String) -> T,
) -> T {
    let generation = renders().latest;
    tauri::async_runtime::spawn_blocking(move || {
        let _turn = EVAL.lock().unwrap_or_else(|e| e.into_inner());
        let cancel = {
            let mut r = renders();
            if r.latest != generation {
                return stale();
            }
            let c = Cancel::new();
            r.running = Some((generation, c.clone()));
            c
        };
        let res = job(&cancel);
        let mut r = renders();
        if r.running.as_ref().is_some_and(|(g, _)| *g == generation) {
            r.running = None;
        }
        res
    })
    .await
    .unwrap_or_else(|e| failed(e.to_string()))
}

#[cfg(not(target_os = "ios"))]
fn intents_now(source: &str, cancel: &Cancel) -> edit::IntentsResult {
    let (source, cancel) = (source.to_owned(), cancel.clone());
    model::on_engine(move |k| model::intents_with(k, &source, &cancel))
        .unwrap_or_else(|e| edit::IntentsResult { message: Some(e), ..Default::default() })
}

#[cfg(target_os = "ios")]
fn intents_now(_source: &str, _cancel: &Cancel) -> edit::IntentsResult {
    edit::IntentsResult { message: Some(IOS_NO_EVAL.into()), ..Default::default() }
}

#[cfg(not(target_os = "ios"))]
fn remedies_now(source: &str, cancel: &Cancel) -> edit::RemediesResult {
    let (source, cancel) = (source.to_owned(), cancel.clone());
    model::on_engine(move |k| model::remedies_with(k, &source, &cancel))
        .unwrap_or_else(|e| edit::RemediesResult { message: Some(e), ..Default::default() })
}

#[cfg(target_os = "ios")]
fn remedies_now(_source: &str, _cancel: &Cancel) -> edit::RemediesResult {
    edit::RemediesResult { message: Some(IOS_NO_EVAL.into()), ..Default::default() }
}

#[cfg(target_os = "ios")]
const IOS_NO_EVAL: &str = "unsupported: evaluation on iPadOS (the OCCT kernel is not built for iOS yet, ADR 0001)";

// --- text-only editor services (spec §13), off the main thread ----------

#[tauri::command]
async fn rename_target(source: String, offset: u32) -> edit::EditResult {
    edit::rename_target(&source, offset)
}

#[tauri::command]
async fn rename_symbol(source: String, offset: u32, new_name: String) -> edit::EditResult {
    edit::rename(&source, offset, &new_name)
}

#[tauri::command]
async fn delete_statement(source: String, offset: u32) -> edit::EditResult {
    edit::delete_statement(&source, offset)
}

#[tauri::command]
async fn delete_dependants(source: String, name: String) -> edit::EditResult {
    edit::delete_dependants(&source, &name)
}

#[tauri::command]
async fn unresolved_uses(source: String, names: Vec<String>) -> Vec<edit::NameUse> {
    edit::unresolved_uses(&source, &names)
}

#[tauri::command]
async fn format_touched(source: String, ranges: Vec<[u32; 2]>) -> Vec<edit::Change> {
    edit::format_touched(&source, &ranges)
}

#[tauri::command]
async fn param_list(source: String) -> Vec<edit::ParamRow> {
    edit::params(&source)
}

/// The bundled fonts a `text` can use (spec §6.3), for the font picker.
#[tauri::command]
fn fonts() -> Vec<String> {
    #[cfg(not(target_os = "ios"))]
    return makeshift_eval::text::font_names().map(String::from).collect();
    #[cfg(target_os = "ios")]
    Vec::new()
}

/// A bundled font file, so the font picker can show each font in its own face.
#[tauri::command]
fn font_file(name: String) -> Response {
    #[cfg(not(target_os = "ios"))]
    return Response::new(makeshift_eval::text::font_data(&name).map(<[u8]>::to_vec).unwrap_or_default());
    #[cfg(target_os = "ios")]
    {
        let _ = name;
        Response::new(Vec::new())
    }
}

#[tauri::command]
async fn freehand(points: Vec<[f64; 2]>, grid: f64, source: String) -> Vec<edit::FreehandRow> {
    edit::freehand(&points, grid, &source)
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
/// Read it with `cat "$(xcrun simctl get_app_container booted com.cedrichaase.makeshift data)/tmp/makeshift.log"`.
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
            cancel_render,
            select_reference,
            select_faces,
            reference_view,
            intents,
            remedies,
            files::new_file,
            files::open_file,
            files::save_file,
            files::forget_file,
            files::pick_svg,
            files::set_examples,
            export::export_file,
            rename_target,
            rename_symbol,
            delete_statement,
            delete_dependants,
            unresolved_uses,
            format_touched,
            param_list,
            freehand,
            fonts,
            font_file,
            easter_eggs::easter_eggs,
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
