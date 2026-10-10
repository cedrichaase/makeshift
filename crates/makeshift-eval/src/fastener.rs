//! Fastener presets (spec §10.2). Values in mm.

#[derive(Debug, PartialEq)]
pub struct Fastener {
    pub name: &'static str,
    pub clearance: f64,
    pub tap: f64,
    pub head_d: f64,
    pub head_h: f64,
    pub csk_d: f64,
    pub nut_af: f64,
    pub nut_h: f64,
    pub insert_d: f64,
    pub insert_len: f64,
    pub insert_depth: f64,
}

macro_rules! f {
    ($n:literal $($v:literal)*) => {{
        let [clearance, tap, head_d, head_h, csk_d, nut_af, nut_h, insert_d, insert_len, insert_depth] = [$($v as f64),*];
        Fastener { name: $n, clearance, tap, head_d, head_h, csk_d, nut_af, nut_h, insert_d, insert_len, insert_depth }
    }};
}

pub static FASTENERS: std::sync::LazyLock<[Fastener; 6]> = std::sync::LazyLock::new(|| {
    [
        f!("m2" 2.4 1.6 3.8 2 4.7 4 1.6 3.2 4 5),
        f!("m2_5" 2.9 2.05 4.5 2.5 5.88 5 2 4.0 5.7 6.7),
        f!("m3" 3.4 2.5 5.5 3 6.72 5.5 2.4 4.0 5.7 6.7),
        f!("m4" 4.5 3.3 7 4 8.96 7 3.2 5.6 8.1 9.1),
        f!("m5" 5.5 4.2 8.5 5 11.2 8 4.7 6.4 9.5 10.5),
        f!("m6" 6.6 5 10 6 13.44 10 5.2 8 12.7 13.7),
    ]
});

pub const FIELDS: &[&str] = &[
    "clearance",
    "tap",
    "head_d",
    "head_h",
    "csk_d",
    "nut_af",
    "nut_h",
    "insert_d",
    "insert_len",
    "insert_depth",
];

pub fn lookup(name: &str) -> Option<&'static Fastener> {
    FASTENERS.iter().find(|f| f.name == name)
}

impl Fastener {
    pub fn field(&self, name: &str) -> Option<f64> {
        Some(match name {
            "clearance" => self.clearance,
            "tap" => self.tap,
            "head_d" => self.head_d,
            "head_h" => self.head_h,
            "csk_d" => self.csk_d,
            "nut_af" => self.nut_af,
            "nut_h" => self.nut_h,
            "insert_d" => self.insert_d,
            "insert_len" => self.insert_len,
            "insert_depth" => self.insert_depth,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn table_matches_spec() {
        let m3 = super::lookup("m3").unwrap();
        assert_eq!(m3.clearance, 3.4);
        assert_eq!(m3.insert_depth, 6.7);
        assert_eq!(super::lookup("m6").unwrap().csk_d, 13.44);
        for f in super::FASTENERS.iter() {
            assert!(
                (f.insert_depth - f.insert_len - 1.0).abs() < 1e-9,
                "{}",
                f.name
            );
        }
    }
}
