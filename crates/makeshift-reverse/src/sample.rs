//! Deterministic surface samples of a mesh (concept section 4.5): every mesh
//! vertex plus area-weighted interior points from a fixed low-discrepancy
//! sequence. No RNG: the same mesh always gives the same samples.
//!
//! Budget: at most `cap` samples in total (default [`DEFAULT_SAMPLE_CAP`]).
//! Vertices take at most half of it; when a mesh has more vertices than
//! that, every k-th vertex is kept (`floor(i * V / budget)`, in index order).
//! The rest of the cap goes to interior points: point `j` of `N` lies at
//! cumulative area `(j + 0.5) / N` of the whole surface (triangles in index
//! order), so triangles get points in proportion to their area (a triangle
//! smaller than the spacing may get none), and within its triangle at the
//! barycentric coordinates of the R2 (Kronecker) sequence's point `j`,
//! folded into the triangle.
//!
//! Interior samples carry the area they stand for (`total area / N`);
//! vertex samples carry none (they are there to catch corners and edges),
//! so the area of a set of samples is the sum of their `weight`s.

use crate::mesh::{Mesh, triangle_area};
use crate::types::Vec3;
use crate::vec::{add, cross, scale, sub, unit};

/// Default sample cap per side.
pub const DEFAULT_SAMPLE_CAP: usize = 50_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub point: Vec3,
    /// B-rep face of the triangle the sample lies on (for a vertex: of the
    /// first triangle, in index order, that uses it).
    pub face: u32,
    pub triangle: u32,
    /// Unit normal of the triangle (winding order) for interior samples;
    /// `None` for vertex samples.
    pub normal: Option<Vec3>,
    /// Area this sample stands for, mm² (zero for vertex samples).
    pub weight: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Samples {
    pub samples: Vec<Sample>,
    pub total_area: f64,
    /// Area per interior sample (zero when there are none).
    pub area_per_sample: f64,
    pub vertex_samples: usize,
    pub interior_samples: usize,
    /// Some vertices were left out to stay under the cap.
    pub thinned: bool,
}

/// The R2 sequence's generator constants (1/g, 1/g², g the plastic number).
const R2_A1: f64 = 0.754_877_666_246_692_8;
const R2_A2: f64 = 0.569_840_290_998_053_3;

/// Samples of a mesh's surface, at most `cap` (see the module comment).
pub fn sample_surface(mesh: &Mesh, cap: usize) -> Result<Samples, String> {
    mesh.validate()?;
    let tri_count = mesh.triangles.len();
    // Vertices used by a triangle, each with its first triangle.
    let mut first_tri: Vec<Option<u32>> = vec![None; mesh.positions.len()];
    for (t, tri) in mesh.triangles.iter().enumerate() {
        for &v in tri {
            if let Some(slot) = first_tri.get_mut(v as usize)
                && slot.is_none()
            {
                *slot = Some(t as u32);
            }
        }
    }
    let used: Vec<(usize, u32)> = first_tri
        .iter()
        .enumerate()
        .filter_map(|(v, t)| t.map(|t| (v, t)))
        .collect();
    let vertex_budget = used.len().min(cap / 2);
    let thinned = vertex_budget < used.len();
    let mut samples = Vec::with_capacity(cap.min(used.len() + cap));
    for i in 0..vertex_budget {
        let k = if thinned {
            // floor(i * V / budget) without overflow.
            ((i as u128 * used.len() as u128) / vertex_budget as u128) as usize
        } else {
            i
        };
        let Some(&(v, t)) = used.get(k) else { continue };
        let face = mesh.face_of_triangle.get(t as usize).copied().unwrap_or(0);
        samples.push(Sample {
            point: mesh.positions[v],
            face,
            triangle: t,
            normal: None,
            weight: 0.0,
        });
    }
    let vertex_samples = samples.len();

    // Interior points along the cumulative area.
    let areas: Vec<f64> = (0..tri_count)
        .map(|t| mesh.triangle(t).map(|c| triangle_area(&c)).unwrap_or(0.0))
        .collect();
    let total_area: f64 = areas.iter().sum();
    let n = if total_area > 0.0 && total_area.is_finite() {
        cap.saturating_sub(vertex_samples)
    } else {
        0
    };
    let area_per_sample = if n > 0 { total_area / n as f64 } else { 0.0 };
    let mut t = 0usize;
    let mut acc = 0.0; // area of triangles before `t`
    for j in 0..n {
        let target = (j as f64 + 0.5) * area_per_sample;
        while t + 1 < tri_count && acc + areas[t] <= target {
            acc += areas[t];
            t += 1;
        }
        // Skip zero-area triangles at the end of a run.
        let Some(c) = mesh.triangle(t) else { break };
        let (mut u, mut v) = (
            (0.5 + j as f64 * R2_A1).fract(),
            (0.5 + j as f64 * R2_A2).fract(),
        );
        if u + v > 1.0 {
            u = 1.0 - u;
            v = 1.0 - v;
        }
        let e1 = sub(c[1], c[0]);
        let e2 = sub(c[2], c[0]);
        let p = add(c[0], add(scale(e1, u), scale(e2, v)));
        let nrm = unit(cross(e1, e2));
        samples.push(Sample {
            point: p,
            face: mesh.face_of_triangle.get(t).copied().unwrap_or(0),
            triangle: t as u32,
            normal: Some(nrm),
            weight: area_per_sample,
        });
    }
    let interior_samples = samples.len() - vertex_samples;
    Ok(Samples {
        samples,
        total_area,
        area_per_sample,
        vertex_samples,
        interior_samples,
        thinned,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meshutil::box_mesh;

    #[test]
    fn samples_are_capped_area_weighted_and_deterministic() {
        // 10 x 10 x 1 plate: faces 4/5 (z) are 100 mm² each, the four sides
        // 10 mm² each.
        let m = box_mesh([0.0; 3], [10.0, 10.0, 1.0]);
        let s = sample_surface(&m, 2000).unwrap();
        assert_eq!(s.samples.len(), 2000);
        // The builder doesn't share vertices between quads: 24 of them.
        assert_eq!(s.vertex_samples, 24);
        assert!((s.total_area - 240.0).abs() < 1e-9);
        let on = |f: u32| {
            s.samples
                .iter()
                .filter(|x| x.face == f && x.normal.is_some())
                .map(|x| x.weight)
                .sum::<f64>()
        };
        assert!((on(5) - 100.0).abs() < 1.0, "{}", on(5));
        assert!((on(0) - 10.0).abs() < 1.0, "{}", on(0));
        // Every sample lies on the box surface.
        for x in &s.samples {
            let p = x.point;
            let on_face = (0..3).any(|k| p[k].abs() < 1e-9)
                || (p[0] - 10.0).abs() < 1e-9
                || (p[1] - 10.0).abs() < 1e-9
                || (p[2] - 1.0).abs() < 1e-9;
            assert!(on_face, "{p:?}");
        }
        assert_eq!(s, sample_surface(&m, 2000).unwrap());
        // Thinning keeps half the cap for vertices at most.
        let s = sample_surface(&m, 10).unwrap();
        assert_eq!(s.vertex_samples, 5);
        assert!(s.thinned);
        assert_eq!(s.samples.len(), 10);
    }
}
