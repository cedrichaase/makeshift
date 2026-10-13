//! `svg` import (spec §6.3): the filled shapes of an SVG file as closed
//! sketch loops.
//!
//! `usvg` normalises the file (CSS, `use`, transforms, arcs, units) without
//! fonts or the network, so the same file gives the same geometry
//! everywhere (§1.7). Each filled path is one *shape*: its subpaths are
//! classified by containment among themselves, and the shapes are unioned
//! ([`crate::sketch::svg`]). Strokes are ignored with a warning.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use makeshift_kernel::Vec2;
use rustybuzz::ttf_parser::OutlineBuilder;
use usvg::tiny_skia_path::PathSegment;

use crate::sketch::{Entity, Loop};
use crate::text::Outline;

/// Millimetres per SVG user unit at the CSS resolution of 96 per inch.
const MM_PER_PX: f64 = 25.4 / 96.0;

/// One filled path in canvas units (y down), as SVG path segments.
type Shape = Vec<PathSegment>;

/// A parsed file: its filled shapes, and what was left out.
#[derive(Debug)]
struct Parsed {
    shapes: Vec<Shape>,
    /// Paths drawn with a stroke only, which are left out.
    strokes: usize,
    /// Groups with a clip path or mask, which are ignored.
    clipped: bool,
}

/// How to place the drawing in the sketch.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub at: Vec2,
    /// Position of `at` within the bounds, each in −1..1 (`anchor:`).
    pub anchor: Vec2,
    /// Uniform scale to this width (`w:`) or height (`h:`) of the bounds;
    /// neither keeps the file's own size.
    pub w: Option<f64>,
    pub h: Option<f64>,
    /// Rotation about `at`, in radians.
    pub angle: f64,
}

/// The placed drawing.
#[derive(Debug)]
pub struct Drawing {
    /// Each filled path's contours, in sketch coordinates.
    pub shapes: Vec<Vec<Loop>>,
    /// Bounds of the placed shapes.
    pub bounds: (Vec2, Vec2),
    /// What was left out, as warnings for the statement.
    pub warnings: Vec<String>,
}

/// Where `file` is: relative paths are relative to `base` (the directory
/// of the `.shift` file).
pub fn resolve(file: &str, base: Option<&Path>) -> Result<PathBuf, String> {
    let p = Path::new(file);
    if p.is_absolute() {
        return Ok(p.to_path_buf());
    }
    match base {
        Some(b) => Ok(b.join(p)),
        None => Err(format!(
            "cannot find \"{file}\": a relative path is relative to the .shift file, so save it first"
        )),
    }
}

/// Reads, parses and places `path`. Parsing is cached by file content.
pub fn import(id: u32, path: &Path, place: Place) -> Result<Drawing, String> {
    let shown = path.display();
    let data = std::fs::read(path).map_err(|e| format!("cannot read \"{shown}\": {e}"))?;
    let parsed = parse_cached(&data).map_err(|m| format!("\"{shown}\": {m}"))?;
    let mut warnings = Vec::new();
    if parsed.strokes > 0 {
        let n = parsed.strokes;
        let (s, them) = if n == 1 { ("", "it") } else { ("s", "them") };
        warnings.push(format!(
            "{n} path{s} drawn only with a stroke left out: convert {them} to filled paths (Inkscape: Path ▸ Stroke to Path)"
        ));
    }
    if parsed.clipped {
        warnings.push("clip paths and masks in the SVG are ignored".into());
    }
    if parsed.shapes.is_empty() {
        return Err(if parsed.strokes > 0 {
            format!(
                "\"{shown}\" has no filled shapes, only strokes: convert them to filled paths (Inkscape: Path ▸ Stroke to Path)"
            )
        } else {
            format!("\"{shown}\" has no filled shapes")
        });
    }
    place_shapes(id, &parsed, place).map(|(shapes, bounds)| Drawing {
        shapes,
        bounds,
        warnings,
    })
}

/// The width and height (mm) of `path`'s filled shapes at the file's own
/// size, for choosing a scale when importing it.
pub fn natural_size(path: &Path) -> Result<(f64, f64), String> {
    let d = import(
        0,
        path,
        Place {
            at: [0.0, 0.0],
            anchor: [0.0, 0.0],
            w: None,
            h: None,
            angle: 0.0,
        },
    )?;
    Ok((d.bounds.1[0] - d.bounds.0[0], d.bounds.1[1] - d.bounds.0[1]))
}

/// `s` as a makeshift string literal (spec §2): quotes, backslashes and
/// braces escaped.
pub fn string_literal(s: &str) -> String {
    let mut out = String::from('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '{' => out.push_str("{{"),
            '}' => out.push_str("}}"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Parsed files by (hash, length) of their content.
type Cache = HashMap<(u64, usize), Arc<Parsed>>;

/// Parses `data`, reusing the result for content seen before (the editor
/// re-evaluates on every edit).
fn parse_cached(data: &[u8]) -> Result<Arc<Parsed>, String> {
    static CACHE: Mutex<Option<Cache>> = Mutex::new(None);
    let mut h = DefaultHasher::new();
    data.hash(&mut h);
    let key = (h.finish(), data.len());
    if let Some(p) = CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_default()
        .get(&key)
    {
        return Ok(p.clone());
    }
    let p = Arc::new(parse(data)?);
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let c = c.get_or_insert_default();
    if c.len() >= 16 {
        c.clear();
    }
    c.insert(key, p.clone());
    Ok(p)
}

fn parse(data: &[u8]) -> Result<Parsed, String> {
    let text = std::str::from_utf8(data).map_err(|_| "not a UTF-8 SVG file".to_string())?;
    // what usvg would drop silently without fonts, or can't be geometry
    // potrace and Illustrator write a DOCTYPE; usvg accepts it too
    let opts = usvg::roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = usvg::roxmltree::Document::parse_with_options(text, opts)
        .map_err(|e| format!("not valid XML: {e}"))?;
    const SVG_NS: &str = "http://www.w3.org/2000/svg";
    for n in doc.descendants().filter(|n| n.is_element()) {
        let name = n.tag_name();
        if name.namespace().is_some_and(|ns| ns != SVG_NS) {
            continue;
        }
        match name.name() {
            "text" => {
                return Err(
                    "unsupported: text in an SVG; convert it to paths (Inkscape: Path ▸ Object to Path)"
                        .into(),
                );
            }
            "image" => return Err("unsupported: a raster image in an SVG".into()),
            _ => {}
        }
    }
    let tree = usvg::Tree::from_str(text, &usvg::Options::default())
        .map_err(|e| format!("not a valid SVG: {e}"))?;
    let mut out = Parsed {
        shapes: Vec::new(),
        strokes: 0,
        clipped: false,
    };
    collect(tree.root(), &mut out);
    Ok(out)
}

fn collect(g: &usvg::Group, out: &mut Parsed) {
    if g.clip_path().is_some() || g.mask().is_some() {
        out.clipped = true;
    }
    for n in g.children() {
        match n {
            usvg::Node::Group(g) => collect(g, out),
            usvg::Node::Path(p) => {
                if !p.is_visible() {
                    continue;
                }
                if p.fill().is_none() {
                    if p.stroke().is_some() {
                        out.strokes += 1;
                    }
                    continue;
                }
                let t = p.abs_transform();
                let map = |q: usvg::tiny_skia_path::Point| {
                    usvg::tiny_skia_path::Point::from_xy(
                        t.sx * q.x + t.kx * q.y + t.tx,
                        t.ky * q.x + t.sy * q.y + t.ty,
                    )
                };
                let shape = p
                    .data()
                    .segments()
                    .map(|s| match s {
                        PathSegment::MoveTo(a) => PathSegment::MoveTo(map(a)),
                        PathSegment::LineTo(a) => PathSegment::LineTo(map(a)),
                        PathSegment::QuadTo(a, b) => PathSegment::QuadTo(map(a), map(b)),
                        PathSegment::CubicTo(a, b, c) => {
                            PathSegment::CubicTo(map(a), map(b), map(c))
                        }
                        PathSegment::Close => PathSegment::Close,
                    })
                    .collect();
                out.shapes.push(shape);
            }
            // images and text are refused in `parse`
            _ => {}
        }
    }
}

/// Each shape's loops, and the bounds of them all.
type Placed = (Vec<Vec<Loop>>, (Vec2, Vec2));

/// Places the shapes: millimetres, y up, scaled, anchored and rotated.
fn place_shapes(id: u32, parsed: &Parsed, place: Place) -> Result<Placed, String> {
    // the drawing in mm, y up, before placement; usvg computes in f32, so
    // snap to 10 nm to give round sizes in the file back exactly
    let snap = |v: f64| (v * 1e5).round() / 1e5 + 0.0;
    let natural = |x: f32, y: f32| [snap(x as f64 * MM_PER_PX), snap(-(y as f64) * MM_PER_PX)];
    let raw = outline(id, parsed, &natural);
    let pts: Vec<Vec2> = raw.iter().flatten().flat_map(Loop::samples).collect();
    if pts.is_empty() {
        return Err("the SVG's filled shapes have no area".into());
    }
    let (lo, hi) = crate::sketch::bounds_of(&pts);
    let (w0, h0) = (hi[0] - lo[0], hi[1] - lo[1]);
    let k = match (place.w, place.h) {
        (Some(_), Some(_)) => return Err("give either `w:` or `h:`, not both".into()),
        (Some(w), None) if w <= 0.0 => return Err(format!("`w:` must be positive, got {w}")),
        (None, Some(h)) if h <= 0.0 => return Err(format!("`h:` must be positive, got {h}")),
        (Some(_), None) if w0 < 1e-9 => return Err("the drawing has no width to scale".into()),
        (None, Some(_)) if h0 < 1e-9 => return Err("the drawing has no height to scale".into()),
        (Some(w), None) => w / w0,
        (None, Some(h)) => h / h0,
        (None, None) => 1.0,
    };
    // the anchor point of the natural bounds lands on `at`
    let r = [
        (lo[0] + hi[0]) / 2.0 + place.anchor[0] * w0 / 2.0,
        (lo[1] + hi[1]) / 2.0 + place.anchor[1] * h0 / 2.0,
    ];
    let (s, c) = place.angle.sin_cos();
    let placed = |x: f32, y: f32| {
        let p = natural(x, y);
        let (dx, dy) = ((p[0] - r[0]) * k, (p[1] - r[1]) * k);
        [place.at[0] + c * dx - s * dy, place.at[1] + s * dx + c * dy]
    };
    let shapes = outline(id, parsed, &placed);
    let pts: Vec<Vec2> = shapes.iter().flatten().flat_map(Loop::samples).collect();
    Ok((shapes, crate::sketch::bounds_of(&pts)))
}

/// Each shape's closed loops under `map`; shapes without area are dropped.
fn outline(id: u32, parsed: &Parsed, map: &dyn Fn(f32, f32) -> Vec2) -> Vec<Vec<Loop>> {
    let mut out = Vec::new();
    for (i, shape) in parsed.shapes.iter().enumerate() {
        let mut ob = Outline::new(map, Entity::tag(id, &format!("shape{i}")));
        for s in shape {
            match *s {
                PathSegment::MoveTo(a) => ob.move_to(a.x, a.y),
                PathSegment::LineTo(a) => ob.line_to(a.x, a.y),
                PathSegment::QuadTo(a, b) => ob.quad_to(a.x, a.y, b.x, b.y),
                PathSegment::CubicTo(a, b, c) => ob.curve_to(a.x, a.y, b.x, b.y, c.x, c.y),
                PathSegment::Close => ob.close(),
            }
        }
        let loops = ob.into_loops();
        if !loops.is_empty() {
            out.push(loops);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(svg: &str) -> Parsed {
        parse(svg.as_bytes()).unwrap()
    }

    fn place() -> Place {
        Place {
            at: [0.0, 0.0],
            anchor: [0.0, 0.0],
            w: None,
            h: None,
            angle: 0.0,
        }
    }

    const SQUARE_WITH_HOLE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="10mm" viewBox="0 0 20 10">
  <path d="M0 0 H20 V10 H0 Z M5 3 H15 V7 H5 Z"/>
</svg>"#;

    #[test]
    fn units_and_anchor() {
        let p = parsed(SQUARE_WITH_HOLE);
        assert_eq!(p.shapes.len(), 1);
        let (shapes, b) = place_shapes(1, &p, place()).unwrap();
        assert_eq!(shapes[0].len(), 2, "outer and hole");
        // 20mm × 10mm, centred on the origin
        assert!(
            (b.0[0] + 10.0).abs() < 1e-3 && (b.1[0] - 10.0).abs() < 1e-3,
            "{b:?}"
        );
        assert!(
            (b.0[1] + 5.0).abs() < 1e-3 && (b.1[1] - 5.0).abs() < 1e-3,
            "{b:?}"
        );
        let (_, b) = place_shapes(
            1,
            &p,
            Place {
                at: [1.0, 2.0],
                anchor: [-1.0, -1.0],
                w: Some(40.0),
                ..place()
            },
        )
        .unwrap();
        assert!(
            (b.0[0] - 1.0).abs() < 1e-3 && (b.0[1] - 2.0).abs() < 1e-3,
            "{b:?}"
        );
        assert!(
            (b.1[0] - 41.0).abs() < 1e-3 && (b.1[1] - 22.0).abs() < 1e-3,
            "{b:?}"
        );
    }

    #[test]
    fn doctype_is_accepted() {
        // potrace's header
        let p = parsed(
            r#"<?xml version="1.0" standalone="no"?>
<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 20010904//EN"
 "http://www.w3.org/TR/2001/REC-SVG-20010904/DTD/svg10.dtd">
<svg version="1.0" xmlns="http://www.w3.org/2000/svg" width="10pt" height="10pt" viewBox="0 0 10 10">
<path d="M0 0 H10 V10 H0 Z"/>
</svg>"#,
        );
        assert_eq!(p.shapes.len(), 1);
    }

    #[test]
    fn y_points_up() {
        // a triangle with its point at the top of the canvas (small y)
        let p = parsed(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><path d="M5 0 L10 10 L0 10 Z"/></svg>"#,
        );
        let (shapes, _) = place_shapes(1, &p, place()).unwrap();
        let pts = shapes[0][0].samples();
        let top = pts
            .iter()
            .fold(pts[0], |a, b| if b[1] > a[1] { *b } else { a });
        assert!(top[0].abs() < 1e-4, "the apex is up and centred: {top:?}");
    }

    #[test]
    fn strokes_and_invisible_boxes_are_left_out() {
        let p = parsed(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24">
  <path d="M0 0h24v24H0z" fill="none"/>
  <circle cx="12" cy="12" r="5" fill="none" stroke="black"/>
  <g transform="translate(2 2)" style="fill:red"><rect width="4" height="4"/></g>
</svg>"#,
        );
        assert_eq!((p.shapes.len(), p.strokes), (1, 1));
        let (_, b) = place_shapes(1, &p, place()).unwrap();
        let w = (b.1[0] - b.0[0]) / MM_PER_PX;
        assert!((w - 4.0).abs() < 1e-3, "only the 4px rect: {w}");
    }

    #[test]
    fn text_and_images_are_refused() {
        let e = parse(br#"<svg xmlns="http://www.w3.org/2000/svg"><text>hi</text></svg>"#)
            .err()
            .unwrap();
        assert!(e.starts_with("unsupported: text"), "{e}");
        let e = parse(br#"<svg xmlns="http://www.w3.org/2000/svg"><image href="a.png"/></svg>"#)
            .err()
            .unwrap();
        assert!(e.starts_with("unsupported: a raster image"), "{e}");
    }

    #[test]
    fn deterministic() {
        let p = parsed(SQUARE_WITH_HOLE);
        let a = place_shapes(3, &p, place()).unwrap();
        let b = place_shapes(3, &p, place()).unwrap();
        assert_eq!(a.0, b.0);
    }
}
