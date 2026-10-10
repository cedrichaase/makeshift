//! The real renderer: `.shift` source → `makeshift-eval` on the OCCT kernel
//! → one viewport mesh for all bodies, plus the face table that ties every
//! B-rep face back to the source (spec §8, §13).
//!
//! Bodies are shown where the model puts them, not in export orientation:
//! push/pull happens in model space.

use std::time::Instant;

use makeshift_eval::provenance::{FaceSource, Term, face_sources};
use makeshift_eval::{Diagnostic, Level, Options, evaluate};
use makeshift_kernel::{Kernel, OcctKernel};
use makeshift_syntax::TextRange;

use crate::mesh::{DiagInfo, FaceEdit, FaceInfo, Insert, LinkedEdit, Mesh, Meta, Span};

/// Viewport tessellation: coarser than export (0.02 mm, 0.15 rad), which is
/// for the printer, not the screen.
pub const LINEAR_MM: f64 = 0.05;
pub const ANGULAR_RAD: f64 = 0.25;

/// Evaluate `source` and build the viewport mesh. On failure the mesh is
/// empty, `meta.ok` is false and `meta.diagnostics` says why.
pub fn render(source: &str) -> (Mesh, Meta) {
    let t0 = Instant::now();
    let pos = Utf16::new(source);
    let mut meta = Meta { source_kind: "eval".into(), ..Default::default() };
    let mut k = OcctKernel::new();
    let outcome = evaluate(&mut k, source, &Options { overrides: Vec::new() });
    meta.eval_us = t0.elapsed().as_micros() as u64;
    let outcome = match outcome {
        Ok(o) => o,
        Err(f) => {
            meta.diagnostics = f.diagnostics.iter().map(|d| diag(&pos, d)).collect();
            meta.render_us = t0.elapsed().as_micros() as u64;
            return (Mesh::default(), meta);
        }
    };
    meta.diagnostics = outcome.warnings.iter().map(|d| diag(&pos, d)).collect();
    let mut mesh = Mesh::default();
    for (bi, body) in outcome.bodies.iter().enumerate() {
        let Some(shape) = body.shape else { continue };
        let built = k
            .mesh_with(shape, LINEAR_MM, ANGULAR_RAD)
            .and_then(|m| Ok((m, k.faces(shape)?, face_sources(&k, &outcome, bi)?)));
        let (km, infos, sources) = match built {
            Ok(b) => b,
            Err(e) => {
                let r = body.range;
                meta.diagnostics.push(DiagInfo {
                    severity: "error".into(),
                    from: pos.at(r.start().into()),
                    to: pos.at(r.end().into()),
                    message: format!("could not mesh `{}`: {}", body.name, e.message),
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
            meta.faces.push(face_info(&pos, base + f as u32, &body.name, f, info.normal, src));
        }
        append_faces(&mut mesh, &km, base);
    }
    meta.ok = true;
    meta.render_us = t0.elapsed().as_micros() as u64;
    (mesh, meta)
}

/// One face table row.
pub fn face_info(
    pos: &Utf16,
    id: u32,
    body: &str,
    index: usize,
    normal: [f64; 3],
    src: Option<&FaceSource>,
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
        // rounded corners: four fillet-like side faces named by the rect's edges
        let side = face(&meta, "l.side(r.left)");
        assert!(side.edit.is_none());
        assert!(side.note.as_deref().unwrap().contains("not supported"));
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
}
