//! Plain triangle meshes as the kernel hands them over: positions,
//! triangles, and the B-rep face each triangle belongs to.

use crate::types::Vec3;
use crate::vec::{cross, norm, sub};

/// A triangle mesh. Construct with [`Mesh::new`], which validates; code that
/// takes a `Mesh` validates again (the fields are public), so an invalid mesh
/// is an error, never a panic.
#[derive(Debug, Clone, PartialEq)]
pub struct Mesh {
    pub positions: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
    /// B-rep face index per triangle (same length as `triangles`).
    pub face_of_triangle: Vec<u32>,
}

impl Mesh {
    /// A validated mesh.
    pub fn new(
        positions: Vec<Vec3>,
        triangles: Vec<[u32; 3]>,
        face_of_triangle: Vec<u32>,
    ) -> Result<Mesh, String> {
        let m = Mesh {
            positions,
            triangles,
            face_of_triangle,
        };
        m.validate()?;
        Ok(m)
    }

    /// Checks that every index is in range, there is one face index per
    /// triangle and every position is finite.
    pub fn validate(&self) -> Result<(), String> {
        if self.face_of_triangle.len() != self.triangles.len() {
            return Err(format!(
                "mesh has {} triangles but {} face indices",
                self.triangles.len(),
                self.face_of_triangle.len()
            ));
        }
        if u32::try_from(self.triangles.len()).is_err() {
            return Err("mesh has too many triangles".into());
        }
        for (i, p) in self.positions.iter().enumerate() {
            if !p.iter().all(|c| c.is_finite()) {
                return Err(format!("mesh position {i} is not finite"));
            }
        }
        let n = self.positions.len();
        for (i, t) in self.triangles.iter().enumerate() {
            if t.iter().any(|&v| v as usize >= n) {
                return Err(format!(
                    "mesh triangle {i} refers to a vertex out of range ({} positions)",
                    n
                ));
            }
        }
        Ok(())
    }

    /// Corner positions of triangle `t`. Requires a validated mesh and
    /// `t < triangles.len()`; returns `None` otherwise.
    pub fn triangle(&self, t: usize) -> Option<[Vec3; 3]> {
        let tri = self.triangles.get(t)?;
        Some([
            *self.positions.get(tri[0] as usize)?,
            *self.positions.get(tri[1] as usize)?,
            *self.positions.get(tri[2] as usize)?,
        ])
    }

    /// Total surface area.
    pub fn area(&self) -> f64 {
        (0..self.triangles.len())
            .filter_map(|t| self.triangle(t))
            .map(|c| triangle_area(&c))
            .sum()
    }

    /// Axis-aligned bounding box of the positions used by triangles, or
    /// `None` for a mesh without triangles.
    pub fn bbox(&self) -> Option<(Vec3, Vec3)> {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        let mut any = false;
        for t in 0..self.triangles.len() {
            if let Some(c) = self.triangle(t) {
                for p in c {
                    any = true;
                    for k in 0..3 {
                        lo[k] = lo[k].min(p[k]);
                        hi[k] = hi[k].max(p[k]);
                    }
                }
            }
        }
        any.then_some((lo, hi))
    }

    /// The mesh with every position mapped by `f` (faces and triangles
    /// unchanged).
    pub fn map_positions(&self, f: impl Fn(Vec3) -> Vec3) -> Mesh {
        Mesh {
            positions: self.positions.iter().map(|&p| f(p)).collect(),
            triangles: self.triangles.clone(),
            face_of_triangle: self.face_of_triangle.clone(),
        }
    }
}

pub fn triangle_area(c: &[Vec3; 3]) -> f64 {
    norm(cross(sub(c[1], c[0]), sub(c[2], c[0]))) / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validation_errors_not_panics() {
        assert!(Mesh::new(vec![[0.0; 3]; 3], vec![[0, 1, 2]], vec![0]).is_ok());
        assert!(Mesh::new(vec![[0.0; 3]; 3], vec![[0, 1, 3]], vec![0]).is_err());
        assert!(Mesh::new(vec![[0.0; 3]; 3], vec![[0, 1, 2]], vec![]).is_err());
        assert!(Mesh::new(vec![[f64::NAN, 0.0, 0.0]], vec![], vec![]).is_err());
        let m = Mesh {
            positions: vec![],
            triangles: vec![[0, 1, 2]],
            face_of_triangle: vec![0],
        };
        assert_eq!(m.area(), 0.0);
        assert!(m.triangle(0).is_none());
        assert!(m.bbox().is_none());
    }
}
