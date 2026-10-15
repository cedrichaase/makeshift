//! The bundled material table (`materials.toml`), parsed once.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;

/// How well a material resists something (UV, moisture, a chemical).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Rating {
    None,
    Poor,
    Fair,
    Good,
}

impl Rating {
    pub fn word(self) -> &'static str {
        match self {
            Rating::None => "none",
            Rating::Poor => "poor",
            Rating::Fair => "fair",
            Rating::Good => "good",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    pub id: String,
    pub name: String,
    pub processes: Vec<String>,
    /// g/cm³.
    pub density: f64,
    /// degC.
    pub temp_max: f64,
    pub temp_min: f64,
    pub uv: Rating,
    pub moisture: Rating,
    pub chemicals: BTreeMap<String, Rating>,
    pub contact: Vec<String>,
    pub stiffness: u8,
    pub toughness: u8,
    pub ease: u8,
    pub cost: u8,
    pub needs: Vec<String>,
    /// Typical strength, MPa (tensile or flexural yield, or the breaking
    /// strength of a brittle material), for the strength estimate (§16.9).
    pub strength: f64,
    /// Across the layers of a print, MPa (the layer bond); the same as
    /// `strength` for materials that aren't printed in layers.
    pub layer_strength: f64,
    /// What a profile says about it: `Prusament PLA, black`.
    pub spool: Option<String>,
    /// A profile's price for it.
    pub price: Option<Price>,
    /// The slicer's filament preset for it, from a profile.
    pub slicer: Option<String>,
}

/// A price from a profile: `"25EUR/kg"`, `"4EUR/sheet"`.
#[derive(Clone, Debug, PartialEq)]
pub struct Price {
    pub amount: f64,
    pub currency: String,
    /// `kg`, `g`, `cm3` or `sheet`.
    pub per: String,
}

impl Price {
    pub fn parse(s: &str) -> Result<Price, String> {
        let bad = || {
            format!("price {s:?}: write an amount, a currency and what it is per, `\"25EUR/kg\"`")
        };
        // not `quantity`: the E of EUR would read as an exponent
        let t = s.trim();
        let split = t
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(t.len());
        let amount: f64 = t[..split].parse().map_err(|_| bad())?;
        let rest = &t[split..];
        let (currency, per) = rest.split_once('/').ok_or_else(bad)?;
        if currency.is_empty() || !currency.chars().all(|c| c.is_ascii_uppercase()) {
            return Err(bad());
        }
        if !["kg", "g", "cm3", "sheet"].contains(&per) {
            return Err(format!("price {s:?}: per kg, g, cm3 or sheet"));
        }
        if amount < 0.0 {
            return Err(bad());
        }
        Ok(Price {
            amount,
            currency: currency.into(),
            per: per.into(),
        })
    }

    /// The price of `grams` of material of `density` g/cm³, when it is per
    /// mass or volume.
    pub fn of_mass(&self, grams: f64, density: f64) -> Option<f64> {
        match self.per.as_str() {
            "kg" => Some(self.amount * grams / 1000.0),
            "g" => Some(self.amount * grams),
            "cm3" => Some(self.amount * grams / density),
            _ => None,
        }
    }

    pub fn describe(&self) -> String {
        format!("{}{}/{}", crate::num(self.amount), self.currency, self.per)
    }
}

/// Sheet stock a laser cuts: a material at one thickness.
#[derive(Clone, Debug, PartialEq)]
pub struct Stock {
    pub id: String,
    pub material: String,
    /// mm.
    pub thickness: f64,
    pub kerf: f64,
    pub min_web: f64,
    /// The smallest hole it keeps sound, mm (sheet metal: about its
    /// thickness); `None`: not checked.
    pub min_hole: Option<f64>,
    /// The processes that cut it; by default its material's.
    pub processes: Vec<String>,
    /// The sheet size, mm, from a profile.
    pub sheet: Option<[f64; 2]>,
    pub price: Option<Price>,
    /// The machine settings a profile gives for cutting it (`power`,
    /// `speed`, `passes`), copied into the report and the order sheet.
    pub settings: Vec<(String, String)>,
}

#[derive(Deserialize)]
struct RawTable {
    version: String,
    material: Vec<RawMaterial>,
    #[serde(default)]
    stock: Vec<RawStock>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStock {
    id: String,
    material: String,
    thickness: f64,
    #[serde(default)]
    kerf: f64,
    min_web: f64,
    min_hole: Option<f64>,
    processes: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMaterial {
    id: String,
    name: String,
    processes: Vec<String>,
    density: String,
    temp_max: String,
    temp_min: String,
    uv: Rating,
    moisture: Rating,
    chemicals: BTreeMap<String, Rating>,
    contact: Vec<String>,
    stiffness: u8,
    toughness: u8,
    ease: u8,
    cost: u8,
    needs: Vec<String>,
    strength: String,
    layer_strength: Option<String>,
}

/// The table's source, bundled into the binary.
pub const SOURCE: &str = include_str!("../materials.toml");

/// A quantity string from a table or profile: `"70degC"` → (70, "degC").
/// Bare numbers have no unit.
pub fn quantity(s: &str) -> Option<(f64, &str)> {
    let s = s.trim();
    let split = s
        .find(|c: char| c.is_ascii_alphabetic() && c != 'e' && c != 'E')
        .unwrap_or(s.len());
    let v: f64 = s[..split].parse().ok()?;
    Some((v, &s[split..]))
}

fn unit(s: &str, want: &str, what: &str) -> Result<f64, String> {
    match quantity(s) {
        Some((v, u)) if u == want => Ok(v),
        _ => Err(format!("{what}: expected a value in {want}, found {s:?}")),
    }
}

/// Parses a material table: its version, materials and stock.
pub fn parse_all(src: &str) -> Result<(String, Vec<Material>, Vec<Stock>), String> {
    let raw: RawTable = toml::from_str(src).map_err(|e| e.to_string())?;
    let (version, materials) = parse(src)?;
    let mut stock = Vec::new();
    for s in raw.stock {
        if !materials.iter().any(|m| m.id == s.material) {
            return Err(format!("stock `{}`: no material `{}`", s.id, s.material));
        }
        if s.thickness <= 0.0 || s.kerf < 0.0 || s.min_web < 0.0 {
            return Err(format!("stock `{}`: bad dimensions", s.id));
        }
        let processes = match s.processes {
            Some(p) => p,
            None => materials
                .iter()
                .find(|m| m.id == s.material)
                .map(|m| m.processes.clone())
                .unwrap_or_default(),
        };
        stock.push(Stock {
            id: s.id,
            material: s.material,
            thickness: s.thickness,
            kerf: s.kerf,
            min_web: s.min_web,
            min_hole: s.min_hole,
            processes,
            sheet: None,
            price: None,
            settings: Vec::new(),
        });
    }
    Ok((version, materials, stock))
}

/// Parses a material table.
pub fn parse(src: &str) -> Result<(String, Vec<Material>), String> {
    let raw: RawTable = toml::from_str(src).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for m in raw.material {
        let what = |f: &str| format!("material `{}`, {f}", m.id);
        let strength = unit(&m.strength, "MPa", &what("strength"))?;
        let layer_strength = match &m.layer_strength {
            Some(s) => unit(s, "MPa", &what("layer_strength"))?,
            None => strength,
        };
        out.push(Material {
            strength,
            layer_strength,
            density: unit(&m.density, "g/cm3", &what("density"))?,
            temp_max: unit(&m.temp_max, "degC", &what("temp_max"))?,
            temp_min: unit(&m.temp_min, "degC", &what("temp_min"))?,
            id: m.id,
            name: m.name,
            processes: m.processes,
            uv: m.uv,
            moisture: m.moisture,
            chemicals: m.chemicals,
            contact: m.contact,
            stiffness: m.stiffness,
            toughness: m.toughness,
            ease: m.ease,
            cost: m.cost,
            needs: m.needs,
            spool: None,
            price: None,
            slicer: None,
        });
    }
    Ok((raw.version, out))
}

/// The bundled table.
pub fn table() -> &'static [Material] {
    static T: OnceLock<Vec<Material>> = OnceLock::new();
    T.get_or_init(|| parse(SOURCE).expect("bundled materials.toml").1)
}

/// The bundled stock, in table order.
pub fn stock_table() -> &'static [Stock] {
    static T: OnceLock<Vec<Stock>> = OnceLock::new();
    T.get_or_init(|| parse_all(SOURCE).expect("bundled materials.toml").2)
}

pub fn stock(id: &str) -> Option<&'static Stock> {
    stock_table().iter().find(|s| s.id == id)
}

/// A stock as a material of its own (`birch plywood 6mm`), so that
/// derivation ranks stock the way it ranks FDM materials.
pub fn stock_as_material(s: &Stock, m: &Material) -> Material {
    Material {
        id: s.id.clone(),
        name: format!("{} {}mm", m.name, crate::num(s.thickness)),
        price: s.price.clone(),
        ..m.clone()
    }
}

/// Changes to a bundled material, from a profile's `override = {…}`.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct MaterialOverride {
    name: Option<String>,
    density: Option<String>,
    temp_max: Option<String>,
    temp_min: Option<String>,
    uv: Option<Rating>,
    moisture: Option<Rating>,
    chemicals: Option<BTreeMap<String, Rating>>,
    contact: Option<Vec<String>>,
    stiffness: Option<u8>,
    toughness: Option<u8>,
    ease: Option<u8>,
    cost: Option<u8>,
    needs: Option<Vec<String>>,
    strength: Option<String>,
    layer_strength: Option<String>,
}

impl MaterialOverride {
    /// Applies it to `m`; chemicals are merged, every other field replaced.
    pub(crate) fn apply(self, m: &mut Material) -> Result<(), String> {
        let what = |f: &str| format!("material `{}`, {f}", m.id);
        if let Some(v) = self.name {
            m.name = v;
        }
        if let Some(v) = self.density {
            m.density = unit(&v, "g/cm3", &what("density"))?;
        }
        if let Some(v) = self.temp_max {
            m.temp_max = unit(&v, "degC", &what("temp_max"))?;
        }
        if let Some(v) = self.temp_min {
            m.temp_min = unit(&v, "degC", &what("temp_min"))?;
        }
        if let Some(v) = self.strength {
            m.strength = unit(&v, "MPa", &what("strength"))?;
        }
        if let Some(v) = self.layer_strength {
            m.layer_strength = unit(&v, "MPa", &what("layer_strength"))?;
        }
        if let Some(v) = self.uv {
            m.uv = v;
        }
        if let Some(v) = self.moisture {
            m.moisture = v;
        }
        if let Some(cs) = self.chemicals {
            for (c, r) in cs {
                if !crate::CHEMICALS.contains(&c.as_str()) {
                    return Err(format!(
                        "{}: no chemical `{c}`; there are {}",
                        what("chemicals"),
                        crate::CHEMICALS.join(" ")
                    ));
                }
                m.chemicals.insert(c, r);
            }
        }
        if let Some(v) = self.contact {
            if let Some(c) = v.iter().find(|c| !crate::CONTACTS.contains(&c.as_str())) {
                return Err(format!("{}: no contact `{c}`", what("contact")));
            }
            m.contact = v;
        }
        for (f, v, slot) in [
            ("stiffness", self.stiffness, &mut m.stiffness),
            ("toughness", self.toughness, &mut m.toughness),
            ("ease", self.ease, &mut m.ease),
            ("cost", self.cost, &mut m.cost),
        ] {
            if let Some(v) = v {
                if !(1..=5).contains(&v) {
                    return Err(format!("{}: a score from 1 to 5", what(f)));
                }
                *slot = v;
            }
        }
        if let Some(v) = self.needs {
            if let Some(n) = v
                .iter()
                .find(|n| !["enclosure", "hardened_nozzle"].contains(&n.as_str()))
            {
                return Err(format!(
                    "{}: `{n}`; a machine can need `enclosure` or `hardened_nozzle`",
                    what("needs")
                ));
            }
            m.needs = v;
        }
        Ok(())
    }
}

/// The bundled stock, each with its material: what a laser target has
/// without a profile.
pub fn bundled_stock() -> Vec<(Stock, Material)> {
    bundled_stock_for("laser")
}

/// The bundled stock a process cuts, each with its material, in table
/// order.
pub fn bundled_stock_for(process: &str) -> Vec<(Stock, Material)> {
    stock_table()
        .iter()
        .filter(|s| s.processes.iter().any(|p| p == process))
        .map(|s| {
            let m = lookup(&s.material).expect("checked by parse_all");
            (s.clone(), stock_as_material(s, m))
        })
        .collect()
}

/// The bundled materials for a process, in table order.
pub fn for_process(process: &str) -> Vec<&'static Material> {
    table()
        .iter()
        .filter(|m| m.processes.iter().any(|p| p == process))
        .collect()
}

pub fn lookup(id: &str) -> Option<&'static Material> {
    table().iter().find(|m| m.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_table_parses() {
        let (version, t) = parse(SOURCE).unwrap();
        assert_eq!(version, crate::TABLE_VERSION);
        assert!(t.len() >= 5);
        let petg = lookup("petg").unwrap();
        assert_eq!(petg.temp_max, 70.0);
        assert_eq!(petg.chemicals["acetone"], Rating::Poor);
        for m in t {
            for s in [m.stiffness, m.toughness, m.ease, m.cost] {
                assert!((1..=5).contains(&s), "{}", m.id);
            }
            for c in m.chemicals.keys() {
                assert!(crate::CHEMICALS.contains(&c.as_str()), "{}: {c}", m.id);
            }
        }
    }

    #[test]
    fn bundled_stock_parses() {
        let (_, _, stock) = parse_all(SOURCE).unwrap();
        assert!(stock.len() >= 5);
        let p = super::stock("plywood_6mm").unwrap();
        assert_eq!(p.thickness, 6.0);
        let all = bundled_stock();
        let (_, m) = all.iter().find(|(s, _)| s.id == "plywood_6mm").unwrap();
        assert_eq!(m.name, "birch plywood 6mm");
        assert!(for_process("fdm").iter().all(|m| m.id != "mdf"));
    }

    #[test]
    fn quantities() {
        assert_eq!(quantity("70degC"), Some((70.0, "degC")));
        assert_eq!(quantity("-20degC"), Some((-20.0, "degC")));
        assert_eq!(quantity("1.27g/cm3"), Some((1.27, "g/cm3")));
        assert_eq!(quantity("0.4"), Some((0.4, "")));
        assert!(parse("version = \"0.1\"\n[[material]]\nid = \"x\"\n").is_err());
    }

    #[test]
    fn prices() {
        let p = Price::parse("25EUR/kg").unwrap();
        assert_eq!(p.of_mass(40.0, 1.24), Some(1.0));
        assert_eq!(Price::parse("4EUR/sheet").unwrap().of_mass(1.0, 1.0), None);
        assert!(Price::parse("25/kg").is_err());
        assert!(Price::parse("25EUR").is_err());
        assert!(Price::parse("25EUR/m").is_err());
    }
}
