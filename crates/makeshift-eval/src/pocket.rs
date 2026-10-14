//! The cells of `pocket` (spec §7.1, 2026-10-14): a hex, square or
//! triangle pattern laid over a face, centred on its outline's bounds and
//! turned by `angle:`, keeping only the whole cells that stay `margin`
//! from every edge of the face (its holes too). Plain geometry in the
//! face's frame; the feature cuts the cells.

use makeshift_kernel::{Seg, Vec2};

/// More cells than this is a mistake (a cell size in the wrong unit).
const MAX_CELLS: usize = 5000;

/// The cells as closed loops, counter-clockwise, sorted by their centres
/// (v, then u) so the output doesn't depend on the face's edge order.
pub fn cells(
    pattern: &str,
    cell: f64,
    rib: f64,
    round: f64,
    angle: f64,
    margin: f64,
    bound: &[(Vec2, Vec2)],
) -> Result<Vec<Vec<Seg>>, String> {
    let (lo, hi) = bounds(bound);
    let centre = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
    let reach = 0.5 * ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2)).sqrt() + cell;
    let s3 = 3f64.sqrt();
    // (centre, corners) in the pattern's own frame
    let mut local: Vec<(Vec2, Vec<Vec2>)> = Vec::new();
    let ring = |r: f64, start: f64, n: usize| -> Vec<Vec2> {
        (0..n)
            .map(|k| {
                let a = start + std::f64::consts::TAU * k as f64 / n as f64;
                [r * a.cos(), r * a.sin()]
            })
            .collect()
    };
    let deg = std::f64::consts::PI / 180.0;
    match pattern {
        "hex" => {
            // flats face the neighbours: points at the top
            let p = cell + rib;
            let row = p * s3 / 2.0;
            let shape = ring(cell / s3, 30.0 * deg, 6);
            let nj = (reach / row).ceil() as i64 + 1;
            let ni = (reach / p).ceil() as i64 + 1;
            for j in -nj..=nj {
                for i in -ni..=ni {
                    let x = i as f64 * p + if j.rem_euclid(2) == 1 { p / 2.0 } else { 0.0 };
                    local.push(([x, j as f64 * row], shape.clone()));
                }
            }
        }
        "grid" => {
            let p = cell + rib;
            let h = cell / 2.0;
            let shape = vec![[-h, -h], [h, -h], [h, h], [-h, h]];
            let n = (reach / p).ceil() as i64 + 1;
            for j in -n..=n {
                for i in -n..=n {
                    local.push(([i as f64 * p, j as f64 * p], shape.clone()));
                }
            }
        }
        "tri" => {
            // the big triangles of the tiling, each shrunk to the cell
            let l = cell + s3 * rib;
            let h = l * s3 / 2.0;
            let up = ring(cell / s3, 90.0 * deg, 3);
            let down = ring(cell / s3, 270.0 * deg, 3);
            let nj = (reach / h).ceil() as i64 + 1;
            let ni = (reach / l).ceil() as i64 + 1;
            for j in -nj..=nj {
                let shift = if j.rem_euclid(2) == 1 { l / 2.0 } else { 0.0 };
                let y = j as f64 * h - h / 2.0;
                for i in -ni..=ni {
                    let x = i as f64 * l + shift;
                    local.push(([x, y + h / 3.0], up.clone()));
                    local.push(([x + l / 2.0, y + 2.0 * h / 3.0], down.clone()));
                }
            }
        }
        other => return Err(format!("unknown pattern `{other}`: hex, grid or tri")),
    }
    let (c, s) = (angle.cos(), angle.sin());
    let place = |p: Vec2| {
        [
            centre[0] + c * p[0] - s * p[1],
            centre[1] + s * p[0] + c * p[1],
        ]
    };
    let mut kept: Vec<(Vec2, Vec<Vec2>)> = Vec::new();
    for (at, shape) in local {
        let at = place(at);
        if (at[0] - centre[0]).abs() > reach || (at[1] - centre[1]).abs() > reach {
            continue;
        }
        let corners: Vec<Vec2> = shape
            .iter()
            .map(|q| place(q.to_owned()))
            .map(|q| [q[0] - centre[0] + at[0], q[1] - centre[1] + at[1]])
            .collect();
        if fits(&corners, at, margin, bound) {
            kept.push((at, corners));
            if kept.len() > MAX_CELLS {
                return Err(format!(
                    "more than {MAX_CELLS} cells: is `cell:` in the right unit?"
                ));
            }
        }
    }
    kept.sort_by(|a, b| a.0[1].total_cmp(&b.0[1]).then(a.0[0].total_cmp(&b.0[0])));
    kept.into_iter()
        .map(|(_, corners)| rounded(&corners, round))
        .collect()
}

/// The bounds of the outline.
pub fn bounds(bound: &[(Vec2, Vec2)]) -> (Vec2, Vec2) {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for (a, b) in bound {
        for p in [a, b] {
            for k in 0..2 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
    }
    (lo, hi)
}

/// A whole cell: its centre inside the face, no edge of the face nearer to
/// it than `margin`, and none inside it (a small hole within the cell).
fn fits(corners: &[Vec2], at: Vec2, margin: f64, bound: &[(Vec2, Vec2)]) -> bool {
    if !inside(at, bound) {
        return false;
    }
    let n = corners.len();
    for &(a, b) in bound {
        if inside_convex(a, corners) || inside_convex(b, corners) {
            return false;
        }
        for i in 0..n {
            if seg_dist(corners[i], corners[(i + 1) % n], a, b) < margin - 1e-9 {
                return false;
            }
        }
    }
    true
}

/// Even-odd: a ray along +u crosses the outline an odd number of times.
fn inside(p: Vec2, bound: &[(Vec2, Vec2)]) -> bool {
    let mut odd = false;
    for &(a, b) in bound {
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let x = a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
            if x > p[0] {
                odd = !odd;
            }
        }
    }
    odd
}

fn inside_convex(p: Vec2, corners: &[Vec2]) -> bool {
    let n = corners.len();
    (0..n).all(|i| {
        let (a, b) = (corners[i], corners[(i + 1) % n]);
        (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]) > 1e-12
    })
}

fn point_seg(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let l2 = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if l2 < 1e-24 {
        0.0
    } else {
        (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / l2).clamp(0.0, 1.0)
    };
    let q = [a[0] + t * ab[0] - p[0], a[1] + t * ab[1] - p[1]];
    (q[0] * q[0] + q[1] * q[1]).sqrt()
}

fn cross(o: Vec2, a: Vec2, b: Vec2) -> f64 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

/// The distance between two segments: 0 where they cross.
fn seg_dist(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> f64 {
    let (d1, d2) = (cross(a, b, c), cross(a, b, d));
    let (d3, d4) = (cross(c, d, a), cross(c, d, b));
    if d1 * d2 < 0.0 && d3 * d4 < 0.0 {
        return 0.0;
    }
    point_seg(a, c, d)
        .min(point_seg(b, c, d))
        .min(point_seg(c, a, b))
        .min(point_seg(d, a, b))
}

/// A convex counter-clockwise polygon as a loop, its corners rounded to
/// `r` (0: sharp).
fn rounded(corners: &[Vec2], r: f64) -> Result<Vec<Seg>, String> {
    let n = corners.len();
    let tag = || "wall".to_string();
    if r <= 0.0 {
        return Ok((0..n)
            .map(|i| Seg::Line {
                a: corners[i],
                b: corners[(i + 1) % n],
                tag: tag(),
            })
            .collect());
    }
    let unit = |v: Vec2| {
        let l = (v[0] * v[0] + v[1] * v[1]).sqrt();
        [v[0] / l, v[1] / l]
    };
    // per corner: where its arc starts and ends, and the arc's midpoint
    let mut arcs: Vec<(Vec2, Vec2, Vec2)> = Vec::new();
    for i in 0..n {
        let p = corners[i];
        let prev = corners[(i + n - 1) % n];
        let next = corners[(i + 1) % n];
        let din = unit([p[0] - prev[0], p[1] - prev[1]]);
        let dout = unit([next[0] - p[0], next[1] - p[1]]);
        let turn = (din[0] * dout[1] - din[1] * dout[0]).atan2(din[0] * dout[0] + din[1] * dout[1]);
        let inner = std::f64::consts::PI - turn;
        let t = r / (inner / 2.0).tan();
        let side = |a: Vec2, b: Vec2| ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        if t > side(prev, p) / 2.0 + 1e-9 || t > side(p, next) / 2.0 + 1e-9 {
            return Err(format!(
                "`pocket round:` {} is too large for the cell",
                crate::value::fmt_num(r)
            ));
        }
        let bis = unit([dout[0] - din[0], dout[1] - din[1]]);
        let k = r / (inner / 2.0).sin();
        let centre = [p[0] + bis[0] * k, p[1] + bis[1] * k];
        let mid = [centre[0] - bis[0] * r, centre[1] - bis[1] * r];
        let a = [p[0] - din[0] * t, p[1] - din[1] * t];
        let b = [p[0] + dout[0] * t, p[1] + dout[1] * t];
        arcs.push((a, mid, b));
    }
    let mut out = Vec::new();
    for i in 0..n {
        let (a, m, b) = arcs[i];
        out.push(Seg::Arc {
            a,
            m,
            b,
            tag: tag(),
        });
        let next = arcs[(i + 1) % n].0;
        if ((next[0] - b[0]).powi(2) + (next[1] - b[1]).powi(2)).sqrt() > 1e-9 {
            out.push(Seg::Line {
                a: b,
                b: next,
                tag: tag(),
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(w: f64, h: f64) -> Vec<(Vec2, Vec2)> {
        let p = [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]];
        (0..4).map(|i| (p[i], p[(i + 1) % 4])).collect()
    }

    #[test]
    fn whole_cells_only() {
        // a 100 x 50 face, 20mm squares with 5mm ribs and margin: 3 x 1
        // fit (a 4th would need 105mm, a 2nd row 95mm)
        let c = cells("grid", 20.0, 5.0, 0.0, 0.0, 5.0, &square(100.0, 50.0)).unwrap();
        assert_eq!(c.len(), 3, "{c:?}");
        let h = cells("hex", 10.0, 2.0, 0.0, 0.0, 3.0, &square(100.0, 50.0)).unwrap();
        assert!(h.len() > 20, "{}", h.len());
        let t = cells("tri", 10.0, 2.0, 0.0, 0.0, 3.0, &square(100.0, 50.0)).unwrap();
        assert!(t.len() > 20, "{}", t.len());
        assert!(
            cells("grid", 60.0, 5.0, 0.0, 0.0, 5.0, &square(50.0, 50.0))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_hole_keeps_its_margin() {
        let mut b = square(100.0, 100.0);
        // a hole in the middle, 10 across
        let p = [[45.0, 45.0], [45.0, 55.0], [55.0, 55.0], [55.0, 45.0]];
        b.extend((0..4).map(|i| (p[i], p[(i + 1) % 4])));
        let c = cells("grid", 20.0, 5.0, 0.0, 0.0, 5.0, &b).unwrap();
        // the 3 x 3 grid loses its middle cell
        assert_eq!(c.len(), 8, "{}", c.len());
    }

    #[test]
    fn rounded_corners_are_arcs() {
        let c = cells("grid", 20.0, 5.0, 2.0, 0.0, 5.0, &square(30.0, 30.0)).unwrap();
        assert_eq!(c.len(), 1);
        assert_eq!(
            c[0].iter().filter(|s| matches!(s, Seg::Arc { .. })).count(),
            4
        );
        assert!(cells("grid", 20.0, 5.0, 11.0, 0.0, 5.0, &square(30.0, 30.0)).is_err());
    }
}
