//! Reverse-engineering helpers shared by the CLI (`compare`, `render
//! --png --ghost --heatmap`) and the app's reference layer (concept
//! `docs/design/reverse-engineering.md` §3.13, T15): placing a `reference`
//! statement's solid, the signed deviation of mesh vertices to a reference
//! mesh, and the refinement that keeps a per-vertex colour from smearing
//! over a whole face.
//!
//! Kernel-generic: everything goes through the [`Kernel`] trait.

use std::collections::BTreeMap;
use std::path::Path;

use makeshift_kernel::{KResult, Kernel, Mesh, ShapeId, Transform};
use makeshift_reverse::Bvh;

use crate::reference::{AfterStep, ReferenceDecl};

/// A heatmap splits triangle edges longer than the body's diagonal over
/// this.
pub const REFINE_DIVISIONS: f64 = 150.0;
/// At most this many split passes.
pub const REFINE_PASSES: usize = 8;

/// A statement's `rotate:` (radians) in degrees as written: `30deg` comes
/// back from radians as 29.999999999999996, so round to 1e-9 (and never
/// give `-0`).
pub fn statement_degrees(rotate: [f64; 3]) -> [f64; 3] {
    rotate.map(|x| {
        let r = (x.to_degrees() * 1e9).round() / 1e9;
        if r == 0.0 { 0.0 } else { r }
    })
}

/// Turn `shape` as `rotate by: (rx, ry, rz)` (degrees): about world X, then
/// Y, then Z, through the origin. Zero angles are skipped.
pub fn rotate_deg<K: Kernel + ?Sized>(
    k: &mut K,
    shape: ShapeId,
    deg: [f64; 3],
) -> KResult<ShapeId> {
    let mut s = shape;
    for (i, a) in deg.into_iter().enumerate() {
        if a != 0.0 {
            let mut axis = [0.0; 3];
            axis[i] = 1.0;
            s = k
                .transform(
                    s,
                    Transform::Rotate {
                        origin: [0.0; 3],
                        axis,
                        angle: a.to_radians(),
                    },
                )?
                .shape;
        }
    }
    Ok(s)
}

/// Move `shape` by `by` (mm); a zero move is skipped.
pub fn translate<K: Kernel + ?Sized>(k: &mut K, shape: ShapeId, by: [f64; 3]) -> KResult<ShapeId> {
    if by == [0.0; 3] {
        return Ok(shape);
    }
    Ok(k.transform(shape, Transform::Translate(by))?.shape)
}

/// Carry a placed reference by the rigid steps after the statement
/// ([`ReferenceDecl::carried`]), so it sits with the final body.
pub fn carry<K: Kernel + ?Sized>(k: &mut K, shape: ShapeId, d: &ReferenceDecl) -> KResult<ShapeId> {
    let mut s = shape;
    for t in d.carried() {
        s = k.transform(s, t)?.shape;
    }
    Ok(s)
}

/// The steps after the statement that the reference does not follow
/// (`scale`, `mirror`): `(op, line)`, in order, for a note.
pub fn not_followed(d: &ReferenceDecl) -> Vec<(&'static str, u32)> {
    d.after
        .iter()
        .filter_map(|a| match a {
            AfterStep::Other { op, line } if matches!(*op, "scale" | "mirror") => {
                Some((*op, *line))
            }
            _ => None,
        })
        .collect()
}

/// Whether `path` names a STEP file (`.step` / `.stp`, any case).
pub fn is_step(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("step") || e.eq_ignore_ascii_case("stp"))
}

/// The solid of `d`'s STEP file, placed as the statement says (`rotate:`
/// about X, Y, Z, then `move:`) and carried by the rigid steps after it:
/// what a viewer draws with the final body. Errors are messages for the
/// user. Only STEP files (`.shift` references are the CLI's).
pub fn place_reference<K: Kernel + ?Sized>(
    k: &mut K,
    d: &ReferenceDecl,
) -> Result<ShapeId, String> {
    let file = &d.file;
    let Some(path) = d.path.as_deref() else {
        return Err(format!(
            "reference \"{file}\": a relative file name needs the document saved first"
        ));
    };
    if !is_step(path) {
        return Err(format!(
            "unsupported: reference \"{file}\": only STEP files are shown here"
        ));
    }
    let meta = std::fs::metadata(path).map_err(|e| {
        format!(
            "reference file \"{file}\" not found ({}): {e}",
            path.display()
        )
    })?;
    if meta.len() > makeshift_kernel::STEP_SIZE_LIMIT as u64 {
        return Err(format!(
            "\"{file}\": STEP file too large: {} bytes (limit {} MB)",
            meta.len(),
            makeshift_kernel::STEP_SIZE_LIMIT >> 20
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("\"{file}\": {e}"))?;
    let imp = k
        .read_step(&bytes)
        .map_err(|e| format!("\"{file}\": {e}"))?;
    let shape = if let Some(p) = &d.product {
        let found: Vec<_> = imp
            .solids
            .iter()
            .filter(|s| s.product.as_deref() == Some(p.as_str()))
            .collect();
        match found.as_slice() {
            [one] => one.result.shape,
            [] => return Err(format!("\"{file}\" has no product \"{p}\"")),
            many => {
                return Err(format!(
                    "\"{file}\" has {} solids of product \"{p}\"; pick one with `solid:`",
                    many.len()
                ));
            }
        }
    } else {
        let n = d.solid.unwrap_or(1);
        let total = imp.solids.len();
        match n.checked_sub(1).and_then(|i| imp.solids.get(i)) {
            Some(s) => s.result.shape,
            None => {
                return Err(format!(
                    "\"{file}\": no solid {n}; the file has {total} solid{}",
                    if total == 1 { "" } else { "s" }
                ));
            }
        }
    };
    let place = |e: makeshift_kernel::KernelError| format!("placing the reference: {e}");
    let s = rotate_deg(k, shape, statement_degrees(d.rotate)).map_err(place)?;
    let s = translate(k, s, d.move_by).map_err(place)?;
    carry(k, s, d).map_err(place)
}

/// Signed distance (mm; negative inside the reference) of each point to the
/// reference mesh; 0 where none is found.
pub fn vertex_deviation(reference: &Mesh, points: &[[f64; 3]]) -> Result<Vec<f64>, String> {
    let rm = makeshift_reverse::Mesh::new(
        reference.positions.clone(),
        reference.triangles.clone(),
        reference.face_of_tri.clone(),
    )
    .map_err(|e| format!("mesh: {e}"))?;
    let bvh = Bvh::new(&rm)?;
    Ok(points
        .iter()
        .map(|&p| bvh.signed_nearest(p).map_or(0.0, |n| n.distance))
        .collect())
}

/// Split every edge longer than `target` at its midpoint, conformingly (a
/// triangle splits into 2, 3 or 4 by how many of its edges split), until
/// none is, [`REFINE_PASSES`] passes ran, or another pass could exceed
/// `max_tris`. Midpoints are shared through an ordered map, so the result
/// is deterministic. `flags` (one per triangle, or empty) follow their
/// triangles.
pub fn refine(
    positions: &mut Vec<[f64; 3]>,
    triangles: &mut Vec<[u32; 3]>,
    flags: &mut Vec<bool>,
    target: f64,
    max_tris: usize,
) {
    if !(target.is_finite() && target > 0.0) {
        return;
    }
    let t2 = target * target;
    let len2 = |p: [f64; 3], q: [f64; 3]| {
        (p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)
    };
    let at = |positions: &[[f64; 3]], i: u32| positions.get(i as usize).copied();
    for _ in 0..REFINE_PASSES {
        let mut mids: BTreeMap<(u32, u32), u32> = BTreeMap::new();
        for t in triangles.iter() {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                let key = (a.min(b), a.max(b));
                if mids.contains_key(&key) {
                    continue;
                }
                if let (Some(p), Some(q)) = (at(positions, a), at(positions, b))
                    && len2(p, q) > t2
                {
                    mids.insert(key, u32::MAX);
                }
            }
        }
        if mids.is_empty() || triangles.len() * 4 > max_tris {
            return;
        }
        for (&(a, b), m) in mids.iter_mut() {
            if let (Some(p), Some(q)) = (at(positions, a), at(positions, b)) {
                *m = positions.len() as u32;
                positions.push([
                    (p[0] + q[0]) / 2.0,
                    (p[1] + q[1]) / 2.0,
                    (p[2] + q[2]) / 2.0,
                ]);
            }
        }
        let flagged = !flags.is_empty();
        let mut tris = Vec::with_capacity(triangles.len() * 2);
        let mut fl = Vec::new();
        for (i, t) in triangles.iter().enumerate() {
            let mid = |k: usize| {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                mids.get(&(a.min(b), a.max(b))).copied()
            };
            let m = [mid(0), mid(1), mid(2)];
            let before = tris.len();
            match m {
                [None, None, None] => tris.push(*t),
                [Some(x), Some(y), Some(z)] => {
                    tris.push([t[0], x, z]);
                    tris.push([x, t[1], y]);
                    tris.push([z, y, t[2]]);
                    tris.push([x, y, z]);
                }
                _ => {
                    // rotate so that edge 0 (t[r], t[r+1]) is split and,
                    // with two splits, edge 1 is the other one
                    let r = (0..3)
                        .find(|&r| m[r].is_some() && (m[(r + 2) % 3].is_none()))
                        .unwrap_or(0);
                    let (a, b, c) = (t[r], t[(r + 1) % 3], t[(r + 2) % 3]);
                    let (m0, m1) = (m[r], m[(r + 1) % 3]);
                    match (m0, m1) {
                        (Some(x), None) => {
                            tris.push([a, x, c]);
                            tris.push([x, b, c]);
                        }
                        (Some(x), Some(y)) => {
                            tris.push([a, x, c]);
                            tris.push([x, b, y]);
                            tris.push([x, y, c]);
                        }
                        _ => tris.push(*t),
                    }
                }
            }
            if flagged {
                let f = flags.get(i).copied().unwrap_or(false);
                fl.extend(std::iter::repeat_n(f, tris.len() - before));
            }
        }
        *triangles = tris;
        if flagged {
            *flags = fl;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refine_splits_long_edges_conformingly() {
        let mut positions = vec![
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            [0.0, 10.0, 0.0],
        ];
        let mut triangles = vec![[0, 1, 2], [0, 2, 3]];
        let mut flags = vec![true, false];
        refine(&mut positions, &mut triangles, &mut flags, 3.0, 2_000_000);
        assert_eq!(flags.len(), triangles.len());
        // every edge is short, and the area is kept
        let mut area = 0.0;
        for t in &triangles {
            let p = t.map(|i| positions[i as usize]);
            for k in 0..3 {
                let (a, b) = (p[k], p[(k + 1) % 3]);
                assert!(((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt() <= 3.0);
            }
            area += ((p[1][0] - p[0][0]) * (p[2][1] - p[0][1])
                - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]))
                .abs()
                / 2.0;
        }
        assert!((area - 100.0).abs() < 1e-9);
        let lit = flags.iter().filter(|f| **f).count();
        assert_eq!(lit * 2, triangles.len());
    }

    #[test]
    fn refine_without_flags_and_capped() {
        let mut positions = vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];
        let mut triangles = vec![[0, 1, 2]];
        let mut flags = Vec::new();
        refine(&mut positions, &mut triangles, &mut flags, 1.0, 16);
        assert!(flags.is_empty());
        // 1 → 4 → 16, then a pass could exceed the cap
        assert_eq!(triangles.len(), 16);
        // out-of-range indices are left alone, not a panic
        let mut bad = vec![[0, 1, 9]];
        refine(&mut positions, &mut bad, &mut flags, 1.0, 1000);
    }

    #[test]
    fn statement_degrees_as_written() {
        let d = statement_degrees([30f64.to_radians(), -0.0, -90f64.to_radians()]);
        assert_eq!(d, [30.0, 0.0, -90.0]);
        assert!(d[1].is_sign_positive());
    }
}
