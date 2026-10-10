//! Stub renderer. Stands in for evaluator + kernel until `makeshift render`
//! exists: it pattern-matches a few statements in the source and builds a
//! mesh plus a fake face → source-span map.
//!
//! Recognised, in priority order:
//! 1. `# stub: dense <triangles>` – a smooth torus of about that many
//!    triangles (performance tests; no editable faces).
//! 2. `# stub: stl <name>` – `target/kernel/spike/<name>.stl` from the
//!    kernel spike, with planar faces recovered from the triangles.
//! 3. the first `box size: (x, y, z)` – a box, `anchor: bottom` (spec §7.1).
//!    `.top` edits `z`; `.right`/`.back` edit `x`/`y` (×2: the box is
//!    centred, so the spike grows it symmetrically instead of editing `at:`).
//! 4. the first `extrude … by: n` – a 40 × 30 slab of height `n`; `.end`
//!    edits `by:`.
//! 5. otherwise the kernel spike's `enclosure.stl` if present, else a 20 mm
//!    cube.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use crate::mesh::{FaceEdit, FaceInfo, Mesh, Meta};

pub fn render(source: &str) -> (Mesh, Meta) {
    let t0 = Instant::now();
    let mut meta = Meta::default();
    let mesh = if let Some(n) = directive(source, "dense").and_then(|a| a.parse::<usize>().ok()) {
        meta.source_kind = "dense".into();
        torus(n)
    } else if let Some(name) = directive(source, "stl") {
        meta.source_kind = format!("stl:{name}");
        load_spike_stl(name, &mut meta)
    } else if let Some(m) = box_from_source(source) {
        meta.source_kind = "box".into();
        m
    } else if let Some(m) = extrude_from_source(source) {
        meta.source_kind = "extrude".into();
        m
    } else {
        meta.source_kind = "stl:enclosure".into();
        meta.diagnostics.push("stub: nothing recognised; showing the kernel spike's enclosure".into());
        load_spike_stl("enclosure", &mut meta)
    };
    meta.faces = mesh.faces.clone();
    meta.render_us = t0.elapsed().as_micros() as u64;
    (mesh, meta)
}

/// `# stub: <key> <arg>` anywhere in the file.
fn directive<'a>(source: &'a str, key: &str) -> Option<&'a str> {
    source.lines().find_map(|line| {
        let rest = line.trim().strip_prefix('#')?.trim().strip_prefix("stub:")?.trim();
        let rest = rest.strip_prefix(key)?;
        Some(rest.trim())
    })
}

// ---------------------------------------------------------------------------
// Tiny source scanning (a stand-in for the real parser in makeshift-syntax).

/// A numeric literal found in the source.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Literal {
    /// Byte span of the digits (unit excluded).
    pub start: usize,
    pub end: usize,
    pub value_mm: f64,
    pub unit_mm: f64,
}

/// Parse a number with an optional length unit at `pos` (after whitespace).
/// Returns the literal and the byte offset after it (unit included).
pub fn literal_at(src: &str, pos: usize) -> Option<(Literal, usize)> {
    let b = src.as_bytes();
    let mut i = pos;
    while i < b.len() && b[i] == b' ' {
        i += 1;
    }
    let start = i;
    if i < b.len() && b[i] == b'-' {
        i += 1;
    }
    let digits = i;
    while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
        i += 1;
    }
    if i == digits {
        return None;
    }
    // exponent
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'-' || b[j] == b'+') {
            j += 1;
        }
        if j < b.len() && b[j].is_ascii_digit() {
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            i = j;
        }
    }
    let end = i;
    let value: f64 = src[start..end].parse().ok()?;
    let mut k = end;
    while k < b.len() && b[k].is_ascii_alphabetic() {
        k += 1;
    }
    let unit_mm = match &src[end..k] {
        "" | "mm" => 1.0,
        "cm" => 10.0,
        "m" => 1000.0,
        "in" => 25.4,
        _ => return None,
    };
    // A literal must end here (not be the start of an expression like `2 * wall`).
    let mut after = k;
    while after < b.len() && b[after] == b' ' {
        after += 1;
    }
    if after < b.len() && !matches!(b[after], b',' | b')' | b']' | b'\n' | b'\r' | b'#') {
        // allow trailing labels: `by: 20 symmetric: true`
        if !b[after].is_ascii_alphabetic() {
            return None;
        }
    }
    Some((Literal { start, end, value_mm: value * unit_mm, unit_mm }, k))
}

/// Byte offset → UTF-16 offset (CodeMirror positions).
pub fn utf16_offset(src: &str, byte: usize) -> u32 {
    src[..byte].encode_utf16().count() as u32
}

fn code_lines(src: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut off = 0;
    src.split_inclusive('\n').map(move |l| {
        let start = off;
        off += l.len();
        // strip comments (no `#` inside strings in the lines we care about)
        let code = l.split('#').next().unwrap_or("");
        (start, code)
    })
}

/// First `box size: (x, y, z)` with three literal components.
pub fn find_box(src: &str) -> Option<[Literal; 3]> {
    for (line_start, code) in code_lines(src) {
        let Some(bx) = find_word(code, "box") else { continue };
        let Some(sz) = code[bx..].find("size:") else { continue };
        let mut p = line_start + bx + sz + "size:".len();
        let b = src.as_bytes();
        while p < b.len() && b[p] == b' ' {
            p += 1;
        }
        if b.get(p) != Some(&b'(') {
            continue;
        }
        p += 1;
        let mut lits = Vec::new();
        for i in 0..3 {
            let Some((lit, next)) = literal_at(src, p) else { break };
            lits.push(lit);
            p = next;
            while p < b.len() && b[p] == b' ' {
                p += 1;
            }
            let want = if i < 2 { b',' } else { b')' };
            if b.get(p) != Some(&want) {
                break;
            }
            p += 1;
        }
        if lits.len() == 3 {
            return Some([lits[0], lits[1], lits[2]]);
        }
    }
    None
}

/// First `extrude … by: <literal>`.
pub fn find_extrude_by(src: &str) -> Option<Literal> {
    for (line_start, code) in code_lines(src) {
        let Some(ex) = find_word(code, "extrude") else { continue };
        let Some(by) = code[ex..].find("by:") else { continue };
        if let Some((lit, _)) = literal_at(src, line_start + ex + by + 3) {
            return Some(lit);
        }
    }
    None
}

fn find_word(code: &str, word: &str) -> Option<usize> {
    let b = code.as_bytes();
    let mut from = 0;
    while let Some(i) = code[from..].find(word) {
        let i = from + i;
        let before_ok = i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_');
        let j = i + word.len();
        let after_ok = j >= b.len() || !(b[j].is_ascii_alphanumeric() || b[j] == b'_');
        if before_ok && after_ok {
            return Some(i);
        }
        from = j;
    }
    None
}

fn edit(src: &str, lit: &Literal, scale: f64) -> FaceEdit {
    FaceEdit {
        from: utf16_offset(src, lit.start),
        to: utf16_offset(src, lit.end),
        value_mm: lit.value_mm,
        unit_mm: lit.unit_mm,
        scale,
    }
}

// ---------------------------------------------------------------------------
// Meshes

fn box_from_source(src: &str) -> Option<Mesh> {
    let [x, y, z] = find_box(src)?;
    let size = [x.value_mm as f32, y.value_mm as f32, z.value_mm as f32];
    let edits = BoxEdits {
        top: Some(edit(src, &z, 1.0)),
        right: Some(edit(src, &x, 2.0)),
        back: Some(edit(src, &y, 2.0)),
    };
    Some(box_mesh(size, "b", edits))
}

fn extrude_from_source(src: &str) -> Option<Mesh> {
    let by = find_extrude_by(src)?;
    let edits = BoxEdits { top: Some(edit(src, &by, 1.0)), right: None, back: None };
    let mut m = box_mesh([40.0, 30.0, by.value_mm as f32], "l", edits);
    // name the faces like an extrude's references
    for f in &mut m.faces {
        f.name = match f.name.as_str() {
            "l.top" => "l.end".into(),
            "l.bottom" => "l.start".into(),
            other => other.replace("l.", "l.side:"),
        };
    }
    Some(m)
}

struct BoxEdits {
    top: Option<FaceEdit>,
    right: Option<FaceEdit>,
    back: Option<FaceEdit>,
}

/// Box with `anchor: bottom`: centred in x/y, resting on z = 0.
fn box_mesh(size: [f32; 3], name: &str, mut e: BoxEdits) -> Mesh {
    let [sx, sy, sz] = size.map(|v| v.max(0.01));
    let (hx, hy) = (sx / 2.0, sy / 2.0);
    let mut m = Mesh::default();
    // (label, normal, 4 corners counter-clockwise seen from outside)
    let faces: [(&str, [f32; 3], [[f32; 3]; 4]); 6] = [
        ("top", [0.0, 0.0, 1.0], [[-hx, -hy, sz], [hx, -hy, sz], [hx, hy, sz], [-hx, hy, sz]]),
        ("bottom", [0.0, 0.0, -1.0], [[-hx, -hy, 0.0], [-hx, hy, 0.0], [hx, hy, 0.0], [hx, -hy, 0.0]]),
        ("right", [1.0, 0.0, 0.0], [[hx, -hy, 0.0], [hx, hy, 0.0], [hx, hy, sz], [hx, -hy, sz]]),
        ("left", [-1.0, 0.0, 0.0], [[-hx, -hy, 0.0], [-hx, -hy, sz], [-hx, hy, sz], [-hx, hy, 0.0]]),
        ("back", [0.0, 1.0, 0.0], [[-hx, hy, 0.0], [-hx, hy, sz], [hx, hy, sz], [hx, hy, 0.0]]),
        ("front", [0.0, -1.0, 0.0], [[-hx, -hy, 0.0], [hx, -hy, 0.0], [hx, -hy, sz], [-hx, -hy, sz]]),
    ];
    for (id, (label, n, c)) in faces.iter().enumerate() {
        let id = id as u32;
        m.push_flat_triangle([c[0], c[1], c[2]], *n, id);
        m.push_flat_triangle([c[0], c[2], c[3]], *n, id);
        let edit = match *label {
            "top" => e.top.take(),
            "right" => e.right.take(),
            "back" => e.back.take(),
            _ => None,
        };
        m.faces.push(FaceInfo { id, normal: *n, name: format!("{name}.{label}"), edit });
    }
    m
}

/// Smooth torus lying on the bed, about `target_tris` triangles, grouped into
/// 10 × 10-quad patches as pickable faces.
pub fn torus(target_tris: usize) -> Mesh {
    let quads = (target_tris / 2).max(8);
    // ratio 5:4 around the ring vs. around the tube
    let nu = ((quads as f64 * 1.25).sqrt().round() as usize).max(4);
    let nv = (quads / nu).max(3);
    let (big_r, small_r) = (40.0f32, 15.0f32);
    let mut m = Mesh::default();
    for i in 0..=nu {
        let u = i as f32 / nu as f32 * std::f32::consts::TAU;
        for j in 0..=nv {
            let v = j as f32 / nv as f32 * std::f32::consts::TAU;
            let (su, cu, sv, cv) = (u.sin(), u.cos(), v.sin(), v.cos());
            let r = big_r + small_r * cv;
            m.positions.extend_from_slice(&[r * cu, r * su, small_r + small_r * sv]);
            m.normals.extend_from_slice(&[cv * cu, cv * su, sv]);
        }
    }
    let patch = 10;
    let pu = nu.div_ceil(patch);
    let row = (nv + 1) as u32;
    for i in 0..nu {
        for j in 0..nv {
            let a = i as u32 * row + j as u32;
            let b = a + row;
            let face = ((i / patch) * nv.div_ceil(patch) + j / patch) as u32;
            m.indices.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
            m.face_ids.extend_from_slice(&[face, face]);
        }
    }
    let nfaces = pu * nv.div_ceil(patch);
    for id in 0..nfaces as u32 {
        m.faces.push(FaceInfo { id, normal: [0.0, 0.0, 1.0], name: format!("torus.patch{id}"), edit: None });
    }
    m
}

// ---------------------------------------------------------------------------
// STL from the kernel spike

pub fn spike_dir() -> Option<PathBuf> {
    if let Ok(d) = std::env::var("MAKESHIFT_SPIKE_DIR") {
        return Some(PathBuf::from(d));
    }
    let compiled = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/kernel/spike"));
    if compiled.is_dir() {
        return Some(compiled);
    }
    let mut dir = std::env::current_dir().ok()?;
    loop {
        let cand = dir.join("target/kernel/spike");
        if cand.is_dir() {
            return Some(cand);
        }
        if !dir.pop() {
            return None;
        }
    }
}

fn load_spike_stl(name: &str, meta: &mut Meta) -> Mesh {
    let path = spike_dir().map(|d| d.join(format!("{name}.stl")));
    match path.as_ref().map(std::fs::read) {
        Some(Ok(bytes)) => match parse_binary_stl(&bytes) {
            Some(tris) => faces_from_triangles(&tris),
            None => {
                meta.diagnostics.push(format!("stub: {name}.stl is not a binary STL; showing a cube"));
                cube()
            }
        },
        _ => {
            meta.diagnostics.push(format!("stub: {name}.stl not found (run the kernel spike); showing a cube"));
            cube()
        }
    }
}

fn cube() -> Mesh {
    box_mesh([20.0; 3], "cube", BoxEdits { top: None, right: None, back: None })
}

pub fn parse_binary_stl(b: &[u8]) -> Option<Vec<[[f32; 3]; 3]>> {
    if b.len() < 84 {
        return None;
    }
    let n = u32::from_le_bytes(b[80..84].try_into().ok()?) as usize;
    if b.len() < 84 + n * 50 {
        return None;
    }
    let f = |o: usize| f32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    Some(
        (0..n)
            .map(|t| {
                let o = 84 + t * 50 + 12; // skip the stored normal
                [0, 1, 2].map(|v| [f(o + v * 12), f(o + v * 12 + 4), f(o + v * 12 + 8)])
            })
            .collect(),
    )
}

/// Recover planar faces from a triangle soup: triangles that share an edge
/// and have (nearly) the same normal get the same face id. Curved surfaces
/// fall apart into strips; the real kernel will supply B-rep face ids.
pub fn faces_from_triangles(tris: &[[[f32; 3]; 3]]) -> Mesh {
    let q = |p: [f32; 3]| p.map(|c| (c * 1e4).round() as i64);
    let normal = |t: &[[f32; 3]; 3]| {
        let a = sub(t[1], t[0]);
        let b = sub(t[2], t[0]);
        let n = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-12);
        n.map(|c| c / l)
    };
    let normals: Vec<[f32; 3]> = tris.iter().map(normal).collect();
    let mut parent: Vec<usize> = (0..tris.len()).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    let mut edges: HashMap<([i64; 3], [i64; 3]), usize> = HashMap::new();
    let cos_tol = (1.0f32).to_radians().cos();
    for (t, tri) in tris.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (q(tri[k]), q(tri[(k + 1) % 3]));
            let key = if a < b { (a, b) } else { (b, a) };
            if let Some(&o) = edges.get(&key) {
                if dot(normals[t], normals[o]) > cos_tol {
                    let (ra, rb) = (find(&mut parent, t), find(&mut parent, o));
                    parent[ra] = rb;
                }
            } else {
                edges.insert(key, t);
            }
        }
    }
    let mut ids: HashMap<usize, u32> = HashMap::new();
    let mut m = Mesh::default();
    for (t, tri) in tris.iter().enumerate() {
        let root = find(&mut parent, t);
        let next = ids.len() as u32;
        let id = *ids.entry(root).or_insert(next);
        if id == next {
            m.faces.push(FaceInfo { id, normal: normals[t], name: format!("face{id}"), edit: None });
        }
        m.push_flat_triangle(*tri, normals[t], id);
    }
    m
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn box_spans_point_at_literals() {
        let src = "body demo\n  b = box size: (40, 30mm, 2cm)\n";
        let [x, y, z] = find_box(src).unwrap();
        assert_eq!(&src[x.start..x.end], "40");
        assert_eq!(&src[y.start..y.end], "30");
        assert_eq!(&src[z.start..z.end], "2");
        assert_eq!(z.value_mm, 20.0);
        assert_eq!(z.unit_mm, 10.0);
    }

    #[test]
    fn box_with_expression_is_not_editable() {
        assert!(find_box("b = box size: (outer.x, 3, 4)\n").is_none());
        assert!(find_box("b = box size: (2 * w, 3, 4)\n").is_none());
    }

    #[test]
    fn extrude_by() {
        let src = "  l = extrude profile by: 20 symmetric: true\n";
        let by = find_extrude_by(src).unwrap();
        assert_eq!(&src[by.start..by.end], "20");
        assert!(find_extrude_by("  l = extrude profile by: wall\n").is_none());
    }

    #[test]
    fn utf16_offsets() {
        // "ä" is 2 bytes in UTF-8 but 1 UTF-16 unit; "😀" is 4 bytes / 2 units.
        let src = "# ä😀\nb = box size: (1, 2, 3)\n";
        let [x, ..] = find_box(src).unwrap();
        let (m, _) = render(src);
        let top = m.faces.iter().find(|f| f.name == "b.top").unwrap();
        let e = top.edit.as_ref().unwrap();
        let utf16: Vec<u16> = src.encode_utf16().collect();
        assert_eq!(String::from_utf16(&utf16[e.from as usize..e.to as usize]).unwrap(), "3");
        assert_eq!(utf16_offset(src, x.start), (src[..x.start].chars().map(char::len_utf16).sum::<usize>()) as u32);
    }

    #[test]
    fn render_box_has_six_faces_and_twelve_triangles() {
        let (m, meta) = render("b = box size: (10, 20, 30)\n");
        assert_eq!(meta.source_kind, "box");
        assert_eq!(m.faces.len(), 6);
        assert_eq!(m.triangle_count(), 12);
        let zmax = m.positions.chunks(3).map(|p| p[2]).fold(f32::MIN, f32::max);
        assert_eq!(zmax, 30.0);
    }

    #[test]
    fn dense_torus_hits_target() {
        let (m, meta) = render("# stub: dense 100000\n");
        assert_eq!(meta.source_kind, "dense");
        let t = m.triangle_count();
        assert!((95_000..=105_000).contains(&t), "{t}");
        assert_eq!(m.face_ids.len(), t);
        assert!(m.face_ids.iter().all(|&f| (f as usize) < m.faces.len()));
    }

    #[test]
    fn stl_faces_cube() {
        // A cube from the box generator, as a triangle soup, must regroup into 6 faces.
        let b = cube();
        let tris: Vec<[[f32; 3]; 3]> = b
            .indices
            .chunks(3)
            .map(|t| {
                let p = |i: u32| {
                    let i = i as usize * 3;
                    [b.positions[i], b.positions[i + 1], b.positions[i + 2]]
                };
                [p(t[0]), p(t[1]), p(t[2])]
            })
            .collect();
        assert_eq!(faces_from_triangles(&tris).faces.len(), 6);
    }

    #[test]
    fn spike_stl_loads_if_present() {
        let Some(dir) = spike_dir() else { return };
        if !dir.join("enclosure.stl").exists() {
            return;
        }
        let (m, meta) = render("# stub: stl enclosure\n");
        assert!(meta.diagnostics.is_empty(), "{:?}", meta.diagnostics);
        assert!(m.triangle_count() > 100);
        assert!(m.faces.len() < m.triangle_count());
    }
}
