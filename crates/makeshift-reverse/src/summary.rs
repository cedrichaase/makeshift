//! The `compare --summary` numbers (concept section 3.5): reference, model
//! and delta for volume, area, size, face counts by type after merging
//! coplanar splits, validity, and the common volume with the symmetric
//! difference.

use crate::fmt::{Json, f3};
use crate::group::{DEFAULT_TOL, merged_faces};
use crate::types::{Solid, SurfaceKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TypeCounts {
    pub plane: usize,
    pub cylinder: usize,
    pub cone: usize,
    pub sphere: usize,
    pub torus: usize,
    pub other: usize,
}

impl TypeCounts {
    pub fn total(&self) -> usize {
        self.plane + self.cylinder + self.cone + self.sphere + self.torus + self.other
    }

    pub fn count(&self, k: SurfaceKind) -> usize {
        match k {
            SurfaceKind::Plane => self.plane,
            SurfaceKind::Cylinder => self.cylinder,
            SurfaceKind::Cone => self.cone,
            SurfaceKind::Sphere => self.sphere,
            SurfaceKind::Torus => self.torus,
            SurfaceKind::Other => self.other,
        }
    }

    /// Counts of the merged faces of a solid.
    pub fn of(solid: &Solid, tol: f64) -> TypeCounts {
        let mut c = TypeCounts::default();
        for m in merged_faces(solid, tol) {
            match m.surface.kind() {
                SurfaceKind::Plane => c.plane += 1,
                SurfaceKind::Cylinder => c.cylinder += 1,
                SurfaceKind::Cone => c.cone += 1,
                SurfaceKind::Sphere => c.sphere += 1,
                SurfaceKind::Torus => c.torus += 1,
                SurfaceKind::Other => c.other += 1,
            }
        }
        c
    }

    /// `83 (34 P 37 C 4 T 8 O)`: P plane, C cylinder, K cone, S sphere,
    /// T torus, O other; zero counts are left out.
    pub fn text(&self) -> String {
        let parts: Vec<String> = [
            (self.plane, "P"),
            (self.cylinder, "C"),
            (self.cone, "K"),
            (self.sphere, "S"),
            (self.torus, "T"),
            (self.other, "O"),
        ]
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, l)| format!("{n} {l}"))
        .collect();
        format!("{} ({})", self.total(), parts.join(" "))
    }
}

/// One numeric row: reference, model, delta, and the delta in percent of the
/// reference (`None` when the reference is zero).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Row {
    pub reference: f64,
    pub model: f64,
    pub delta: f64,
    pub percent: Option<f64>,
}

impl Row {
    fn new(reference: f64, model: f64) -> Row {
        let delta = model - reference;
        let percent = if reference.abs() > 1e-12 {
            Some(100.0 * delta / reference)
        } else {
            None
        };
        Row {
            reference,
            model,
            delta,
            percent,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompareSummary {
    pub reference_label: String,
    pub model_label: String,
    pub volume: Row,
    pub area: Row,
    /// Bounding-box size per axis.
    pub size: [Row; 3],
    pub faces_reference: TypeCounts,
    pub faces_model: TypeCounts,
    pub valid_reference: bool,
    pub valid_model: bool,
    pub shells_reference: usize,
    pub shells_model: usize,
    /// Common volume, from the kernel.
    pub common: Option<f64>,
    /// Model minus reference, mm3 (model volume - common).
    pub model_minus_ref: Option<f64>,
    /// Reference minus model, mm3 (reference volume - common).
    pub ref_minus_model: Option<f64>,
}

/// Build the summary. `common` is the common volume from the kernel; the
/// two differences follow from it.
pub fn compare_summary(reference: &Solid, model: &Solid, common: Option<f64>) -> CompareSummary {
    let (rs, ms) = (reference.size(), model.size());
    CompareSummary {
        reference_label: reference.label.clone(),
        model_label: model.label.clone(),
        volume: Row::new(reference.volume, model.volume),
        area: Row::new(reference.area, model.area),
        size: [
            Row::new(rs[0], ms[0]),
            Row::new(rs[1], ms[1]),
            Row::new(rs[2], ms[2]),
        ],
        faces_reference: TypeCounts::of(reference, DEFAULT_TOL),
        faces_model: TypeCounts::of(model, DEFAULT_TOL),
        valid_reference: reference.valid,
        valid_model: model.valid,
        shells_reference: reference.shell_count,
        shells_model: model.shell_count,
        common,
        model_minus_ref: common.map(|c| (model.volume - c).max(0.0)),
        ref_minus_model: common.map(|c| (reference.volume - c).max(0.0)),
    }
}

fn signed(v: f64) -> String {
    let s = f3(v);
    if s.starts_with('-') || s == "0.000" {
        s
    } else {
        format!("+{s}")
    }
}

impl CompareSummary {
    /// The summary table, close to the concept's illustration. Columns are
    /// as wide as their widest cell.
    pub fn render_text(&self) -> String {
        let pct = |r: &Row| match r.percent {
            Some(p) => format!(" ({} %)", signed(p)),
            None => String::new(),
        };
        let sz = |f: &dyn Fn(&Row) -> f64| {
            self.size
                .iter()
                .map(|r| f3(f(r)))
                .collect::<Vec<_>>()
                .join(" x ")
        };
        let v = |b: bool| if b { "valid" } else { "INVALID" }.to_string();
        let rows: Vec<[String; 4]> = vec![
            [
                String::new(),
                "reference".into(),
                "model".into(),
                "delta".into(),
            ],
            [
                "volume mm3".into(),
                f3(self.volume.reference),
                f3(self.volume.model),
                format!("{}{}", signed(self.volume.delta), pct(&self.volume)),
            ],
            [
                "area mm2".into(),
                f3(self.area.reference),
                f3(self.area.model),
                format!("{}{}", signed(self.area.delta), pct(&self.area)),
            ],
            [
                "size mm".into(),
                sz(&|r| r.reference),
                sz(&|r| r.model),
                self.size
                    .iter()
                    .map(|r| signed(r.delta))
                    .collect::<Vec<_>>()
                    .join(" "),
            ],
            [
                "faces".into(),
                self.faces_reference.text(),
                self.faces_model.text(),
                {
                    let d = self.faces_model.total() as i64 - self.faces_reference.total() as i64;
                    if d > 0 {
                        format!("+{d}")
                    } else {
                        d.to_string()
                    }
                },
            ],
            [
                "validity".into(),
                v(self.valid_reference),
                v(self.valid_model),
                String::new(),
            ],
            [
                "shells".into(),
                self.shells_reference.to_string(),
                self.shells_model.to_string(),
                String::new(),
            ],
        ];
        let mut w = [0usize; 4];
        for r in &rows {
            for (i, c) in r.iter().enumerate() {
                w[i] = w[i].max(c.chars().count());
            }
        }
        let mut out = format!("{}  vs  {}\n", self.model_label, self.reference_label);
        for r in &rows {
            let line = format!(
                "  {:<w0$}  {:>w1$}  {:>w2$}  {:>w3$}",
                r[0],
                r[1],
                r[2],
                r[3],
                w0 = w[0],
                w1 = w[1],
                w2 = w[2],
                w3 = w[3]
            );
            out.push_str(line.trim_end());
            out.push('\n');
        }
        if let (Some(c), Some(a), Some(b)) =
            (self.common, self.model_minus_ref, self.ref_minus_model)
        {
            out.push_str(&format!(
                "  common {}  model-ref {}  ref-model {} mm3\n",
                f3(c),
                f3(a),
                f3(b)
            ));
        }
        out
    }

    pub fn to_json(&self) -> Json {
        let row = |r: &Row| {
            Json::obj(vec![
                ("reference", Json::num(r.reference)),
                ("model", Json::num(r.model)),
                ("delta", Json::num(r.delta)),
                ("percent", Json::opt(r.percent.map(Json::num))),
            ])
        };
        let counts = |c: &TypeCounts| {
            Json::obj(vec![
                ("total", Json::int(c.total())),
                ("plane", Json::int(c.plane)),
                ("cylinder", Json::int(c.cylinder)),
                ("cone", Json::int(c.cone)),
                ("sphere", Json::int(c.sphere)),
                ("torus", Json::int(c.torus)),
                ("other", Json::int(c.other)),
            ])
        };
        Json::obj(vec![
            ("reference", Json::str(self.reference_label.clone())),
            ("model", Json::str(self.model_label.clone())),
            ("volume", row(&self.volume)),
            ("area", row(&self.area)),
            ("size", Json::Arr(self.size.iter().map(row).collect())),
            (
                "faces",
                Json::obj(vec![
                    ("reference", counts(&self.faces_reference)),
                    ("model", counts(&self.faces_model)),
                ]),
            ),
            (
                "valid",
                Json::obj(vec![
                    ("reference", Json::Bool(self.valid_reference)),
                    ("model", Json::Bool(self.valid_model)),
                ]),
            ),
            (
                "shells",
                Json::obj(vec![
                    ("reference", Json::int(self.shells_reference)),
                    ("model", Json::int(self.shells_model)),
                ]),
            ),
            ("common_volume", Json::opt(self.common.map(Json::num))),
            (
                "model_minus_ref",
                Json::opt(self.model_minus_ref.map(Json::num)),
            ),
            (
                "ref_minus_model",
                Json::opt(self.ref_minus_model.map(Json::num)),
            ),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;

    #[test]
    fn deltas_percent_and_counts() {
        let r = box_solid("light_mount.step solid 1", [0.0; 3], [10.0, 10.0, 10.0]);
        let mut m = box_solid("clamp", [0.0; 3], [10.0, 10.0, 10.1]);
        m.valid = false;
        let s = compare_summary(&r, &m, Some(1000.0));
        assert!((s.volume.delta - 10.0).abs() < 1e-9);
        assert!((s.volume.percent.unwrap() - 1.0).abs() < 1e-9);
        assert!((s.size[2].delta - 0.1).abs() < 1e-9);
        assert_eq!(s.faces_reference.text(), "6 (6 P)");
        assert!((s.model_minus_ref.unwrap() - 10.0).abs() < 1e-9);
        assert_eq!(s.ref_minus_model, Some(0.0));
        let t = s.render_text();
        assert!(t.contains("clamp  vs  light_mount.step solid 1"));
        assert!(t.contains("+10.000 (+1.000 %)"), "{t}");
        assert!(t.contains("INVALID"));
        assert!(t.contains("common 1000.000  model-ref 10.000  ref-model 0.000 mm3"));
        assert_eq!(t, compare_summary(&r, &m, Some(1000.0)).render_text());
    }

    #[test]
    fn coplanar_splits_do_not_change_counts() {
        let r = box_solid("r", [0.0; 3], [10.0; 3]);
        let mut m = r.clone();
        let mut half = m.faces[5].clone();
        half.index = 6;
        half.neighbours = vec![5];
        m.faces[5].neighbours.push(6);
        m.faces.push(half);
        let s = compare_summary(&r, &m, None);
        assert_eq!(s.faces_reference, s.faces_model);
        assert!(s.to_json().render().contains("\"common_volume\": null"));
        assert!(!s.render_text().contains("common"));
    }

    #[test]
    fn zero_reference_has_no_percent() {
        let mut r = box_solid("r", [0.0; 3], [1.0; 3]);
        r.volume = 0.0;
        let m = box_solid("m", [0.0; 3], [1.0; 3]);
        assert_eq!(compare_summary(&r, &m, None).volume.percent, None);
    }
}
