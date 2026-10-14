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

#[derive(Clone, Debug)]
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
}

/// Sheet stock a laser cuts: a material at one thickness.
#[derive(Clone, Debug)]
pub struct Stock {
    pub id: String,
    pub material: String,
    /// mm.
    pub thickness: f64,
    pub kerf: f64,
    pub min_web: f64,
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
    kerf: f64,
    min_web: f64,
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
        stock.push(Stock {
            id: s.id,
            material: s.material,
            thickness: s.thickness,
            kerf: s.kerf,
            min_web: s.min_web,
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
        out.push(Material {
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

/// Each stock as a material of its own (`birch plywood 6mm`), so that
/// derivation ranks stock the way it ranks FDM materials. Same order as
/// [`stock_table`].
pub fn stock_materials() -> &'static [Material] {
    static T: OnceLock<Vec<Material>> = OnceLock::new();
    T.get_or_init(|| {
        stock_table()
            .iter()
            .map(|s| {
                let m = lookup(&s.material).expect("checked by parse_all");
                Material {
                    id: s.id.clone(),
                    name: format!("{} {}mm", m.name, crate::num(s.thickness)),
                    ..m.clone()
                }
            })
            .collect()
    })
}

pub fn stock_material(id: &str) -> Option<&'static Material> {
    stock_materials().iter().find(|m| m.id == id)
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
        assert_eq!(
            stock_material("plywood_6mm").unwrap().name,
            "birch plywood 6mm"
        );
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
}
