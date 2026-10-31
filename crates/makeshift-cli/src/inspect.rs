//! `makeshift inspect FILE [--solid N | --body NAME] [--frame auto|rx,ry,rz]
//! [--faces | --group] [--decode] [--features] [--nudge] [--json]
//! [-D name=value]...`
//!
//! What a STEP reference or a `.shift` body is made of (concept
//! `docs/design/reverse-engineering.md` §3.3, T1): the STEP header, totals
//! per solid, a frame proposal, faces flat or grouped (coplanar splits
//! merged), mirror planes, and relations between solids. STEP solids and
//! `.shift` bodies print in the same schema, so two outputs diff.
//! `--decode` (T10, §3.11) classifies every measured value in the frame
//! as round, derived, relation, noise or unround; `--features` (T11)
//! lists feature candidates per solid (prisms, revolves, holes and bores,
//! round and fillet families, chamfers, patterns, mirrors).

use std::path::PathBuf;

use makeshift_kernel::{Kernel, OcctKernel, ShapeId};
use makeshift_reverse::fmt::{f3, v3c};
use makeshift_reverse::{
    Frame, Json, Nudge, Solid, SurfaceKind, decode, features, frame as rframe, group, relations,
    symmetry,
};

use crate::reference::{self as r, CliResult, FrameArg, Select};
use crate::report::Reporter;

/// The nudge offsets of the gap probe, mm.
const NUDGES: [f64; 5] = [0.04, 0.1, 0.2, 0.5, 1.0];

#[derive(PartialEq)]
enum Faces {
    None,
    Flat,
    Grouped,
}

pub fn inspect(args: &[String], reporter: &mut Reporter) -> CliResult<bool> {
    let mut file = None::<PathBuf>;
    let mut sel = Select::default();
    let mut frame = FrameArg::Given(Frame::identity());
    let mut ref_of = r::RefOf::default();
    let mut faces = Faces::None;
    let mut nudge = false;
    let mut want_decode = false;
    let mut want_features = false;
    let mut json = false;
    let mut overrides = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--solid" => sel.solid = Some(r::parse_index(a, &r::value(&mut it, a)?)?),
            "--body" => sel.body = Some(r::value(&mut it, a)?),
            "--frame" => frame = FrameArg::parse(&r::value(&mut it, a)?)?,
            "--ref-of" => ref_of.model = Some(PathBuf::from(r::value(&mut it, a)?)),
            "--ref-body" => ref_of.body = Some(r::value(&mut it, a)?),
            "--faces" | "--group" => {
                let want = if a == "--faces" {
                    Faces::Flat
                } else {
                    Faces::Grouped
                };
                if faces != Faces::None && faces != want {
                    return r::usage("`--faces` and `--group` exclude each other");
                }
                faces = want;
            }
            "--nudge" => nudge = true,
            "--json" => json = true,
            "--decode" => want_decode = true,
            "--features" => want_features = true,
            s => {
                if r::define(s, &mut it, &mut overrides)? {
                    continue;
                }
                if s.starts_with('-') && s != "-" {
                    return r::usage(format!("unknown option `{s}`"));
                }
                r::file_arg(&mut file, "inspect", s)?;
            }
        }
    }
    let Some(path) = file else {
        return r::usage("no input file");
    };
    let mut kernel = OcctKernel::new();
    let mut loaded = r::load(&mut kernel, &path, &sel, &overrides, reporter)?;
    if (ref_of.model.is_some() || ref_of.body.is_some()) && frame != FrameArg::Ref {
        return r::usage("`--ref-of` and `--ref-body` go with `--frame ref`");
    }
    if frame == FrameArg::Ref {
        for n in r::apply_ref_frame(
            &mut kernel,
            &mut loaded,
            sel.solid.is_some(),
            &ref_of,
            &overrides,
            reporter,
        )? {
            reporter.note(&n);
        }
    }

    // the frame: proposed from every selected solid's faces together
    let mut candidates = None;
    let chosen = match frame {
        FrameArg::Given(f) => f,
        FrameArg::Ref => Frame::identity(),
        FrameArg::Auto => {
            let mut world = Vec::new();
            for item in &loaded.items {
                world.push(r::to_solid(&kernel, item, item.shape)?);
            }
            let c = rframe::propose_frames_solids(&world);
            let best = c.first().map(|c| c.frame).unwrap_or(Frame::identity());
            candidates = Some(c);
            best
        }
    };
    let mut shapes: Vec<ShapeId> = Vec::new();
    let mut solids: Vec<Solid> = Vec::new();
    for item in &loaded.items {
        let s = r::rotate(&mut kernel, item.shape, &chosen)?;
        shapes.push(s);
        solids.push(r::to_solid(&kernel, item, s)?);
    }
    let solid_counts: Vec<u32> = shapes
        .iter()
        .map(|&s| kernel.solid_count(s).unwrap_or(0))
        .collect();

    // relations, with the kernel's parts
    let rel = if solids.len() > 1 {
        let mut rel = relations::relations(&solids, group::DEFAULT_TOL);
        match kernel.min_distance(shapes[0], shapes[1], 1) {
            Ok(v) => rel.min_distance = v.first().copied(),
            Err(e) => reporter.note(&format!("warning: min distance: {e}")),
        }
        match r::common_volume(&mut kernel, shapes[0], shapes[1]) {
            Ok(v) => rel.interference = Some(v),
            Err(e) => reporter.note(&format!("warning: interference volume: {e}")),
        }
        if nudge {
            for (axis, dir) in [('x', [1.0, 0.0, 0.0]), ('z', [0.0, 0.0, 1.0])] {
                for sign in [-1.0, 1.0] {
                    for d in NUDGES {
                        let off = sign * d;
                        let moved = r::translate(
                            &mut kernel,
                            shapes[1],
                            [dir[0] * off, dir[1] * off, dir[2] * off],
                        )?;
                        match r::common_volume(&mut kernel, shapes[0], moved) {
                            Ok(v) => rel.nudges.push(Nudge {
                                axis,
                                offset: off,
                                common_volume: v,
                            }),
                            Err(e) => reporter.note(&format!(
                                "warning: nudge {axis} {off:+}: common volume: {e}"
                            )),
                        }
                        kernel.release(moved);
                    }
                }
            }
        }
        Some(rel)
    } else {
        if nudge {
            reporter.note("note: --nudge needs two solids or bodies; skipped");
        }
        None
    };

    let decoded = want_decode.then(|| decode::decode(&solids));
    let feats: Option<Vec<features::Features>> =
        want_features.then(|| solids.iter().map(features::features).collect());

    if json {
        print!(
            "{}",
            to_json(
                &loaded,
                &chosen,
                candidates.as_deref(),
                &solids,
                &solid_counts,
                &faces,
                rel.as_ref(),
                decoded.as_ref(),
                feats.as_deref(),
            )
            .render()
        );
    } else {
        let mut out = String::new();
        if loaded.is_step() {
            out.push_str(&r::header_text(&loaded));
        } else {
            out.push_str(&format!(
                "{}: makeshift, {} bod{}\n",
                loaded.name,
                loaded.items.len(),
                if loaded.items.len() == 1 { "y" } else { "ies" }
            ));
        }
        if let Some(c) = &candidates {
            out.push_str(&rframe::render_text(c));
        }
        for (i, ((item, s), n)) in loaded
            .items
            .iter()
            .zip(&solids)
            .zip(&solid_counts)
            .enumerate()
        {
            out.push('\n');
            out.push_str(&solid_text(s, item, *n, &chosen, &faces));
            if let Some(f) = feats.as_ref().and_then(|f| f.get(i)) {
                out.push_str(&indent(&f.render_text(), "  "));
            }
        }
        if let Some(d) = &decoded {
            out.push('\n');
            out.push_str(&d.render_text());
        }
        if let Some(rel) = &rel {
            out.push('\n');
            out.push_str(&relations::render_text(rel, &solids));
        }
        print!("{out}");
    }
    Ok(true)
}

fn indent(text: &str, by: &str) -> String {
    text.lines().map(|l| format!("{by}{l}\n")).collect()
}

/// Faces by surface type, not merged: `83 (plane 34, cylinder 37, torus 4, other 8)`.
fn raw_counts(s: &Solid) -> Vec<(SurfaceKind, usize)> {
    let kinds = [
        SurfaceKind::Plane,
        SurfaceKind::Cylinder,
        SurfaceKind::Cone,
        SurfaceKind::Sphere,
        SurfaceKind::Torus,
        SurfaceKind::Other,
    ];
    kinds
        .iter()
        .map(|&k| (k, s.faces.iter().filter(|f| f.surface.kind() == k).count()))
        .filter(|(_, n)| *n > 0)
        .collect()
}

fn solid_text(s: &Solid, item: &r::Item, solids: u32, frame: &Frame, faces: &Faces) -> String {
    let mut out = String::new();
    let product = match &s.product {
        Some(p) => format!(" (product \"{p}\")"),
        None => String::new(),
    };
    let placed = if item.placed { ", placed" } else { "" };
    let in_frame = if frame.is_identity() {
        "in the file's frame".to_string()
    } else {
        format!("in frame {}", r::frame_text(frame))
    };
    out.push_str(&format!("{}{product}{placed}    {in_frame}\n", s.label));
    out.push_str(&format!(
        "  volume {} mm3  area {} mm2  {}\n",
        f3(s.volume),
        f3(s.area),
        if s.valid { "valid" } else { "INVALID" }
    ));
    let size = s.size();
    out.push_str(&format!(
        "  bbox {} .. {}  size {} x {} x {}\n",
        v3c(s.bbox.0),
        v3c(s.bbox.1),
        f3(size[0]),
        f3(size[1]),
        f3(size[2])
    ));
    out.push_str(&format!("  centre of mass {}\n", v3c(s.center_of_mass)));
    let kinds: Vec<String> = raw_counts(s)
        .iter()
        .map(|(k, n)| format!("{} {n}", k.name()))
        .collect();
    let merged = group::merged_faces(s, group::DEFAULT_TOL).len();
    let merged_text = if merged != s.faces.len() {
        format!(", {merged} with coplanar splits merged")
    } else {
        String::new()
    };
    out.push_str(&format!(
        "  solids {solids}  shells {}  faces {} ({}){merged_text}  edges {}\n",
        s.shell_count,
        s.faces.len(),
        kinds.join(", "),
        s.edge_count
    ));
    out.push_str(&symmetry::render_text(
        &symmetry::mirror_planes(s, symmetry::DEFAULT_TOL),
        "  ",
    ));
    match faces {
        Faces::None => {}
        Faces::Grouped => {
            out.push_str(&group::render_text(
                &group::group_faces(s, group::DEFAULT_TOL),
                "  ",
            ));
        }
        Faces::Flat => {
            out.push_str("  faces\n");
            for m in single_faces(s) {
                out.push_str(&format!("    {}\n", group::face_line(&m)));
            }
        }
    }
    out
}

/// Every face as its own (unmerged) face.
fn single_faces(s: &Solid) -> Vec<group::MergedFace> {
    s.faces
        .iter()
        .map(|f| group::MergedFace {
            indices: vec![f.index],
            surface: f.surface.clone(),
            area: f.area,
            centroid: f.centroid,
            bbox: f.bbox,
            neighbours: f.neighbours.clone(),
        })
        .collect()
}

fn to_json(
    loaded: &r::Loaded,
    frame: &Frame,
    candidates: Option<&[rframe::FrameCandidate]>,
    solids: &[Solid],
    solid_counts: &[u32],
    faces: &Faces,
    rel: Option<&relations::Relations>,
    decoded: Option<&decode::Decode>,
    feats: Option<&[features::Features]>,
) -> Json {
    let solid_json: Vec<Json> = loaded
        .items
        .iter()
        .zip(solids)
        .zip(solid_counts)
        .enumerate()
        .map(|(i, ((item, s), n))| {
            let counts = Json::Obj(
                raw_counts(s)
                    .iter()
                    .map(|(k, n)| (k.name().to_string(), Json::int(*n)))
                    .collect(),
            );
            let mut pairs: Vec<(&str, Json)> = vec![
                ("label", Json::str(s.label.clone())),
                ("index", Json::int(item.index)),
                (
                    "product",
                    Json::opt(s.product.as_ref().map(|p| Json::str(p.clone()))),
                ),
                ("placed", Json::Bool(item.placed)),
                ("volume", Json::num(s.volume)),
                ("area", Json::num(s.area)),
                (
                    "bbox",
                    Json::Arr(vec![Json::vec3(s.bbox.0), Json::vec3(s.bbox.1)]),
                ),
                ("size", Json::vec3(s.size())),
                ("center_of_mass", Json::vec3(s.center_of_mass)),
                (
                    "principal_axes",
                    Json::Arr(s.principal_axes.iter().map(|a| Json::unit3(*a)).collect()),
                ),
                ("valid", Json::Bool(s.valid)),
                ("solids", Json::Int(i64::from(*n))),
                ("shells", Json::int(s.shell_count)),
                ("faces", Json::int(s.faces.len())),
                (
                    "faces_merged",
                    Json::int(group::merged_faces(s, group::DEFAULT_TOL).len()),
                ),
                ("face_types", counts),
                ("edges", Json::int(s.edge_count)),
                (
                    "mirror_planes",
                    symmetry::to_json(&symmetry::mirror_planes(s, symmetry::DEFAULT_TOL)),
                ),
            ];
            match faces {
                Faces::None => {}
                Faces::Grouped => pairs.push((
                    "groups",
                    group::to_json(&group::group_faces(s, group::DEFAULT_TOL)),
                )),
                Faces::Flat => {
                    let list: Vec<Json> = single_faces(s)
                        .iter()
                        .flat_map(|m| {
                            match group::to_json(&group::group_merged(
                                std::slice::from_ref(m),
                                group::DEFAULT_TOL,
                            )) {
                                Json::Arr(v) => v,
                                _ => Vec::new(),
                            }
                        })
                        .collect();
                    pairs.push(("face_list", Json::Arr(list)));
                }
            }
            if let Some(f) = feats.and_then(|f| f.get(i)) {
                pairs.push(("features", f.to_json()));
            }
            Json::obj(pairs)
        })
        .collect();
    Json::obj(vec![
        ("schema", Json::str("makeshift.inspect/1")),
        ("file", Json::str(loaded.name.clone())),
        (
            "source",
            Json::str(if loaded.is_step() { "step" } else { "shift" }),
        ),
        ("header", r::header_json(loaded)),
        ("frame", r::frame_json(frame)),
        (
            "frame_candidates",
            match candidates {
                Some(c) => rframe::to_json(c),
                None => Json::Null,
            },
        ),
        ("solids", Json::Arr(solid_json)),
        (
            "relations",
            match rel {
                Some(rel) => relations::to_json(rel, solids),
                None => Json::Null,
            },
        ),
        (
            "decode",
            match decoded {
                Some(d) => d.to_json(),
                None => Json::Null,
            },
        ),
    ])
}
