//! Deterministic software PNG views for agents (concept section 3.13, T16).
//!
//! Input is plain triangle meshes; output is PNG bytes. The renderer is an
//! orthographic, z-buffered, flat-shaded rasterizer written here (no GPU, no
//! threads, no hash iteration), so identical input gives identical bytes.
//! `resvg::tiny_skia` is used only to encode the PNG.
//!
//! # View conventions
//!
//! They follow the app camera (`app/src/camera-rig.ts`): Z is up, azimuth 0
//! looks from -Y towards +Y, the default (iso) camera sits at azimuth -45
//! degrees and elevation 30 degrees, i.e. towards (+x, -y, +z).
//!
//! | view   | camera is at | screen right | screen up |
//! |--------|--------------|--------------|-----------|
//! | iso    | +x -y +z (az -45, el 30) | (cos45, sin45, 0) | derived |
//! | front  | -y (looks along +y) | +x | +z |
//! | back   | +y (looks along -y) | -x | +z |
//! | right  | +x (looks along -x) | +y | +z |
//! | left   | -x (looks along +x) | -y | +z |
//! | top    | +z (looks down)     | +x | +y |
//! | bottom | -z (looks up)       | +x | -y |
//!
//! # Passes
//!
//! 1. The body is rasterized with a depth buffer. Shading is flat Lambert
//!    from a key light fixed in world space (upper front left) plus a weak
//!    fill and ambient, two-sided, so a cube's top and front differ. Colour is neutral grey, the accent colour for
//!    highlighted triangles, or, when `vertex_values` is given, the heatmap:
//!    per-vertex value interpolated per pixel, blue at `-tol`, white at 0,
//!    red at `+tol`, clamped. A legend bar with tick marks at -tol, 0, +tol
//!    is drawn bottom right (no text: there is no font dependency).
//! 2. Pixels on the body silhouette and at depth jumps get a dark outline.
//! 3. The ghost is rasterized into its own depth buffer and alpha-blended
//!    over the result in the reference colour. Where the body is in front of
//!    the ghost the ghost is faint (alpha 0.15), elsewhere stronger (0.45),
//!    so hidden parts show through the body more weakly.
//!
//! The legend is drawn last, over everything.

use resvg::tiny_skia;

/// Largest side of the output image.
pub const MAX_SIDE: u32 = 4096;

/// A triangle mesh to draw, in model coordinates.
#[derive(Debug, Clone, Default)]
pub struct ViewMesh {
    pub positions: Vec<[f64; 3]>,
    pub triangles: Vec<[u32; 3]>,
    /// Signed deviation per vertex (heatmap); same length as `positions`.
    pub vertex_values: Option<Vec<f64>>,
    /// Triangles drawn in the accent colour; empty means none.
    pub highlight_tris: Vec<bool>,
}

impl ViewMesh {
    fn validate(&self, what: &str) -> Result<(), String> {
        for (i, p) in self.positions.iter().enumerate() {
            if !p.iter().all(|c| c.is_finite()) {
                return Err(format!("{what}: vertex {i} is not finite"));
            }
        }
        let n = self.positions.len();
        for (i, t) in self.triangles.iter().enumerate() {
            if t.iter().any(|&v| v as usize >= n) {
                return Err(format!("{what}: triangle {i} indexes a missing vertex"));
            }
        }
        if let Some(v) = &self.vertex_values {
            if v.len() != n {
                return Err(format!(
                    "{what}: {} vertex values for {n} vertices",
                    v.len()
                ));
            }
            if v.iter().any(|x| !x.is_finite()) {
                return Err(format!("{what}: a vertex value is not finite"));
            }
        }
        if !self.highlight_tris.is_empty() && self.highlight_tris.len() != self.triangles.len() {
            return Err(format!(
                "{what}: {} highlight flags for {} triangles",
                self.highlight_tris.len(),
                self.triangles.len()
            ));
        }
        Ok(())
    }
}

/// Named camera directions (see the module docs for the conventions).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewDir {
    Iso,
    Front,
    Back,
    Top,
    Bottom,
    Left,
    Right,
}

impl ViewDir {
    pub fn parse(s: &str) -> Result<ViewDir, String> {
        Ok(match s.trim().to_ascii_lowercase().as_str() {
            "iso" | "isometric" => ViewDir::Iso,
            "front" => ViewDir::Front,
            "back" | "rear" => ViewDir::Back,
            "top" => ViewDir::Top,
            "bottom" => ViewDir::Bottom,
            "left" => ViewDir::Left,
            "right" => ViewDir::Right,
            other => {
                return Err(format!(
                    "unknown view `{other}` (iso, front, back, top, bottom, left, right)"
                ));
            }
        })
    }

    /// `(right, up, toward_camera)` as orthonormal world vectors.
    fn basis(self) -> ([f64; 3], [f64; 3], [f64; 3]) {
        match self {
            ViewDir::Iso => {
                let (az, el) = (-std::f64::consts::FRAC_PI_4, std::f64::consts::FRAC_PI_6);
                let f = [-az.sin() * el.cos(), -az.cos() * el.cos(), el.sin()];
                let r = [az.cos(), -az.sin(), 0.0];
                (r, cross(f, r), f)
            }
            ViewDir::Front => ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0]),
            ViewDir::Back => ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
            ViewDir::Right => ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
            ViewDir::Left => ([0.0, -1.0, 0.0], [0.0, 0.0, 1.0], [-1.0, 0.0, 0.0]),
            ViewDir::Top => ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
            ViewDir::Bottom => ([1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ViewOptions {
    pub width: u32,
    pub height: u32,
    pub view: ViewDir,
    /// Heatmap scale: the deviation drawn fully blue / red. Must be > 0 when
    /// the body has vertex values.
    pub tol: f64,
    pub background: [u8; 3],
    pub body_color: [u8; 3],
    pub highlight_color: [u8; 3],
    pub ghost_color: [u8; 3],
    /// Dark outline around the body silhouette and depth jumps.
    pub outline: bool,
}

impl Default for ViewOptions {
    fn default() -> Self {
        ViewOptions {
            width: 800,
            height: 600,
            view: ViewDir::Iso,
            tol: 0.1,
            background: [246, 246, 244],
            body_color: [170, 176, 184],
            highlight_color: [255, 150, 0],
            ghost_color: [40, 120, 220],
            outline: true,
        }
    }
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Screen-space vertex: pixel x, pixel y (down), depth (bigger = nearer).
type SV = [f64; 3];

struct Layer {
    /// Nearest depth per pixel, NEG_INFINITY where empty.
    depth: Vec<f64>,
    /// Linear RGB-ish colour per pixel (0..255 floats).
    color: Vec<[f64; 3]>,
}

impl Layer {
    fn new(n: usize) -> Layer {
        Layer {
            depth: vec![f64::NEG_INFINITY; n],
            color: vec![[0.0; 3]; n],
        }
    }
}

fn unit(l: [f64; 3]) -> [f64; 3] {
    let n = dot(l, l).sqrt();
    [l[0] / n, l[1] / n, l[2] / n]
}

/// Key light in world space (from the upper front left) and a weak fill from
/// the opposite side, so faces with different normals differ in every view.
fn lights() -> ([f64; 3], [f64; 3]) {
    (unit([-0.35, -0.5, 0.8]), unit([0.5, 0.6, 0.2]))
}

fn heat(v: f64, tol: f64) -> [f64; 3] {
    let t = (v / tol).clamp(-1.0, 1.0);
    let blue = [40.0, 80.0, 220.0];
    let red = [220.0, 40.0, 40.0];
    let white = [255.0, 255.0, 255.0];
    let (end, a) = if t < 0.0 { (blue, -t) } else { (red, t) };
    [
        white[0] + (end[0] - white[0]) * a,
        white[1] + (end[1] - white[1]) * a,
        white[2] + (end[2] - white[2]) * a,
    ]
}

#[allow(clippy::too_many_arguments)]
fn rasterize(
    mesh: &ViewMesh,
    sv: &[SV],
    world: &[[f64; 3]],
    toward: [f64; 3],
    w: usize,
    h: usize,
    layer: &mut Layer,
    base: [u8; 3],
    accent: [u8; 3],
    heat_tol: Option<f64>,
) {
    let (key, fill) = lights();
    let values = if heat_tol.is_some() {
        mesh.vertex_values.as_ref()
    } else {
        None
    };
    for (ti, t) in mesh.triangles.iter().enumerate() {
        let (i0, i1, i2) = (t[0] as usize, t[1] as usize, t[2] as usize);
        let (a, b, c) = (sv[i0], sv[i1], sv[i2]);
        let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        // Normal in world space, flipped to face the camera (two-sided).
        let e1 = [
            world[i1][0] - world[i0][0],
            world[i1][1] - world[i0][1],
            world[i1][2] - world[i0][2],
        ];
        let e2 = [
            world[i2][0] - world[i0][0],
            world[i2][1] - world[i0][1],
            world[i2][2] - world[i0][2],
        ];
        let mut nrm = cross(e1, e2);
        let len = dot(nrm, nrm).sqrt();
        if len < 1e-300 || area.abs() < 1e-12 {
            continue; // degenerate or edge-on
        }
        for k in nrm.iter_mut() {
            *k /= len;
        }
        if dot(nrm, toward) < 0.0 {
            for k in nrm.iter_mut() {
                *k = -*k;
            }
        }
        let shade = (0.35 + 0.65 * dot(nrm, key).max(0.0) + 0.2 * dot(nrm, fill).max(0.0)).min(1.0);
        let highlighted = mesh.highlight_tris.get(ti).copied().unwrap_or(false);
        let flat = if highlighted { accent } else { base };

        let minx = a[0].min(b[0]).min(c[0]).floor().max(0.0) as usize;
        let maxx = (a[0].max(b[0]).max(c[0]).ceil().min(w as f64 - 1.0)).max(0.0) as usize;
        let miny = a[1].min(b[1]).min(c[1]).floor().max(0.0) as usize;
        let maxy = (a[1].max(b[1]).max(c[1]).ceil().min(h as f64 - 1.0)).max(0.0) as usize;
        let inv = 1.0 / area;
        for py in miny..=maxy {
            for px in minx..=maxx {
                let (x, y) = (px as f64 + 0.5, py as f64 + 0.5);
                let w0 = ((b[0] - x) * (c[1] - y) - (b[1] - y) * (c[0] - x)) * inv;
                let w1 = ((c[0] - x) * (a[1] - y) - (c[1] - y) * (a[0] - x)) * inv;
                let w2 = 1.0 - w0 - w1;
                let eps = -1e-9;
                if w0 < eps || w1 < eps || w2 < eps {
                    continue;
                }
                let z = w0 * a[2] + w1 * b[2] + w2 * c[2];
                let idx = py * w + px;
                if z <= layer.depth[idx] {
                    continue;
                }
                layer.depth[idx] = z;
                let col = match (values, highlighted) {
                    (Some(v), false) => {
                        let val = w0 * v[i0] + w1 * v[i1] + w2 * v[i2];
                        let hc = heat(val, heat_tol.unwrap_or(1.0));
                        // Softer shading so the colour stays readable.
                        let s = 0.7 + 0.3 * shade;
                        [hc[0] * s, hc[1] * s, hc[2] * s]
                    }
                    _ => [
                        flat[0] as f64 * shade,
                        flat[1] as f64 * shade,
                        flat[2] as f64 * shade,
                    ],
                };
                layer.color[idx] = col;
            }
        }
    }
}

/// Render `body` (and optionally a translucent `ghost`) to PNG bytes.
pub fn render_png(
    body: &ViewMesh,
    ghost: Option<&ViewMesh>,
    opts: &ViewOptions,
) -> Result<Vec<u8>, String> {
    if opts.width == 0 || opts.height == 0 || opts.width > MAX_SIDE || opts.height > MAX_SIDE {
        return Err(format!(
            "image size {}x{} is outside 1..={MAX_SIDE}",
            opts.width, opts.height
        ));
    }
    body.validate("body")?;
    if let Some(g) = ghost {
        g.validate("ghost")?;
    }
    if body.triangles.is_empty() {
        return Err("body has no triangles".into());
    }
    let heatmap = body.vertex_values.is_some();
    if heatmap && !(opts.tol.is_finite() && opts.tol > 0.0) {
        return Err("the heatmap tolerance must be positive".into());
    }
    let (w, h) = (opts.width as usize, opts.height as usize);
    let (right, up, toward) = opts.view.basis();
    let project = |m: &ViewMesh| -> Vec<[f64; 3]> {
        m.positions
            .iter()
            .map(|p| [dot(*p, right), dot(*p, up), dot(*p, toward)])
            .collect()
    };
    let body_cam = project(body);
    let ghost_cam = ghost.map(project);

    // Fit the union of both meshes' used vertices.
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    let mut grow = |m: &ViewMesh, cam: &[[f64; 3]]| {
        for t in &m.triangles {
            for &v in t {
                let p = cam[v as usize];
                for k in 0..2 {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
        }
    };
    grow(body, &body_cam);
    if let (Some(g), Some(gc)) = (ghost, &ghost_cam) {
        grow(g, gc);
    }
    let margin = (w.min(h) as f64 * 0.06).max(2.0);
    let (dx, dy) = ((hi[0] - lo[0]).max(1e-9), (hi[1] - lo[1]).max(1e-9));
    let scale =
        ((w as f64 - 2.0 * margin).max(1.0) / dx).min((h as f64 - 2.0 * margin).max(1.0) / dy);
    let (cx, cy) = ((lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0);
    let to_screen = |cam: &[[f64; 3]]| -> Vec<SV> {
        cam.iter()
            .map(|p| {
                [
                    w as f64 / 2.0 + (p[0] - cx) * scale,
                    h as f64 / 2.0 - (p[1] - cy) * scale,
                    p[2],
                ]
            })
            .collect()
    };

    let n = w * h;
    let mut bl = Layer::new(n);
    rasterize(
        body,
        &to_screen(&body_cam),
        &body.positions,
        toward,
        w,
        h,
        &mut bl,
        opts.body_color,
        opts.highlight_color,
        if heatmap { Some(opts.tol) } else { None },
    );

    let bg = [
        opts.background[0] as f64,
        opts.background[1] as f64,
        opts.background[2] as f64,
    ];
    let mut img: Vec<[f64; 3]> = (0..n)
        .map(|i| {
            if bl.depth[i] == f64::NEG_INFINITY {
                bg
            } else {
                bl.color[i]
            }
        })
        .collect();

    if opts.outline {
        let span = {
            let mut z = (f64::INFINITY, f64::NEG_INFINITY);
            for &d in &bl.depth {
                if d != f64::NEG_INFINITY {
                    z = (z.0.min(d), z.1.max(d));
                }
            }
            (z.1 - z.0).max(1e-9)
        };
        let mut edge = vec![false; n];
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let d = bl.depth[i];
                if d == f64::NEG_INFINITY {
                    continue;
                }
                let mut e = false;
                for (nx, ny) in [
                    (x as i64 - 1, y as i64),
                    (x as i64 + 1, y as i64),
                    (x as i64, y as i64 - 1),
                    (x as i64, y as i64 + 1),
                ] {
                    if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                        e = true;
                        continue;
                    }
                    let nd = bl.depth[ny as usize * w + nx as usize];
                    // Background neighbour, or a neighbour clearly nearer.
                    if nd == f64::NEG_INFINITY || nd - d > span * 0.05 {
                        e = true;
                    }
                }
                edge[i] = e;
            }
        }
        for i in 0..n {
            if edge[i] {
                img[i] = [40.0, 40.0, 46.0];
            }
        }
    }

    if let (Some(g), Some(gc)) = (ghost, &ghost_cam) {
        let mut gl = Layer::new(n);
        rasterize(
            g,
            &to_screen(gc),
            &g.positions,
            toward,
            w,
            h,
            &mut gl,
            opts.ghost_color,
            opts.ghost_color,
            None,
        );
        for i in 0..n {
            if gl.depth[i] == f64::NEG_INFINITY {
                continue;
            }
            let behind_body = bl.depth[i] > gl.depth[i];
            let a = if behind_body { 0.15 } else { 0.45 };
            for k in 0..3 {
                img[i][k] = img[i][k] * (1.0 - a) + gl.color[i][k] * a;
            }
        }
    }

    if heatmap {
        draw_legend(&mut img, w, h, opts.tol);
    }

    let mut pix = tiny_skia::Pixmap::new(opts.width, opts.height)
        .ok_or_else(|| "cannot allocate the canvas".to_string())?;
    for (i, px) in pix.data_mut().chunks_exact_mut(4).enumerate() {
        for k in 0..3 {
            px[k] = img[i][k].round().clamp(0.0, 255.0) as u8;
        }
        px[3] = 255;
    }
    pix.encode_png()
        .map_err(|e| format!("cannot encode the PNG: {e}"))
}

/// A gradient bar bottom right with ticks at -tol, 0 and +tol.
fn draw_legend(img: &mut [[f64; 3]], w: usize, h: usize, tol: f64) {
    let bar_w = (w / 3).clamp(3, 240);
    let bar_h = (h / 30).clamp(3, 16);
    let pad = (w.min(h) / 40).max(1);
    if w < bar_w + 2 * pad + 2 || h < bar_h + 2 * pad + 8 {
        return;
    }
    let x0 = w - pad - bar_w;
    let y0 = h - pad - bar_h;
    let dark = [30.0, 30.0, 34.0];
    for x in 0..bar_w {
        let v = ((x as f64 + 0.5) / bar_w as f64 * 2.0 - 1.0) * tol;
        let c = heat(v, tol);
        for y in 0..bar_h {
            img[(y0 + y) * w + x0 + x] = c;
        }
    }
    for x in 0..bar_w {
        img[y0 * w + x0 + x] = dark;
        img[(y0 + bar_h - 1) * w + x0 + x] = dark;
    }
    for y in 0..bar_h {
        img[(y0 + y) * w + x0] = dark;
        img[(y0 + y) * w + x0 + bar_w - 1] = dark;
    }
    // Ticks below the bar (up to 4 px) at -tol, 0, +tol.
    let tick = 4.min(h - y0 - bar_h);
    for tx in [x0, x0 + bar_w / 2, x0 + bar_w - 1] {
        for y in 0..tick {
            img[(y0 + bar_h + y) * w + tx] = dark;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(s: f64) -> ViewMesh {
        let p = |x: f64, y: f64, z: f64| [x * s, y * s, z * s];
        let positions = vec![
            p(0., 0., 0.),
            p(1., 0., 0.),
            p(1., 1., 0.),
            p(0., 1., 0.),
            p(0., 0., 1.),
            p(1., 0., 1.),
            p(1., 1., 1.),
            p(0., 1., 1.),
        ];
        let quads: [[u32; 4]; 6] = [
            [0, 3, 2, 1],
            [4, 5, 6, 7],
            [0, 1, 5, 4],
            [1, 2, 6, 5],
            [2, 3, 7, 6],
            [3, 0, 4, 7],
        ];
        let mut triangles = vec![];
        for q in quads {
            triangles.push([q[0], q[1], q[2]]);
            triangles.push([q[0], q[2], q[3]]);
        }
        ViewMesh {
            positions,
            triangles,
            vertex_values: None,
            highlight_tris: vec![],
        }
    }

    fn opts(view: ViewDir) -> ViewOptions {
        ViewOptions {
            width: 120,
            height: 90,
            view,
            ..Default::default()
        }
    }

    #[test]
    fn cube_renders_in_all_views_and_views_differ() {
        let c = cube(10.0);
        let mut seen = vec![];
        for v in ["iso", "front", "back", "top", "bottom", "left", "right"] {
            let png = render_png(&c, None, &opts(ViewDir::parse(v).unwrap())).unwrap();
            assert_eq!(&png[1..4], b"PNG");
            seen.push((v, png));
        }
        let get = |n: &str| &seen.iter().find(|(v, _)| *v == n).unwrap().1;
        assert_ne!(get("top"), get("front"));
        assert_ne!(get("iso"), get("front"));
        // The cube is not blank: decode and count non-background pixels.
        let pm = tiny_skia::Pixmap::decode_png(get("iso")).unwrap();
        let bg = ViewOptions::default().background;
        let body = pm.data().chunks(4).filter(|p| p[..3] != bg).count();
        assert!(body > 1000, "{body}");
    }

    #[test]
    fn heatmap_highlight_ghost_differ() {
        let c = cube(10.0);
        let o = opts(ViewDir::Iso);
        let plain = render_png(&c, None, &o).unwrap();

        let mut hm = c.clone();
        hm.vertex_values = Some((0..8).map(|i| i as f64 * 0.02 - 0.07).collect());
        let heat = render_png(&hm, None, &o).unwrap();
        assert_ne!(plain, heat);

        let mut hl = c.clone();
        hl.highlight_tris = vec![false; 12];
        hl.highlight_tris[2] = true;
        hl.highlight_tris[3] = true;
        assert_ne!(plain, render_png(&hl, None, &o).unwrap());

        let mut g = cube(10.0);
        for p in &mut g.positions {
            p[0] += 3.0;
        }
        assert_ne!(plain, render_png(&c, Some(&g), &o).unwrap());
    }

    #[test]
    fn deterministic() {
        let c = cube(10.0);
        let mut g = cube(8.0);
        g.positions[0][2] -= 1.0;
        let mut b = c.clone();
        b.vertex_values = Some(vec![0.05; 8]);
        let o = opts(ViewDir::Iso);
        assert_eq!(
            render_png(&b, Some(&g), &o).unwrap(),
            render_png(&b, Some(&g), &o).unwrap()
        );
    }

    #[test]
    fn invalid_input_is_an_error() {
        let c = cube(1.0);
        let o = opts(ViewDir::Top);
        let mut bad = c.clone();
        bad.triangles[0][0] = 99;
        assert!(render_png(&bad, None, &o).is_err());
        let mut bad = c.clone();
        bad.positions[0][0] = f64::NAN;
        assert!(render_png(&bad, None, &o).is_err());
        let mut bad = c.clone();
        bad.vertex_values = Some(vec![0.0; 3]);
        assert!(render_png(&bad, None, &o).is_err());
        let mut bad = c.clone();
        bad.highlight_tris = vec![true; 2];
        assert!(render_png(&bad, None, &o).is_err());
        assert!(render_png(&c, Some(&bad), &o).is_err());
        assert!(render_png(&ViewMesh::default(), None, &o).is_err());
        let mut hm = c.clone();
        hm.vertex_values = Some(vec![0.0; 8]);
        assert!(
            render_png(
                &hm,
                None,
                &ViewOptions {
                    tol: 0.0,
                    ..o.clone()
                }
            )
            .is_err()
        );
        assert!(ViewDir::parse("sideways").is_err());
    }

    #[test]
    fn size_limits() {
        let c = cube(1.0);
        for (w, h) in [(0, 10), (10, 0), (4097, 10), (10, 4097)] {
            let o = ViewOptions {
                width: w,
                height: h,
                ..Default::default()
            };
            assert!(render_png(&c, None, &o).is_err(), "{w}x{h}");
        }
        let o = ViewOptions {
            width: 1,
            height: 1,
            ..Default::default()
        };
        assert!(render_png(&c, None, &o).is_ok());
        let o = ViewOptions {
            width: 4096,
            height: 8,
            ..Default::default()
        };
        assert!(render_png(&c, None, &o).is_ok());
    }
}
