//! Synthetic meshes for the IPC and viewport benchmarks (`bench.ts`): a
//! smooth torus of a given triangle count, independent of the evaluator.

use crate::mesh::{FaceInfo, Mesh, Meta};

pub fn render(target_tris: usize) -> (Mesh, Meta) {
    let t0 = std::time::Instant::now();
    let mesh = torus(target_tris);
    let meta = Meta {
        source_kind: "bench".into(),
        ok: true,
        faces: mesh.faces.clone(),
        render_us: t0.elapsed().as_micros() as u64,
        ..Default::default()
    };
    (mesh, meta)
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
        m.faces.push(FaceInfo {
            id,
            normal: [0.0, 0.0, 1.0],
            name: format!("torus.patch{id}"),
            body: "torus".into(),
            feature: None,
            edit: None,
            note: Some("benchmark mesh".into()),
            plane: None,
            sketch_on: None,
            push: None,
        });
    }
    m
}

#[cfg(test)]
mod tests {
    #[test]
    fn dense_torus_hits_target() {
        let (m, meta) = super::render(100_000);
        assert_eq!(meta.source_kind, "bench");
        let t = m.triangle_count();
        assert!((95_000..=105_000).contains(&t), "{t}");
        assert_eq!(m.face_ids.len(), t);
        assert!(m.face_ids.iter().all(|&f| (f as usize) < m.faces.len()));
    }
}
