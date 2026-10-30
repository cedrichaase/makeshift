//! Shared number formatting and a tiny deterministic JSON writer (objects keep
//! the order they are built in, so output is byte-stable).

/// Round to three decimals; never negative zero.
pub fn r3(v: f64) -> f64 {
    if !v.is_finite() {
        return v;
    }
    let r = (v * 1000.0).round() / 1000.0;
    if r == 0.0 { 0.0 } else { r }
}

/// Three decimals, never `-0.000`.
pub fn f3(v: f64) -> String {
    if !v.is_finite() {
        return "nan".into();
    }
    format!("{:.3}", r3(v))
}

/// Round to six decimals (unit vectors); never negative zero.
pub fn r6(v: f64) -> f64 {
    if !v.is_finite() {
        return v;
    }
    let r = (v * 1e6).round() / 1e6;
    if r == 0.0 { 0.0 } else { r }
}

/// Six decimals, never `-0.000000`.
pub fn f6(v: f64) -> String {
    if !v.is_finite() {
        return "nan".into();
    }
    format!("{:.6}", r6(v))
}

/// `(  x,   y,   z)` at three decimals, each padded to width 6.
pub fn v3(v: [f64; 3]) -> String {
    format!("({:>6}, {:>6}, {:>6})", f3(v[0]), f3(v[1]), f3(v[2]))
}

/// `(x, y, z)` at three decimals, unpadded.
pub fn v3c(v: [f64; 3]) -> String {
    format!("({}, {}, {})", f3(v[0]), f3(v[1]), f3(v[2]))
}

/// `(x, y)` at three decimals, unpadded.
pub fn v2c(v: [f64; 2]) -> String {
    format!("({}, {})", f3(v[0]), f3(v[1]))
}

/// A JSON value. Objects are ordered lists, so key order is whatever the
/// builder chose.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Int(i64),
    /// Number with this many decimals.
    Num(f64, u8),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    /// A length or similar at three decimals.
    pub fn num(v: f64) -> Json {
        Json::Num(v, 3)
    }

    /// A unit-vector component at six decimals.
    pub fn unit(v: f64) -> Json {
        Json::Num(v, 6)
    }

    pub fn str(s: impl Into<String>) -> Json {
        Json::Str(s.into())
    }

    pub fn int(v: usize) -> Json {
        Json::Int(i64::try_from(v).unwrap_or(i64::MAX))
    }

    pub fn vec3(v: [f64; 3]) -> Json {
        Json::Arr(v.iter().map(|c| Json::num(*c)).collect())
    }

    pub fn unit3(v: [f64; 3]) -> Json {
        Json::Arr(v.iter().map(|c| Json::unit(*c)).collect())
    }

    pub fn vec2(v: [f64; 2]) -> Json {
        Json::Arr(v.iter().map(|c| Json::num(*c)).collect())
    }

    pub fn opt(v: Option<Json>) -> Json {
        v.unwrap_or(Json::Null)
    }

    pub fn obj(pairs: Vec<(&str, Json)>) -> Json {
        Json::Obj(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }

    fn scalar(&self) -> bool {
        !matches!(self, Json::Arr(_) | Json::Obj(_))
    }

    /// Pretty-printed with two-space indent and a trailing newline. Arrays of
    /// scalars stay on one line.
    pub fn render(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, 0);
        out.push('\n');
        out
    }

    fn write(&self, out: &mut String, indent: usize) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Json::Int(i) => out.push_str(&i.to_string()),
            Json::Num(v, d) => {
                if v.is_finite() {
                    let scale = 10f64.powi(i32::from(*d));
                    let r = (v * scale).round() / scale;
                    let r = if r == 0.0 { 0.0 } else { r };
                    out.push_str(&format!("{:.*}", usize::from(*d), r));
                } else {
                    out.push_str("null");
                }
            }
            Json::Str(s) => write_str(out, s),
            Json::Arr(items) if items.is_empty() => out.push_str("[]"),
            Json::Arr(items) if items.iter().all(Json::scalar) => {
                out.push('[');
                for (i, it) in items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    it.write(out, indent);
                }
                out.push(']');
            }
            Json::Arr(items) => {
                out.push_str("[\n");
                for (i, it) in items.iter().enumerate() {
                    out.push_str(&"  ".repeat(indent + 1));
                    it.write(out, indent + 1);
                    out.push_str(if i + 1 < items.len() { ",\n" } else { "\n" });
                }
                out.push_str(&"  ".repeat(indent));
                out.push(']');
            }
            Json::Obj(pairs) if pairs.is_empty() => out.push_str("{}"),
            Json::Obj(pairs) => {
                out.push_str("{\n");
                for (i, (k, v)) in pairs.iter().enumerate() {
                    out.push_str(&"  ".repeat(indent + 1));
                    write_str(out, k);
                    out.push_str(": ");
                    v.write(out, indent + 1);
                    out.push_str(if i + 1 < pairs.len() { ",\n" } else { "\n" });
                }
                out.push_str(&"  ".repeat(indent));
                out.push('}');
            }
        }
    }
}

fn write_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_negative_zero() {
        assert_eq!(f3(-0.0001), "0.000");
        assert_eq!(f6(-1e-9), "0.000000");
        assert_eq!(Json::num(-0.0004).render(), "0.000\n");
    }

    #[test]
    fn json_order_and_escape() {
        let j = Json::obj(vec![
            ("b", Json::int(1)),
            ("a", Json::str("x\"y")),
            ("v", Json::vec3([1.0, -0.0, 2.5])),
            ("n", Json::Num(f64::NAN, 3)),
            (
                "l",
                Json::Arr(vec![Json::obj(vec![("k", Json::Bool(true))])]),
            ),
        ]);
        let s = j.render();
        assert_eq!(
            s,
            "{\n  \"b\": 1,\n  \"a\": \"x\\\"y\",\n  \"v\": [1.000, 0.000, 2.500],\n  \"n\": null,\n  \"l\": [\n    {\n      \"k\": true\n    }\n  ]\n}\n"
        );
    }
}
