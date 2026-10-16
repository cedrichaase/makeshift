//! Machine profiles (spec §16.7, research note §3.4): one TOML file per
//! machine, named by `via: "<dir>/<name>"`. A profile is data: the
//! process, the machine's values, and the materials or stock it has, with
//! datasheet overrides of the bundled table.
//!
//! This module parses a profile's text; finding the file is the
//! evaluator's job (next to the source, then the user's profiles, then the
//! ones bundled here), so the crate reads no files.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::materials::{self, Material, MaterialOverride, Price, Stock};

/// The profiles bundled with makeshift, by id. They are versioned with the
/// language, like the material table.
pub const BUNDLED: &[(&str, &str)] = &[
    ("creality/k1", include_str!("../profiles/creality/k1.toml")),
    (
        "elegoo/saturn-4-ultra-16k",
        include_str!("../profiles/elegoo/saturn-4-ultra-16k.toml"),
    ),
    (
        "anycubic/photon-mono-m7-pro",
        include_str!("../profiles/anycubic/photon-mono-m7-pro.toml"),
    ),
    (
        "generic/sls-pa12",
        include_str!("../profiles/generic/sls-pa12.toml"),
    ),
    (
        "generic/mjf-pa12",
        include_str!("../profiles/generic/mjf-pa12.toml"),
    ),
    (
        "generic/sheet-metal",
        include_str!("../profiles/generic/sheet-metal.toml"),
    ),
    (
        "carbide3d/shapeoko-5-pro-4x4",
        include_str!("../profiles/carbide3d/shapeoko-5-pro-4x4.toml"),
    ),
    (
        "sienci/longmill-mk2-48x30",
        include_str!("../profiles/sienci/longmill-mk2-48x30.toml"),
    ),
];

/// Where a profile was found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    /// `profiles/<id>.toml` next to the source: the reproducible place.
    Project(String),
    /// The user's profile directory: the file then depends on the machine.
    User(String),
    Bundled,
}

/// A parsed profile. The process reads [`Profile::machine`] and
/// [`Profile::values`] and builds its materials or stock with
/// [`Profile::materials`] / [`Profile::stock`].
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    /// As written in `via:`.
    pub id: String,
    pub name: String,
    /// A machine, or a service that makes the part for you.
    pub kind: Kind,
    pub process: String,
    /// Who runs the machine, for the order sheet.
    pub contact: Option<String>,
    /// Whether `make` writes `<body>.order.md`.
    pub order_sheet: bool,
    pub origin: Origin,
    /// FNV-1a 64 of the file's bytes, hex: outputs record it.
    pub hash: String,
    pub machine: toml::Table,
    pub values: toml::Table,
    raw_materials: Vec<RawMaterial>,
    raw_stock: Vec<RawStock>,
    /// `[slicer]`: what the 3MF tells the slicer (§16.7).
    pub slicer: Slicer,
    /// `[service]`: `Some` exactly for a service profile.
    pub service: Option<ServiceInfo>,
}

/// What a profile describes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A machine you run, or a makerspace runs.
    Machine,
    /// A service you upload files to and order from.
    Service,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Kind::Machine => "machine",
            Kind::Service => "service",
        }
    }
}

/// The upload formats a service profile may ask for.
pub const UPLOADS: &[&str] = &["3mf", "stl", "step", "svg", "dxf"];

/// A service profile's `[service]`: what it accepts and offers. Makeshift
/// never fetches anything from it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ServiceInfo {
    /// Shown on the order sheet, never fetched.
    pub url: Option<String>,
    /// What `make` writes for it, by extension (one of [`UPLOADS`]);
    /// empty: the process's own outputs.
    pub upload: Vec<String>,
    /// The finishes it offers, by id; the first is the default.
    pub finishes: Vec<String>,
    /// Laser and router services: the service offsets the cut itself, so
    /// the files are drawn at nominal size.
    pub kerf_compensated: bool,
    /// Free text for the order sheet.
    pub notes: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawService {
    url: Option<String>,
    #[serde(default)]
    upload: Vec<String>,
    #[serde(default)]
    finishes: Vec<String>,
    #[serde(default)]
    kerf_compensated: bool,
    notes: Option<String>,
}

/// The slicer presets a profile names, written into the 3MF so OrcaSlicer
/// opens it on this machine (`crate::slicer`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slicer {
    /// The printer preset: `Creality K1 (0.4 nozzle)`.
    pub printer: Option<String>,
    /// The print (process) preset the derived settings start from.
    pub print: Option<String>,
    /// OrcaSlicer's bed type (`curr_bed_type`: `High Temp Plate`,
    /// `Textured PEI Plate`, …); without it, Orca's default for printers
    /// that name none.
    pub bed: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProfile {
    profile: Header,
    #[serde(default)]
    machine: toml::Table,
    #[serde(default)]
    values: toml::Table,
    #[serde(default)]
    material: Vec<RawMaterial>,
    #[serde(default)]
    stock: Vec<RawStock>,
    #[serde(default)]
    slicer: Slicer,
    service: Option<RawService>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    name: String,
    kind: String,
    process: String,
    contact: Option<String>,
    /// Default: false for a machine, true for a service.
    order_sheet: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMaterial {
    id: String,
    /// The bundled material a new id starts from.
    base: Option<String>,
    spool: Option<String>,
    price: Option<String>,
    /// The slicer's filament preset.
    slicer: Option<String>,
    #[serde(rename = "override")]
    over: Option<toml::Table>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStock {
    id: String,
    material: Option<String>,
    thickness: Option<f64>,
    kerf: Option<f64>,
    min_web: Option<f64>,
    min_hole: Option<f64>,
    sheet: Option<[f64; 2]>,
    price: Option<String>,
    settings: Option<BTreeMap<String, toml::Value>>,
}

/// FNV-1a, 64 bit: a content hash for telling profile versions apart, not
/// a security measure.
pub fn hash(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Whether `id` is a well-formed profile id: `/`-separated parts of
/// lowercase letters, digits, `_`, `-` and `.`, no `..`.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.split('/').all(|p| {
            !p.is_empty()
                && p != "."
                && p != ".."
                && p.chars().all(|c| {
                    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '.')
                })
        })
}

pub fn bundled(id: &str) -> Option<&'static str> {
    BUNDLED.iter().find(|(i, _)| *i == id).map(|(_, s)| *s)
}

/// A name the language can write: `dyed_black`.
fn word(s: &str) -> bool {
    s.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Checks a service profile's `[service]` (which may be left out).
fn service_info(raw: Option<RawService>, process: &str) -> Result<ServiceInfo, String> {
    let Some(r) = raw else {
        return Ok(ServiceInfo::default());
    };
    for (i, u) in r.upload.iter().enumerate() {
        if !UPLOADS.contains(&u.as_str()) {
            return Err(format!(
                "service.upload: `{u}` is not a format makeshift writes; it writes {}",
                UPLOADS.join(" ")
            ));
        }
        if r.upload[..i].contains(u) {
            return Err(format!("service.upload: `{u}` is listed twice"));
        }
    }
    for (i, f) in r.finishes.iter().enumerate() {
        if !word(f) {
            return Err(format!(
                "service.finishes: `{f}` is not a name the language can write (lowercase letters, digits and `_`, `dyed_black`)"
            ));
        }
        if r.finishes[..i].contains(f) {
            return Err(format!("service.finishes: `{f}` is listed twice"));
        }
    }
    if r.kerf_compensated && process != "laser" {
        return Err(format!(
            "service.kerf_compensated is for laser services (a router has no kerf); this one is {process}"
        ));
    }
    Ok(ServiceInfo {
        url: r.url,
        upload: r.upload,
        finishes: r.finishes,
        kerf_compensated: r.kerf_compensated,
        notes: r.notes,
    })
}

impl Profile {
    pub fn parse(id: &str, src: &str, origin: Origin) -> Result<Profile, String> {
        let raw: RawProfile = toml::from_str(src).map_err(|e| e.message().to_string())?;
        let kind = match raw.profile.kind.as_str() {
            "machine" => Kind::Machine,
            "service" => Kind::Service,
            k => {
                return Err(format!(
                    "profile.kind: `{k}`; a profile is a `machine` or a `service`"
                ));
            }
        };
        let process = raw.profile.process;
        let service = match (kind, raw.service) {
            (Kind::Machine, Some(_)) => {
                return Err(
                    "[service] is for service profiles: this one has `kind = \"machine\"`".into(),
                );
            }
            (Kind::Machine, None) => None,
            (Kind::Service, s) => Some(service_info(s, &process)?),
        };
        Ok(Profile {
            id: id.into(),
            name: raw.profile.name,
            kind,
            process,
            contact: raw.profile.contact,
            order_sheet: raw.profile.order_sheet.unwrap_or(kind == Kind::Service),
            origin,
            hash: hash(src.as_bytes()),
            machine: raw.machine,
            values: raw.values,
            raw_materials: raw.material,
            raw_stock: raw.stock,
            slicer: raw.slicer,
            service,
        })
    }

    /// `profile creality/k1: Creality K1, bundled, a3f825a9` (`service
    /// generic/sls-pa12: …` for a service), for the report and the outputs.
    pub fn describe(&self) -> String {
        let place = match &self.origin {
            Origin::Project(p) => p.clone(),
            Origin::User(p) => format!(
                "{p} (your profiles: a copy in profiles/ next to the file would make it reproducible)"
            ),
            Origin::Bundled => "bundled".into(),
        };
        let what = match self.kind {
            Kind::Machine => "profile",
            Kind::Service => "service",
        };
        format!(
            "{what} {}: {}, {place}, {}",
            self.id,
            self.name,
            self.short_hash()
        )
    }

    pub fn short_hash(&self) -> &str {
        &self.hash[..8]
    }

    /// The materials the machine has, in the profile's order (the final
    /// tie-break), with its overrides applied. An empty list means the
    /// profile names none: then every bundled one of the process.
    pub fn materials(&self) -> Result<Vec<Material>, String> {
        let mut out: Vec<Material> = Vec::new();
        for r in &self.raw_materials {
            let what = format!("material `{}`", r.id);
            if out.iter().any(|m| m.id == r.id) {
                return Err(format!("{what} is listed twice"));
            }
            let base_id = r.base.as_deref().unwrap_or(&r.id);
            let base = materials::lookup(base_id)
                .filter(|m| m.processes.contains(&self.process))
                .ok_or_else(|| {
                    let ids: Vec<&str> = materials::for_process(&self.process)
                        .iter()
                        .map(|m| m.id.as_str())
                        .collect();
                    match &r.base {
                        Some(b) => format!("{what}: `base = \"{b}\"` is not a bundled {} material; there are {}", self.process, ids.join(" ")),
                        None => format!(
                            "{what} is not a bundled {} material ({}); a new one names the one it starts from with `base = \"pla\"`",
                            self.process,
                            ids.join(" ")
                        ),
                    }
                })?;
            if r.base.is_some() && materials::lookup(&r.id).is_some() {
                return Err(format!(
                    "{what} is a bundled material already: change it with `override`, without `base`"
                ));
            }
            let mut m = base.clone();
            m.id = r.id.clone();
            if let Some(t) = &r.over {
                let o: MaterialOverride = t
                    .clone()
                    .try_into()
                    .map_err(|e: toml::de::Error| format!("{what}, override: {}", e.message()))?;
                o.apply(&mut m)?;
            }
            m.spool = r.spool.clone();
            m.slicer = r.slicer.clone();
            m.price = r
                .price
                .as_deref()
                .map(Price::parse)
                .transpose()
                .map_err(|e| format!("{what}: {e}"))?;
            out.push(m);
        }
        Ok(out)
    }

    /// The stock the machine has, in the profile's order, each with its
    /// material. A bundled id starts from the bundled stock; a new one
    /// gives `material`, `thickness`, `kerf` and `min_web`.
    pub fn stock(&self) -> Result<Vec<(Stock, Material)>, String> {
        let mut out: Vec<(Stock, Material)> = Vec::new();
        for r in &self.raw_stock {
            let what = format!("stock `{}`", r.id);
            if out.iter().any(|(s, _)| s.id == r.id) {
                return Err(format!("{what} is listed twice"));
            }
            let mut s = match materials::stock(&r.id) {
                Some(s) => s.clone(),
                None => {
                    let need = |f: &str, v: Option<f64>| {
                        v.ok_or_else(|| {
                            format!("{what} is not bundled, so it needs `{f}` (`material`, `thickness`, `kerf`, `min_web`)")
                        })
                    };
                    // a router's stock has no kerf: the tool is a value of
                    // its own
                    let kerf = if self.process == "laser" {
                        need("kerf", r.kerf)?
                    } else {
                        r.kerf.unwrap_or(0.0)
                    };
                    Stock {
                        id: r.id.clone(),
                        material: r.material.clone().ok_or_else(|| {
                            format!("{what} is not bundled, so it needs `material` (`material`, `thickness`, `kerf`, `min_web`)")
                        })?,
                        thickness: need("thickness", r.thickness)?,
                        kerf,
                        min_web: need("min_web", r.min_web)?,
                        min_hole: None,
                        processes: vec![self.process.clone()],
                        sheet: None,
                        price: None,
                        settings: Vec::new(),
                    }
                }
            };
            if let Some(m) = &r.material {
                s.material = m.clone();
            }
            for (v, slot) in [
                (r.thickness, &mut s.thickness),
                (r.kerf, &mut s.kerf),
                (r.min_web, &mut s.min_web),
            ] {
                if let Some(v) = v {
                    *slot = v;
                }
            }
            if let Some(h) = r.min_hole {
                s.min_hole = Some(h);
            }
            if s.thickness <= 0.0
                || s.kerf < 0.0
                || s.min_web < 0.0
                || s.min_hole.is_some_and(|h| h <= 0.0)
            {
                return Err(format!(
                    "{what}: thickness and min_hole must be positive, kerf and min_web not negative"
                ));
            }
            if let Some(sh) = r.sheet {
                if sh[0] <= 0.0 || sh[1] <= 0.0 {
                    return Err(format!("{what}: sheet takes its size, `[600, 300]`"));
                }
                s.sheet = Some(sh);
            }
            s.price = r
                .price
                .as_deref()
                .map(Price::parse)
                .transpose()
                .map_err(|e| format!("{what}: {e}"))?;
            for (k, v) in r.settings.iter().flatten() {
                let v = match v {
                    toml::Value::String(x) => x.clone(),
                    toml::Value::Integer(x) => x.to_string(),
                    toml::Value::Float(x) => crate::num(*x),
                    toml::Value::Boolean(x) => x.to_string(),
                    _ => {
                        return Err(format!(
                            "{what}: settings.{k} must be a number, word or bool"
                        ));
                    }
                };
                s.settings.push((k.clone(), v));
            }
            let process = self.process.as_str();
            let m = materials::lookup(&s.material)
                .filter(|m| m.processes.iter().any(|p| p == process))
                .ok_or_else(|| {
                    let ids: Vec<&str> = materials::for_process(process)
                        .iter()
                        .map(|m| m.id.as_str())
                        .collect();
                    format!(
                        "{what}: `{}` is not a bundled {process} material; there are {}",
                        s.material,
                        ids.join(" ")
                    )
                })?;
            if !s.processes.iter().any(|p| p == process) {
                s.processes.push(process.to_string());
            }
            let sm = materials::stock_as_material(&s, m);
            out.push((s, sm));
        }
        Ok(out)
    }

    pub fn lists_materials(&self) -> bool {
        !self.raw_materials.is_empty()
    }

    /// Fails on a `[machine]` key the process doesn't know. (`[values]`
    /// is open: a key it doesn't set is a value of its own.)
    pub fn known_keys(&self, machine: &[&str]) -> Result<(), String> {
        if let Some(k) = self.machine.keys().find(|k| !machine.contains(&k.as_str())) {
            return Err(format!(
                "machine.{k}: a {} profile's [machine] has {}",
                self.process,
                machine.join(" ")
            ));
        }
        Ok(())
    }
}

/// A length from a profile: a bare number is mm, else a string with `mm`.
pub fn length(t: &toml::Table, table: &str, key: &str) -> Result<Option<f64>, String> {
    let Some(v) = t.get(key) else { return Ok(None) };
    let bad = || format!("{table}.{key}: expected a length, a number in mm or `\"0.4mm\"`");
    let x = match v {
        toml::Value::Integer(i) => *i as f64,
        toml::Value::Float(f) => *f,
        toml::Value::String(s) => match materials::quantity(s) {
            Some((x, "mm")) => x,
            _ => return Err(bad()),
        },
        _ => return Err(bad()),
    };
    if x < 0.0 {
        return Err(format!("{table}.{key} can't be negative"));
    }
    Ok(Some(x))
}

/// A profile's own `[values]`: every key but `known`, as a target value. A
/// bare number is a length in mm; strings take `mm` or `deg`.
pub fn extra_values(
    t: &toml::Table,
    known: &[&str],
    taken: &[&str],
) -> Result<Vec<(String, crate::Quantity)>, String> {
    let mut out = Vec::new();
    for (k, v) in t {
        if known.contains(&k.as_str()) {
            continue;
        }
        if taken.contains(&k.as_str()) {
            return Err(format!(
                "values.{k}: `{k}` is not set in a profile; the profile's [values] set {}",
                known.join(" ")
            ));
        }
        let ident = k.chars().next().is_some_and(|c| c.is_ascii_lowercase())
            && k.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if !ident {
            return Err(format!(
                "values.{k}: a value's name is a lowercase name, `snap_clearance`"
            ));
        }
        let q = match v {
            toml::Value::Boolean(b) => crate::Quantity::Bool(*b),
            toml::Value::String(s) if materials::quantity(s).is_some_and(|(_, u)| u == "deg") => {
                crate::Quantity::Angle(materials::quantity(s).expect("checked").0)
            }
            _ => match length(t, "values", k) {
                Ok(Some(x)) => crate::Quantity::Length(x),
                _ => {
                    return Err(format!(
                        "values.{k}: expected a length (a number in mm, `\"0.4mm\"`), an angle (`\"45deg\"`) or true/false"
                    ));
                }
            },
        };
        out.push((k.clone(), q));
    }
    Ok(out)
}

/// An angle from a profile: a bare number is degrees, else `"45deg"`.
pub fn angle(t: &toml::Table, table: &str, key: &str) -> Result<Option<f64>, String> {
    let Some(v) = t.get(key) else { return Ok(None) };
    let bad = || format!("{table}.{key}: expected an angle, a number in deg or `\"45deg\"`");
    Ok(Some(match v {
        toml::Value::Integer(i) => *i as f64,
        toml::Value::Float(f) => *f,
        toml::Value::String(s) => match materials::quantity(s) {
            Some((x, "deg")) => x,
            _ => return Err(bad()),
        },
        _ => return Err(bad()),
    }))
}

pub fn boolean(t: &toml::Table, table: &str, key: &str) -> Result<Option<bool>, String> {
    match t.get(key) {
        None => Ok(None),
        Some(toml::Value::Boolean(b)) => Ok(Some(*b)),
        Some(_) => Err(format!("{table}.{key}: expected true or false")),
    }
}

/// A list of `n` lengths: `bed = [250, 210, 220]`.
pub fn lengths(
    t: &toml::Table,
    table: &str,
    key: &str,
    n: usize,
) -> Result<Option<Vec<f64>>, String> {
    let Some(v) = t.get(key) else { return Ok(None) };
    let bad = || format!("{table}.{key}: expected {n} lengths in mm");
    let toml::Value::Array(a) = v else {
        return Err(bad());
    };
    if a.len() != n {
        return Err(bad());
    }
    let mut out = Vec::new();
    for x in a {
        out.push(match x {
            toml::Value::Integer(i) if *i > 0 => *i as f64,
            toml::Value::Float(f) if *f > 0.0 => *f,
            _ => return Err(bad()),
        });
    }
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LASER: &str = r#"
[profile]
name = "Epilog"
kind = "machine"
process = "laser"

[machine]
bed = [610, 305]

[[stock]]
id = "plywood_6mm"
thickness = 6.2
kerf = 0.18
sheet = [600, 300]
price = "4EUR/sheet"
settings = { power = 100, speed = 12, passes = 1 }

[[stock]]
id = "oak_4mm"
material = "birch_plywood"
thickness = 4
kerf = 0.2
min_web = 2
"#;

    #[test]
    fn bundled_profiles_parse() {
        for (id, src) in BUNDLED {
            let p = Profile::parse(id, src, Origin::Bundled).unwrap();
            let (ms, st) = (p.materials().unwrap(), p.stock().unwrap());
            // a resin printer prints any resin: no list
            assert!(
                p.process == "resin" || !ms.is_empty() || !st.is_empty(),
                "{id}"
            );
        }
    }

    #[test]
    fn stock_from_a_profile() {
        let p = Profile::parse("x/epilog", LASER, Origin::Bundled).unwrap();
        let st = p.stock().unwrap();
        assert_eq!(st[0].0.thickness, 6.2);
        assert_eq!(st[0].0.min_web, 3.0, "kept from the bundled stock");
        assert_eq!(st[0].0.settings[0], ("passes".into(), "1".into()));
        assert_eq!(st[0].1.name, "birch plywood 6.2mm");
        assert_eq!(st[1].0.id, "oak_4mm");
        let bad = LASER.replace("min_web = 2\n", "");
        let p = Profile::parse("x/epilog", &bad, Origin::Bundled).unwrap();
        assert!(p.stock().unwrap_err().contains("needs `min_web`"));
    }

    #[test]
    fn materials_with_overrides_and_bases() {
        let src = r#"
[profile]
name = "P"
kind = "machine"
process = "fdm"

[[material]]
id = "petg"
price = "28EUR/kg"
override = { temp_max = "75degC", chemicals = { acetone = "fair" } }

[[material]]
id = "pla_cf"
base = "pla"
override = { name = "PLA-CF", needs = ["hardened_nozzle"], stiffness = 5 }
"#;
        let p = Profile::parse("x/p", src, Origin::Bundled).unwrap();
        let ms = p.materials().unwrap();
        assert_eq!(ms[0].temp_max, 75.0);
        assert_eq!(ms[0].chemicals["acetone"], materials::Rating::Fair);
        assert_eq!(ms[0].chemicals["oil"], materials::Rating::Good);
        assert_eq!(ms[0].price.as_ref().unwrap().describe(), "28EUR/kg");
        assert_eq!(ms[1].name, "PLA-CF");
        assert_eq!(ms[1].needs, vec!["hardened_nozzle".to_string()]);
        let twice = format!("{src}\n[[material]]\nid = \"petg\"\n");
        let unitless = src.replace("\"75degC\"", "\"75\"");
        for (bad, msg) in [
            (twice, "listed twice"),
            (unitless, "expected a value in degC"),
        ] {
            let p = Profile::parse("x/p", &bad, Origin::Bundled).unwrap();
            let e = p.materials().unwrap_err();
            assert!(e.contains(msg), "{e}");
        }
        let s = src.replace("base = \"pla\"", "");
        let e = Profile::parse("x/p", &s, Origin::Bundled)
            .unwrap()
            .materials()
            .unwrap_err();
        assert!(e.contains("with `base = \"pla\"`"), "{e}");
    }

    #[test]
    fn header_and_ids() {
        assert!(valid_id("creality/k1"));
        assert!(valid_id("my-space/prusa_mk4.s"));
        for bad in ["", "/x", "a//b", "../x", "A/b", "a/b/"] {
            assert!(!valid_id(bad), "{bad}");
        }
        // a service needs no [service]; it writes an order sheet
        let p = Profile::parse(
            "s",
            "[profile]\nname = \"S\"\nkind = \"service\"\nprocess = \"sls\"\n",
            Origin::Bundled,
        )
        .unwrap();
        assert_eq!(p.kind, Kind::Service);
        assert!(p.order_sheet);
        assert_eq!(p.service, Some(ServiceInfo::default()));
        assert!(p.describe().starts_with("service s: S, bundled, "));
        assert!(Profile::parse("s", "[profile]\nname = \"S\"\n", Origin::Bundled).is_err());
        assert_eq!(hash(b""), "cbf29ce484222325");
    }

    #[test]
    fn service_sections() {
        let src = r#"
[profile]
name = "Cut"
kind = "service"
process = "laser"
contact = "orders@example.com"

[service]
url = "https://example.com/upload"
upload = ["dxf", "step"]
finishes = ["raw", "deburred"]
kerf_compensated = true
notes = "one part per file"
"#;
        let p = Profile::parse("x/cut", src, Origin::Bundled).unwrap();
        let s = p.service.as_ref().unwrap();
        assert_eq!(s.upload, vec!["dxf".to_string(), "step".into()]);
        assert_eq!(s.finishes[0], "raw");
        assert!(s.kerf_compensated);
        assert_eq!(s.notes.as_deref(), Some("one part per file"));
        assert!(p.order_sheet);
        for (bad, msg) in [
            (
                src.replace("\"service\"", "\"machine\""),
                "[service] is for service profiles",
            ),
            (
                src.replace("\"dxf\", ", "\"obj\", "),
                "`obj` is not a format",
            ),
            (
                src.replace("\"step\"]", "\"dxf\"]"),
                "`dxf` is listed twice",
            ),
            (
                src.replace("\"deburred\"", "\"Deburred\""),
                "not a name the language",
            ),
            (
                src.replace("\"laser\"", "\"sls\""),
                "kerf_compensated is for laser",
            ),
            (src.replace("notes =", "note ="), "unknown field `note`"),
        ] {
            let e = Profile::parse("x/cut", &bad, Origin::Bundled).unwrap_err();
            assert!(e.contains(msg), "{msg}: {e}");
        }
        let quiet = src.replace("contact =", "order_sheet = false\ncontact =");
        assert!(
            !Profile::parse("x/cut", &quiet, Origin::Bundled)
                .unwrap()
                .order_sheet
        );
    }
}
