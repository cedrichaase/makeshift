//! Surface deviation between a model and a reference mesh (concept section
//! 3.5 "Deviation", section 4.5).
//!
//! Both surfaces are sampled ([`crate::sample`]); every sample's signed
//! distance to the other mesh is measured with a [`Bvh`] (positive outside
//! the other solid). Model → reference catches extra material (positive:
//! the model sticks out of the reference), reference → model catches
//! missing material (positive: the reference sticks out of the model).
//!
//! Samples over `tol` are clustered by the face they lie on (the model face
//! for model → reference, the reference face for reference → model) and
//! whether they are excepted. A sample is excepted when its model face (the
//! sampled face, or for reference → model the nearest model face) is in
//! `except_faces`: it is still listed, but doesn't count toward the verdict.
//!
//! Mesh distances include the tessellation's chord error. The caller can
//! re-measure the worst samples exactly (`Kernel::nearest` on the B-rep) and
//! hand the values to [`Deviation::refine_max`]; percentiles, histograms and
//! clusters stay mesh-based.

use std::collections::BTreeMap;

use crate::bvh::Bvh;
use crate::fmt::{Json, f3, v3c};
use crate::mesh::Mesh;
use crate::sample::{DEFAULT_SAMPLE_CAP, Sample, sample_surface};
use crate::types::Vec3;

/// Histogram bin edges as multiples of `tol`.
pub const HISTOGRAM_EDGES: [f64; 8] = [-4.0, -2.0, -1.0, -0.5, 0.5, 1.0, 2.0, 4.0];

#[derive(Debug, Clone, PartialEq)]
pub struct DeviationOptions {
    /// Tolerance, mm.
    pub tol: f64,
    /// Model faces whose deviations are listed as excepted and don't count
    /// toward the verdict.
    pub except_faces: Vec<u32>,
    /// Samples per side.
    pub sample_cap: usize,
    /// How many worst samples per direction to keep for re-measuring.
    pub worst_count: usize,
}

impl DeviationOptions {
    pub fn new(tol: f64) -> DeviationOptions {
        DeviationOptions {
            tol,
            except_faces: Vec::new(),
            sample_cap: DEFAULT_SAMPLE_CAP,
            worst_count: 8,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Direction {
    ModelToRef,
    RefToModel,
}

impl Direction {
    pub fn name(self) -> &'static str {
        match self {
            Direction::ModelToRef => "model->ref",
            Direction::RefToModel => "ref->model",
        }
    }
}

/// One histogram bin in mm (signed); `None` is unbounded. Bins are
/// symmetric in |d|: a bin holds `a < |d| <= b` on its side of zero, and the
/// middle bin holds `|d| <= tol/2`.
#[derive(Debug, Clone, PartialEq)]
pub struct Bin {
    pub lo: Option<f64>,
    pub hi: Option<f64>,
    pub count: usize,
}

/// A sample kept for exact re-measuring.
#[derive(Debug, Clone, PartialEq)]
pub struct WorstSample {
    pub point: Vec3,
    /// Closest point on the other mesh.
    pub nearest: Vec3,
    /// Signed distance, mm.
    pub distance: f64,
    pub model_face: u32,
    pub ref_face: u32,
    /// Replaced by an exact value through [`Deviation::refine_max`].
    pub refined: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DirectionStats {
    pub direction: Direction,
    pub samples: usize,
    pub area_per_sample: f64,
    pub histogram: Vec<Bin>,
    /// Percentiles of |distance| (nearest rank), mm.
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    /// Largest |distance|, all samples.
    pub max: f64,
    /// Largest positive signed distance (0 if none).
    pub max_outside: f64,
    /// Most negative signed distance (0 if none).
    pub max_inside: f64,
    /// Largest |distance| outside excepted faces: the verdict's number.
    pub counted_max: f64,
    /// The `worst_count` largest |distance| samples outside excepted faces,
    /// descending.
    pub worst: Vec<WorstSample>,
    rest: Rest,
}

/// Extremes of the samples not in `worst` (they bound the maxima after
/// refining).
#[derive(Debug, Clone, PartialEq, Default)]
struct Rest {
    counted_abs: f64,
    excepted_abs: f64,
    outside: f64,
    inside: f64,
}

/// Samples over `tol` on one face.
#[derive(Debug, Clone, PartialEq)]
pub struct Cluster {
    pub direction: Direction,
    /// Model face: the sampled face (model → reference) or the worst
    /// sample's nearest model face (reference → model).
    pub model_face: u32,
    /// Reference face: the worst sample's nearest reference face (model →
    /// reference) or the sampled face (reference → model).
    pub ref_face: u32,
    pub samples: usize,
    /// Interior samples × area per sample, mm².
    pub area: f64,
    /// Mean signed distance, mm.
    pub mean: f64,
    /// Signed distance of the worst sample, mm.
    pub max: f64,
    /// The worst sample.
    pub point: Vec3,
    pub excepted: bool,
    /// Filled by the caller: the model face as a stable reference.
    pub model_ref: Option<String>,
    /// Filled by the caller: the line of the statement that made the face.
    pub statement_line: Option<u32>,
    /// Filled by the caller: the reference face described (T1).
    pub ref_face_desc: Option<String>,
    /// Filled by the caller: a parameter hint (for example from
    /// [`crate::facematch`]).
    pub hint: Option<String>,
}

impl Cluster {
    /// What the sign means for the model, in words.
    pub fn material(&self) -> &'static str {
        match (self.direction, self.max >= 0.0) {
            (Direction::ModelToRef, true) | (Direction::RefToModel, false) => {
                "the model has more material here"
            }
            (Direction::ModelToRef, false) | (Direction::RefToModel, true) => {
                "the model has less material here"
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Deviation {
    pub tol: f64,
    pub model_to_ref: DirectionStats,
    pub ref_to_model: DirectionStats,
    /// By descending area, then |max|, then face index; excepted ones
    /// included (flagged).
    pub clusters: Vec<Cluster>,
    /// Max |deviation| outside excepted faces is within `tol`, both ways.
    pub pass: bool,
}

struct Measured {
    sample: Sample,
    d: f64,
    nearest: Vec3,
    other_face: u32,
}

/// Deviation between `model` and `reference`.
pub fn deviation(
    model: &Mesh,
    reference: &Mesh,
    opts: &DeviationOptions,
) -> Result<Deviation, String> {
    if !(opts.tol > 0.0 && opts.tol.is_finite()) {
        return Err(format!("tolerance must be positive, got {}", opts.tol));
    }
    let model_bvh = Bvh::new(model)?;
    let ref_bvh = Bvh::new(reference)?;
    if model_bvh.is_empty() || ref_bvh.is_empty() {
        return Err("cannot measure deviation of an empty mesh".into());
    }
    let ms = sample_surface(model, opts.sample_cap)?;
    let rs = sample_surface(reference, opts.sample_cap)?;
    let measure = |samples: Vec<Sample>, other: &Bvh| -> Vec<Measured> {
        samples
            .into_iter()
            .filter_map(|s| {
                let n = other.signed_nearest(s.point)?;
                Some(Measured {
                    sample: s,
                    d: n.distance,
                    nearest: n.point,
                    other_face: n.face,
                })
            })
            .collect()
    };
    let m2r = measure(ms.samples, &ref_bvh);
    let r2m = measure(rs.samples, &model_bvh);
    let mut clusters = Vec::new();
    let model_to_ref = stats(
        Direction::ModelToRef,
        &m2r,
        ms.area_per_sample,
        opts,
        &mut clusters,
    );
    let ref_to_model = stats(
        Direction::RefToModel,
        &r2m,
        rs.area_per_sample,
        opts,
        &mut clusters,
    );
    clusters.sort_by(|a, b| {
        b.area
            .total_cmp(&a.area)
            .then(b.max.abs().total_cmp(&a.max.abs()))
            .then(a.model_face.cmp(&b.model_face))
            .then(a.ref_face.cmp(&b.ref_face))
            .then(a.direction.cmp(&b.direction))
            .then(a.excepted.cmp(&b.excepted))
    });
    let mut dev = Deviation {
        tol: opts.tol,
        model_to_ref,
        ref_to_model,
        clusters,
        pass: false,
    };
    dev.pass = dev.verdict();
    Ok(dev)
}

fn stats(
    direction: Direction,
    ms: &[Measured],
    area_per_sample: f64,
    opts: &DeviationOptions,
    clusters: &mut Vec<Cluster>,
) -> DirectionStats {
    let tol = opts.tol;
    let model_face = |m: &Measured| match direction {
        Direction::ModelToRef => m.sample.face,
        Direction::RefToModel => m.other_face,
    };
    let ref_face = |m: &Measured| match direction {
        Direction::ModelToRef => m.other_face,
        Direction::RefToModel => m.sample.face,
    };
    let excepted = |m: &Measured| opts.except_faces.contains(&model_face(m));

    // Histogram.
    let edges: Vec<f64> = HISTOGRAM_EDGES.iter().map(|e| e * tol).collect();
    let mut histogram: Vec<Bin> = (0..=edges.len())
        .map(|i| Bin {
            lo: i.checked_sub(1).and_then(|j| edges.get(j).copied()),
            hi: edges.get(i).copied(),
            count: 0,
        })
        .collect();
    for m in ms {
        // Symmetric in |d|: (a, b] on either side, the middle bin closed.
        let d = m.d;
        let bin = if d < 0.0 {
            edges.iter().filter(|&&e| e <= d).count()
        } else {
            edges.iter().filter(|&&e| e < d).count()
        };
        if let Some(b) = histogram.get_mut(bin) {
            b.count += 1;
        }
    }

    // Percentiles of |d|.
    let mut abs: Vec<f64> = ms.iter().map(|m| m.d.abs()).collect();
    abs.sort_by(f64::total_cmp);
    let pct = |p: f64| -> f64 {
        if abs.is_empty() {
            return 0.0;
        }
        let rank = ((p * abs.len() as f64).ceil() as usize).clamp(1, abs.len());
        abs[rank - 1]
    };

    // Worst samples: by |d| descending, then face, then coordinates.
    let mut order: Vec<usize> = (0..ms.len()).filter(|&i| !excepted(&ms[i])).collect();
    order.sort_by(|&a, &b| {
        let (ma, mb) = (&ms[a], &ms[b]);
        mb.d.abs()
            .total_cmp(&ma.d.abs())
            .then(model_face(ma).cmp(&model_face(mb)))
            .then(cmp3(ma.sample.point, mb.sample.point))
    });
    let k = opts.worst_count.min(order.len());
    let worst: Vec<WorstSample> = order[..k]
        .iter()
        .map(|&i| {
            let m = &ms[i];
            WorstSample {
                point: m.sample.point,
                nearest: m.nearest,
                distance: m.d,
                model_face: model_face(m),
                ref_face: ref_face(m),
                refined: false,
            }
        })
        .collect();
    let mut rest = Rest::default();
    let in_worst: Vec<bool> = {
        let mut v = vec![false; ms.len()];
        for &i in &order[..k] {
            v[i] = true;
        }
        v
    };
    let mut max_outside: f64 = 0.0;
    let mut max_inside: f64 = 0.0;
    let mut counted_max: f64 = 0.0;
    for (i, m) in ms.iter().enumerate() {
        max_outside = max_outside.max(m.d);
        max_inside = max_inside.min(m.d);
        let ex = excepted(m);
        if !ex {
            counted_max = counted_max.max(m.d.abs());
        }
        if !in_worst[i] {
            rest.outside = rest.outside.max(m.d);
            rest.inside = rest.inside.min(m.d);
            if ex {
                rest.excepted_abs = rest.excepted_abs.max(m.d.abs());
            } else {
                rest.counted_abs = rest.counted_abs.max(m.d.abs());
            }
        }
    }

    // Clusters: over-tol samples by (sampled face, excepted).
    let mut groups: BTreeMap<(u32, bool), Vec<usize>> = BTreeMap::new();
    for (i, m) in ms.iter().enumerate() {
        if m.d.abs() > tol {
            groups
                .entry((m.sample.face, excepted(m)))
                .or_default()
                .push(i);
        }
    }
    for ((_, ex), list) in groups {
        let mut sum = 0.0;
        let mut area = 0.0;
        let mut w = list[0];
        for &i in &list {
            sum += ms[i].d;
            area += ms[i].sample.weight;
            let (a, b) = (&ms[i], &ms[w]);
            let worse = a.d.abs() > b.d.abs()
                || (a.d.abs() == b.d.abs() && cmp3(a.sample.point, b.sample.point).is_lt());
            if worse {
                w = i;
            }
        }
        let m = &ms[w];
        clusters.push(Cluster {
            direction,
            model_face: model_face(m),
            ref_face: ref_face(m),
            samples: list.len(),
            area,
            mean: sum / list.len() as f64,
            max: m.d,
            point: m.sample.point,
            excepted: ex,
            model_ref: None,
            statement_line: None,
            ref_face_desc: None,
            hint: None,
        });
    }

    DirectionStats {
        direction,
        samples: ms.len(),
        area_per_sample,
        histogram,
        p50: pct(0.50),
        p95: pct(0.95),
        p99: pct(0.99),
        max: abs.last().copied().unwrap_or(0.0),
        max_outside,
        max_inside,
        counted_max,
        worst,
        rest,
    }
}

fn cmp3(a: Vec3, b: Vec3) -> std::cmp::Ordering {
    a[0].total_cmp(&b[0])
        .then(a[1].total_cmp(&b[1]))
        .then(a[2].total_cmp(&b[2]))
}

impl DirectionStats {
    fn refine(&mut self, exact: &[f64]) {
        for (w, &d) in self.worst.iter_mut().zip(exact) {
            if d.is_finite() {
                w.distance = d;
                w.refined = true;
            }
        }
        let worst_abs = self
            .worst
            .iter()
            .map(|w| w.distance.abs())
            .fold(0.0, f64::max);
        self.counted_max = worst_abs.max(self.rest.counted_abs);
        self.max = self.counted_max.max(self.rest.excepted_abs);
        self.max_outside = self
            .worst
            .iter()
            .map(|w| w.distance)
            .fold(self.rest.outside, f64::max);
        self.max_inside = self
            .worst
            .iter()
            .map(|w| w.distance)
            .fold(self.rest.inside, f64::min);
        self.worst.sort_by(|a, b| {
            b.distance
                .abs()
                .total_cmp(&a.distance.abs())
                .then(a.model_face.cmp(&b.model_face))
                .then(cmp3(a.point, b.point))
        });
    }
}

impl Deviation {
    fn verdict(&self) -> bool {
        self.model_to_ref.counted_max <= self.tol && self.ref_to_model.counted_max <= self.tol
    }

    pub fn stats(&self, direction: Direction) -> &DirectionStats {
        match direction {
            Direction::ModelToRef => &self.model_to_ref,
            Direction::RefToModel => &self.ref_to_model,
        }
    }

    /// The points to re-measure exactly: each direction's worst samples, in
    /// the order of `stats(direction).worst`.
    pub fn worst_points(&self, direction: Direction) -> Vec<Vec3> {
        self.stats(direction)
            .worst
            .iter()
            .map(|w| w.point)
            .collect()
    }

    /// Replace the worst samples' mesh distances by exact signed distances
    /// (`exact[i]` for `worst[i]`; extra or non-finite values are ignored)
    /// and recompute the maxima and the verdict. A cluster whose worst
    /// sample was refined takes the refined value as its `max`.
    pub fn refine_max(&mut self, direction: Direction, exact: &[f64]) {
        let before: Vec<WorstSample> = self.stats(direction).worst.clone();
        let st = match direction {
            Direction::ModelToRef => &mut self.model_to_ref,
            Direction::RefToModel => &mut self.ref_to_model,
        };
        st.refine(exact);
        for (w, &d) in before.iter().zip(exact) {
            if !d.is_finite() {
                continue;
            }
            for c in &mut self.clusters {
                if c.direction == direction && c.point == w.point && c.max == w.distance {
                    c.max = d;
                }
            }
        }
        self.pass = self.verdict();
    }

    /// Clusters counting toward the verdict.
    pub fn regions_over_tol(&self) -> usize {
        self.clusters.iter().filter(|c| !c.excepted).count()
    }

    pub fn render_text(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "deviation (tol {}mm, {} samples model->ref, {} ref->model)\n",
            f3(self.tol),
            self.model_to_ref.samples,
            self.ref_to_model.samples
        ));
        for st in [&self.model_to_ref, &self.ref_to_model] {
            out.push_str(&format!(
                "  {}  p50 {}  p95 {}  p99 {}  max {}  (outside {}, inside {})\n",
                st.direction.name(),
                f3(st.p50),
                f3(st.p95),
                f3(st.p99),
                f3(st.max),
                signed(st.max_outside),
                signed(st.max_inside)
            ));
        }
        // Histogram table.
        let labels: Vec<String> = histogram_labels();
        let widths: Vec<usize> = labels
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let c = [&self.model_to_ref, &self.ref_to_model]
                    .iter()
                    .map(|s| s.histogram.get(i).map_or(1, |b| b.count.to_string().len()))
                    .max()
                    .unwrap_or(1);
                l.len().max(c)
            })
            .collect();
        out.push_str(&format!("  {:<10}", "histogram"));
        for (l, w) in labels.iter().zip(&widths) {
            out.push_str(&format!("  {l:>w$}"));
        }
        out.push('\n');
        for st in [&self.model_to_ref, &self.ref_to_model] {
            out.push_str(&format!("  {:<10}", st.direction.name()));
            for (b, w) in st.histogram.iter().zip(&widths) {
                out.push_str(&format!("  {:>w$}", b.count));
            }
            out.push('\n');
        }
        let counted: Vec<&Cluster> = self.clusters.iter().filter(|c| !c.excepted).collect();
        let excepted: Vec<&Cluster> = self.clusters.iter().filter(|c| c.excepted).collect();
        if !counted.is_empty() {
            out.push_str("  over tol:\n");
            for (i, c) in counted.iter().enumerate() {
                out.push_str(&cluster_text(i + 1, c));
            }
        }
        if !excepted.is_empty() {
            out.push_str("  excepted:\n");
            for (i, c) in excepted.iter().enumerate() {
                out.push_str(&cluster_text(i + 1, c));
            }
        }
        let worst = self
            .model_to_ref
            .counted_max
            .max(self.ref_to_model.counted_max);
        if self.pass {
            out.push_str(&format!("PASS  max {} <= {}mm\n", f3(worst), f3(self.tol)));
        } else {
            let n = self.regions_over_tol();
            out.push_str(&format!(
                "FAIL  {} region{} over {}mm (max {})\n",
                n,
                if n == 1 { "" } else { "s" },
                f3(self.tol),
                f3(worst)
            ));
        }
        out
    }

    pub fn to_json(&self) -> Json {
        let dir = |st: &DirectionStats| {
            Json::obj(vec![
                ("direction", Json::str(st.direction.name())),
                ("samples", Json::int(st.samples)),
                ("area_per_sample", Json::Num(st.area_per_sample, 6)),
                ("p50", Json::num(st.p50)),
                ("p95", Json::num(st.p95)),
                ("p99", Json::num(st.p99)),
                ("max", Json::num(st.max)),
                ("max_outside", Json::num(st.max_outside)),
                ("max_inside", Json::num(st.max_inside)),
                ("counted_max", Json::num(st.counted_max)),
                (
                    "histogram",
                    Json::Arr(
                        st.histogram
                            .iter()
                            .map(|b| {
                                Json::obj(vec![
                                    ("lo", Json::opt(b.lo.map(Json::num))),
                                    ("hi", Json::opt(b.hi.map(Json::num))),
                                    ("count", Json::int(b.count)),
                                ])
                            })
                            .collect(),
                    ),
                ),
                (
                    "worst",
                    Json::Arr(
                        st.worst
                            .iter()
                            .map(|w| {
                                Json::obj(vec![
                                    ("point", Json::vec3(w.point)),
                                    ("nearest", Json::vec3(w.nearest)),
                                    ("distance", Json::num(w.distance)),
                                    ("model_face", Json::int(w.model_face as usize)),
                                    ("ref_face", Json::int(w.ref_face as usize)),
                                    ("refined", Json::Bool(w.refined)),
                                ])
                            })
                            .collect(),
                    ),
                ),
            ])
        };
        let cluster = |c: &Cluster| {
            Json::obj(vec![
                ("direction", Json::str(c.direction.name())),
                ("model_face", Json::int(c.model_face as usize)),
                ("ref_face", Json::int(c.ref_face as usize)),
                ("samples", Json::int(c.samples)),
                ("area", Json::num(c.area)),
                ("mean", Json::num(c.mean)),
                ("max", Json::num(c.max)),
                ("point", Json::vec3(c.point)),
                ("excepted", Json::Bool(c.excepted)),
                ("material", Json::str(c.material())),
                ("model_ref", Json::opt(c.model_ref.clone().map(Json::Str))),
                (
                    "statement_line",
                    Json::opt(c.statement_line.map(|l| Json::Int(i64::from(l)))),
                ),
                (
                    "ref_face_desc",
                    Json::opt(c.ref_face_desc.clone().map(Json::Str)),
                ),
                ("hint", Json::opt(c.hint.clone().map(Json::Str))),
            ])
        };
        Json::obj(vec![
            ("tol", Json::num(self.tol)),
            ("pass", Json::Bool(self.pass)),
            ("regions_over_tol", Json::int(self.regions_over_tol())),
            (
                "directions",
                Json::Arr(vec![dir(&self.model_to_ref), dir(&self.ref_to_model)]),
            ),
            (
                "clusters",
                Json::Arr(self.clusters.iter().map(cluster).collect()),
            ),
        ])
    }
}

fn histogram_labels() -> Vec<String> {
    let t = |m: f64| -> String {
        let a = m.abs();
        let s = if a == 1.0 {
            "t".to_string()
        } else if a == 0.5 {
            "t/2".to_string()
        } else {
            format!("{}t", a as i64)
        };
        if m < 0.0 { format!("-{s}") } else { s }
    };
    let e = HISTOGRAM_EDGES;
    let mut v = vec![format!("<{}", t(e[0]))];
    for i in 0..e.len() - 1 {
        if e[i] == -0.5 && e[i + 1] == 0.5 {
            v.push("+-t/2".into());
        } else {
            v.push(format!("{}..{}", t(e[i]), t(e[i + 1])));
        }
    }
    v.push(format!(">{}", t(e[e.len() - 1])));
    v
}

fn signed(v: f64) -> String {
    let s = f3(v);
    if s.starts_with('-') || s == "0.000" {
        s
    } else {
        format!("+{s}")
    }
}

fn cluster_text(n: usize, c: &Cluster) -> String {
    let mut out = format!(
        "  {}. {} mm2  max {}  mean {}  at {}  {}\n",
        n,
        f3(c.area),
        signed(c.max),
        signed(c.mean),
        v3c(c.point),
        c.direction.name()
    );
    let model = match (&c.model_ref, c.statement_line) {
        (Some(r), Some(l)) => format!("{r} (line {l})"),
        (Some(r), None) => r.clone(),
        (None, Some(l)) => format!("face {} (line {l})", c.model_face),
        (None, None) => format!("face {}", c.model_face),
    };
    out.push_str(&format!("     model: {model}\n"));
    let r = c
        .ref_face_desc
        .clone()
        .unwrap_or_else(|| format!("face {}", c.ref_face));
    out.push_str(&format!("     ref:   {r}\n"));
    match &c.hint {
        Some(h) => out.push_str(&format!("     {}: {h}\n", c.material())),
        None => out.push_str(&format!("     {}\n", c.material())),
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meshutil::{box_mesh, holed_cube, uv_sphere};

    #[test]
    fn identical_meshes_pass() {
        let m = box_mesh([0.0; 3], [10.0; 3]);
        let d = deviation(&m, &m, &DeviationOptions::new(0.02)).unwrap();
        assert!(d.pass);
        assert!(d.clusters.is_empty());
        assert!(d.model_to_ref.max < 1e-9);
        assert_eq!(d.model_to_ref.samples, DEFAULT_SAMPLE_CAP);
        assert_eq!(d.model_to_ref.histogram[4].count, DEFAULT_SAMPLE_CAP);
        assert!(d.render_text().contains("PASS"));
    }

    #[test]
    fn shifted_face_makes_one_cluster() {
        // Model: the +x face moved out by 0.1 mm.
        let reference = box_mesh([0.0; 3], [10.0; 3]);
        let model = box_mesh([0.0; 3], [10.1, 10.0, 10.0]);
        let mut opts = DeviationOptions::new(0.02);
        opts.sample_cap = 20_000;
        let d = deviation(&model, &reference, &opts).unwrap();
        assert!(!d.pass);
        let c = &d.clusters[0];
        assert_eq!(c.direction, Direction::ModelToRef);
        assert_eq!(c.model_face, 1);
        assert_eq!(c.ref_face, 1);
        assert!((c.mean - 0.1).abs() < 1e-9, "{}", c.mean);
        assert!((c.max - 0.1).abs() < 1e-9);
        assert!((c.area - 100.0).abs() < 2.0, "{}", c.area);
        assert_eq!(c.material(), "the model has more material here");
        // Reference -> model sees the reference's +x face inside the model.
        let r = d
            .clusters
            .iter()
            .find(|c| c.direction == Direction::RefToModel)
            .unwrap();
        assert_eq!(r.ref_face, 1);
        assert_eq!(r.model_face, 1);
        // Samples within 0.1 of the face's edges are closer to the model's
        // side faces.
        assert!(r.mean < -0.09 && r.mean >= -0.1 - 1e-9, "{}", r.mean);
        assert!((r.max + 0.1).abs() < 1e-9);
        assert_eq!(r.material(), "the model has more material here");
        assert!((d.model_to_ref.max_outside - 0.1).abs() < 1e-9);
        assert!((d.ref_to_model.max_inside + 0.1).abs() < 1e-9);
        assert!(d.model_to_ref.max_inside.abs() < 1e-9);
        let text = d.render_text();
        assert!(text.contains("FAIL"), "{text}");
        assert!(text.contains("     model: face 1\n"), "{text}");

        // Excepting model face 1 (and the side strips) passes; the regions
        // are still listed as excepted.
        opts.except_faces = vec![1, 2, 3, 4, 5];
        let d = deviation(&model, &reference, &opts).unwrap();
        assert!(d.pass, "{}", d.render_text());
        assert!(d.clusters.iter().all(|c| c.excepted));
        assert!(d.render_text().contains("  excepted:\n"));
    }

    #[test]
    fn missing_hole_is_missing_material_seen_from_the_reference() {
        let reference = holed_cube();
        let model = box_mesh([0.0; 3], [10.0; 3]);
        let mut opts = DeviationOptions::new(0.05);
        opts.sample_cap = 20_000;
        let d = deviation(&model, &reference, &opts).unwrap();
        // The hole walls lie inside the model: ref->model negative, 4 mm
        // deep at most (the wall's middle, 4 mm from the model's side).
        assert!(
            (d.ref_to_model.max_inside + 4.0).abs() < 1e-2,
            "{}",
            d.ref_to_model.max_inside
        );
        assert!(d.model_to_ref.max_outside < 1.0 + 1e-9);
        let hole: f64 = d
            .clusters
            .iter()
            .filter(|c| c.direction == Direction::RefToModel && (6..10).contains(&c.ref_face))
            .map(|c| c.area)
            .sum();
        assert!((hole - 80.0).abs() < 2.0, "{hole}");
    }

    #[test]
    fn refine_max_replaces_the_reported_max() {
        let reference = box_mesh([0.0; 3], [10.0; 3]);
        let model = box_mesh([0.0; 3], [10.1, 10.0, 10.0]);
        let mut opts = DeviationOptions::new(0.2);
        opts.sample_cap = 5000;
        let mut d = deviation(&model, &reference, &opts).unwrap();
        assert!(d.pass);
        let pts = d.worst_points(Direction::ModelToRef);
        assert_eq!(pts.len(), 8);
        // Pretend the exact distance is larger (chord error).
        let exact: Vec<f64> = vec![0.3; pts.len()];
        d.refine_max(Direction::ModelToRef, &exact);
        assert!(!d.pass);
        assert!((d.model_to_ref.max - 0.3).abs() < 1e-12);
        assert!(d.model_to_ref.worst.iter().all(|w| w.refined));
    }

    #[test]
    fn deterministic_json() {
        let reference = holed_cube();
        let model = box_mesh([0.0, 0.0, 0.0], [10.0, 10.05, 10.0]);
        let mut opts = DeviationOptions::new(0.02);
        opts.sample_cap = 8000;
        opts.except_faces = vec![3];
        let a = deviation(&model, &reference, &opts).unwrap();
        let b = deviation(&model, &reference, &opts).unwrap();
        assert_eq!(a.to_json().render(), b.to_json().render());
        assert_eq!(a.render_text(), b.render_text());
        assert!(!a.to_json().render().contains("-0.000"));
    }

    #[test]
    fn errors_not_panics() {
        let m = box_mesh([0.0; 3], [1.0; 3]);
        assert!(deviation(&m, &m, &DeviationOptions::new(0.0)).is_err());
        let e = Mesh::new(vec![], vec![], vec![]).unwrap();
        assert!(deviation(&m, &e, &DeviationOptions::new(0.1)).is_err());
        let bad = Mesh {
            positions: vec![],
            triangles: vec![[0, 0, 0]],
            face_of_triangle: vec![0],
        };
        assert!(deviation(&bad, &m, &DeviationOptions::new(0.1)).is_err());
    }

    /// Two ~20k-triangle meshes, 50k samples per side.
    /// `cargo test --release -p makeshift-reverse -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn perf_two_20k_meshes() {
        let model = uv_sphere([0.0; 3], 20.0, 100, 100);
        let reference = uv_sphere([0.01, 0.0, 0.0], 20.02, 100, 101);
        assert!(model.triangles.len() >= 19_000 && reference.triangles.len() >= 19_000);
        let t = std::time::Instant::now();
        let d = deviation(&model, &reference, &DeviationOptions::new(0.02)).unwrap();
        let el = t.elapsed();
        eprintln!(
            "deviation: {} + {} triangles, {} + {} samples: {:?}",
            model.triangles.len(),
            reference.triangles.len(),
            d.model_to_ref.samples,
            d.ref_to_model.samples,
            el
        );
        assert!(el.as_secs_f64() < 2.0, "{el:?}");
    }
}
