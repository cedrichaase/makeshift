//! The real renderer: `.shift` source → `makeshift-eval` on the OCCT kernel
//! → one viewport mesh for all bodies, plus the face table that ties every
//! B-rep face back to the source (spec §8, §13).
//!
//! Bodies are shown where the model puts them, not in export orientation:
//! push/pull happens in model space.
//!
//! The app evaluates on one [`Engine`] that lives as long as the app, on a
//! thread of its own ([`on_engine`]), so a re-render reuses the kernel work
//! an edit didn't touch (ADR 0002).

use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, OnceLock, mpsc};
use std::time::Instant;

use makeshift_eval::geom::Frame;
use makeshift_eval::provenance::{FaceSource, Term, face_sources};
use makeshift_eval::refwriter::{self, Expansion, Writer, write_reference};
use makeshift_eval::sketch::{AngleLit, LenLit, PointLit, SizeLit, outlines};
use makeshift_eval::{Diagnostic, Level, Options, Outcome, Progress, Session, evaluate};
use makeshift_kernel::{Cancel, CurveKind, EdgeIdx, FaceIdx, Kernel, MemoKernel, OcctKernel, SurfaceKind};
use makeshift_syntax::{TextRange, TextSize};
use makeshift_syntax::ast::{self, AstNode, Stmt};

use crate::mesh::{
    BindingInsert, BodyRow, DiagInfo, EdgeRow, FaceEdit, FaceInfo, FaceRef, Insert, LinkedEdit, Mesh, Meta, NumSpan,
    PlaneFrame, PointEdit, Radial, RefResult, RefSpan, Region2, SketchRow, SketchShape, Span,
};
use crate::edit;
use crate::mesh::{ConstraintRow, EntityRow, HintRow, LockRow, PointRow, RotRow, TextRow, XformEdit};
use makeshift_eval::sketch::Props;

/// Viewport tessellation: coarser than export (0.02 mm, 0.15 rad), which is
/// for the printer, not the screen.
pub const LINEAR_MM: f64 = 0.05;
pub const ANGULAR_RAD: f64 = 0.25;

/// The kernel the app evaluates on: OCCT behind a cache that reuses op
/// results across evaluations (ADR 0002). Meshing leaves no triangulations
/// on cached shapes, so they stay exactly as their op made them.
pub type Engine = MemoKernel<OcctKernel>;

pub fn new_engine() -> Engine {
    let mut k = OcctKernel::new();
    k.set_keep_meshes(false);
    MemoKernel::new(k)
}

type Job = Box<dyn FnOnce(&mut Engine) + Send>;

/// Runs `f` on the app's [`Engine`] and waits for it. OCCT shapes are not
/// `Send`, so the engine lives on one thread (`makeshift-eval`) and work is
/// sent to it, one job at a time. If a job panics, the engine is replaced
/// by a fresh one (its cache may be inconsistent) and the error comes back
/// here.
pub fn on_engine<R: Send + 'static>(f: impl FnOnce(&mut Engine) -> R + Send + 'static) -> Result<R, String> {
    static WORKER: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
    let tx = WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("makeshift-eval".into())
            .spawn(move || {
                let mut k = new_engine();
                for job in rx {
                    if std::panic::catch_unwind(AssertUnwindSafe(|| job(&mut k))).is_err() {
                        k = new_engine();
                    }
                }
            })
            .expect("spawn the evaluation thread");
        tx
    });
    let (rtx, rrx) = mpsc::sync_channel(1);
    tx.send(Box::new(move |k: &mut Engine| {
        let _ = rtx.send(f(k));
    }))
    .map_err(|_| "the evaluation thread is gone".to_string())?;
    rrx.recv().map_err(|_| "evaluation failed unexpectedly (panic)".to_string())
}

/// Evaluate `source` and build the viewport mesh. On failure the mesh is
/// empty, `meta.ok` is false and `meta.diagnostics` says why.
pub fn render(source: &str) -> (Mesh, Meta) {
    render_cancellable(source, &Cancel::new(), None)
}

/// [`render`] that stops early once `cancel` is cancelled; the result is
/// then empty and `meta.stale`.
///
/// With a `session`, this is one evaluation of the editing session of the
/// document: references whose face or edge count changed since the
/// session's previous successful evaluation get a warning (spec §8.1).
/// Candidate renders (drag previews) pass `None`, so they neither warn nor
/// move the baseline.
pub fn render_cancellable(source: &str, cancel: &Cancel, session: Option<&mut Session>) -> (Mesh, Meta) {
    render_with(&mut new_engine(), source, cancel, session, None)
}

/// The share of a render's progress that evaluation gets; meshing the
/// bodies fills the rest.
const EVAL_SHARE: f32 = 0.85;

/// [`render_cancellable`] on `k`, reusing what earlier renders on it left
/// in its cache. A render that evaluates to the end evicts the cached
/// results that no evaluation used since the previous one; a cancelled or
/// failed one keeps them all (typing passes through broken text).
///
/// `progress` hears how far the render has got (0–1): evaluation by how far
/// it is through the source, then meshing body by body.
pub fn render_with(
    k: &mut Engine,
    source: &str,
    cancel: &Cancel,
    session: Option<&mut Session>,
    progress: Option<Progress>,
) -> (Mesh, Meta) {
    let t0 = Instant::now();
    let pos = Utf16::new(source);
    let mut meta = Meta { source_kind: "eval".into(), ..Default::default() };
    let stale = || (Mesh::default(), Meta { source_kind: "eval".into(), stale: true, ..Default::default() });
    k.inner_mut().set_cancel(cancel.clone());
    let eval_progress = progress.clone().map(|f| -> Progress { Arc::new(move |p| f(p * EVAL_SHARE)) });
    let opts = Options { progress: eval_progress, ..crate::files::eval_options() };
    let outcome = match session {
        Some(s) => s.evaluate(k, source, &opts),
        None => evaluate(k, source, &opts),
    };
    meta.eval_us = t0.elapsed().as_micros() as u64;
    if cancel.is_cancelled() {
        meta.render_us = meta.eval_us;
        trace_cache(k, "cancelled", &meta);
        return stale();
    }
    let outcome = match outcome {
        Ok(o) => o,
        Err(f) => {
            meta.diagnostics = f.diagnostics.iter().map(|d| diag(&pos, d)).collect();
            meta.render_us = t0.elapsed().as_micros() as u64;
            trace_cache(k, "failed", &meta);
            return (Mesh::default(), meta);
        }
    };
    // every shape of `outcome` was used by this evaluation, so it survives
    k.finish();
    meta.diagnostics = outcome.warnings.iter().map(|d| diag(&pos, d)).collect();
    let mut mesh = Mesh::default();
    let parse = makeshift_syntax::parse(source);
    let root = parse.tree();
    let uses = name_uses(&root);
    let ids = GlobalIds::new(&*k, &outcome);
    let n_bodies = outcome.bodies.len().max(1) as f32;
    for (bi, body) in outcome.bodies.iter().enumerate() {
        if let Some(f) = &progress {
            f(EVAL_SHARE + (1.0 - EVAL_SHARE) * bi as f32 / n_bodies);
        }
        let Some(shape) = body.shape else { continue };
        if cancel.is_cancelled() {
            return stale();
        }
        let built = k
            .mesh_with(shape, LINEAR_MM, ANGULAR_RAD)
            .and_then(|m| Ok((m, k.faces(shape)?, face_sources(&*k, &outcome, bi)?)))
            .and_then(|b| Ok((b, k.edge_polylines(shape, LINEAR_MM, ANGULAR_RAD)?, k.edges(shape)?)))
            .map_err(|e| e.message)
            .and_then(|b| Ok((b, Writer::new(&*k, source, &outcome, bi, false)?, ids.as_ref().map_err(String::clone)?)));
        let (((km, infos, sources), polylines, edge_infos), writer, ids) = match built {
            Ok(b) => b,
            Err(e) => {
                let r = body.range;
                meta.diagnostics.push(DiagInfo {
                    severity: "error".into(),
                    from: pos.at(r.start().into()),
                    to: pos.at(r.end().into()),
                    message: format!("could not mesh `{}`: {}", body.name, e),
                    label: None,
                    help: None,
                });
                meta.render_us = t0.elapsed().as_micros() as u64;
                return (Mesh::default(), meta);
            }
        };
        let base = meta.faces.len() as u32;
        for (f, info) in infos.iter().enumerate() {
            let src = sources.get(f).and_then(Option::as_ref);
            let mut row = face_info(&pos, base + f as u32, &body.name, f, info.normal, src, &uses);
            if info.surface == SurfaceKind::Plane {
                row.plane = Some(plane_frame(&Frame::on_face(info.normal, info.centroid)));
                row.sketch_on = writer
                    .sketch_plane_reference(f as FaceIdx)
                    .map(|(reference, b)| FaceRef { reference, bindings: bindings(&pos, b) });
            }
            // §13 "drag any other face": `push <ref> by: <d>`
            if row.edit.is_none() && src.is_some_and(|s| s.pushable) {
                if info.surface != SurfaceKind::Plane {
                    row.note = Some("a curved face can't be pushed (`push` takes planar faces)".into());
                } else {
                    row.push = push_reference(&writer, f as FaceIdx)
                        .map(|(reference, b)| FaceRef { reference, bindings: bindings(&pos, b) });
                    if row.push.is_none() {
                        row.note = Some("no stable reference names this face, so it can't be pushed".into());
                    }
                }
            }
            meta.faces.push(row);
        }
        append_faces(&mut mesh, &km, base);
        for &(e, faces) in &ids.edges[bi] {
            let id = meta.edges.len() as u32;
            let seam = faces[0] == faces[1];
            if !seam {
                for w in polylines[e as usize].windows(2) {
                    mesh.edge_points.extend(w[0].iter().chain(&w[1]).map(|&c| c as f32));
                    mesh.edge_ids.push(id);
                }
            }
            meta.edges.push(EdgeRow {
                id,
                body: body.name.clone(),
                faces: faces.map(|f| base + f),
                curve: match edge_infos[e as usize].curve {
                    CurveKind::Line => "line",
                    CurveKind::Circle => "circle",
                    _ => "other",
                }
                .into(),
                seam,
                reference: if seam { None } else { writer.single_edge_reference(e) },
            });
        }
    }
    if let Ok(ids) = &ids {
        meta.refs = outcome
            .refs
            .iter()
            .map(|r| RefSpan {
                from: pos.at(r.range.start().into()),
                to: pos.at(r.range.end().into()),
                faces: r.faces.iter().map(|&f| ids.face_base[r.body] + f).collect(),
                edges: r.edges.iter().filter_map(|&e| ids.global_edge(r.body, e)).collect(),
            })
            .collect();
    }
    meta.bodies = body_rows(source, &root, &pos, &outcome);
    meta.sketches = sketch_rows(k, source, &root, &pos, &outcome);
    meta.ok = true;
    meta.render_us = t0.elapsed().as_micros() as u64;
    trace_cache(k, "render", &meta);
    (mesh, meta)
}

/// With `MAKESHIFT_TRACE`: the engine's cache counters since the last line.
fn trace_cache(k: &mut Engine, what: &str, meta: &Meta) {
    if std::env::var_os("MAKESHIFT_TRACE").is_some() {
        let st = k.take_stats();
        eprintln!(
            "[cache] {what}: {} hits, {} misses, {} evicted, {} cached; eval {} ms, total {} ms",
            st.hits,
            st.misses,
            st.evicted,
            k.len(),
            meta.eval_us / 1000,
            meta.render_us / 1000
        );
    }
}

/// The global face and edge ids of a render: faces and edges are numbered
/// across bodies in body order. An edge gets an id unless it is
/// degenerated (or has no face). The single source of truth for both
/// `render` and `select_reference`.
pub struct GlobalIds {
    /// Per body: the first global face id.
    pub face_base: Vec<u32>,
    /// Per body: the first global edge id.
    pub edge_base: Vec<u32>,
    /// Per body: (local edge, local faces of its two sides) in id order.
    pub edges: Vec<Vec<(EdgeIdx, [FaceIdx; 2])>>,
}

impl GlobalIds {
    pub fn new(k: &dyn Kernel, outcome: &Outcome) -> Result<Self, String> {
        let (mut face_base, mut edge_base, mut edges) = (Vec::new(), Vec::new(), Vec::new());
        let (mut nf, mut ne) = (0u32, 0u32);
        for body in &outcome.bodies {
            face_base.push(nf);
            edge_base.push(ne);
            let Some(shape) = body.shape else {
                edges.push(Vec::new());
                continue;
            };
            let faces = k.faces(shape).map_err(|e| e.message)?.len() as u32;
            let infos = k.edges(shape).map_err(|e| e.message)?;
            let mut adj: Vec<Vec<FaceIdx>> = vec![Vec::new(); infos.len()];
            for f in 0..faces {
                for e in k.face_edges(shape, f).map_err(|e| e.message)? {
                    adj[e as usize].push(f);
                }
            }
            let rows: Vec<(EdgeIdx, [FaceIdx; 2])> = adj
                .iter()
                .enumerate()
                .filter(|(e, _)| infos[*e].curve != CurveKind::Degenerate)
                .filter_map(|(e, fs)| {
                    let a = *fs.first()?;
                    Some((e as EdgeIdx, [a, *fs.get(1).unwrap_or(&a)]))
                })
                .collect();
            nf += faces;
            ne += rows.len() as u32;
            edges.push(rows);
        }
        Ok(GlobalIds { face_base, edge_base, edges })
    }

    pub fn global_edge(&self, body: usize, local: EdgeIdx) -> Option<u32> {
        let i = self.edges[body].binary_search_by_key(&local, |r| r.0).ok()?;
        Some(self.edge_base[body] + i as u32)
    }

    /// (body, local edge) of a global edge id.
    pub fn local_edge(&self, global: u32) -> Option<(usize, EdgeIdx)> {
        self.edges.iter().enumerate().find_map(|(b, rows)| {
            let i = global.checked_sub(self.edge_base[b])? as usize;
            rows.get(i).map(|r| (b, r.0))
        })
    }
}

/// Where each body block is in the source, for appending statements.
pub fn body_rows(source: &str, root: &ast::SourceFile, pos: &Utf16, outcome: &Outcome) -> Vec<BodyRow> {
    let blocks: Vec<ast::Body> = root
        .stmts()
        .filter_map(|s| match s {
            Stmt::Body(b) => Some(b),
            _ => None,
        })
        .collect();
    let exported = makeshift_eval::render::exported(outcome);
    outcome
        .bodies
        .iter()
        .zip(exported)
        .filter_map(|(b, exported)| {
            let node = blocks.iter().find(|n| n.name().is_some_and(|t| t.text() == b.name))?;
            let (first, last) = (ast::first_token(node.syntax())?, ast::last_token(node.syntax())?);
            let span = (usize::from(first.text_range().start()), usize::from(last.text_range().end()));
            let (append_at, indent) = append_point(source, node.block(), span)?;
            Some(BodyRow {
                name: b.name.clone(),
                span: Span { from: pos.at(span.0 as u32), to: pos.at(span.1 as u32) },
                append_at: pos.at(append_at as u32),
                indent,
                exported,
            })
        })
        .collect()
}

/// The start of the line after `at` (or the end of the file).
fn line_end(source: &str, at: usize) -> usize {
    source[at..].find('\n').map_or(source.len(), |i| at + i + 1)
}

/// Where a new last statement of a block goes, and its indentation: after
/// the block's last statement, indented like its first; for an empty block,
/// after the header (`span`), indented two more spaces than the header.
fn append_point(source: &str, block: Option<ast::Block>, span: (usize, usize)) -> Option<(usize, String)> {
    let stmts: Vec<Stmt> = block.map(|bl| bl.stmts().collect()).unwrap_or_default();
    let indent_at = |start: usize| -> String {
        let line = source[..start].rfind('\n').map_or(0, |i| i + 1);
        source[line..start].chars().take_while(|c| c.is_whitespace()).collect()
    };
    Some(match (stmts.first(), stmts.last()) {
        (Some(s0), Some(sn)) => {
            let start = usize::from(ast::first_token(s0.syntax())?.text_range().start());
            let end = usize::from(ast::last_token(sn.syntax())?.text_range().end());
            (line_end(source, end), indent_at(start))
        }
        _ => (line_end(source, span.1), indent_at(span.0) + "  "),
    })
}

/// Every evaluated sketch block with its frame and material regions
/// (design doc §5, spec §13). The regions come from the kernel, built the
/// way `extrude` builds them (`makeshift_eval::sketch::outlines`); a block
/// evaluated several times is listed once, from its first evaluation.
pub fn sketch_rows(
    k: &mut dyn Kernel,
    source: &str,
    root: &ast::SourceFile,
    pos: &Utf16,
    outcome: &Outcome,
) -> Vec<SketchRow> {
    let nodes: Vec<ast::Sketch> = root.syntax().descendants().filter_map(ast::Sketch::cast).collect();
    let span = |r: TextRange| Span { from: pos.at(r.start().into()), to: pos.at(r.end().into()) };
    outcome
        .sketches
        .iter()
        .filter_map(|s| {
            let r = (usize::from(s.range.start()), usize::from(s.range.end()));
            let node = nodes.iter().find(|n| {
                ast::first_token(n.syntax()).is_some_and(|t| usize::from(t.text_range().start()) == r.0)
                    && ast::last_token(n.syntax()).is_some_and(|t| usize::from(t.text_range().end()) == r.1)
            })?;
            let (append_at, indent) = append_point(source, node.block(), r)?;
            let regions = match &s.profile {
                Ok(region) => outlines(k, &s.frame, region).unwrap_or_default(),
                Err(_) => Vec::new(),
            };
            let num = |(r, value_mm, unit_mm): (TextRange, f64, f64)| NumSpan {
                from: pos.at(r.start().into()),
                to: pos.at(r.end().into()),
                value_mm,
                unit_mm,
            };
            let (moves, move_note) = match &s.moves {
                _ if s.evaluations > 1 => (Vec::new(), Some("the sketch is repeated: move it in code".into())),
                Ok(points) => {
                    let edits = points.iter().map(|p| match *p {
                        PointLit::Tuple { x, y } => PointEdit { x: num(x), y: num(y), insert: false },
                        PointLit::Missing { at } => {
                            let here = (TextRange::empty(at), 0.0, 1.0);
                            PointEdit { x: num(here), y: num(here), insert: true }
                        }
                    });
                    (edits.collect(), None)
                }
                Err(m) => (Vec::new(), Some(m.clone())),
            };
            let xform = |lits: Result<Vec<XformEdit>, String>, what: &str| match lits {
                _ if s.evaluations > 1 => (Vec::new(), Some(format!("the sketch is repeated: {what} it in code"))),
                Ok(v) => (v, None),
                Err(m) => (Vec::new(), Some(m)),
            };
            let missing = |label: &str, at: TextSize, value: f64| XformEdit {
                lit: num((TextRange::empty(at), value, 1.0)),
                insert: Some(label.to_string()),
            };
            let (turns, turn_note) = xform(
                s.xform.angles.clone().map(|v| {
                    v.into_iter()
                        .map(|a| match a {
                            AngleLit::Lit(n) => XformEdit { lit: num(n), insert: None },
                            AngleLit::Missing { label, at } => missing(label, at, 0.0),
                        })
                        .collect()
                }),
                "turn",
            );
            let (scales, scale_note) = xform(
                s.xform.lengths.clone().map(|v| {
                    v.into_iter()
                        .map(|l| match l {
                            LenLit::Lit(n) => XformEdit { lit: num(n), insert: None },
                            LenLit::Missing { label, at, mm } => missing(label, at, mm),
                        })
                        .collect()
                }),
                "scale",
            );
            let sizes = |size: &Result<SizeLit, String>| -> (Vec<NumSpan>, bool, Option<String>) {
                match size {
                    _ if s.evaluations > 1 => (Vec::new(), false, Some("the sketch is repeated: change it in code".into())),
                    Ok(SizeLit::Rect { w, h }) => (vec![num(*w), num(*h)], false, None),
                    Ok(SizeLit::Circle { n, radius }) => (vec![num(*n)], *radius, None),
                    Err(m) => (Vec::new(), false, Some(m.clone())),
                }
            };
            let shapes = s
                .shapes
                .iter()
                .map(|sh| match sh {
                    makeshift_eval::SketchShape::Rect { center, corners, size } => {
                        let (size, _, size_note) = sizes(size);
                        SketchShape::Rect { center: *center, corners: *corners, size, size_note }
                    }
                    makeshift_eval::SketchShape::Circle { center, r, size, tip } => {
                        let (size, radius, size_note) = sizes(size);
                        SketchShape::Circle { center: *center, r: *r, size, radius, size_note, tip: *tip }
                    }
                })
                .collect();
            Some(SketchRow {
                name: s.name.clone(),
                body: s.body.map(|b| outcome.bodies[b].name.clone()),
                span: span(s.range),
                append_at: pos.at(append_at as u32),
                indent,
                frame: plane_frame(&s.frame),
                regions: regions.into_iter().map(|o| Region2 { outer: o.outer, holes: o.holes }).collect(),
                repeated: s.evaluations > 1,
                shapes,
                moves,
                move_note,
                turns,
                turn_note,
                scales,
                scale_note,
                entities: s.entities.iter().map(|e| entity_row(e, &num)).collect(),
                constraints: s
                    .constraints
                    .iter()
                    .map(|c| ConstraintRow {
                        span: span(c.range),
                        lock: c.lock.as_ref().map(|l| LockRow {
                            kind: l.kind.as_str().into(),
                            lines: l.lines.clone(),
                            value: l.value.map(num),
                            driven: l.driven,
                        }),
                    })
                    .collect(),
                dof: s.solution.as_ref().map(|x| x.dof as u32),
                hints: s
                    .solution
                    .iter()
                    .flat_map(|x| &x.unknowns)
                    .map(|u| HintRow { lit: u.lit.map(num), hint: u.hint, value: u.value, free: u.free })
                    .collect(),
            })
        })
        .collect()
}

/// One sketch entity for the payload (design doc §5.4–§5.6).
fn entity_row(e: &makeshift_eval::SketchEntity, num: &dyn Fn((TextRange, f64, f64)) -> NumSpan) -> EntityRow {
    let ends = match &e.props {
        Props::Line { a, b } | Props::Arc { a, b, .. } | Props::Slot { a, b, .. } => vec![*a, *b],
        Props::Rect { corners, .. } => corners.to_vec(),
        Props::Circle { c, .. } | Props::Teardrop { c, .. } => vec![*c],
        Props::Point { p } => vec![*p],
        _ => Vec::new(),
    };
    let (rot, rot_note) = match &e.rot {
        None => (None, None),
        Some(Err(m)) => (None, Some(m.clone())),
        Some(Ok(r)) => {
            let deg = match &e.props {
                Props::Rect { angle, .. } => angle.to_degrees(),
                _ => 0.0,
            };
            let insert_at = num((TextRange::empty(r.insert_at), 0.0, 1.0)).from;
            (Some(RotRow { angle: r.angle.map(num), insert_at, pivot: r.pivot, deg }), None)
        }
    };
    EntityRow {
        kind: e.kind.into(),
        name: e.name.clone(),
        construction: e.construction,
        ends,
        path: e.path.clone(),
        closed: e.closed,
        points: e
            .points
            .iter()
            .map(|p| PointRow {
                label: p.label.clone(),
                span: num((p.range, 0.0, 1.0)).span(),
                x: p.lit.map(|l| num(l.0)),
                y: p.lit.map(|l| num(l.1)),
                hint: p.hint,
            })
            .collect(),
        rot,
        rot_note,
        glyphs: e.glyphs.clone(),
        text: text_row(e, num),
    }
}

/// A `text` entity's values and literals (design doc §5.8).
fn text_row(e: &makeshift_eval::SketchEntity, num: &dyn Fn((TextRange, f64, f64)) -> NumSpan) -> Option<TextRow> {
    let Props::Text { bounds, string, at, size, font } = &e.props else { return None };
    let span = |r: TextRange| num((r, 0.0, 1.0)).span();
    let split = |r: Result<Option<Span>, String>| match r {
        Ok(s) => (s, None),
        Err(m) => (None, Some(m)),
    };
    let lits = e.text.clone().unwrap_or_else(|| Err("a `text` made this way is changed in code".into()));
    let lit = |f: &dyn Fn(&makeshift_eval::sketch::TextLits) -> Result<Option<Span>, String>| split(lits.as_ref().map_err(|m| m.clone()).and_then(f));
    let (string_span, string_note) = lit(&|l| l.string.clone().map(|r| Some(span(r))));
    let (font_span, font_note) = lit(&|l| l.font.clone().map(|r| r.map(span)));
    let (size_lit, size_note) = match lits.as_ref().map_err(|m| m.clone()).and_then(|l| l.size.clone()) {
        Ok(n) => (Some(num(n)), None),
        Err(m) => (None, Some(m)),
    };
    let (at_lit, at_note) = match lits.as_ref().map_err(|m| m.clone()).and_then(|l| l.at.clone()) {
        Ok(p) => (p.map(|(x, y)| [num(x), num(y)]), None),
        Err(m) => (None, Some(m)),
    };
    let insert_at = lits.as_ref().map_or(0, |l| num((TextRange::empty(l.insert_at), 0.0, 1.0)).from);
    Some(TextRow {
        string: string.clone(),
        font: font.to_string(),
        size: *size,
        at: *at,
        bounds: [bounds.0, bounds.1],
        string_span,
        string_note,
        font_span,
        font_note,
        size_lit,
        size_note,
        at_lit,
        at_note,
        insert_at,
    })
}

/// The reference a `push` of planar face `f` appended at the end of its
/// body writes (spec §8, §13): a name for exactly this face, else one for a
/// coplanar set containing it (a face split in two pushes as one). Checked
/// natively; the drag's candidate render checks the rest.
fn push_reference(w: &Writer, f: FaceIdx) -> Option<(String, Vec<refwriter::BindingInsert>)> {
    match w.face_candidates(&[f]).into_iter().next() {
        Some(c) => Some((c.text, w.bindings(&c.lazy))),
        None => w.sketch_plane_reference(f),
    }
}

fn plane_frame(f: &Frame) -> PlaneFrame {
    PlaneFrame { origin: f.origin, u: f.u, v: f.v, n: f.n }
}

fn bindings(pos: &Utf16, bs: Vec<refwriter::BindingInsert>) -> Vec<BindingInsert> {
    bs.into_iter().map(|b| BindingInsert { at: pos.at(b.at.into()), text: b.text }).collect()
}

/// How often each name is used as a bare name in the source (for the
/// "used N×" label of a param-driven push/pull, design doc §4.1). Counts
/// name references, not declarations, labels or members; shadowing is
/// ignored.
pub fn name_uses(root: &ast::SourceFile) -> HashMap<String, u32> {
    let mut out: HashMap<String, u32> = HashMap::new();
    for n in root.syntax().descendants().filter_map(ast::NameRef::cast) {
        if let Some(t) = n.ident() {
            *out.entry(t.text().to_string()).or_default() += 1;
        }
    }
    out
}

/// The `select_reference` command (design doc §3.4): `edges` and `face`
/// are global ids of a render of exactly `source`.
pub fn select_reference(source: &str, body: &str, edges: &[u32], expand: Option<&str>, face: Option<u32>) -> RefResult {
    select_reference_with(&mut new_engine(), source, body, edges, expand, face)
}

/// [`select_reference`] on `k`. `source` is usually the text just rendered
/// on it, so its evaluations are answered from the cache.
pub fn select_reference_with(
    k: &mut Engine,
    source: &str,
    body: &str,
    edges: &[u32],
    expand: Option<&str>,
    face: Option<u32>,
) -> RefResult {
    k.inner_mut().set_cancel(Cancel::new());
    match try_select_reference(k, source, body, edges, expand, face) {
        Ok(r) => r,
        Err(message) => RefResult { message: Some(message), ..Default::default() },
    }
}

fn try_select_reference(
    k: &mut Engine,
    source: &str,
    body: &str,
    edges: &[u32],
    expand: Option<&str>,
    face: Option<u32>,
) -> Result<RefResult, String> {
    let pos = Utf16::new(source);
    let outcome = evaluate(k, source, &crate::files::eval_options())
        .map_err(|f| format!("the source does not evaluate: {}", f.to_string().trim_end()))?;
    let ids = GlobalIds::new(&*k, &outcome)?;
    let bi = outcome.bodies.iter().position(|b| b.name == body).ok_or_else(|| format!("there is no body `{body}`"))?;
    let mut local = Vec::new();
    for &g in edges {
        match ids.local_edge(g) {
            Some((b, e)) if b == bi => local.push(e),
            Some(_) => return Err(format!("edge {g} is not in body `{body}`")),
            None => return Err(format!("there is no edge {g}")),
        }
    }
    if local.is_empty() {
        return Err("no edges selected".into());
    }
    let prefer = match expand {
        None => None,
        Some("loop") => {
            let f = match face {
                None => None,
                Some(g) => {
                    let base = ids.face_base[bi];
                    let n = outcome.bodies[bi]
                        .shape
                        .map_or(Ok(0), |s| k.faces(s).map(|f| f.len()))
                        .map_err(|e| e.message)? as u32;
                    if g < base || g >= base + n {
                        return Err(format!("face {g} is not in body `{body}`"));
                    }
                    Some(g - base)
                }
            };
            Some(Expansion::Loop { face: f })
        }
        Some("parallel") => Some(Expansion::Parallel),
        Some("feature") => Some(Expansion::Feature),
        Some(o) => {
            return Err(format!("unknown expansion `{o}` (expected `loop`, `parallel` or `feature`)"));
        }
    };
    if let Some(how) = prefer {
        let [e] = local[..] else {
            return Err("an expansion starts from exactly one edge".into());
        };
        let w = Writer::new(&*k, source, &outcome, bi, false)?;
        local = w.expand(e, how)?;
    }
    let w = write_reference(k, source, &outcome, bi, &local, prefer)?;
    Ok(RefResult {
        ok: true,
        reference: w.reference,
        edges: w.edges.iter().filter_map(|&e| ids.global_edge(bi, e)).collect(),
        faces: Vec::new(),
        stability: w.stability.as_str().into(),
        bindings: bindings(&pos, w.bindings),
        message: None,
    })
}

/// The `select_faces` command (design doc §3.3): widen selected faces
/// (global ids of a render of exactly `source`). `"feature"`: one face → the
/// faces of its feature (`boss.sides`, `b.faces`); `"shared"`: two faces, or
/// the faces of two features → the edges between them (`edge(a, b)`);
/// `"edges"`: any faces → every edge bounding them (`b.top.edges`);
/// `"exact"`: a reference naming exactly these faces (Copy reference).
pub fn select_faces(source: &str, body: &str, faces: &[u32], expand: &str) -> RefResult {
    select_faces_with(&mut new_engine(), source, body, faces, expand)
}

/// [`select_faces`] on `k`, answered from its cache like
/// [`select_reference_with`].
pub fn select_faces_with(k: &mut Engine, source: &str, body: &str, faces: &[u32], expand: &str) -> RefResult {
    k.inner_mut().set_cancel(Cancel::new());
    match try_select_faces(k, source, body, faces, expand) {
        Ok(r) => r,
        Err(message) => RefResult { message: Some(message), ..Default::default() },
    }
}

fn try_select_faces(k: &mut Engine, source: &str, body: &str, faces: &[u32], expand: &str) -> Result<RefResult, String> {
    let pos = Utf16::new(source);
    let outcome = evaluate(k, source, &crate::files::eval_options())
        .map_err(|f| format!("the source does not evaluate: {}", f.to_string().trim_end()))?;
    let ids = GlobalIds::new(&*k, &outcome)?;
    let bi = outcome.bodies.iter().position(|b| b.name == body).ok_or_else(|| format!("there is no body `{body}`"))?;
    let base = ids.face_base[bi];
    let n = outcome.bodies[bi].shape.map_or(Ok(0), |s| k.faces(s).map(|f| f.len())).map_err(|e| e.message)? as u32;
    let local: Vec<FaceIdx> = faces
        .iter()
        .map(|&g| if g >= base && g < base + n { Ok(g - base) } else { Err(format!("face {g} is not in body `{body}`")) })
        .collect::<Result<_, _>>()?;
    if expand == "exact" {
        let r = refwriter::write_face_reference(k, source, &outcome, bi, &local)?;
        return Ok(RefResult {
            ok: true,
            reference: r.reference,
            edges: Vec::new(),
            faces: r.faces.iter().map(|&f| base + f).collect(),
            stability: r.stability.as_str().into(),
            bindings: bindings(&pos, r.bindings),
            message: None,
        });
    }
    let w = Writer::new(&*k, source, &outcome, bi, false)?;
    match expand {
        "feature" => {
            let [f] = local[..] else {
                return Err("Whole feature starts from exactly one face".into());
            };
            let set = w.expand_face(f)?;
            drop(w);
            let r = refwriter::write_face_reference(k, source, &outcome, bi, &set)?;
            Ok(RefResult {
                ok: true,
                reference: r.reference,
                edges: Vec::new(),
                faces: r.faces.iter().map(|&f| base + f).collect(),
                stability: r.stability.as_str().into(),
                bindings: bindings(&pos, r.bindings),
                message: None,
            })
        }
        "shared" => {
            let edges = w.shared_edges(&local)?;
            drop(w);
            let r = write_reference(k, source, &outcome, bi, &edges, None)?;
            Ok(RefResult {
                ok: true,
                reference: r.reference,
                edges: r.edges.iter().filter_map(|&e| ids.global_edge(bi, e)).collect(),
                faces: Vec::new(),
                stability: r.stability.as_str().into(),
                bindings: bindings(&pos, r.bindings),
                message: None,
            })
        }
        "edges" => {
            let edges = w.boundary_edges(&local)?;
            drop(w);
            // The loop selector (`b.top.edges`) first, as for Loop on an edge.
            let r = write_reference(k, source, &outcome, bi, &edges, Some(Expansion::Loop { face: None }))?;
            Ok(RefResult {
                ok: true,
                reference: r.reference,
                edges: r.edges.iter().filter_map(|&e| ids.global_edge(bi, e)).collect(),
                faces: Vec::new(),
                stability: r.stability.as_str().into(),
                bindings: bindings(&pos, r.bindings),
                message: None,
            })
        }
        o => Err(format!("unknown face expansion `{o}` (expected `exact`, `feature`, `shared` or `edges`)")),
    }
}

/// One face table row.
pub fn face_info(
    pos: &Utf16,
    id: u32,
    body: &str,
    index: usize,
    normal: [f64; 3],
    src: Option<&FaceSource>,
    uses: &HashMap<String, u32>,
) -> FaceInfo {
    let span = |r: TextRange| Span { from: pos.at(r.start().into()), to: pos.at(r.end().into()) };
    let edit = src.and_then(|s| s.driver.as_ref()).map(|d| {
        let main = &d.terms[0];
        let s = span(main.range);
        FaceEdit {
            from: s.from,
            to: s.to,
            value_mm: main.value,
            unit_mm: main.unit_mm,
            scale: main.scale,
            linked: d.terms[1..].iter().map(|t| linked(pos, t)).collect(),
            param: main.param.clone(),
            uses: main.param.as_ref().map_or(0, |p| uses.get(p).copied().unwrap_or(0)),
            signed: d.signed,
            remove: d.remove.map(span),
            radial: d.radial.map(|(center, axis)| Radial { center, axis }),
        }
    });
    FaceInfo {
        id,
        normal: normal.map(|c| c as f32),
        name: src.map_or_else(|| format!("{body}.face{index}"), |s| s.reference.clone()),
        body: body.to_string(),
        feature: src.map(|s| span(s.feature)),
        edit,
        note: match src {
            Some(s) => s.why_not.clone(),
            None => Some("no feature named this face".into()),
        },
        plane: None,
        sketch_on: None,
        push: None,
    }
}

fn linked(pos: &Utf16, t: &Term) -> LinkedEdit {
    LinkedEdit {
        from: pos.at(t.range.start().into()),
        to: pos.at(t.range.end().into()),
        value_mm: t.value,
        unit_mm: t.unit_mm,
        scale: t.scale,
        insert: t.insert.as_ref().map(|(p, s)| Insert { prefix: p.clone(), suffix: s.clone() }),
    }
}

fn diag(pos: &Utf16, d: &Diagnostic) -> DiagInfo {
    DiagInfo {
        severity: match d.level {
            Level::Error => "error",
            Level::Warning => "warning",
        }
        .into(),
        from: pos.at(d.range.start().into()),
        to: pos.at(d.range.end().into()),
        message: d.message.clone(),
        label: d.label.clone(),
        help: d.help.clone(),
    }
}

/// Append a kernel mesh, giving each B-rep face its own vertices so face
/// boundaries stay sharp. Normals are area-weighted per face: flat on
/// planes, smooth across a curved face's triangles.
pub fn append_faces(out: &mut Mesh, km: &makeshift_kernel::Mesh, face_base: u32) {
    use std::collections::HashMap;
    let mut index: HashMap<(u32, u32), u32> = HashMap::new();
    let mut acc: Vec<[f64; 3]> = Vec::new();
    let first = out.vertex_count() as u32;
    for (t, &face) in km.triangles.iter().zip(&km.face_of_tri) {
        let [a, b, c] = t.map(|i| km.positions[i as usize]);
        let n = cross(sub(b, a), sub(c, a));
        let mut tri = [0u32; 3];
        for (k, &v) in t.iter().enumerate() {
            let idx = *index.entry((face, v)).or_insert_with(|| {
                let p = km.positions[v as usize];
                out.positions.extend(p.map(|c| c as f32));
                acc.push([0.0; 3]);
                first + acc.len() as u32 - 1
            });
            let a = &mut acc[(idx - first) as usize];
            for i in 0..3 {
                a[i] += n[i];
            }
            tri[k] = idx;
        }
        out.indices.extend_from_slice(&tri);
        out.face_ids.push(face_base + face);
    }
    for n in acc {
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        let n = if l > 0.0 { n.map(|c| c / l) } else { [0.0, 0.0, 1.0] };
        out.normals.extend(n.map(|c| c as f32));
    }
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// Byte offset → UTF-16 offset (CodeMirror positions).
pub struct Utf16 {
    /// `None` for ASCII sources, where the two agree.
    map: Option<Vec<u32>>,
}

impl Utf16 {
    pub fn new(src: &str) -> Self {
        if src.is_ascii() {
            return Utf16 { map: None };
        }
        let mut map = vec![0u32; src.len() + 1];
        let mut u = 0u32;
        for (b, ch) in src.char_indices() {
            for i in 0..ch.len_utf8() {
                map[b + i] = u;
            }
            u += ch.len_utf16() as u32;
        }
        map[src.len()] = u;
        Utf16 { map: Some(map) }
    }

    pub fn at(&self, byte: u32) -> u32 {
        match &self.map {
            None => byte,
            Some(m) => m[byte as usize],
        }
    }
}

/// The `intents` command (ADR 0003): the verified intents of `source`,
/// best first. `cancel` stops it when a render comes in (it is the
/// lowest-priority job on the engine); the result then says `stale`.
pub fn intents_with(k: &mut Engine, source: &str, cancel: &Cancel) -> edit::IntentsResult {
    use makeshift_eval::intent::{IntentOptions, intents};
    k.inner_mut().set_cancel(cancel.clone());
    let r = intents(k, source, &crate::files::eval_options(), &IntentOptions::default());
    if cancel.is_cancelled() {
        return edit::IntentsResult { stale: true, ..Default::default() };
    }
    let found = match r {
        Ok(f) => f,
        Err(f) => {
            return edit::IntentsResult {
                message: Some(format!("the source does not evaluate: {}", f.to_string().trim_end())),
                ..Default::default()
            };
        }
    };
    let pos = edit::Offsets::new(source);
    let intents = found
        .into_iter()
        .map(|i| edit::IntentRow {
            id: i.id,
            kind: i.kind.to_string(),
            class: i.class.as_str().to_string(),
            score: i.score,
            title: i.title,
            detail: i.detail,
            code: i.code,
            changes: i.edits.iter().map(|e| edit::utf16_change(&pos, e.range, &e.insert)).collect(),
            covers: i.covers.iter().map(|c| edit::utf16_span(&pos, *c)).collect(),
            group: i.group,
            moved: i.moved,
            volume_change: i.volume_change,
        })
        .collect();
    edit::IntentsResult { intents, ..Default::default() }
}

/// The `remedies` command (spec §16.6): the verified remedies for the
/// design-rule findings of `source`'s `make`s, in the evaluator's order
/// (by finding, the best of each first), with UTF-16 edits.
pub fn remedies_with(k: &mut Engine, source: &str, cancel: &Cancel) -> edit::RemediesResult {
    k.inner_mut().set_cancel(cancel.clone());
    let r = makeshift_eval::remedy::remedies(k, source, &crate::files::eval_options());
    if cancel.is_cancelled() {
        return edit::RemediesResult { stale: true, ..Default::default() };
    }
    let found = match r {
        Ok(f) => f,
        Err(f) => {
            return edit::RemediesResult {
                message: Some(format!("the source does not evaluate: {}", f.to_string().trim_end())),
                ..Default::default()
            };
        }
    };
    let pos = edit::Offsets::new(source);
    let remedies = found
        .into_iter()
        .map(|r| edit::RemedyRow {
            id: r.id,
            rule: r.rule.to_string(),
            kind: r.kind.to_string(),
            body: r.body,
            title: r.title,
            detail: r.detail,
            code: r.code,
            changes: r.edits.iter().map(|e| edit::utf16_change(&pos, e.range, &e.insert)).collect(),
            covers: r.covers.iter().map(|c| edit::utf16_span(&pos, *c)).collect(),
            geometry: r.geometry,
        })
        .collect();
    edit::RemediesResult { remedies, ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16_slice(src: &str, from: u32, to: u32) -> String {
        let u: Vec<u16> = src.encode_utf16().collect();
        String::from_utf16(&u[from as usize..to as usize]).unwrap()
    }

    fn face<'a>(meta: &'a Meta, name: &str) -> &'a FaceInfo {
        let found: Vec<&FaceInfo> = meta.faces.iter().filter(|f| f.name == name).collect();
        assert_eq!(found.len(), 1, "{name}: {:?}", meta.faces.iter().map(|f| &f.name).collect::<Vec<_>>());
        found[0]
    }

    const SLAB: &str = "makeshift 0.1\n\nsketch profile on: xy\n  r = rect at: (0, 0) size: (40, 30) round: 2\n\nbody slab\n  l = extrude profile by: 12mm\n";

    #[test]
    fn extrude_cap_maps_to_its_by_literal() {
        let (m, meta) = render(SLAB);
        assert!(meta.ok, "{:?}", meta.diagnostics);
        let end = face(&meta, "l.end");
        let e = end.edit.as_ref().expect("l.end is draggable");
        assert_eq!(&SLAB[e.from as usize..e.to as usize], "12");
        assert_eq!((e.value_mm, e.unit_mm, e.scale), (12.0, 1.0, 1.0));
        assert!(e.linked.is_empty());
        let f = end.feature.unwrap();
        assert_eq!(&SLAB[f.from as usize..f.to as usize], "extrude profile by: 12mm");
        assert_eq!(end.body, "slab");
        // the cap points up and its triangles are at z = 12
        assert_eq!(end.normal, [0.0, 0.0, 1.0]);
        let mut n = 0;
        for (t, &fid) in m.face_ids.iter().enumerate() {
            if fid == end.id {
                n += 1;
                for k in 0..3 {
                    let v = m.indices[3 * t + k] as usize;
                    assert!((m.positions[3 * v + 2] - 12.0).abs() < 1e-4);
                    assert_eq!(&m.normals[3 * v..3 * v + 3], &[0.0, 0.0, 1.0]);
                }
            }
        }
        assert!(n >= 2);
        // a side edits the rect's width and `at:` (spec §13); the rounded
        // corners are curved: no literal, and not pushable
        let side = face(&meta, "l.side(r.left)").edit.as_ref().expect("a sketch-dimension side");
        assert_eq!(&SLAB[side.from as usize..side.to as usize], "40");
        assert_eq!(side.linked.len(), 1);
        let corner = face(&meta, "l.side(r.corner_tl)");
        assert!(corner.edit.is_none() && corner.push.is_none());
        assert!(corner.note.as_deref().unwrap().contains("curved"), "{:?}", corner.note);
    }

    #[test]
    fn faces_without_a_literal_get_a_push_reference() {
        let src = "body t\n  b = box size: (40, 30, 20)\n  chamfer edge(b.top, b.front) d: 2\n";
        let (_, meta) = render(src);
        assert!(meta.ok, "{:?}", meta.diagnostics);
        let ch = face(&meta, "chamfer@3.faces");
        assert!(ch.edit.is_none());
        let p = ch.push.as_ref().expect("a planar chamfer face is pushable");
        assert_eq!(p.reference, "chamfer1.faces");
        assert_eq!(p.bindings.iter().map(|b| b.text.as_str()).collect::<Vec<_>>(), ["chamfer1 = "]);
        // box faces keep their literal and have no push
        assert!(face(&meta, "b.top").push.is_none());
        // a pushed face then edits its push, which may cross zero
        let src = "body t\n  b = box size: (40, 30, 20)\n  push b.top by: 3\n";
        let (_, meta) = render(src);
        let top = face(&meta, "b.top").edit.as_ref().unwrap();
        assert_eq!(&src[top.from as usize..top.to as usize], "3");
        assert!(top.signed);
        let rm = top.remove.unwrap();
        assert_eq!(&src[rm.from as usize..rm.to as usize], "push b.top by: 3");
    }

    #[test]
    fn select_faces_exact_names_the_selection() {
        let src = "sketch p on: xy\n  r = rect size: (20, 10)\n\nbody t\n  b = box size: (40, 30, 5)\n  boss = extrude p by: 10\n";
        let (_, meta) = render(src);
        let top = face(&meta, "b.top").id;
        let r = select_faces(src, "t", &[top], "exact");
        assert!(r.ok, "{:?}", r.message);
        assert_eq!((r.reference.as_str(), r.faces.as_slice()), ("b.top", &[top][..]));
        assert!(r.bindings.is_empty());
        let sides = select_faces(src, "t", &[face(&meta, "boss.side(r.right)").id], "feature").faces;
        let r = select_faces(src, "t", &sides, "exact");
        assert_eq!(r.reference, "boss.sides");
        // an unnamed feature is named first (spec §13 lazy naming)
        let src = "body t\n  box size: (40, 30, 5)\n";
        let (_, meta) = render(src);
        let id = meta.faces.iter().find(|f| f.normal[2] > 0.9).unwrap().id;
        let r = select_faces(src, "t", &[id], "exact");
        assert!(r.ok, "{:?}", r.message);
        assert_eq!(r.bindings.len(), 1, "{r:?}");
        let name = r.bindings[0].text.trim_end_matches(" = ");
        assert_eq!(r.reference, format!("{name}.top"));
    }

    #[test]
    fn select_faces_same_feature_and_shared() {
        let src = "sketch p on: xy\n  r = rect size: (20, 10)\n\nbody t\n  b = box size: (40, 30, 5)\n  boss = extrude p by: 10\n";
        let (_, meta) = render(src);
        let side = face(&meta, "boss.side(r.right)").id;
        let r = select_faces(src, "t", &[side], "feature");
        assert!(r.ok, "{:?}", r.message);
        assert_eq!(r.reference, "boss.sides");
        assert_eq!(r.faces.len(), 4);
        let top = meta.faces.iter().find(|f| f.name == "b.top").unwrap().id;
        let mut set = r.faces.clone();
        set.push(top);
        let r = select_faces(src, "t", &set, "shared");
        assert!(r.ok, "{:?}", r.message);
        assert_eq!(r.reference, "edge(b.top, boss.sides)");
        assert_eq!(r.edges.len(), 4);
        assert!(!select_faces(src, "t", &[side], "shared").ok);
        assert!(!select_faces(src, "t", &[side], "nope").ok);
        // Face edges: every edge around the face, as its loop selector
        let r = select_faces(src, "t", &[side], "edges");
        assert!(r.ok, "{:?}", r.message);
        assert_eq!((r.reference.as_str(), r.stability.as_str()), ("boss.side(r.right).edges", "selector"));
        assert_eq!(r.edges.len(), 4);
        assert!(r.edges.iter().all(|&x| meta.edges[x as usize].faces.contains(&side)));
        // two faces: the edges of both, a shared edge once
        let end = meta.faces.iter().find(|f| f.name == "boss.end").unwrap().id;
        let r = select_faces(src, "t", &[side, end], "edges");
        assert!(r.ok, "{:?}", r.message);
        assert_eq!(r.edges.len(), 7);
        // Whole feature from an edge: every edge of the feature
        let e = edge_by_ref(&meta, "edge(b.top, boss.side(r.right))").id;
        let r = select_reference(src, "t", &[e], Some("feature"), None);
        assert!(r.ok, "{:?}", r.message);
        assert_eq!(r.reference, "boss.edges");
    }

    #[test]
    fn every_triangle_points_at_a_face_row() {
        let (m, meta) = render(SLAB);
        assert_eq!(m.face_ids.len() * 3, m.indices.len());
        assert_eq!(m.positions.len(), m.normals.len());
        for (i, f) in meta.faces.iter().enumerate() {
            assert_eq!(f.id as usize, i);
        }
        assert!(m.face_ids.iter().all(|&f| (f as usize) < meta.faces.len()));
        assert!(m.indices.iter().all(|&i| (i as usize) < m.vertex_count()));
        // every face has triangles
        for f in &meta.faces {
            assert!(m.face_ids.contains(&f.id), "{}", f.name);
        }
    }

    #[test]
    fn box_face_links_at_so_the_opposite_face_stays() {
        let src = "body t\n  b = box size: (40, 30, 20)\n";
        let (_, meta) = render(src);
        let top = face(&meta, "b.top").edit.clone().unwrap();
        assert_eq!(&src[top.from as usize..top.to as usize], "20");
        assert!(top.linked.is_empty());
        let right = face(&meta, "b.right").edit.clone().unwrap();
        assert_eq!(&src[right.from as usize..right.to as usize], "40");
        let at = &right.linked[0];
        assert_eq!((at.from, at.to), (src.find(")\n").unwrap() as u32 + 1, src.find(")\n").unwrap() as u32 + 1));
        assert_eq!(at.insert, Some(Insert { prefix: " at: (".into(), suffix: ", 0, 0)".into() }));
        assert_eq!(at.scale, 0.5);
    }

    #[test]
    fn spans_are_utf16() {
        // "ä" is 2 bytes in UTF-8 but 1 UTF-16 unit; "😀" is 4 bytes / 2 units.
        let src = "# ä😀\nbody t\n  b = box size: (1, 2, 3)\n";
        let (_, meta) = render(src);
        let top = face(&meta, "b.top");
        let e = top.edit.as_ref().unwrap();
        assert_eq!(utf16_slice(src, e.from, e.to), "3");
        let f = top.feature.unwrap();
        assert_eq!(utf16_slice(src, f.from, f.to), "box size: (1, 2, 3)");
    }

    #[test]
    fn errors_are_located_diagnostics() {
        let src = "body t\n  b = box size: (1, 2, 3)\n  fillet b.top.edges r: 30\n";
        let (m, meta) = render(src);
        assert!(!meta.ok);
        assert_eq!(m.triangle_count(), 0);
        let d = meta.diagnostics.iter().find(|d| d.severity == "error").unwrap();
        assert!(d.message.contains("too large"), "{}", d.message);
        assert_eq!(&src[d.from as usize..d.to as usize], "fillet b.top.edges r: 30");

        let (_, meta) = render("body t\n  b = box size: (1, 2\n");
        assert!(!meta.ok);
        assert!(!meta.diagnostics.is_empty());
    }

    fn corpus(name: &str) -> String {
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/").to_string() + name).unwrap()
    }

    #[test]
    fn enclosure_lip_cap_is_draggable() {
        let src = corpus("04_enclosure.shift");
        let (m, meta) = render(&src);
        assert!(meta.ok, "{:?}", meta.diagnostics);
        assert!(m.triangle_count() > 1000);
        assert_eq!(
            meta.faces.iter().map(|f| f.body.as_str()).collect::<std::collections::BTreeSet<_>>(),
            ["base", "lid"].into()
        );
        // `extrude lip by: 4` is the only literal-driven cap in the file
        let lip = meta.faces.iter().find(|f| f.name.ends_with(".end") && f.body == "lid").unwrap();
        let e = lip.edit.as_ref().unwrap();
        assert_eq!(utf16_slice(&src, e.from, e.to), "4");
        let f = lip.feature.unwrap();
        assert_eq!(utf16_slice(&src, f.from, f.to), "extrude lip by: 4");
        // the base's sides come from `b = box size: (outer.x, …)`: named, not draggable
        let front = face(&meta, "b.front");
        assert!(front.edit.is_none());
        assert_eq!(front.note.as_deref(), Some("`size:` y is not a single number"));
        // …but its z is the bare param `height`: the rim (the shelled-open
        // top) drags `param height = 30mm` (spec §13)
        let rim = face(&meta, "b.top").edit.clone().expect("b.top drags the param");
        assert_eq!(utf16_slice(&src, rim.from, rim.to), "30");
        assert_eq!((rim.param.as_deref(), rim.uses, rim.scale), (Some("height"), 1, 1.0));
        assert!(rim.linked.is_empty());
        // the vents and lip sketches sit on the lid's top; the USB sketch on the front
        let names: Vec<(Option<&str>, Option<&str>)> =
            meta.sketches.iter().map(|s| (s.name.as_deref(), s.body.as_deref())).collect();
        assert_eq!(names, [(Some("usb"), Some("base")), (Some("vents"), Some("lid")), (Some("lip"), Some("lid"))]);
        let vents = &meta.sketches[1];
        assert_eq!(vents.regions.len(), 7);
        assert_eq!(meta.sketches[2].regions.len(), 1);
        assert_eq!(meta.sketches[2].regions[0].holes.len(), 1, "the lip is a ring");
        // standoffs come from a macro called in a loop
        let posts: Vec<&FaceInfo> = meta.faces.iter().filter(|f| f.name == "post.top").collect();
        assert_eq!(posts.len(), 4);
        assert!(posts.iter().all(|p| p.edit.is_none()));
    }

    #[test]
    fn shelf_bracket_renders_with_named_faces() {
        let src = corpus("03_shelf_bracket.shift");
        let (m, meta) = render(&src);
        assert!(meta.ok, "{:?}", meta.diagnostics);
        assert!(m.triangle_count() > 100);
        assert!(meta.faces.iter().any(|f| f.name == "l.side(foot.top)"));
        assert!(meta.faces.iter().any(|f| f.name.starts_with("hole@")));
        assert!(meta.faces.iter().all(|f| f.feature.is_some()), "every face has a feature");
    }

    const BOX: &str = "body t\n  b = box size: (40, 30, 20)\n";

    #[test]
    fn cancelled_render_is_stale() {
        let cancel = Cancel::new();
        cancel.cancel();
        let (m, meta) = render_cancellable(BOX, &cancel, None);
        assert!(meta.stale && !meta.ok);
        assert_eq!(m.triangle_count(), 0);
    }

    /// The payload without its timings, which differ between runs.
    fn payload(mut m: (Mesh, Meta)) -> Vec<u8> {
        m.1.eval_us = 0;
        m.1.render_us = 0;
        m.0.encode(&m.1)
    }

    #[test]
    fn a_rerender_reuses_the_engine_and_matches_a_fresh_one() {
        let src = corpus("13_gridfinity_baseplate.shift");
        let edited = src.replace("parallel(z) r: 4", "parallel(z) r: 3");
        let mut k = new_engine();
        let none = Cancel::new();
        render_with(&mut k, &src, &none, None, None);
        render_with(&mut k, &edited, &none, None, None);
        k.take_stats();
        let again = render_with(&mut k, &src, &none, None, None);
        let st = k.take_stats();
        // the old fillet and subtraction were evicted by the edited render
        assert_eq!(st.misses, 2, "{st:?}");
        assert!(payload(again) == payload(render(&src)), "reused render differs from a fresh one");
    }

    #[test]
    fn select_reference_after_a_render_is_answered_from_the_cache() {
        let mut k = new_engine();
        let (_, meta) = render_with(&mut k, BOX, &Cancel::new(), None, None);
        let e = edge_by_ref(&meta, "edge(b.top, b.front)").id;
        k.take_stats();
        let r = select_reference_with(&mut k, BOX, "t", &[e], None, None);
        assert!(r.ok, "{:?}", r.message);
        assert_eq!(k.take_stats().misses, 0);
    }

    #[test]
    fn session_renders_warn_when_a_reference_count_changes() {
        let before = format!("{BOX}  t = b.top\n");
        let after = format!("{BOX}  sketch s on: b.top\n    rect size: (4, 40)\n  cut s depth: 5\n  t = b.top\n");
        let mut session = Session::new();
        let cancel = Cancel::new();
        let warned = |meta: &Meta| meta.diagnostics.iter().any(|d| d.message.contains("now resolves to 2 faces"));
        let (_, meta) = render_cancellable(&before, &cancel, Some(&mut session));
        assert!(meta.ok && !warned(&meta), "{:?}", meta.diagnostics);
        // a candidate render neither warns nor moves the baseline
        let (_, meta) = render_cancellable(&after, &cancel, None);
        assert!(meta.ok && !warned(&meta));
        let (_, meta) = render_cancellable(&after, &cancel, Some(&mut session));
        assert!(meta.ok && warned(&meta), "{:?}", meta.diagnostics);
    }

    fn edge_by_ref<'a>(meta: &'a Meta, r: &str) -> &'a EdgeRow {
        meta.edges
            .iter()
            .find(|e| e.reference.as_deref() == Some(r))
            .unwrap_or_else(|| panic!("{r}: {:?}", meta.edges.iter().map(|e| &e.reference).collect::<Vec<_>>()))
    }

    #[test]
    fn box_has_twelve_named_edges_with_segments() {
        let (m, meta) = render(BOX);
        assert!(meta.ok, "{:?}", meta.diagnostics);
        assert_eq!(meta.edges.len(), 12);
        for (i, e) in meta.edges.iter().enumerate() {
            assert_eq!(e.id as usize, i);
            assert_eq!(e.body, "t");
            assert_ne!(e.faces[0], e.faces[1]);
            assert!(e.faces.iter().all(|&f| (f as usize) < meta.faces.len()));
            assert_eq!(e.curve, "line");
            assert!(!e.seam);
            let r = e.reference.as_deref().expect("every box edge has a reference");
            assert!(r.starts_with("edge(b."), "{r}");
        }
        let top_front = edge_by_ref(&meta, "edge(b.top, b.front)");
        let names: Vec<&str> = top_front.faces.iter().map(|&f| meta.faces[f as usize].name.as_str()).collect();
        assert_eq!(names, ["b.front", "b.top"]);
        // one segment per straight edge, each pointing at its row
        assert_eq!(m.edge_ids.len(), 12);
        assert_eq!(m.edge_points.len(), 6 * m.edge_ids.len());
        assert!(m.edge_ids.iter().all(|&e| (e as usize) < meta.edges.len()));
        let k = m.edge_ids.iter().position(|&e| e == top_front.id).unwrap();
        let seg = &m.edge_points[6 * k..6 * k + 6];
        assert_eq!((seg[1], seg[2], seg[4], seg[5]), (-15.0, 20.0, -15.0, 20.0));
    }

    #[test]
    fn cylinder_seam_is_a_row_without_segments() {
        let (m, meta) = render("body t\n  c = cylinder d: 10 h: 5\n");
        assert!(meta.ok, "{:?}", meta.diagnostics);
        let seams: Vec<&EdgeRow> = meta.edges.iter().filter(|e| e.seam).collect();
        assert_eq!(seams.len(), 1);
        assert_eq!(seams[0].faces[0], seams[0].faces[1]);
        assert!(!m.edge_ids.contains(&seams[0].id));
        let circles: Vec<&EdgeRow> = meta.edges.iter().filter(|e| e.curve == "circle").collect();
        assert_eq!(circles.len(), 2);
        assert!(m.edge_ids.iter().filter(|&&e| e == circles[0].id).count() > 8);
        assert!(circles.iter().any(|e| e.reference.as_deref() == Some("edge(c.top, c.side)")));
    }

    #[test]
    fn bodies_say_whether_they_are_exported() {
        let two = "body a\n  box size: (10, 10, 10)\n\nbody cutter\n  box size: (2, 2, 20)\n";
        let exported = |src: &str| {
            let (_, meta) = render(src);
            assert!(meta.ok, "{:?}", meta.diagnostics);
            meta.bodies.iter().map(|b| (b.name.clone(), b.exported)).collect::<Vec<_>>()
        };
        // Without `export`, every body is exported (spec §5).
        assert_eq!(exported(two), [("a".into(), true), ("cutter".into(), true)]);
        let with = format!("{two}\nexport a\n");
        assert_eq!(exported(&with), [("a".into(), true), ("cutter".into(), false)]);
    }

    #[test]
    fn append_at_is_the_line_after_the_last_statement() {
        for (src, tail) in [
            (
                "body t\n  b = box size: (1, 2, 3)\n  fillet b.top.edges r: 0.2\n\nbody u\n    c = cylinder d: 1 h: 1\n",
                true,
            ),
            (
                "body t\n  b = box size: (1, 2, 3)\n  fillet b.top.edges r: 0.2\n\nbody u\n    c = cylinder d: 1 h: 1",
                false,
            ),
        ] {
            let (_, meta) = render(src);
            assert!(meta.ok, "{:?}", meta.diagnostics);
            let t = &meta.bodies[0];
            assert_eq!(t.name, "t");
            assert_eq!(t.indent, "  ");
            assert_eq!(
                &src[t.span.from as usize..t.span.to as usize],
                "body t\n  b = box size: (1, 2, 3)\n  fillet b.top.edges r: 0.2"
            );
            // the start of the (blank) line after `fillet …`
            assert_eq!(&src[t.append_at as usize..], &src[src.find("\n\nbody u").unwrap() + 1..]);
            let mut s = src.to_string();
            s.insert_str(t.append_at as usize, "  chamfer b.bottom.edges d: 0.1\n");
            assert!(render(&s).1.ok);
            let u = &meta.bodies[1];
            assert_eq!(u.indent, "    ");
            if tail {
                assert_eq!(u.append_at as usize, src.len());
                // inserting there makes a new last statement
                let mut s = src.to_string();
                s.insert_str(u.append_at as usize, "    fillet c.top.edges r: 0.1\n");
                assert!(render(&s).1.ok);
            } else {
                assert_eq!(u.append_at as usize, src.len(), "no trailing newline: end of file");
            }
        }
    }

    #[test]
    fn refs_map_reference_spans_to_ids() {
        let src = "body t\n  b = box size: (40, 30, 20)\n  sketch s on: b.top\n    c = circle at: (0, 0) d: 10\n  cut s depth: 5\n";
        let (_, meta) = render(src);
        assert!(meta.ok, "{:?}", meta.diagnostics);
        let r = meta.refs.iter().find(|r| utf16_slice(src, r.from, r.to) == "b.top").unwrap();
        assert_eq!(r.faces.len(), 1);
        assert_eq!(meta.faces[r.faces[0] as usize].name, "b.top");
        assert!(r.edges.is_empty());
    }

    fn close3(a: [f64; 3], b: [f64; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-9)
    }

    #[test]
    fn planar_faces_carry_their_sketch_frame_and_reference() {
        let (_, meta) = render(BOX);
        let top = face(&meta, "b.top");
        let p = top.plane.unwrap();
        assert!(close3(p.n, [0.0, 0.0, 1.0]) && close3(p.v, [0.0, 1.0, 0.0]) && close3(p.u, [1.0, 0.0, 0.0]));
        assert!(close3(p.origin, [0.0, 0.0, 20.0]), "{:?}", p.origin);
        assert_eq!(top.sketch_on, Some(FaceRef { reference: "b.top".into(), bindings: vec![] }));
        // the front face, seen from the front (spec §6.2)
        let front = face(&meta, "b.front");
        let p = front.plane.unwrap();
        assert!(close3(p.n, [0.0, -1.0, 0.0]) && close3(p.u, [1.0, 0.0, 0.0]) && close3(p.v, [0.0, 0.0, 1.0]));
        assert!(close3(p.origin, [0.0, -15.0, 0.0]), "{:?}", p.origin);
        assert_eq!(front.sketch_on.as_ref().unwrap().reference, "b.front");
        // curved faces have neither
        let (_, meta) = render("body t\n  c = cylinder d: 10 h: 5\n");
        let side = face(&meta, "c.side");
        assert!(side.plane.is_none() && side.sketch_on.is_none());
        assert!(face(&meta, "c.top").sketch_on.is_some());
    }

    #[test]
    fn an_unbound_cap_gets_a_lazy_binding_for_sketch_on() {
        let src = "# ä😀\nsketch p on: xy\n  circle d: 10\n\nbody t\n  extrude p by: 5\n";
        let (_, meta) = render(src);
        assert!(meta.ok, "{:?}", meta.diagnostics);
        let cap = meta.faces.iter().find(|f| f.name.ends_with(".end")).unwrap();
        let r = cap.sketch_on.as_ref().unwrap();
        assert_eq!(r.reference, "extrude1.end");
        let [b] = &r.bindings[..] else { panic!("{:?}", r.bindings) };
        assert_eq!(b.text, "extrude1 = ");
        let u: Vec<u16> = src.encode_utf16().collect();
        assert_eq!(String::from_utf16(&u[b.at as usize..]).unwrap(), "extrude p by: 5\n");
        assert!(close3(cap.plane.unwrap().origin, [0.0, 0.0, 5.0]));
    }

    #[test]
    fn top_level_sketch_regions_have_holes() {
        let src = "sketch plate on: xy\n  r = rect at: (0, 0) size: (40, 30)\n  c = circle d: 10\n\nbody t\n  extrude plate by: 3\n";
        let (_, meta) = render(src);
        assert!(meta.ok, "{:?}", meta.diagnostics);
        assert_eq!(meta.sketches.len(), 1);
        let s = &meta.sketches[0];
        assert_eq!((s.name.as_deref(), s.body.as_deref(), s.repeated), (Some("plate"), None, false));
        assert_eq!(&src[s.span.from as usize..s.span.to as usize], &src[..src.find("\n\nbody").unwrap()]);
        assert_eq!(s.indent, "  ");
        assert_eq!(&src[s.append_at as usize..], &src[src.find("\nbody").unwrap()..]);
        assert_eq!(
            s.frame,
            PlaneFrame { origin: [0.0; 3], u: [1.0, 0.0, 0.0], v: [0.0, 1.0, 0.0], n: [0.0, 0.0, 1.0] }
        );
        assert_eq!(s.regions.len(), 1);
        assert_eq!(s.regions[0].holes.len(), 1);
        assert_eq!(s.regions[0].outer.len(), 4);
        let json = serde_json::to_value(s).unwrap();
        assert_eq!(json["regions"][0]["outer"].as_array().unwrap().len(), 4);
        assert!(json["frame"]["n"].is_array());
    }

    #[test]
    fn sketch_rows_carry_their_shapes_and_what_a_move_rewrites() {
        let src = "# ä😀\nsketch plate on: xy\n  r = rect at: (-2, 1cm) size: (40, 30)\n  c = circle d: 10\n  line from: (0, 0) to: (5, 0) construction: true\n";
        let (_, meta) = render(src);
        assert!(meta.ok, "{:?}", meta.diagnostics);
        let s = &meta.sketches[0];
        assert_eq!(s.move_note, None);
        assert_eq!(s.shapes.len(), 2, "construction lines are not shapes");
        let SketchShape::Rect { center, corners, ref size, .. } = s.shapes[0] else { panic!("{:?}", s.shapes) };
        assert_eq!((center, corners[0], corners[2]), ([-2.0, 10.0], [-22.0, -5.0], [18.0, 25.0]));
        // UTF-16 offsets: `ä` and `😀` are 1 + 2 units, 2 + 4 bytes
        let utf16: Vec<u16> = src.encode_utf16().collect();
        let text = |n: &NumSpan| String::from_utf16(&utf16[n.from as usize..n.to as usize]).unwrap();
        assert_eq!((text(&size[0]), text(&size[1]), size[1].value_mm), ("40".into(), "30".into(), 30.0));
        let SketchShape::Circle { center, r, ref size, radius, .. } = s.shapes[1] else { panic!("{:?}", s.shapes) };
        assert_eq!((center, r, radius, text(&size[0])), ([0.0, 0.0], 5.0, false, "10".into()));
        let m = &s.moves;
        assert_eq!(m.len(), 4, "{m:?}");
        assert_eq!((text(&m[0].x), text(&m[0].y), m[0].y.value_mm, m[0].y.unit_mm), ("-2".into(), "1".into(), 10.0, 10.0));
        assert!(m[1].insert && m[1].x.from == m[1].x.to);
        assert_eq!(String::from_utf16(&utf16[..m[1].x.from as usize]).unwrap(), "# ä😀\nsketch plate on: xy\n  r = rect at: (-2, 1cm) size: (40, 30)\n  c = circle");
        assert_eq!((text(&m[3].x), m[3].x.value_mm), ("5".into(), 5.0));
        // turning inserts the rect's `angle:`; scaling rewrites its size and the diameter
        assert_eq!((s.turn_note.as_deref(), s.scale_note.as_deref()), (None, None));
        let [t] = &s.turns[..] else { panic!("{:?}", s.turns) };
        assert_eq!(t.insert.as_deref(), Some("angle"));
        assert_eq!(String::from_utf16(&utf16[..t.lit.from as usize]).unwrap(), "# ä😀\nsketch plate on: xy\n  r = rect at: (-2, 1cm) size: (40, 30)");
        let scaled: Vec<String> = s.scales.iter().map(|x| text(&x.lit)).collect();
        assert_eq!(scaled, ["40", "30", "10"]);
        let json = serde_json::to_value(s).unwrap();
        assert_eq!(json["shapes"][1]["kind"], "circle");

        let computed = "param w = 4\nsketch p on: xy\n  rect at: (w, 0) size: (4, 4)\n";
        let (_, meta) = render(computed);
        assert!(meta.sketches[0].moves.is_empty());
        assert_eq!(meta.sketches[0].move_note.as_deref(), Some("rect: `at:` is computed: move it in code"));

        let sized = "param w = 4\nsketch p on: xy\n  rect size: (w, 4)\n  circle at: (20, 0) r: 2in\n";
        let (_, meta) = render(sized);
        let s = &meta.sketches[0];
        let SketchShape::Rect { size, size_note, .. } = &s.shapes[0] else { panic!("{:?}", s.shapes) };
        assert!(size.is_empty());
        assert_eq!(size_note.as_deref(), Some("`size:` is computed: change it in code"));
        let SketchShape::Circle { size, radius, .. } = &s.shapes[1] else { panic!("{:?}", s.shapes) };
        assert!(*radius);
        assert_eq!((size[0].value_mm, size[0].unit_mm), (50.8, 25.4));
    }

    #[test]
    fn a_teardrop_is_sized_and_moved_like_its_circle() {
        let src = "sketch p on: xy\n  rect size: (40, 30)\n  t = teardrop d: 8 tip: 0deg\n";
        let (_, meta) = render(src);
        assert!(meta.ok, "{:?}", meta.diagnostics);
        let s = &meta.sketches[0];
        let SketchShape::Circle { center, r, ref size, radius, tip, .. } = s.shapes[1] else { panic!("{:?}", s.shapes) };
        assert_eq!((center, r, radius, tip), ([0.0, 0.0], 4.0, false, Some(0.0)));
        assert_eq!(&src[size[0].from as usize..size[0].to as usize], "8");
        // its missing `at:` is inserted after the head, like a circle's
        let m = &s.moves;
        assert!(m[1].insert, "{m:?}");
        assert_eq!(&src[..m[1].x.from as usize], "sketch p on: xy\n  rect size: (40, 30)\n  t = teardrop");
        let t = &s.entities[1];
        assert_eq!((t.kind.as_str(), t.ends.clone()), ("teardrop", vec![[0.0, 0.0]]));
        let json = serde_json::to_value(s).unwrap();
        assert_eq!((json["shapes"][1]["kind"].as_str(), json["shapes"][1]["tip"].as_f64()), (Some("circle"), Some(0.0)));
        assert!(json["shapes"][0].get("tip").is_none());
    }

    #[test]
    fn sketch_rows_carry_lines_locks_hints_and_freedom() {
        let src = "# ä😀\nsketch s on: xz\n  l1 = line from: (0, 0) to: ~(30, 0)\n  l2 = line from: l1.end to: ~(30, 20)\n  l3 = line from: l2.end to: l1.start\n  r = rect at: (50, 0) size: (4, 4)\n  constrain l1.length == 30\n  constrain horizontal(l1)\n  constrain l2.length == 20\n";
        let (_, meta) = render(src);
        assert!(meta.ok, "{:?}", meta.diagnostics);
        let s = &meta.sketches[0];
        let utf16: Vec<u16> = src.encode_utf16().collect();
        let text = |a: u32, b: u32| String::from_utf16(&utf16[a as usize..b as usize]).unwrap();
        assert_eq!(s.entities.len(), 4);
        let l2 = &s.entities[1];
        assert_eq!((l2.kind.as_str(), l2.name.as_deref(), l2.closed), ("line", Some("l2"), false));
        assert_eq!(l2.ends, vec![[30.0, 0.0], [30.0, 20.0]]);
        assert_eq!(text(l2.points[0].span.from, l2.points[0].span.to), "l1.end");
        assert_eq!(text(l2.points[1].span.from, l2.points[1].span.to), "~(30, 20)");
        let x = l2.points[1].x.as_ref().unwrap();
        assert_eq!((text(x.from, x.to), l2.points[1].hint), ("30".into(), true));
        let rot = s.entities[3].rot.as_ref().unwrap();
        assert!(rot.angle.is_none());
        assert_eq!(text(0, rot.insert_at), src[..src.find(")\n  constrain").unwrap() + 1]);
        assert_eq!(s.constraints.len(), 3);
        let lock = s.constraints[0].lock.as_ref().unwrap();
        assert_eq!((lock.kind.as_str(), lock.lines.clone(), lock.driven), ("length", vec!["l1".to_string()], false));
        let v = lock.value.as_ref().unwrap();
        assert_eq!(text(v.from, v.to), "30");
        assert_eq!(text(s.constraints[1].span.from, s.constraints[1].span.to), "constrain horizontal(l1)");
        assert_eq!(s.dof, Some(1), "the apex can still swing about l2's end");
        assert_eq!(s.hints.len(), 4);
        assert!(s.hints.iter().all(|h| h.lit.is_some()));
        let json = serde_json::to_value(s).unwrap();
        assert_eq!(json["entities"][0]["points"][1]["hint"], true);
        assert_eq!(json["constraints"][0]["lock"]["kind"], "length");
        assert_eq!(json["hints"][0]["free"], false);
    }

    #[test]
    fn text_rows_carry_their_values_literals_and_glyphs() {
        let src = "# ä😀\nparam n = \"X\"\nsketch s on: xy\n  text \"Hé\" at: (2, 3) size: 5 font: \"pacifico\"\n  text n size: 4\n";
        let (_, meta) = render(src);
        assert!(meta.ok, "{:?}", meta.diagnostics);
        let s = &meta.sketches[0];
        let utf16: Vec<u16> = src.encode_utf16().collect();
        let text = |a: u32, b: u32| String::from_utf16(&utf16[a as usize..b as usize]).unwrap();
        let a = s.entities[0].text.as_ref().unwrap();
        assert_eq!((a.string.as_str(), a.font.as_str(), a.size, a.at), ("Hé", "Pacifico", 5.0, [2.0, 3.0]));
        let sp = a.string_span.as_ref().unwrap();
        assert_eq!(text(sp.from, sp.to), "\"Hé\"");
        let f = a.font_span.as_ref().unwrap();
        assert_eq!(text(f.from, f.to), "\"pacifico\"");
        let size = a.size_lit.as_ref().unwrap();
        assert_eq!(text(size.from, size.to), "5");
        let at = a.at_lit.as_ref().unwrap();
        assert_eq!((text(at[0].from, at[0].to), text(at[1].from, at[1].to)), ("2".into(), "3".into()));
        assert_eq!(text(0, a.insert_at), src[..src.find("\"pacifico\"").unwrap() + 10]);
        assert!(!s.entities[0].glyphs.is_empty() && s.entities[0].path.is_empty());
        let b = s.entities[1].text.as_ref().unwrap();
        assert!(b.string_span.is_none() && b.string_note.as_deref().unwrap().contains("computed"));
        assert!(b.at_lit.is_none() && b.at_note.is_none(), "no `at:` written: it can be inserted");
        let json = serde_json::to_value(s).unwrap();
        assert_eq!(json["entities"][0]["text"]["font"], "Pacifico");
        assert!(json["entities"][0]["glyphs"].is_array());
    }

    #[test]
    fn face_sketch_rows_know_their_body_and_frame() {
        let src = "body t\n  b = box size: (40, 30, 20)\n  sketch on: b.front\n    rect at: (0, 10) size: (4, 4)\n\nbody u\n  for i in 0..2\n    sketch s on: xy\n        circle at: (i * 20, 50) d: 3\n";
        let (_, meta) = render(src);
        assert!(meta.ok, "{:?}", meta.diagnostics);
        assert_eq!(meta.sketches.len(), 2);
        let s = &meta.sketches[0];
        assert_eq!((s.name.as_deref(), s.body.as_deref(), s.repeated), (None, Some("t"), false));
        assert_eq!(s.frame, face(&meta, "b.front").plane.unwrap());
        assert_eq!(s.indent, "    ");
        assert_eq!(
            &src[s.span.from as usize..s.span.to as usize],
            "sketch on: b.front\n    rect at: (0, 10) size: (4, 4)"
        );
        assert_eq!(s.append_at as usize, src.find("rect").unwrap() + "rect at: (0, 10) size: (4, 4)\n".len());
        assert_eq!(s.regions.len(), 1);
        let area: f64 = {
            let o = &s.regions[0].outer;
            (0..o.len()).map(|i| o[i][0] * o[(i + 1) % o.len()][1] - o[(i + 1) % o.len()][0] * o[i][1]).sum::<f64>()
                / 2.0
        };
        assert!((area - 16.0).abs() < 1e-6, "{area}");
        // a sketch in a loop: listed once, marked repeated, deeper indent
        let l = &meta.sketches[1];
        assert_eq!((l.name.as_deref(), l.body.as_deref(), l.repeated), (Some("s"), Some("u"), true));
        assert_eq!(l.indent, "        ");
        assert_eq!(l.append_at as usize, src.len());
        assert_eq!(l.regions.len(), 1);
    }

    #[test]
    fn a_bare_param_drives_its_default() {
        let src = "param h = 12mm\nsketch p on: xy\n  circle d: 10\n\nbody a\n  l = extrude p by: h\n";
        let (_, meta) = render(src);
        assert!(meta.ok, "{:?}", meta.diagnostics);
        let e = face(&meta, "l.end").edit.clone().expect("draggable");
        assert_eq!(&src[e.from as usize..e.to as usize], "12");
        assert_eq!((e.param.as_deref(), e.uses), (Some("h"), 1));
        assert_eq!((e.value_mm, e.unit_mm, e.scale), (12.0, 1.0, 1.0));
        let (_, meta) = render(&src.replace("by: h", "by: h - 1"));
        let end = face(&meta, "l.end");
        assert!(end.edit.is_none());
        assert_eq!(end.note.as_deref(), Some("`by:` is not a single number"));
        // literals are not params
        let (_, meta) = render(SLAB);
        let e = face(&meta, "l.end").edit.clone().unwrap();
        assert_eq!((e.param, e.uses), (None, 0));
    }

    fn select(src: &str, edges: &[u32], expand: Option<&str>, face: Option<u32>) -> RefResult {
        let r = select_reference(src, "t", edges, expand, face);
        assert!(r.ok, "{:?}", r.message);
        r
    }

    #[test]
    fn select_reference_writes_and_expands() {
        let (_, meta) = render(BOX);
        let e = edge_by_ref(&meta, "edge(b.top, b.front)").id;
        let r = select(BOX, &[e], None, None);
        assert_eq!((r.reference.as_str(), r.stability.as_str()), ("edge(b.top, b.front)", "generator"));
        assert_eq!(r.edges, [e]);
        assert_eq!(r.bindings, []);
        // Loop from the top face: the top's four edges
        let top = meta.faces.iter().find(|f| f.name == "b.top").unwrap().id;
        let r = select(BOX, &[e], Some("loop"), Some(top));
        assert_eq!((r.reference.as_str(), r.stability.as_str()), ("b.top.edges", "selector"));
        assert_eq!(r.edges.len(), 4);
        assert!(r.edges.iter().all(|&x| meta.edges[x as usize].faces.contains(&top)));
        // Parallel from a vertical edge
        let v = edge_by_ref(&meta, "edge(b.front, b.left)").id;
        let r = select(BOX, &[v], Some("parallel"), None);
        assert_eq!(r.reference, "b.edges.parallel(z)");
        assert_eq!(r.edges.len(), 4);
        // errors are results, not panics
        let bad = select_reference(BOX, "t", &[99], None, None);
        assert!(!bad.ok && bad.message.is_some());
        let bad = select_reference(BOX, "nope", &[e], None, None);
        assert!(!bad.ok);
    }

    #[test]
    fn select_reference_adds_a_lazy_binding_in_utf16() {
        let src = "# ä😀\nbody t\n  b = box size: (40, 30, 20)\n  sketch s on: b.top\n    c = circle at: (0, 0) d: 10\n  cut s depth: 5\n";
        let (_, meta) = render(src);
        let entry = meta
            .edges
            .iter()
            .find(|e| e.curve == "circle" && e.faces.iter().any(|&f| meta.faces[f as usize].name == "b.top"))
            .unwrap();
        // the cut is unbound, so the render table has no reference for it
        assert_eq!(entry.reference, None);
        let r = select(src, &[entry.id], None, None);
        assert_eq!(r.reference, "edge(b.top, cut1.side(c))");
        let [b] = &r.bindings[..] else { panic!("{:?}", r.bindings) };
        assert_eq!(b.text, "cut1 = ");
        let u: Vec<u16> = src.encode_utf16().collect();
        assert_eq!(String::from_utf16(&u[b.at as usize..]).unwrap(), "cut s depth: 5\n");
    }

    #[test]
    fn select_reference_names_an_unnamed_entity() {
        let src = "# ä😀\nbody t\n  sketch s on: xy\n    rect at: (0, 0) size: (40, 30)\n  extrude s by: 12\n";
        let (_, meta) = render(src);
        assert!(meta.ok, "{:?}", meta.diagnostics);
        // the top edge at x = -20
        let e = meta
            .edges
            .iter()
            .find(|e| {
                let names: Vec<&str> = e.faces.iter().map(|&f| meta.faces[f as usize].name.as_str()).collect();
                names.iter().any(|n| n.ends_with(".end")) && names.iter().any(|n| n.contains(".left"))
            })
            .unwrap_or_else(|| panic!("{:?}", meta.faces.iter().map(|f| &f.name).collect::<Vec<_>>()));
        let r = select(src, &[e.id], None, None);
        assert_eq!(r.reference, "edge(extrude1.end, extrude1.side(rect1.left))", "{:?}", r.message);
        assert_eq!(r.stability, "generator");
        let u: Vec<u16> = src.encode_utf16().collect();
        let at: Vec<(String, &str)> = r
            .bindings
            .iter()
            .map(|b| (String::from_utf16(&u[b.at as usize..]).unwrap(), b.text.as_str()))
            .collect();
        assert_eq!(at.len(), 2);
        assert!(at[0].0.starts_with("rect at:") && at[0].1 == "rect1 = ", "{at:?}");
        assert!(at[1].0.starts_with("extrude s") && at[1].1 == "extrude1 = ", "{at:?}");
    }

    #[test]
    fn intents_come_ranked_with_utf16_changes() {
        // a non-ASCII comment before everything: offsets must be UTF-16
        let src = "# ä😀\nsketch s1 on: xy\n  rect at: (0, -2.5) size: (50, 115)\n\nbody b\n  e = extrude s1 by: 25\n  sketch s3 on: e.end\n    rect at: (0, -42.5) size: (50, 35)\n  extrude s3 by: 75\n";
        let res = intents_with(&mut new_engine(), src, &Cancel::new());
        assert!(res.message.is_none() && !res.stale, "{res:?}");
        assert_eq!(res.intents.len(), 1, "{res:?}");
        let i = &res.intents[0];
        assert_eq!(i.kind, "flush-rect");
        assert_eq!(i.class, "exact");
        // apply the UTF-16 changes the way the frontend does
        let mut u: Vec<u16> = src.encode_utf16().collect();
        let mut changes = i.changes.clone();
        changes.sort_by_key(|c| std::cmp::Reverse(c.from));
        for c in &changes {
            u.splice(c.from as usize..c.to as usize, c.insert.encode_utf16());
        }
        let out = String::from_utf16(&u).unwrap();
        assert!(out.contains("  rect1 = rect at: (0, -2.5) size: (50, 115)\n"), "{out}");
        assert!(out.contains("    rect at: rect1.bottom.mid size: (rect1.w, 35) anchor: bottom\n"), "{out}");
    }

    #[test]
    fn remedies_come_with_utf16_changes_that_apply_like_the_cli() {
        // a thin fdm wall, behind a non-ASCII comment: offsets must be UTF-16
        let src = "makeshift 0.1\n\n# Wand ä😀\nprinter = fdm\n\nparam wall = 0.8mm\n\nbody plate\n  box size: (30, 20, wall)\n\nmake plate with: printer\n";
        let res = remedies_with(&mut new_engine(), src, &Cancel::new());
        assert!(res.message.is_none() && !res.stale, "{res:?}");
        let r = res.remedies.iter().find(|r| r.kind == "thicken").expect("a thicken remedy");
        assert_eq!(r.rule, "fdm/min_wall");
        assert_eq!(r.body, "plate");
        assert!(r.geometry);
        assert!(!r.covers.is_empty());
        assert!(utf16_slice(src, r.covers[0][0], r.covers[0][1]).contains("wall"), "{r:?}");
        // the UTF-16 changes, applied the way the frontend does, give the CLI's `--apply` text
        let mut u: Vec<u16> = src.encode_utf16().collect();
        let mut changes = r.changes.clone();
        changes.sort_by_key(|c| std::cmp::Reverse(c.from));
        for c in &changes {
            u.splice(c.from as usize..c.to as usize, c.insert.encode_utf16());
        }
        let out = String::from_utf16(&u).unwrap();
        let cli = makeshift_eval::remedy::remedies(&mut new_engine(), src, &crate::files::eval_options()).unwrap();
        let same = cli.iter().find(|c| c.id == r.id).unwrap();
        assert_eq!(out, makeshift_eval::remedy::apply(src, same));
        assert!(out.contains("param wall = 1.2mm for: printer\n"), "{out}");
    }

    #[test]
    fn no_make_no_remedies() {
        let src = "sketch s on: xy\n  rect at: (0, 0) size: (10, 10)\n\nbody b\n  extrude s by: 2\n";
        let res = remedies_with(&mut new_engine(), src, &Cancel::new());
        assert!(res.remedies.is_empty() && res.message.is_none() && !res.stale, "{res:?}");
    }

    #[test]
    fn cancelled_remedies_are_stale() {
        let src = "printer = fdm\n\nbody plate\n  box size: (30, 20, 0.8)\n\nmake plate with: printer\n";
        let c = Cancel::new();
        c.cancel();
        assert!(remedies_with(&mut new_engine(), src, &c).stale);
    }

    #[test]
    fn cancelled_intents_are_stale() {
        let src = "sketch s on: xy\n  rect at: (0, 0) size: (10, 10)\n\nbody b\n  extrude s by: 2\n";
        let c = Cancel::new();
        c.cancel();
        assert!(intents_with(&mut new_engine(), src, &c).stale);
    }
}
