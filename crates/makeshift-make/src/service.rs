//! Services (spec §16.7, research note §3.4, §6): a profile with
//! `kind = "service"` describes a company you upload files to, with the
//! values of the process it runs, the formats it takes, the finishes it
//! offers and what its order form asks for. Makeshift never fetches
//! anything from it.
//!
//! A [`Service`] wraps the target of the service's process (built from the
//! same profile, with that process's labels) and adds what is the
//! service's: the upload formats, a `finish` choice, and the order sheet's
//! extra rows. Geometry, materials and rules stay the inner process's.

use std::sync::{Arc, Mutex, OnceLock};

use crate::profile::{Kind, Profile, ServiceInfo};
use crate::{Choice, Derivation, Finish, Job, Output, Process, Quantity, ReqKind, Status};

/// A service target: the inner process's target, ordered from a service.
#[derive(Debug)]
pub struct Service {
    inner: Arc<dyn Process>,
    profile: Arc<Profile>,
    info: ServiceInfo,
    outputs: Vec<Output>,
    make_labels: &'static [&'static str],
}

/// The inner process's `make` labels plus `finish`, once per distinct list
/// for the life of the program: `Process::make_labels` hands out a
/// `'static` slice, and there are only a few processes.
fn with_finish(base: &'static [&'static str]) -> &'static [&'static str] {
    static CACHE: OnceLock<Mutex<Vec<&'static [&'static str]>>> = OnceLock::new();
    let mut c = CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let want: Vec<&'static str> = base
        .iter()
        .copied()
        .chain(std::iter::once("finish"))
        .collect();
    if let Some(l) = c.iter().find(|l| ***l == want[..]) {
        return l;
    }
    let l: &'static [&'static str] = Box::leak(want.into_boxed_slice());
    c.push(l);
    l
}

impl Service {
    /// Wraps `inner`, the target of the profile's process built from this
    /// profile and its labels. Fails when the profile is not a service of
    /// that process, or asks for an upload the process can't write.
    pub fn new(inner: Arc<dyn Process>, profile: Arc<Profile>) -> Result<Service, String> {
        let info = match (profile.kind, &profile.service) {
            (Kind::Service, Some(i)) => i.clone(),
            _ => {
                return Err(format!(
                    "the profile {} is a machine, not a service",
                    profile.id
                ));
            }
        };
        if profile.process != inner.name() {
            return Err(format!(
                "the service {} runs {}, not {}",
                profile.id,
                profile.process,
                inner.name()
            ));
        }
        let own = inner.outputs();
        let outputs = if info.upload.is_empty() {
            own
        } else {
            let mut out = Vec::new();
            for u in &info.upload {
                let o = match u.as_str() {
                    "3mf" => Output::Mesh("3mf"),
                    "stl" => Output::Mesh("stl"),
                    "step" => Output::Step,
                    other => match own.iter().find(|o| o.ext() == other) {
                        Some(o) => *o,
                        None => {
                            let mut can = vec!["3mf", "stl", "step"];
                            for o in &own {
                                if !can.contains(&o.ext()) {
                                    can.push(o.ext());
                                }
                            }
                            return Err(format!(
                                "service.upload: {} writes no `.{other}`; it can write {}",
                                inner.name(),
                                can.join(" ")
                            ));
                        }
                    },
                };
                out.push(o);
            }
            out
        };
        let make_labels = with_finish(inner.make_labels());
        Ok(Service {
            inner,
            profile,
            info,
            outputs,
            make_labels,
        })
    }

    /// What the service offers: `[service]`.
    pub fn info(&self) -> &ServiceInfo {
        &self.info
    }

    /// The target it wraps.
    pub fn inner(&self) -> &dyn Process {
        self.inner.as_ref()
    }

    /// Whether `make … finish: <id>` names a finish the service offers.
    pub fn check_finish(&self, id: &str) -> Result<(), String> {
        if self.info.finishes.iter().any(|f| f == id) {
            return Ok(());
        }
        Err(if self.info.finishes.is_empty() {
            format!(
                "the service {} lists no finishes: add `finishes = [\"{id}\"]` to its [service]",
                self.profile.id
            )
        } else {
            format!(
                "the service {} has no finish `{id}`; it has {}",
                self.profile.id,
                self.info.finishes.join(" ")
            )
        })
    }

    /// The finish for a job, and why: the override, else the first that
    /// says `smooth` for a `finish smooth`, else the service's default.
    fn finish_choice(&self, job: &Job) -> Option<Choice> {
        let first = self.info.finishes.first()?;
        let smooth: Vec<String> = job
            .requirements
            .iter()
            .filter(|r| r.kind == ReqKind::Finish(Finish::Smooth))
            .map(|r| r.name.clone())
            .collect();
        let smoothing = self.info.finishes.iter().find(|f| f.contains("smooth"));
        let (derived, why) = match (smooth.is_empty(), smoothing) {
            (false, Some(f)) => (f, format!("for {}", smooth.join(", "))),
            (false, None) => (
                first,
                "the service's default: it lists no smoothing finish".to_string(),
            ),
            (true, _) => (first, "the service's default".to_string()),
        };
        Some(match &job.overrides.finish {
            Some(f) => Choice {
                name: "finish",
                value: f.clone(),
                overridden: true,
                why: Some(format!("derived: {derived}")),
            },
            None => Choice {
                name: "finish",
                value: derived.clone(),
                overridden: false,
                why: Some(why),
            },
        })
    }
}

impl Process for Service {
    fn check_finish(&self, id: &str) -> Result<(), String> {
        Service::check_finish(self, id)
    }

    fn name(&self) -> &'static str {
        self.inner.name()
    }

    fn source(&self) -> String {
        self.profile.describe()
    }

    fn value(&self, name: &str) -> Option<Result<Quantity, String>> {
        self.inner.value(name)
    }

    fn value_names(&self) -> Vec<String> {
        self.inner.value_names()
    }

    fn profile(&self) -> Option<&Profile> {
        Some(&self.profile)
    }

    fn make_labels(&self) -> &'static [&'static str] {
        self.make_labels
    }

    fn check_material(&self, id: &str) -> Result<(), String> {
        self.inner.check_material(id)
    }

    fn outputs(&self) -> Vec<Output> {
        self.outputs.clone()
    }

    fn write(&self, ext: &str, job: &Job) -> Result<Vec<u8>, String> {
        self.inner.write(ext, job)
    }

    fn derive(&self, job: &Job) -> Derivation {
        let mut d = self.inner.derive(job);
        d.source = self.source();
        let finish = self.finish_choice(job);
        if let Some(f) = &finish {
            if !f.overridden {
                d.pins.push(("finish", f.value.clone()));
            }
            d.settings.push(f.clone());
        }
        // the upload and the url are the order sheet's rows, not details of
        // the material
        for (r, s) in job.requirements.iter().zip(d.statuses.iter_mut()) {
            match (&r.kind, &finish) {
                (ReqKind::Finish(Finish::Smooth), Some(f)) if f.value.contains("smooth") => {
                    s.status = Status::Met;
                    s.notes
                        .insert(0, format!("finish {} from the service", f.value));
                }
                (ReqKind::Finish(Finish::Smooth), Some(f)) => {
                    s.notes.insert(
                        0,
                        format!(
                            "finish {}: not a smoothing finish; {}",
                            f.value,
                            match self.info.finishes.iter().find(|x| x.contains("smooth")) {
                                Some(x) => format!("the service offers {x}"),
                                None => "the service lists none".into(),
                            }
                        ),
                    );
                }
                (ReqKind::Finish(_), Some(f)) => {
                    s.notes
                        .insert(0, format!("finish {} from the service", f.value));
                }
                (ReqKind::Quantity(n), _) => {
                    s.status = Status::Met;
                    s.notes = vec![format!("the order sheet asks the service for {n}")];
                }
                _ => {}
            }
        }
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::tests::cuboid;
    use crate::laser::Laser;
    use crate::powder::Powder;
    use crate::powder::tests::{job, req};
    use crate::profile::{self, Origin};
    use crate::{Configure, Overrides, order};

    fn bundled(id: &str) -> Arc<Profile> {
        Arc::new(Profile::parse(id, profile::bundled(id).unwrap(), Origin::Bundled).unwrap())
    }

    fn sls() -> Service {
        let p = bundled("generic/sls-pa12");
        let inner = Powder::from_profile(p.clone()).unwrap();
        Service::new(Arc::new(inner), p).unwrap()
    }

    #[test]
    fn a_powder_service_uploads_and_finishes() {
        let t = sls();
        assert_eq!(t.name(), "sls");
        assert_eq!(t.outputs(), vec![Output::Mesh("3mf"), Output::Step]);
        assert_eq!(t.make_labels(), &["material", "rotate", "finish"]);
        // the same list each time
        assert!(std::ptr::eq(t.make_labels(), sls().make_labels()));
        assert!(
            t.source()
                .starts_with("service generic/sls-pa12: Generic SLS service (PA12), bundled, ")
        );
        assert_eq!(t.value("escape_d"), Some(Ok(Quantity::Length(4.0))));
        let s = cuboid([0.0; 3], [20.0; 3]);
        let ov = Overrides::default();
        let d = t.derive(&job(&s, &[], &ov));
        let f = d.settings.iter().find(|c| c.name == "finish").unwrap();
        assert_eq!(f.value, "raw");
        assert!(d.pins.contains(&("finish", "raw".to_string())));
        assert_eq!(
            t.outputs(),
            vec![Output::Mesh("3mf"), Output::Step],
            "from `upload`"
        );
        assert!(d.source.starts_with("service "));
        // a smooth finish chooses vapor smoothing and is met
        let reqs = [
            req("nice", ReqKind::Finish(Finish::Smooth)),
            req("batch", ReqKind::Quantity(20)),
        ];
        let d = t.derive(&job(&s, &reqs, &ov));
        let f = d.settings.iter().find(|c| c.name == "finish").unwrap();
        assert_eq!(f.value, "vapor_smoothed");
        assert_eq!(f.why.as_deref(), Some("for nice"));
        assert_eq!(d.statuses[0].status, Status::Met);
        assert_eq!(d.statuses[1].status, Status::Met);
        assert_eq!(
            d.statuses[1].notes,
            vec!["the order sheet asks the service for 20"]
        );
        // an override wins, and a raw finish leaves smooth unverified
        let ov = Overrides {
            finish: Some("dyed_black".into()),
            ..Overrides::default()
        };
        let d = t.derive(&job(&s, &reqs, &ov));
        let f = d.settings.iter().find(|c| c.name == "finish").unwrap();
        assert!(f.overridden);
        assert_eq!(f.why.as_deref(), Some("derived: vapor_smoothed"));
        assert!(!d.pins.iter().any(|(l, _)| *l == "finish"));
        assert_eq!(d.statuses[0].status, Status::Unverified);
        assert!(d.statuses[0].notes[0].contains("offers vapor_smoothed"));
        assert!(t.check_finish("dyed_black").is_ok());
        let e = t.check_finish("gold").unwrap_err();
        assert!(
            e.contains("has no finish `gold`; it has raw dyed_black vapor_smoothed"),
            "{e}"
        );
    }

    #[test]
    fn upload_formats_and_kinds() {
        let src = profile::bundled("generic/sls-pa12").unwrap().replace(
            "upload = [\"3mf\", \"step\"]",
            "upload = [\"stl\", \"dxf\"]",
        );
        let p = Arc::new(Profile::parse("x/s", &src, Origin::Bundled).unwrap());
        let inner = Arc::new(Powder::from_profile(p.clone()).unwrap());
        let e = Service::new(inner.clone(), p).unwrap_err();
        assert!(
            e.contains("sls writes no `.dxf`; it can write 3mf stl step"),
            "{e}"
        );
        // a machine profile is not a service
        let k1 = bundled("creality/k1");
        assert!(
            Service::new(inner.clone(), k1)
                .unwrap_err()
                .contains("not a service")
        );
        // a service of another process
        let mjf = bundled("generic/mjf-pa12");
        assert!(
            Service::new(inner, mjf)
                .unwrap_err()
                .contains("runs mjf, not sls")
        );
        // no upload: the process's own outputs
        let src = profile::bundled("generic/sls-pa12")
            .unwrap()
            .replace("upload = [\"3mf\", \"step\"]\n", "");
        let p = Arc::new(Profile::parse("x/s", &src, Origin::Bundled).unwrap());
        let inner = Arc::new(Powder::from_profile(p.clone()).unwrap());
        let t = Service::new(inner, p).unwrap();
        assert_eq!(t.outputs(), vec![Output::Mesh("3mf")]);
    }

    #[test]
    fn a_sheet_service_compensates_the_kerf() {
        let p = bundled("generic/sheet-metal");
        let inner = Laser::from_profile(p.clone()).unwrap();
        assert!(inner.kerf_compensated);
        assert_eq!(inner.bed, Some([1100.0, 750.0]));
        let t = Service::new(Arc::new(inner), p).unwrap();
        assert_eq!(t.outputs(), vec![Output::File("dxf")]);
        assert_eq!(t.make_labels(), &["stock", "finish"]);
        assert_eq!(t.value("kerf"), Some(Ok(Quantity::Length(0.0))));
        let s = cuboid([0.0; 3], [100.0, 50.0, 3.2]);
        let ov = Overrides::default();
        let j = job(&s, &[], &ov);
        let d = t.derive(&j);
        assert_eq!(d.material.as_ref().unwrap().value, "aluminium 5052 3.2mm");
        let k = d.settings.iter().find(|c| c.name == "kerf").unwrap();
        assert_eq!(k.value, "0mm");
        assert_eq!(
            k.why.as_deref(),
            Some("compensated by the service: draw the part at its nominal size")
        );
        let rules: Vec<&str> = d.checks.iter().map(|c| c.rule).collect();
        assert_eq!(
            rules,
            vec![
                "laser/plate",
                "laser/thickness",
                "laser/min_web",
                "laser/min_hole",
                "laser/bed"
            ]
        );
        let dxf = String::from_utf8(t.write("dxf", &j).unwrap()).unwrap();
        assert!(dxf.contains("kerf compensated by the service"), "{dxf}");
        // the order sheet says so, with the service's rows
        let files = vec!["panel.dxf".to_string()];
        let o = order::sheet(&t, &j, &d, &files);
        assert!(
            o.contains("| service | Generic sheet-cutting service (profile `generic/sheet-metal`"),
            "{o}"
        );
        assert!(o.contains("| finish | raw |"), "{o}");
        assert!(o.contains("| upload | `panel.dxf` |"), "{o}");
        assert!(o.contains("nominal size"), "{o}");
        assert!(o.contains("| notes | One part per file"), "{o}");
        assert!(!o.contains("setting | finish"), "{o}");
    }
}
