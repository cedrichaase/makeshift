//! Hand-made face tables for tests.

use crate::types::{Face, Frame, Solid, Surface, Vec3};

/// Axis-aligned box. Faces: 0 -x, 1 +x, 2 -y, 3 +y, 4 -z, 5 +z.
pub fn box_solid(label: &str, lo: Vec3, hi: Vec3) -> Solid {
    let size = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
    let mid = [
        (lo[0] + hi[0]) / 2.0,
        (lo[1] + hi[1]) / 2.0,
        (lo[2] + hi[2]) / 2.0,
    ];
    let mut faces = Vec::new();
    for axis in 0..3 {
        for side in 0..2 {
            let idx = (axis * 2 + side) as u32;
            let mut normal = [0.0; 3];
            normal[axis] = if side == 0 { -1.0 } else { 1.0 };
            let mut centroid = mid;
            centroid[axis] = if side == 0 { lo[axis] } else { hi[axis] };
            let a1 = (axis + 1) % 3;
            let a2 = (axis + 2) % 3;
            let area = size[a1] * size[a2];
            let mut flo = lo;
            let mut fhi = hi;
            flo[axis] = centroid[axis];
            fhi[axis] = centroid[axis];
            let neighbours = (0..6u32)
                .filter(|&j| j != idx && j / 2 != idx / 2)
                .collect();
            faces.push(Face {
                index: idx,
                surface: Surface::Plane {
                    origin: centroid,
                    normal,
                },
                area,
                centroid,
                bbox: (flo, fhi),
                neighbours,
            });
        }
    }
    Solid {
        label: label.to_string(),
        product: None,
        volume: size[0] * size[1] * size[2],
        area: 2.0 * (size[0] * size[1] + size[1] * size[2] + size[0] * size[2]),
        bbox: (lo, hi),
        center_of_mass: mid,
        principal_axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        faces,
        edge_count: 12,
        shell_count: 1,
        valid: true,
    }
}

/// Rotate a solid's face table by a frame (about the world origin). Bounding
/// boxes become boxes around the rotated corners.
pub fn rotate_solid(s: &Solid, f: Frame) -> Solid {
    let mut out = s.clone();
    let rb = |b: (Vec3, Vec3)| {
        let mut lo = [f64::MAX; 3];
        let mut hi = [f64::MIN; 3];
        for i in 0..8 {
            let c = [
                if i & 1 == 0 { b.0[0] } else { b.1[0] },
                if i & 2 == 0 { b.0[1] } else { b.1[1] },
                if i & 4 == 0 { b.0[2] } else { b.1[2] },
            ];
            let r = f.apply(c);
            for k in 0..3 {
                lo[k] = lo[k].min(r[k]);
                hi[k] = hi[k].max(r[k]);
            }
        }
        (lo, hi)
    };
    out.bbox = rb(s.bbox);
    out.center_of_mass = f.apply(s.center_of_mass);
    out.principal_axes = [
        f.apply(s.principal_axes[0]),
        f.apply(s.principal_axes[1]),
        f.apply(s.principal_axes[2]),
    ];
    for face in &mut out.faces {
        face.centroid = f.apply(face.centroid);
        face.bbox = rb(face.bbox);
        face.surface = match &face.surface {
            Surface::Plane { origin, normal } => Surface::Plane {
                origin: f.apply(*origin),
                normal: f.apply(*normal),
            },
            Surface::Cylinder {
                origin,
                axis,
                radius,
                sweep,
                concave,
            } => Surface::Cylinder {
                origin: f.apply(*origin),
                axis: f.apply(*axis),
                radius: *radius,
                sweep: *sweep,
                concave: *concave,
            },
            other => other.clone(),
        };
    }
    out
}
