//! `text` layout (spec §6.3): shapes a string with a bundled font and turns
//! the glyph outlines into closed sketch loops.
//!
//! Fonts are compiled into the binary, never looked up on the system, so the
//! same text gives the same geometry everywhere (spec §1.7, §6.3). Shaping
//! (kerning, ligatures) is rustybuzz, which is deterministic.

use makeshift_kernel::Vec2;
use rustybuzz::ttf_parser::{GlyphId, OutlineBuilder};
use rustybuzz::{Face, UnicodeBuffer};

use crate::sketch::{Entity, Loop, PSeg, signed_area};

/// The font used when `font:` is not given.
pub const DEFAULT_FONT: &str = "Inter";

/// Bundled fonts (SIL OFL 1.1: Inter's licence is `fonts/OFL.txt`, the
/// others' `fonts/<Font>-OFL.txt`), by the name `font:` takes. Matching
/// ignores case and repeated spaces; "Inter Regular" is "Inter".
const FONTS: &[(&str, &[u8])] = &[
    ("Inter", include_bytes!("../fonts/Inter-Regular.ttf")),
    ("Inter Bold", include_bytes!("../fonts/Inter-Bold.ttf")),
    (
        "IBM Plex Mono",
        include_bytes!("../fonts/IBMPlexMono-Regular.ttf"),
    ),
    (
        "Zilla Slab",
        include_bytes!("../fonts/ZillaSlab-Regular.ttf"),
    ),
    (
        "Varela Round",
        include_bytes!("../fonts/VarelaRound-Regular.ttf"),
    ),
    (
        "Bebas Neue",
        include_bytes!("../fonts/BebasNeue-Regular.ttf"),
    ),
    (
        "Allerta Stencil",
        include_bytes!("../fonts/AllertaStencil-Regular.ttf"),
    ),
    ("Pacifico", include_bytes!("../fonts/Pacifico-Regular.ttf")),
];

pub fn font_names() -> impl Iterator<Item = &'static str> {
    FONTS.iter().map(|(n, _)| *n)
}

/// The bundled name `name` refers to (`"inter regular"` → `"Inter"`).
pub fn canonical_font(name: &str) -> Option<&'static str> {
    find(name).map(|(n, _)| n)
}

/// A bundled font file, by any name `font:` accepts (for the app's font
/// picker, which shows each font in its own face).
pub fn font_data(name: &str) -> Option<&'static [u8]> {
    find(name).map(|(_, d)| d)
}

fn find_font(name: &str) -> Option<&'static [u8]> {
    font_data(name)
}

fn find(name: &str) -> Option<(&'static str, &'static [u8])> {
    let norm = |s: &str| {
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    let mut want = norm(name);
    if let Some(base) = want.strip_suffix(" regular") {
        want = base.to_string();
    }
    FONTS
        .iter()
        .find(|(n, _)| norm(n) == want)
        .map(|(n, d)| (*n, *d))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VAlign {
    Baseline,
    Center,
    Top,
    Bottom,
}

pub struct Layout {
    pub glyphs: Vec<Loop>,
    pub bounds: (Vec2, Vec2),
}

/// Lays out `s` with its anchor at `at`. `size` is the cap height (the
/// height of "H"). Horizontal alignment uses the advance width; vertical
/// alignment uses font metrics (`top` = cap height, `bottom` = descender),
/// so the position doesn't move when the string changes.
pub fn layout(
    id: u32,
    s: &str,
    font: &str,
    at: Vec2,
    size: f64,
    align: Align,
    valign: VAlign,
) -> Result<Layout, String> {
    if size <= 0.0 {
        return Err(format!("text size must be positive, got {size}"));
    }
    if s.contains('\n') {
        return Err("unsupported: multi-line `text`".into());
    }
    let data = find_font(font).ok_or_else(|| {
        let names: Vec<_> = font_names().map(|n| format!("\"{n}\"")).collect();
        format!(
            "unknown font \"{font}\"; the bundled fonts are {}",
            names.join(", ")
        )
    })?;
    let face = Face::from_slice(data, 0).ok_or("could not read the bundled font")?;
    let cap = match face.capital_height() {
        Some(c) if c > 0 => c as f64,
        _ => face.ascender() as f64 * 0.7,
    };
    let k = size / cap;

    let mut buf = UnicodeBuffer::new();
    buf.push_str(s);
    let shaped = rustybuzz::shape(&face, &[], buf);
    let advance: i32 = shaped.glyph_positions().iter().map(|p| p.x_advance).sum();

    let dx = match align {
        Align::Left => 0.0,
        Align::Center => -advance as f64 / 2.0,
        Align::Right => -advance as f64,
    };
    let dy = match valign {
        VAlign::Baseline => 0.0,
        VAlign::Center => -cap / 2.0,
        VAlign::Top => -cap,
        VAlign::Bottom => -(face.descender() as f64),
    };

    let mut glyphs = Vec::new();
    let mut pen = [0i32; 2];
    for (i, (info, pos)) in shaped
        .glyph_infos()
        .iter()
        .zip(shaped.glyph_positions())
        .enumerate()
    {
        let origin = [
            (pen[0] + pos.x_offset) as f64 + dx,
            (pen[1] + pos.y_offset) as f64 + dy,
        ];
        let mut ob = Outline::new(
            |x: f32, y: f32| {
                [
                    at[0] + (origin[0] + x as f64) * k,
                    at[1] + (origin[1] + y as f64) * k,
                ]
            },
            Entity::tag(id, &format!("glyph{i}")),
        );
        face.outline_glyph(GlyphId(info.glyph_id as u16), &mut ob);
        glyphs.extend(ob.into_loops());
        pen[0] += pos.x_advance;
        pen[1] += pos.y_advance;
    }
    if glyphs.is_empty() {
        return Err(format!("text \"{s}\" has no visible glyphs"));
    }
    let samples: Vec<Vec2> = glyphs.iter().flat_map(Loop::samples).collect();
    let bounds = crate::sketch::bounds_of(&samples);
    Ok(Layout { glyphs, bounds })
}

/// Collects one glyph's contours as sketch loops (also an `svg` shape's,
/// see [`crate::svg`]). Quadratics are raised to cubics exactly; an open
/// contour is closed with a line.
pub(crate) struct Outline<F: Fn(f32, f32) -> Vec2> {
    map: F,
    tag: String,
    start: Vec2,
    cur: Vec2,
    segs: Vec<PSeg>,
    loops: Vec<Loop>,
}

impl<F: Fn(f32, f32) -> Vec2> Outline<F> {
    /// `map` takes outline coordinates to sketch coordinates; every
    /// segment gets `tag`.
    pub(crate) fn new(map: F, tag: String) -> Self {
        Outline {
            map,
            tag,
            start: [0.0; 2],
            cur: [0.0; 2],
            segs: Vec::new(),
            loops: Vec::new(),
        }
    }

    /// The closed loops, after closing the last contour.
    pub(crate) fn into_loops(mut self) -> Vec<Loop> {
        self.finish();
        self.loops
    }

    fn line(&mut self, b: Vec2) {
        if dist(self.cur, b) > 1e-9 {
            self.segs.push(PSeg::Line {
                a: self.cur,
                b,
                tag: self.tag.clone(),
            });
        }
        self.cur = b;
    }

    fn cubic(&mut self, c1: Vec2, c2: Vec2, b: Vec2) {
        let a = self.cur;
        if dist(a, b) < 1e-9 && dist(a, c1) < 1e-9 && dist(a, c2) < 1e-9 {
            return;
        }
        // a curve whose control points lie on the chord is a line
        if on_chord(a, b, c1) && on_chord(a, b, c2) {
            return self.line(b);
        }
        self.segs.push(PSeg::Bezier {
            a,
            c1,
            c2,
            b,
            tag: self.tag.clone(),
        });
        self.cur = b;
    }

    fn finish(&mut self) {
        if self.segs.is_empty() {
            return;
        }
        let start = self.start;
        if dist(self.cur, start) > 1e-9 {
            self.line(start);
        }
        let mut segs = std::mem::take(&mut self.segs);
        // close exactly onto the start, so the kernel sees one vertex
        if let Some(PSeg::Line { b, .. } | PSeg::Bezier { b, .. } | PSeg::Arc { b, .. }) =
            segs.last_mut()
        {
            *b = start;
        }
        let l = Loop::Path(segs);
        if signed_area(&l.samples()).abs() > 1e-9 {
            self.loops.push(l);
        }
    }
}

impl<F: Fn(f32, f32) -> Vec2> OutlineBuilder for Outline<F> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.finish();
        self.start = (self.map)(x, y);
        self.cur = self.start;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let b = (self.map)(x, y);
        self.line(b);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (a, q, b) = (self.cur, (self.map)(x1, y1), (self.map)(x, y));
        let c1 = [
            a[0] + 2.0 / 3.0 * (q[0] - a[0]),
            a[1] + 2.0 / 3.0 * (q[1] - a[1]),
        ];
        let c2 = [
            b[0] + 2.0 / 3.0 * (q[0] - b[0]),
            b[1] + 2.0 / 3.0 * (q[1] - b[1]),
        ];
        self.cubic(c1, c2, b);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (c1, c2, b) = ((self.map)(x1, y1), (self.map)(x2, y2), (self.map)(x, y));
        self.cubic(c1, c2, b);
    }
    fn close(&mut self) {
        self.finish();
    }
}

fn dist(a: Vec2, b: Vec2) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

fn on_chord(a: Vec2, b: Vec2, p: Vec2) -> bool {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l = (dx * dx + dy * dy).sqrt();
    if l < 1e-12 {
        return dist(a, p) < 1e-9;
    }
    ((p[0] - a[0]) * dy - (p[1] - a[1]) * dx).abs() / l < 1e-9
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cap_height_is_size() {
        let l = layout(
            1,
            "H",
            "Inter",
            [0.0, 0.0],
            10.0,
            Align::Left,
            VAlign::Baseline,
        )
        .unwrap();
        assert_eq!(l.glyphs.len(), 1);
        assert!((l.bounds.1[1] - 10.0).abs() < 0.05, "{:?}", l.bounds);
        assert!(l.bounds.0[1].abs() < 0.05, "{:?}", l.bounds);
    }

    #[test]
    fn counters_are_separate_loops() {
        let l = layout(
            1,
            "O",
            "Inter Bold",
            [0.0, 0.0],
            8.0,
            Align::Center,
            VAlign::Center,
        )
        .unwrap();
        assert_eq!(l.glyphs.len(), 2);
        let (lo, hi) = l.bounds;
        assert!(
            (lo[1] + hi[1]).abs() < 0.3,
            "roughly centred: {:?}",
            l.bounds
        );
        assert!(
            (lo[0] + hi[0]).abs() < 0.3,
            "roughly centred: {:?}",
            l.bounds
        );
    }

    #[test]
    fn font_names_are_forgiving_and_checked() {
        assert!(find_font("inter  regular").is_some());
        assert!(find_font("INTER BOLD").is_some());
        let e = layout(
            1,
            "x",
            "Comic Sans",
            [0.0; 2],
            5.0,
            Align::Left,
            VAlign::Baseline,
        )
        .err()
        .unwrap();
        assert!(e.contains("\"Inter Bold\""), "{e}");
    }

    #[test]
    fn layout_is_deterministic_and_kerned() {
        let a = layout(
            1,
            "AV",
            "Inter",
            [0.0; 2],
            5.0,
            Align::Left,
            VAlign::Baseline,
        )
        .unwrap();
        let b = layout(
            1,
            "AV",
            "Inter",
            [0.0; 2],
            5.0,
            Align::Left,
            VAlign::Baseline,
        )
        .unwrap();
        assert_eq!(a.glyphs, b.glyphs);
        let a1 = layout(
            1,
            "A",
            "Inter",
            [0.0; 2],
            5.0,
            Align::Left,
            VAlign::Baseline,
        )
        .unwrap();
        let v1 = layout(
            1,
            "V",
            "Inter",
            [0.0; 2],
            5.0,
            Align::Left,
            VAlign::Baseline,
        )
        .unwrap();
        let w = |l: &Layout| l.bounds.1[0] - l.bounds.0[0];
        assert!(w(&a) < w(&a1) + w(&v1), "AV is kerned tighter than A + V");
    }
}
