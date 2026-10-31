//! Frame proposal (concept section 3.3 point 3): candidate frames from the
//! dominant cylinder axes and plane normals, scored by the share of planar
//! area and of planar faces that become axis-aligned, and of axial area
//! whose axis does (benchmark phase 3 (b)).

use crate::fmt::{Json, f3, v3c};
use crate::types::{Face, Frame, Surface, Vec3};
use crate::vec::{Mat3, canon_axis, cross, dot, mat_mul, mat_vec, norm, scale, sub, unit};

/// Normals count as axis-aligned within this angle (radians).
pub const SQUARE_TOL: f64 = 1e-3;
/// Euler angles are rounded to 0.1 degree when that costs less than this
/// (radians).
pub const ROUND_TOL: f64 = 1e-4;
/// At most this many candidates are returned.
pub const MAX_CANDIDATES: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FrameSource {
    /// A dominant cylinder (or cone, torus) axis is mapped to z.
    Axis,
    /// A dominant plane normal.
    Plane,
    /// The frame the faces are already in.
    Identity,
}

impl FrameSource {
    pub fn name(self) -> &'static str {
        match self {
            FrameSource::Axis => "axis",
            FrameSource::Plane => "plane",
            FrameSource::Identity => "identity",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct FrameCandidate {
    /// The `rotate by:` that takes the file into the frame.
    pub frame: Frame,
    /// 0..=1: the share of planar area and of planar faces whose normals
    /// are axis-aligned after the frame (within 1e-3 rad), and of axial
    /// area whose axis is, weighted by [`SCORE_WEIGHTS`].
    pub score: f64,
    pub planes_square: usize,
    pub planes_total: usize,
    pub source: FrameSource,
    /// Which surface drove the candidate and how many planes square up.
    pub evidence: String,
}

struct Dir {
    v: Vec3,
    weight: f64,
    axis: bool,
    desc: String,
}

fn parallel(a: Vec3, b: Vec3) -> bool {
    norm(cross(a, b)) < SQUARE_TOL
}

fn perpendicular(a: Vec3, b: Vec3) -> bool {
    dot(a, b).abs() < SQUARE_TOL
}

fn axis_of(s: &Surface) -> Option<(Vec3, String)> {
    let conv = |c: bool| if c { "concave" } else { "convex" };
    match s {
        Surface::Cylinder {
            axis,
            radius,
            sweep,
            concave,
            ..
        } => Some((
            *axis,
            format!(
                "{} cylinder R{}, {}deg",
                conv(*concave),
                f3(*radius),
                (sweep.to_degrees()).round()
            ),
        )),
        Surface::Cone {
            axis,
            half_angle,
            concave,
            ..
        } => Some((
            *axis,
            format!("{} cone {}deg", conv(*concave), f3(half_angle.to_degrees())),
        )),
        Surface::Torus {
            axis,
            major,
            minor,
            concave,
            ..
        } => Some((
            *axis,
            format!("{} torus R{} r{}", conv(*concave), f3(*major), f3(*minor)),
        )),
        _ => None,
    }
}

/// Cluster undirected directions greedily by area (largest first).
fn directions(faces: &[Face], name: &dyn Fn(u32) -> String) -> Vec<Dir> {
    struct Item {
        v: Vec3,
        area: f64,
        desc: String,
        index: u32,
        axis: bool,
    }
    let mut items: Vec<Item> = Vec::new();
    for f in faces {
        if !f.area.is_finite() || f.area <= 0.0 {
            continue;
        }
        match &f.surface {
            Surface::Plane { normal, .. } => {
                let v = canon_axis(*normal);
                if norm(v) > 0.5 {
                    items.push(Item {
                        v,
                        area: f.area,
                        desc: "plane".into(),
                        index: f.index,
                        axis: false,
                    });
                }
            }
            s => {
                if let Some((a, desc)) = axis_of(s) {
                    let v = canon_axis(a);
                    if norm(v) > 0.5 {
                        items.push(Item {
                            v,
                            area: f.area,
                            desc,
                            index: f.index,
                            axis: true,
                        });
                    }
                }
            }
        }
    }
    items.sort_by(|a, b| b.area.total_cmp(&a.area).then(a.index.cmp(&b.index)));
    let mut dirs: Vec<Dir> = Vec::new();
    let mut best_area: Vec<f64> = Vec::new();
    for it in items {
        match dirs
            .iter()
            .position(|d| d.axis == it.axis && parallel(d.v, it.v))
        {
            Some(i) => dirs[i].weight += it.area,
            None => {
                best_area.push(it.area);
                let desc = if it.axis {
                    format!("{} on {}", it.desc, name(it.index))
                } else {
                    format!("plane normal {} on {}", v3c(it.v), name(it.index))
                };
                dirs.push(Dir {
                    v: it.v,
                    weight: it.area,
                    axis: it.axis,
                    desc,
                });
            }
        }
    }
    dirs.sort_by(|a, b| {
        b.weight
            .total_cmp(&a.weight)
            .then_with(|| a.v[0].total_cmp(&b.v[0]))
            .then_with(|| a.v[1].total_cmp(&b.v[1]))
            .then_with(|| a.v[2].total_cmp(&b.v[2]))
    });
    dirs
}

/// Rotation taking `p` to +z and (the projection of) `s` to +x; without `s`
/// the minimal rotation taking `p` to z.
fn base_rotation(p: Vec3, s: Option<Vec3>) -> Mat3 {
    let z = unit(p);
    if let Some(s) = s {
        let x = unit(sub(s, scale(z, dot(s, z))));
        if norm(x) > 0.5 {
            let y = cross(z, x);
            return [x, y, z];
        }
    }
    // Rodrigues: rotate p to z about p x z.
    let t = [0.0, 0.0, 1.0];
    let c = dot(z, t);
    let k = cross(z, t);
    let kn = norm(k);
    if kn < 1e-12 {
        return if c > 0.0 {
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        } else {
            [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]]
        };
    }
    let u = scale(k, 1.0 / kn);
    // |k| is the sine of the angle between p and z.
    let (sa, ca) = (kn, c);
    let ux = [[0.0, -u[2], u[1]], [u[2], 0.0, -u[0]], [-u[1], u[0], 0.0]];
    let mut r = [[0.0; 3]; 3];
    let uu = mat_mul(&ux, &ux);
    for i in 0..3 {
        for j in 0..3 {
            let id = if i == j { 1.0 } else { 0.0 };
            r[i][j] = id + sa * ux[i][j] + (1.0 - ca) * uu[i][j];
        }
    }
    r
}

/// The 24 proper rotations that permute the axes (signed permutation
/// matrices with determinant +1), in a fixed order.
fn cube_rotations() -> Vec<Mat3> {
    let perms = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    let mut out = Vec::new();
    for p in perms {
        for signs in 0..8u8 {
            let mut m = [[0.0; 3]; 3];
            for (row, &col) in p.iter().enumerate() {
                m[row][col] = if signs >> row & 1 == 1 { -1.0 } else { 1.0 };
            }
            let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
                - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
                + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
            if det > 0.0 {
                out.push(m);
            }
        }
    }
    out
}

/// Round Euler angles: 0.1 degree when that moves the rotation by less than
/// [`ROUND_TOL`], else three decimals.
fn round_frame(f: Frame) -> Frame {
    let r1 = |v: f64| {
        let r = (v * 10.0).round() / 10.0;
        if r == 0.0 { 0.0 } else { r }
    };
    let r3 = crate::fmt::r3;
    let tenth = Frame {
        rx: r1(f.rx),
        ry: r1(f.ry),
        rz: r1(f.rz),
    };
    if f.angle_to(&tenth) < ROUND_TOL {
        tenth
    } else {
        Frame {
            rx: r3(f.rx),
            ry: r3(f.ry),
            rz: r3(f.rz),
        }
    }
}

/// Best (smallest total angle) rounded Euler frame among `base` composed with
/// the allowed cube rotations. Returns the frame and its matrix.
fn best_frame(base: &Mat3, only_about_z: bool) -> Option<Frame> {
    let mut best: Option<(f64, Frame)> = None;
    for g in cube_rotations() {
        // an axis is undirected: it may land on +z or -z
        if only_about_z && (g[2][2].abs() - 1.0).abs() > 1e-9 {
            continue;
        }
        let m = mat_mul(&g, base);
        let (a, b) = Frame::from_matrix_both(&m);
        for f in [a, b] {
            let f = round_frame(f);
            let t = f.total_angle();
            if best.as_ref().is_none_or(|(bt, _)| t < *bt - 1e-9) {
                best = Some((t, f));
            }
        }
    }
    best.map(|(_, f)| f)
}

/// Weights of the score's parts: planar area share, planar count share,
/// and the share of axial (cylinder, cone, torus) area whose axis lands on
/// a frame axis. Without axial faces the last part is left out and the
/// first two share its weight.
pub const SCORE_WEIGHTS: [f64; 3] = [0.4, 0.4, 0.2];

fn is_square(n: Vec3) -> bool {
    let mut mags = [n[0].abs(), n[1].abs(), n[2].abs()];
    mags.sort_by(f64::total_cmp);
    (mags[0] * mags[0] + mags[1] * mags[1]).sqrt() <= SQUARE_TOL
}

/// Score and planar counts that become axis-aligned under `frame`. The
/// score blends the planar area share (big faces), the planar count share
/// (many small faces, such as pockets and slots, squared together) and the
/// axial area share (bores and fillets running along an axis); see
/// [`SCORE_WEIGHTS`].
fn score_frame(faces: &[Face], frame: &Frame) -> (f64, usize, usize) {
    let m = frame.matrix();
    let (mut total, mut square) = (0.0, 0.0);
    let (mut ax_total, mut ax_square) = (0.0, 0.0);
    let (mut nt, mut ns) = (0usize, 0usize);
    for f in faces {
        let a = if f.area.is_finite() && f.area > 0.0 {
            f.area
        } else {
            0.0
        };
        if let Surface::Plane { normal, .. } = &f.surface {
            let n = unit(mat_vec(&m, *normal));
            if norm(n) < 0.5 {
                continue;
            }
            total += a;
            nt += 1;
            if is_square(n) {
                square += a;
                ns += 1;
            }
        } else if let Some((axis, _)) = axis_of(&f.surface) {
            let n = unit(mat_vec(&m, axis));
            if norm(n) < 0.5 {
                continue;
            }
            ax_total += a;
            if is_square(n) {
                ax_square += a;
            }
        }
    }
    let area = if total > 0.0 { square / total } else { 0.0 };
    let count = if nt > 0 { ns as f64 / nt as f64 } else { 0.0 };
    let [wa, wc, wx] = SCORE_WEIGHTS;
    let score = if ax_total > 0.0 {
        wa * area + wc * count + wx * ax_square / ax_total
    } else {
        (wa * area + wc * count) / (wa + wc)
    };
    (score, ns, nt)
}

/// Propose frames for world-frame `faces`, best first (highest score, then
/// axis-driven before plane-driven, then smallest total angle, then evidence
/// text). Always contains the identity frame unless a better frame equals it.
pub fn propose_frames(faces: &[Face]) -> Vec<FrameCandidate> {
    propose_named(faces, &|i| format!("face {i}"))
}

/// [`propose_frames`] over the faces of several solids together; evidence
/// names faces as `<label> face <index>`.
pub fn propose_frames_solids(solids: &[crate::types::Solid]) -> Vec<FrameCandidate> {
    let mut faces = Vec::new();
    let mut starts: Vec<(u32, &str)> = Vec::new();
    for s in solids {
        let base = faces.len() as u32;
        starts.push((base, s.label.as_str()));
        faces.extend(s.faces.iter().enumerate().map(|(i, f)| {
            let mut f = f.clone();
            f.index = base + i as u32;
            f.neighbours.clear();
            f
        }));
    }
    let name = |i: u32| {
        let k = starts.partition_point(|(b, _)| *b <= i).saturating_sub(1);
        match starts.get(k) {
            Some((b, label)) => {
                let local = solids
                    .get(k)
                    .and_then(|s| s.faces.get((i - b) as usize))
                    .map(|f| f.index)
                    .unwrap_or(i - b);
                if solids.len() == 1 {
                    format!("face {local}")
                } else {
                    format!("{label} face {local}")
                }
            }
            None => format!("face {i}"),
        }
    };
    propose_named(&faces, &name)
}

fn propose_named(faces: &[Face], name: &dyn Fn(u32) -> String) -> Vec<FrameCandidate> {
    let dirs = directions(faces, name);
    let axis_dirs: Vec<&Dir> = dirs.iter().filter(|d| d.axis).take(6).collect();
    let plane_dirs: Vec<&Dir> = dirs.iter().filter(|d| !d.axis).take(6).collect();
    let mut cands: Vec<FrameCandidate> = Vec::new();
    let push = |cands: &mut Vec<FrameCandidate>, frame: Frame, source, what: String| {
        if cands.iter().any(|c| c.frame.angle_to(&frame) < 1e-7) {
            return;
        }
        let (score, ns, nt) = score_frame(faces, &frame);
        let evidence = if what.is_empty() {
            format!("{ns} of {nt} planes square")
        } else {
            format!("{what}; {ns} of {nt} planes square after it")
        };
        cands.push(FrameCandidate {
            frame,
            score,
            planes_square: ns,
            planes_total: nt,
            source,
            evidence,
        });
    };
    for (list, source) in [
        (&axis_dirs, FrameSource::Axis),
        (&plane_dirs, FrameSource::Plane),
    ] {
        for d in list.iter() {
            // Second direction: the heaviest perpendicular one, else the
            // heaviest non-parallel one.
            let others = dirs.iter().filter(|o| !parallel(o.v, d.v));
            let second = others
                .clone()
                .find(|o| perpendicular(o.v, d.v))
                .or_else(|| others.clone().next())
                .map(|o| o.v);
            let base = base_rotation(d.v, second);
            let only_z = source == FrameSource::Axis;
            if let Some(frame) = best_frame(&base, only_z) {
                let to = mat_vec(&frame.matrix(), d.v);
                let what = format!("{}; axis {} -> {}", d.desc, v3c(d.v), axis_name(to));
                push(&mut cands, frame, source, what);
            }
        }
    }
    push(
        &mut cands,
        Frame::identity(),
        FrameSource::Identity,
        "faces as given".into(),
    );
    cands.sort_by(|a, b| {
        ((b.score * 1e9).round() as i64)
            .cmp(&((a.score * 1e9).round() as i64))
            .then(a.source.cmp(&b.source))
            .then_with(|| {
                ((a.frame.total_angle() * 1e6).round() as i64)
                    .cmp(&((b.frame.total_angle() * 1e6).round() as i64))
            })
            .then_with(|| a.evidence.cmp(&b.evidence))
    });
    cands.truncate(MAX_CANDIDATES);
    cands
}

fn axis_name(v: Vec3) -> &'static str {
    let u = unit(v);
    let mut best = 0;
    for i in 1..3 {
        if u[i].abs() > u[best].abs() {
            best = i;
        }
    }
    match (best, u[best] < 0.0) {
        (0, false) => "x",
        (0, true) => "-x",
        (1, false) => "y",
        (1, true) => "-y",
        (_, false) => "z",
        (_, true) => "-z",
    }
}

/// Text block close to the concept's `frame auto:` line, one per candidate
/// (the first marked as the choice).
pub fn render_text(cands: &[FrameCandidate]) -> String {
    let mut out = String::new();
    for (i, c) in cands.iter().enumerate() {
        let lead = if i == 0 {
            "frame auto:"
        } else {
            "  candidate:"
        };
        out.push_str(&format!(
            "{lead} rotate ({}deg, {}deg, {}deg)  [{}; score {}]\n",
            c.frame.rx_text(),
            c.frame.ry_text(),
            c.frame.rz_text(),
            c.evidence,
            f3(c.score),
        ));
    }
    out
}

impl Frame {
    fn rx_text(&self) -> String {
        trim_num(self.rx)
    }
    fn ry_text(&self) -> String {
        trim_num(self.ry)
    }
    fn rz_text(&self) -> String {
        trim_num(self.rz)
    }
}

fn trim_num(v: f64) -> String {
    let s = f3(v);
    let s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    if s.is_empty() || s == "-0" {
        "0".into()
    } else {
        s
    }
}

pub fn to_json(cands: &[FrameCandidate]) -> Json {
    Json::Arr(
        cands
            .iter()
            .map(|c| {
                Json::obj(vec![
                    (
                        "frame",
                        Json::Arr(vec![
                            Json::num(c.frame.rx),
                            Json::num(c.frame.ry),
                            Json::num(c.frame.rz),
                        ]),
                    ),
                    ("rotate", Json::str(c.frame.to_string())),
                    ("score", Json::Num(c.score, 6)),
                    ("planes_square", Json::int(c.planes_square)),
                    ("planes_total", Json::int(c.planes_total)),
                    ("source", Json::str(c.source.name())),
                    ("evidence", Json::str(c.evidence.clone())),
                ])
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;

    fn check_square(s: &crate::types::Solid, f: Frame) {
        let (score, n, t) = score_frame(&s.faces, &f);
        assert_eq!((n, t), (6, 6), "{f:?}");
        assert!((score - 1.0).abs() < 1e-12);
    }

    #[test]
    fn rotated_box_is_squared_up() {
        let base = box_solid("b", [-5.0, -10.0, -15.0], [5.0, 10.0, 15.0]);
        for rot in [
            Frame {
                rx: 0.0,
                ry: -30.0,
                rz: 0.0,
            },
            Frame {
                rx: 10.0,
                ry: 20.0,
                rz: 30.0,
            },
            Frame {
                rx: 0.0,
                ry: 0.0,
                rz: 45.0,
            },
        ] {
            let s = rotate_solid(&base, rot);
            let c = propose_frames(&s.faces);
            assert!(!c.is_empty());
            assert!((c[0].score - 1.0).abs() < 1e-12, "{rot:?}: {:?}", c[0]);
            check_square(&s, c[0].frame);
            assert_eq!((c[0].planes_square, c[0].planes_total), (6, 6));
        }
    }

    #[test]
    fn simple_tilt_gives_inverse_angle() {
        let base = box_solid("b", [-5.0, -10.0, -15.0], [5.0, 10.0, 15.0]);
        let s = rotate_solid(
            &base,
            Frame {
                rx: 0.0,
                ry: -30.0,
                rz: 0.0,
            },
        );
        let c = propose_frames(&s.faces);
        assert_eq!(
            c[0].frame,
            Frame {
                rx: 0.0,
                ry: 30.0,
                rz: 0.0
            }
        );
        assert_eq!(c[0].frame.to_string(), "0,30,0");
    }

    #[test]
    fn aligned_box_keeps_identity() {
        let s = box_solid("b", [0.0; 3], [1.0, 2.0, 3.0]);
        let c = propose_frames(&s.faces);
        assert_eq!(c[0].frame, Frame::identity());
        assert!((c[0].score - 1.0).abs() < 1e-12);
    }

    #[test]
    fn cylinder_axis_goes_to_z() {
        // A tilted bore (axis along x) plus a box: the cylinder candidate
        // maps x to z.
        let mut s = box_solid("b", [0.0; 3], [10.0, 10.0, 10.0]);
        s.faces.push(Face {
            index: 20,
            surface: Surface::Cylinder {
                origin: [0.0, 5.0, 5.0],
                axis: [1.0, 0.0, 0.0],
                radius: 2.0,
                sweep: std::f64::consts::PI,
                concave: true,
            },
            area: 500.0,
            centroid: [5.0, 5.0, 5.0],
            bbox: ([0.0, 3.0, 3.0], [10.0, 7.0, 7.0]),
            neighbours: vec![],
        });
        let c = propose_frames(&s.faces);
        assert_eq!(c[0].source, FrameSource::Axis);
        let z = c[0].frame.apply([1.0, 0.0, 0.0]);
        assert!((z[2].abs() - 1.0).abs() < 1e-9, "{z:?}");
        assert!((c[0].score - 1.0).abs() < 1e-12);
        assert!(
            c[0].evidence.contains("concave cylinder R2.000, 180deg"),
            "{}",
            c[0].evidence
        );
    }

    #[test]
    fn a_tilted_bore_takes_the_smallest_turn() {
        // A box with a bore along z, turned by -30deg about y: the bore's
        // axis (undirected) may land on -z, so the smallest turn is 30deg
        // rather than 210deg.
        let mut base = box_solid("b", [-15.0, -10.0, -5.0], [15.0, 10.0, 5.0]);
        base.faces.push(Face {
            index: 6,
            surface: Surface::Cylinder {
                origin: [0.0, 0.0, 0.0],
                axis: [0.0, 0.0, -1.0],
                radius: 1.7,
                sweep: std::f64::consts::TAU,
                concave: true,
            },
            area: 100.0,
            centroid: [0.0, 0.0, 0.0],
            bbox: ([-1.7, -1.7, -5.0], [1.7, 1.7, 5.0]),
            neighbours: vec![],
        });
        let s = rotate_solid(
            &base,
            Frame {
                rx: 0.0,
                ry: -30.0,
                rz: 0.0,
            },
        );
        let c = propose_frames(&s.faces);
        assert_eq!(c[0].frame.to_string(), "0,30,0", "{:?}", c[0]);
    }

    #[test]
    fn many_small_square_faces_beat_one_big_one() {
        // The light mount's case (benchmark phase 3 (b)): one big face is
        // square as given, but a bore and ten small faces (pockets, slots)
        // are square only in the frame turned by 30deg about y. Area alone
        // picked the file's frame; the blend picks the bore's.
        let tilt = Frame {
            rx: 0.0,
            ry: -30.0,
            rz: 0.0,
        };
        let plane = |index: u32, normal: Vec3, area: f64| Face {
            index,
            surface: Surface::Plane {
                origin: [0.0; 3],
                normal,
            },
            area,
            centroid: [0.0; 3],
            bbox: ([0.0; 3], [1.0; 3]),
            neighbours: vec![],
        };
        let mut faces = vec![plane(0, [0.0, 0.0, 1.0], 1000.0)];
        let axes = [
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
            [0.0, 1.0, 0.0],
        ];
        for i in 0..10u32 {
            let n = tilt.apply(axes[i as usize % axes.len()]);
            faces.push(plane(1 + i, n, 50.0));
        }
        faces.push(Face {
            index: 11,
            surface: Surface::Cylinder {
                origin: [0.0; 3],
                axis: tilt.apply([0.0, 0.0, 1.0]),
                radius: 6.75,
                sweep: std::f64::consts::PI,
                concave: true,
            },
            area: 200.0,
            centroid: [0.0; 3],
            bbox: ([0.0; 3], [1.0; 3]),
            neighbours: vec![],
        });
        let c = propose_frames(&faces);
        assert_eq!(c[0].frame.to_string(), "0,30,0", "{:?}", c);
        assert_eq!((c[0].planes_square, c[0].planes_total), (10, 11));
        let id = c.iter().find(|c| c.frame == Frame::identity()).unwrap();
        assert!(id.score < c[0].score);
        // the big face and the two faces along y are square as given:
        // planar area alone (1100 of 1500 mm2) prefers the file's frame
        assert_eq!(id.planes_square, 3);
    }

    #[test]
    fn rounding_uses_tenths_only_when_cheap() {
        let r = round_frame(Frame {
            rx: 0.0,
            ry: 29.99999,
            rz: 0.0,
        });
        assert_eq!(r.ry, 30.0);
        let r = round_frame(Frame {
            rx: 0.0,
            ry: 8.226,
            rz: 0.0,
        });
        assert_eq!(r.ry, 8.226);
    }

    #[test]
    fn empty_and_degenerate_input_do_not_panic() {
        assert_eq!(propose_frames(&[]).len(), 1);
        let mut s = box_solid("b", [0.0; 3], [1.0, 1.0, 1.0]);
        s.faces[0].surface = Surface::Plane {
            origin: [f64::NAN; 3],
            normal: [0.0; 3],
        };
        s.faces[1].area = f64::NAN;
        let c = propose_frames(&s.faces);
        assert!(!c.is_empty());
    }

    #[test]
    fn output_is_deterministic() {
        let base = box_solid("b", [-5.0, -10.0, -15.0], [5.0, 10.0, 15.0]);
        let s = rotate_solid(
            &base,
            Frame {
                rx: 10.0,
                ry: 20.0,
                rz: 30.0,
            },
        );
        let a = to_json(&propose_frames(&s.faces)).render();
        let b = to_json(&propose_frames(&s.faces)).render();
        assert_eq!(a, b);
        assert!(render_text(&propose_frames(&s.faces)).starts_with("frame auto: rotate ("));
    }
}
