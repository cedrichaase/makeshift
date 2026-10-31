//! Rigid alignment of a reference onto a model (concept section 3.7, T6):
//! iterative closest point from several initial guesses, then snapping to
//! round values.
//!
//! A pose maps a source point `p` to `R p + t` with `R = Rz·Ry·Rx` as
//! makeshift's `rotate by: (rx, ry, rz)` followed by `move: t`
//! ([`Pose::frame`], [`Pose::translation`]).
//!
//! **Fit.** Every guess runs a coarse point-to-point ICP (Horn's
//! closed-form quaternion method, the 4x4 eigenproblem solved by Jacobi
//! rotations) on a few source points; the best proper and the best mirrored
//! start are then refined on more points with point-to-plane steps
//! (Gauss-Newton on the point-to-surface distance, the plane through the
//! closest point perpendicular to the offset; damped, best pose kept). All
//! iteration counts and thresholds are fixed and ties go to the lower guess
//! index, so the result is deterministic.
//!
//! **Mirrors.** Only proper rotations are fitted. Mirrored guesses run on the
//! source mirrored in the world YZ plane (`x -> -x`); when that fits clearly
//! better than any proper pose, the result is flagged `mirrored` (the
//! best map has determinant -1) and must never be applied.

use crate::bvh::Bvh;
use crate::fmt::{Json, f3, v3c};
use crate::types::{Frame, Vec3};
use crate::vec::{Mat3, add, canon_axis, cross, dot, mat_mul, mat_vec, norm, scale, sub, unit};

/// A rigid motion `p -> rotation · p + translation`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub rotation: Mat3,
    pub translation: Vec3,
}

impl Pose {
    pub fn identity() -> Pose {
        Pose {
            rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            translation: [0.0; 3],
        }
    }

    /// `rotate by: frame` then `move: translation`.
    pub fn from_frame(frame: Frame, translation: Vec3) -> Pose {
        Pose {
            rotation: frame.matrix(),
            translation,
        }
    }

    pub fn apply(&self, p: Vec3) -> Vec3 {
        add(mat_vec(&self.rotation, p), self.translation)
    }

    /// `self` after `other`: `p -> self(other(p))`.
    pub fn compose(&self, other: &Pose) -> Pose {
        Pose {
            rotation: mat_mul(&self.rotation, &other.rotation),
            translation: self.apply(other.translation),
        }
    }

    /// The rotation as `rotate by:` angles (principal Euler solution).
    pub fn frame(&self) -> Frame {
        Frame::from_matrix(&self.rotation)
    }

    pub fn translation(&self) -> Vec3 {
        self.translation
    }

    pub fn determinant(&self) -> f64 {
        det3(&self.rotation)
    }

    fn is_finite(&self) -> bool {
        self.rotation.iter().flatten().all(|v| v.is_finite())
            && self.translation.iter().all(|v| v.is_finite())
    }
}

fn det3(m: &Mat3) -> f64 {
    dot(m[0], cross(m[1], m[2]))
}

/// The mirror used for mirrored fits: `x -> -x`.
pub fn mirror_x(p: Vec3) -> Vec3 {
    [-p[0], p[1], p[2]]
}

/// An initial pose; `mirrored` ones apply to the source mirrored by
/// [`mirror_x`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Guess {
    pub pose: Pose,
    pub mirrored: bool,
}

impl Guess {
    pub fn proper(pose: Pose) -> Guess {
        Guess {
            pose,
            mirrored: false,
        }
    }
}

/// Eigen-decomposition of a symmetric matrix by cyclic Jacobi rotations
/// (fixed sweep limit). Eigenvalues descending (ties by position) with the
/// eigenvectors as the matching entries of the second array.
pub fn jacobi_eigen<const N: usize>(mut a: [[f64; N]; N]) -> ([f64; N], [[f64; N]; N]) {
    let mut v = [[0.0; N]; N];
    for (i, row) in v.iter_mut().enumerate() {
        row[i] = 1.0;
    }
    for _ in 0..64 {
        let mut off = 0.0;
        let mut diag = 0.0;
        for i in 0..N {
            for j in 0..N {
                if i == j {
                    diag += a[i][j] * a[i][j];
                } else {
                    off += a[i][j] * a[i][j];
                }
            }
        }
        if !(off > 1e-32 * diag) || !off.is_finite() {
            break;
        }
        for p in 0..N {
            for q in p + 1..N {
                if a[p][q] == 0.0 {
                    continue;
                }
                let theta = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
                let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
                let c = 1.0 / (t * t + 1.0).sqrt();
                let s = t * c;
                for row in a.iter_mut() {
                    let (akp, akq) = (row[p], row[q]);
                    row[p] = c * akp - s * akq;
                    row[q] = s * akp + c * akq;
                }
                for k in 0..N {
                    let (apk, aqk) = (a[p][k], a[q][k]);
                    a[p][k] = c * apk - s * aqk;
                    a[q][k] = s * apk + c * aqk;
                }
                for row in v.iter_mut() {
                    let (vkp, vkq) = (row[p], row[q]);
                    row[p] = c * vkp - s * vkq;
                    row[q] = s * vkp + c * vkq;
                }
            }
        }
    }
    let mut idx: [usize; N] = [0; N];
    for (i, x) in idx.iter_mut().enumerate() {
        *x = i;
    }
    idx.sort_by(|&i, &j| a[j][j].total_cmp(&a[i][i]).then(i.cmp(&j)));
    let mut vals = [0.0; N];
    let mut vecs = [[0.0; N]; N];
    for (k, &i) in idx.iter().enumerate() {
        vals[k] = a[i][i];
        for r in 0..N {
            vecs[k][r] = v[r][i];
        }
    }
    (vals, vecs)
}

/// Centroid and principal axes (covariance eigenvectors, largest spread
/// first, sign-canonical) of a point set. A fallback for when the kernel's
/// inertia isn't at hand; `None` for no points.
pub fn point_frame(points: &[Vec3]) -> Option<(Vec3, [Vec3; 3])> {
    if points.is_empty() {
        return None;
    }
    let n = points.len() as f64;
    let c = scale(points.iter().fold([0.0; 3], |a, &p| add(a, p)), 1.0 / n);
    let mut cov = [[0.0; 3]; 3];
    for &p in points {
        let d = sub(p, c);
        for i in 0..3 {
            for j in 0..3 {
                cov[i][j] += d[i] * d[j] / n;
            }
        }
    }
    let (_, vecs) = jacobi_eigen(cov);
    Some((
        c,
        [
            canon_axis(vecs[0]),
            canon_axis(vecs[1]),
            canon_axis(vecs[2]),
        ],
    ))
}

/// Orthonormal right-handed axes from approximate ones (Gram-Schmidt), or
/// the world axes when degenerate.
fn orthonormal(a: [Vec3; 3]) -> [Vec3; 3] {
    let x = unit(a[0]);
    let y = unit(sub(a[1], scale(x, dot(a[1], x))));
    let z = cross(x, y);
    if norm(z) < 0.5 {
        return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    }
    [x, y, z]
}

const PERMS: [[usize; 3]; 6] = [
    [0, 1, 2],
    [0, 2, 1],
    [1, 0, 2],
    [1, 2, 0],
    [2, 0, 1],
    [2, 1, 0],
];

fn frame_maps(sc: Vec3, sa: [Vec3; 3], dc: Vec3, da: [Vec3; 3], mirrored: bool) -> Vec<Guess> {
    let sa = orthonormal(sa);
    let da = orthonormal(da);
    let mut out = Vec::new();
    for perm in PERMS {
        for signs in 0..8u32 {
            let mut r = [[0.0; 3]; 3];
            for (i, &pi) in perm.iter().enumerate() {
                let s = if signs & (1 << i) != 0 { -1.0 } else { 1.0 };
                for row in 0..3 {
                    for col in 0..3 {
                        r[row][col] += s * da[pi][row] * sa[i][col];
                    }
                }
            }
            if det3(&r) > 0.0 {
                let t = sub(dc, mat_vec(&r, sc));
                out.push(Guess {
                    pose: Pose {
                        rotation: r,
                        translation: t,
                    },
                    mirrored,
                });
            }
        }
    }
    out
}

/// Initial guesses from principal frames: the 24 proper rotations taking the
/// source's axes onto the target's (axis permutations and signs), centre
/// onto centre; then the 24 for the source mirrored by [`mirror_x`].
pub fn inertia_guesses(
    src_center: Vec3,
    src_axes: [Vec3; 3],
    dst_center: Vec3,
    dst_axes: [Vec3; 3],
) -> Vec<Guess> {
    let mut v = frame_maps(src_center, src_axes, dst_center, dst_axes, false);
    let m_axes = [
        mirror_x(src_axes[0]),
        mirror_x(src_axes[1]),
        mirror_x(src_axes[2]),
    ];
    v.extend(frame_maps(
        mirror_x(src_center),
        m_axes,
        dst_center,
        dst_axes,
        true,
    ));
    v
}

#[derive(Debug, Clone, PartialEq)]
pub struct AlignOptions {
    /// Source points (evenly picked) per guess in the coarse phase.
    pub coarse_points: usize,
    pub coarse_iterations: usize,
    /// Source points for the refinement and the reported residuals.
    pub fine_points: usize,
    pub fine_iterations: usize,
    /// A mirrored fit is flagged when the best proper RMS exceeds twice the
    /// mirrored RMS plus this, mm.
    pub mirror_noise: f64,
}

impl Default for AlignOptions {
    fn default() -> Self {
        AlignOptions {
            coarse_points: 200,
            coarse_iterations: 15,
            fine_points: 4000,
            fine_iterations: 40,
            mirror_noise: 1e-4,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AlignResult {
    /// The best proper fit.
    pub pose: Pose,
    pub frame: Frame,
    pub translation: Vec3,
    /// Residuals of `pose` over the fine points, mm.
    pub rms: f64,
    pub max: f64,
    /// Index into the caller's guesses of the start that won (the proper
    /// one, or the mirrored one when `mirrored`); `None` for the built-in
    /// identity start.
    pub guess: Option<usize>,
    pub points: usize,
    /// The source is a mirror image of the target: the best map has
    /// determinant -1. Never apply `pose` then.
    pub mirrored: bool,
    /// Determinant of the best map (+1, or -1 when `mirrored`).
    pub det: f64,
    /// Best fit of the mirrored source (pose applies to `mirror_x(p)`).
    pub mirrored_pose: Option<Pose>,
    pub mirrored_rms: Option<f64>,
}

/// Fit a rigid pose taking `source` onto the surface in `target`, from each
/// of `guesses` (identity is always tried first, proper and mirrored).
pub fn fit_rigid(
    source: &[Vec3],
    target: &Bvh,
    guesses: &[Guess],
    opts: &AlignOptions,
) -> Result<AlignResult, String> {
    if target.is_empty() {
        return Err("cannot align onto an empty mesh".into());
    }
    let source: Vec<Vec3> = source
        .iter()
        .copied()
        .filter(|p| p.iter().all(|c| c.is_finite()))
        .collect();
    if source.len() < 3 {
        return Err("alignment needs at least three source points".into());
    }
    let mut all = vec![
        Guess::proper(Pose::identity()),
        Guess {
            pose: Pose::identity(),
            mirrored: true,
        },
    ];
    all.extend(guesses.iter().copied().filter(|g| g.pose.is_finite()));
    let coarse = pick(&source, opts.coarse_points.max(3));
    let fine = pick(&source, opts.fine_points.max(3));
    let mirror = |v: &[Vec3]| v.iter().map(|&p| mirror_x(p)).collect::<Vec<_>>();
    let coarse_m = mirror(&coarse);
    let fine_m = mirror(&fine);

    // Coarse: point-to-point from every guess.
    let mut best: [Option<(f64, usize, Pose)>; 2] = [None, None];
    for (gi, g) in all.iter().enumerate() {
        let pts = if g.mirrored { &coarse_m } else { &coarse };
        let (rms, pose) = icp(pts, target, g.pose, opts.coarse_iterations, false);
        let slot = &mut best[usize::from(g.mirrored)];
        if slot.as_ref().is_none_or(|(r, _, _)| rms < *r) {
            *slot = Some((rms, gi, pose));
        }
    }
    let (_, proper_gi, proper_start) = best[0].ok_or("no proper guess")?;
    // Fine: a few point-to-point steps, then point-to-plane.
    let refine = |pts: &[Vec3], start: Pose| {
        let (_, p) = icp(pts, target, start, 10, false);
        let (_, p) = icp(pts, target, p, opts.fine_iterations, true);
        p
    };
    let pose = refine(&fine, proper_start);
    let (rms, max) = residuals(&fine, target, &pose);
    let (mirrored_pose, mirrored_rms) = match best[1] {
        Some((_, _, start)) => {
            let p = refine(&fine_m, start);
            let (r, _) = residuals(&fine_m, target, &p);
            (Some(p), Some(r))
        }
        None => (None, None),
    };
    let mirrored = mirrored_rms.is_some_and(|m| rms > 2.0 * m + opts.mirror_noise);
    let gi = if mirrored {
        best[1].map_or(proper_gi, |b| b.1)
    } else {
        proper_gi
    };
    Ok(AlignResult {
        pose,
        frame: pose.frame(),
        translation: pose.translation,
        rms,
        max,
        guess: gi.checked_sub(2),
        points: fine.len(),
        mirrored,
        det: if mirrored { -1.0 } else { 1.0 },
        mirrored_pose,
        mirrored_rms,
    })
}

/// `k` evenly spread points (all when there are fewer), in source order.
fn pick(src: &[Vec3], k: usize) -> Vec<Vec3> {
    if src.len() <= k {
        return src.to_vec();
    }
    (0..k)
        .map(|i| src[((i as u128 * src.len() as u128) / k as u128) as usize])
        .collect()
}

/// RMS and max distance of `pose(pts)` to the target.
pub fn residuals(pts: &[Vec3], target: &Bvh, pose: &Pose) -> (f64, f64) {
    let mut s = 0.0;
    let mut mx: f64 = 0.0;
    let mut n = 0usize;
    for &p in pts {
        if let Some(q) = target.nearest(pose.apply(p)) {
            s += q.distance * q.distance;
            mx = mx.max(q.distance);
            n += 1;
        }
    }
    if n == 0 {
        return (f64::INFINITY, f64::INFINITY);
    }
    ((s / n as f64).sqrt(), mx)
}

/// ICP from `start`; returns the best (rms, pose) seen.
fn icp(pts: &[Vec3], target: &Bvh, start: Pose, iterations: usize, plane: bool) -> (f64, Pose) {
    let mut pose = start;
    let mut best = (f64::INFINITY, start);
    let mut prev = f64::INFINITY;
    for _ in 0..=iterations {
        // Correspondences at the current pose.
        let mut xs = Vec::with_capacity(pts.len());
        let mut qs = Vec::with_capacity(pts.len());
        let mut ns = Vec::with_capacity(pts.len());
        let mut src = Vec::with_capacity(pts.len());
        let mut s2 = 0.0;
        for &p in pts {
            let x = pose.apply(p);
            let Some(n) = target.nearest(x) else { continue };
            s2 += n.distance * n.distance;
            let off = sub(x, n.point);
            let dir = if n.distance > 1e-12 {
                scale(off, 1.0 / n.distance)
            } else {
                n.normal
            };
            src.push(p);
            xs.push(x);
            qs.push(n.point);
            ns.push(dir);
        }
        if xs.len() < 3 {
            break;
        }
        let rms = (s2 / xs.len() as f64).sqrt();
        if rms < best.0 {
            best = (rms, pose);
        }
        if !rms.is_finite() || (prev - rms).abs() <= 1e-13 * (1.0 + rms) || rms < 1e-12 {
            break;
        }
        // Stop when a step made things clearly worse.
        if rms > best.0 * (1.0 + 1e-9) + 1e-12 && plane {
            break;
        }
        prev = rms;
        let next = if plane {
            plane_step(&xs, &qs, &ns).map(|d| d.compose(&pose))
        } else {
            horn(&src, &qs)
        };
        match next {
            Some(p) if p.is_finite() => pose = p,
            _ => break,
        }
    }
    best
}

/// Best rigid motion taking `src[i]` onto `dst[i]` (Horn 1987).
fn horn(src: &[Vec3], dst: &[Vec3]) -> Option<Pose> {
    let n = src.len().min(dst.len());
    if n == 0 {
        return None;
    }
    let inv = 1.0 / n as f64;
    let ps = scale(src[..n].iter().fold([0.0; 3], |a, &p| add(a, p)), inv);
    let qs = scale(dst[..n].iter().fold([0.0; 3], |a, &p| add(a, p)), inv);
    let mut s = [[0.0; 3]; 3];
    for i in 0..n {
        let a = sub(src[i], ps);
        let b = sub(dst[i], qs);
        for r in 0..3 {
            for c in 0..3 {
                s[r][c] += a[r] * b[c];
            }
        }
    }
    let [[sxx, sxy, sxz], [syx, syy, syz], [szx, szy, szz]] = s;
    let nm = [
        [sxx + syy + szz, syz - szy, szx - sxz, sxy - syx],
        [syz - szy, sxx - syy - szz, sxy + syx, szx + sxz],
        [szx - sxz, sxy + syx, -sxx + syy - szz, syz + szy],
        [sxy - syx, szx + sxz, syz + szy, -sxx - syy + szz],
    ];
    let (_, vecs) = jacobi_eigen(nm);
    let q = vecs[0];
    let len = (q.iter().map(|v| v * v).sum::<f64>()).sqrt();
    if !(len > 0.0) {
        return None;
    }
    let [w, x, y, z] = [q[0] / len, q[1] / len, q[2] / len, q[3] / len];
    let r = [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - w * z),
            2.0 * (x * z + w * y),
        ],
        [
            2.0 * (x * y + w * z),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - w * x),
        ],
        [
            2.0 * (x * z - w * y),
            2.0 * (y * z + w * x),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ];
    Some(Pose {
        rotation: r,
        translation: sub(qs, mat_vec(&r, ps)),
    })
}

/// Rotation matrix for the rotation vector `w` (Rodrigues).
fn rodrigues(w: Vec3) -> Mat3 {
    let th = norm(w);
    if th < 1e-300 {
        return Pose::identity().rotation;
    }
    let k = scale(w, 1.0 / th);
    let (s, c) = th.sin_cos();
    let v = 1.0 - c;
    [
        [
            c + k[0] * k[0] * v,
            k[0] * k[1] * v - k[2] * s,
            k[0] * k[2] * v + k[1] * s,
        ],
        [
            k[1] * k[0] * v + k[2] * s,
            c + k[1] * k[1] * v,
            k[1] * k[2] * v - k[0] * s,
        ],
        [
            k[2] * k[0] * v - k[1] * s,
            k[2] * k[1] * v + k[0] * s,
            c + k[2] * k[2] * v,
        ],
    ]
}

/// One damped Gauss-Newton point-to-plane step: the small motion (about the
/// current points' centroid) that best moves each `x` onto the plane
/// through `q` with normal `n`.
fn plane_step(xs: &[Vec3], qs: &[Vec3], ns: &[Vec3]) -> Option<Pose> {
    let n = xs.len();
    let c = scale(xs.iter().fold([0.0; 3], |a, &p| add(a, p)), 1.0 / n as f64);
    let mut ata = [[0.0; 6]; 6];
    let mut atb = [0.0; 6];
    for i in 0..n {
        let r = sub(xs[i], c);
        let a = cross(r, ns[i]);
        let row = [a[0], a[1], a[2], ns[i][0], ns[i][1], ns[i][2]];
        let e = dot(sub(xs[i], qs[i]), ns[i]);
        for j in 0..6 {
            atb[j] -= row[j] * e;
            for k in 0..6 {
                ata[j][k] += row[j] * row[k];
            }
        }
    }
    let tr: f64 = (0..6).map(|i| ata[i][i]).sum();
    let lambda = 1e-12 * tr / 6.0 + 1e-300;
    for (i, row) in ata.iter_mut().enumerate() {
        row[i] += lambda;
    }
    let x = solve6(ata, atb)?;
    let r = rodrigues([x[0], x[1], x[2]]);
    // p -> r (p - c) + c + tau
    let t = add(sub(c, mat_vec(&r, c)), [x[3], x[4], x[5]]);
    Some(Pose {
        rotation: r,
        translation: t,
    })
}

/// Gaussian elimination with partial pivoting.
fn solve6(mut a: [[f64; 6]; 6], mut b: [f64; 6]) -> Option<[f64; 6]> {
    for col in 0..6 {
        let piv = (col..6)
            .max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs()).then(j.cmp(&i)))?;
        if !(a[piv][col].abs() > 1e-300) {
            return None;
        }
        a.swap(col, piv);
        b.swap(col, piv);
        for r in col + 1..6 {
            let f = a[r][col] / a[col][col];
            for k in col..6 {
                a[r][k] -= f * a[col][k];
            }
            b[r] -= f * b[col];
        }
    }
    let mut x = [0.0; 6];
    for r in (0..6).rev() {
        let s: f64 = (r + 1..6).map(|k| a[r][k] * x[k]).sum();
        x[r] = (b[r] - s) / a[r][r];
    }
    x.iter().all(|v| v.is_finite()).then_some(x)
}

/// Angle steps (degrees) and offset steps (mm) tried by [`snap_pose`],
/// roundest first.
pub const ANGLE_STEPS: [f64; 3] = [15.0, 1.0, 0.1];
pub const OFFSET_STEPS: [f64; 3] = [0.5, 0.1, 0.01];

#[derive(Debug, Clone, PartialEq)]
pub struct Snapped {
    pub pose: Pose,
    pub frame: Frame,
    pub translation: Vec3,
    /// The evaluator's residual for `pose`.
    pub residual: f64,
    /// The steps used, or `None` when nothing round was within the noise
    /// (the pose is then the unsnapped one).
    pub angle_step: Option<f64>,
    pub offset_step: Option<f64>,
}

fn round_to(v: f64, step: f64) -> f64 {
    let r = (v / step).round() * step;
    let r = (r * 1e6).round() / 1e6;
    if r == 0.0 { 0.0 } else { r }
}

/// Round a pose to the roundest angles (15°, 1°, 0.1°) and offsets (0.5,
/// 0.1, 0.01 mm) whose residual (from the caller's evaluator, for example
/// the RMS distance of the fit's points) is at most `noise`. Candidates are
/// tried coarse angle and offset first: by the sum of the two step levels,
/// then the angle level, both Euler solutions of the rotation. Falls back
/// to the unsnapped pose.
pub fn snap_pose(pose: &Pose, noise: f64, residual: impl Fn(&Pose) -> f64) -> Snapped {
    let (e1, e2) = Frame::from_matrix_both(&pose.rotation);
    let mut order: Vec<(usize, usize)> = Vec::new();
    for a in 0..ANGLE_STEPS.len() {
        for o in 0..OFFSET_STEPS.len() {
            order.push((a, o));
        }
    }
    order.sort_by_key(|&(a, o)| (a + o, a));
    for (a, o) in order {
        let (sa, so) = (ANGLE_STEPS[a], OFFSET_STEPS[o]);
        let t = [
            round_to(pose.translation[0], so),
            round_to(pose.translation[1], so),
            round_to(pose.translation[2], so),
        ];
        let mut tried: Vec<Frame> = Vec::new();
        for e in [e1, e2] {
            let f = Frame {
                rx: round_to(e.rx, sa),
                ry: round_to(e.ry, sa),
                rz: round_to(e.rz, sa),
            };
            if tried.contains(&f) {
                continue;
            }
            tried.push(f);
            let p = Pose::from_frame(f, t);
            let r = residual(&p);
            if r <= noise {
                return Snapped {
                    pose: p,
                    frame: f,
                    translation: t,
                    residual: r,
                    angle_step: Some(sa),
                    offset_step: Some(so),
                };
            }
        }
    }
    Snapped {
        pose: *pose,
        frame: e1,
        translation: pose.translation,
        residual: residual(pose),
        angle_step: None,
        offset_step: None,
    }
}

impl AlignResult {
    pub fn render_text(&self) -> String {
        let mut out = String::new();
        if self.mirrored {
            out.push_str(&format!(
                "MIRRORED  the reference is a mirror image of the model (best fit has determinant -1, rms {} vs {} for the best rotation); not applied\n",
                f3(self.mirrored_rms.unwrap_or(f64::NAN)),
                f3(self.rms)
            ));
            return out;
        }
        out.push_str(&format!(
            "rotate {}  move {}  rms {}  max {}  ({} points)\n",
            self.frame,
            v3c(self.translation),
            f3(self.rms),
            f3(self.max),
            self.points
        ));
        out
    }

    pub fn to_json(&self) -> Json {
        let fr = |f: Frame| Json::Arr(vec![Json::num(f.rx), Json::num(f.ry), Json::num(f.rz)]);
        Json::obj(vec![
            ("mirrored", Json::Bool(self.mirrored)),
            ("det", Json::Int(if self.mirrored { -1 } else { 1 })),
            ("rotate", fr(self.frame)),
            ("move", Json::vec3(self.translation)),
            ("rms", Json::Num(self.rms, 6)),
            ("max", Json::Num(self.max, 6)),
            ("points", Json::int(self.points)),
            ("guess", Json::opt(self.guess.map(Json::int))),
            (
                "mirrored_rms",
                Json::opt(self.mirrored_rms.map(|v| Json::Num(v, 6))),
            ),
        ])
    }
}

impl Snapped {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            (
                "rotate",
                Json::Arr(vec![
                    Json::num(self.frame.rx),
                    Json::num(self.frame.ry),
                    Json::num(self.frame.rz),
                ]),
            ),
            ("move", Json::vec3(self.translation)),
            ("residual", Json::Num(self.residual, 6)),
            ("angle_step", Json::opt(self.angle_step.map(Json::num))),
            ("offset_step", Json::opt(self.offset_step.map(Json::num))),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meshutil::step_l;
    use crate::sample::sample_surface;

    fn setup(frame: Frame, t: Vec3, mirror: bool) -> (Vec<Vec3>, Bvh, Vec<Guess>, Pose) {
        let src_mesh = step_l();
        let pose = Pose::from_frame(frame, t);
        let target = src_mesh.map_positions(|p| {
            let q = pose.apply(p);
            if mirror { mirror_x(q) } else { q }
        });
        let bvh = Bvh::new(&target).unwrap();
        let src: Vec<Vec3> = sample_surface(&src_mesh, 3000)
            .unwrap()
            .samples
            .iter()
            .map(|s| s.point)
            .collect();
        let dst: Vec<Vec3> = sample_surface(&target, 3000)
            .unwrap()
            .samples
            .iter()
            .map(|s| s.point)
            .collect();
        let (sc, sa) = point_frame(&src).unwrap();
        let (dc, da) = point_frame(&dst).unwrap();
        (src, bvh, inertia_guesses(sc, sa, dc, da), pose)
    }

    #[test]
    fn jacobi_reconstructs() {
        let a = [[4.0, 1.0, 2.0], [1.0, 3.0, 0.5], [2.0, 0.5, 6.0]];
        let (vals, vecs) = jacobi_eigen(a);
        assert!(vals[0] >= vals[1] && vals[1] >= vals[2]);
        for k in 0..3 {
            let av = mat_vec(&a, vecs[k]);
            for i in 0..3 {
                assert!((av[i] - vals[k] * vecs[k][i]).abs() < 1e-12);
            }
        }
    }

    #[test]
    fn guesses_are_24_proper_each() {
        let g = inertia_guesses(
            [1.0, 2.0, 3.0],
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            [0.0; 3],
            [[0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        );
        assert_eq!(g.len(), 48);
        assert_eq!(g.iter().filter(|g| g.mirrored).count(), 24);
        assert!(g.iter().all(|g| (g.pose.determinant() - 1.0).abs() < 1e-12));
    }

    #[test]
    fn recovers_a_rotation_and_snaps_it() {
        let truth = Frame {
            rx: 12.345,
            ry: -33.21,
            rz: 101.7,
        };
        let t = [3.2, -1.5, 7.25];
        let (src, bvh, guesses, _) = setup(truth, t, false);
        let r = fit_rigid(&src, &bvh, &guesses, &AlignOptions::default()).unwrap();
        assert!(!r.mirrored, "{}", r.render_text());
        let ang = truth.angle_to(&r.frame).to_degrees();
        assert!(ang < 1e-3, "angle error {ang}: {:?}", r.frame);
        for k in 0..3 {
            assert!(
                (r.translation[k] - t[k]).abs() < 1e-4,
                "{:?}",
                r.translation
            );
        }
        assert!(r.rms < 1e-6, "{}", r.rms);

        // Round truth: snapping lands on it exactly.
        let truth = Frame {
            rx: 30.0,
            ry: -15.0,
            rz: 45.0,
        };
        let t = [10.0, -2.5, 0.5];
        let (src, bvh, guesses, _) = setup(truth, t, false);
        let r = fit_rigid(&src, &bvh, &guesses, &AlignOptions::default()).unwrap();
        let pts = pick(&src, 500);
        let s = snap_pose(&r.pose, r.rms + 1e-4, |p| residuals(&pts, &bvh, p).0);
        assert_eq!(s.frame, truth);
        assert_eq!(s.translation, t);
        assert_eq!(s.angle_step, Some(15.0));
        assert_eq!(s.offset_step, Some(0.5));
        assert!(s.residual < 1e-9);
        assert_eq!(s.frame.to_string(), "30,-15,45");
    }

    #[test]
    fn snap_keeps_fine_values_when_coarse_ones_are_off() {
        let truth = Frame {
            rx: 30.0,
            ry: 0.0,
            rz: 7.0,
        };
        let t = [1.23, 0.0, 0.0];
        let (src, bvh, guesses, _) = setup(truth, t, false);
        let r = fit_rigid(&src, &bvh, &guesses, &AlignOptions::default()).unwrap();
        let pts = pick(&src, 500);
        let s = snap_pose(&r.pose, r.rms + 1e-4, |p| residuals(&pts, &bvh, p).0);
        assert_eq!(s.frame, truth);
        assert_eq!(s.translation, t);
        assert_eq!(s.angle_step, Some(1.0));
        assert_eq!(s.offset_step, Some(0.01));
    }

    #[test]
    fn flags_a_mirrored_model() {
        let truth = Frame {
            rx: 0.0,
            ry: 20.0,
            rz: -60.0,
        };
        let (src, bvh, guesses, _) = setup(truth, [5.0, 0.0, 1.0], true);
        let r = fit_rigid(&src, &bvh, &guesses, &AlignOptions::default()).unwrap();
        assert!(r.mirrored, "rms {} mirrored {:?}", r.rms, r.mirrored_rms);
        assert_eq!(r.det, -1.0);
        assert!(r.mirrored_rms.unwrap() < 1e-6);
        assert!(r.render_text().starts_with("MIRRORED"));
    }

    #[test]
    fn deterministic() {
        let truth = Frame {
            rx: 5.0,
            ry: 6.0,
            rz: 7.0,
        };
        let (src, bvh, guesses, _) = setup(truth, [1.0, 2.0, 3.0], false);
        let a = fit_rigid(&src, &bvh, &guesses, &AlignOptions::default()).unwrap();
        let b = fit_rigid(&src, &bvh, &guesses, &AlignOptions::default()).unwrap();
        assert_eq!(a.to_json().render(), b.to_json().render());
        assert_eq!(a, b);
    }

    #[test]
    fn errors_not_panics() {
        let bvh = Bvh::new(&step_l()).unwrap();
        assert!(fit_rigid(&[], &bvh, &[], &AlignOptions::default()).is_err());
        let e = Bvh::new(&crate::mesh::Mesh::new(vec![], vec![], vec![]).unwrap()).unwrap();
        assert!(fit_rigid(&[[0.0; 3]; 5], &e, &[], &AlignOptions::default()).is_err());
    }
}
