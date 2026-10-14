//! Top-level `param`s with their doc comments and labels (spec §2, §5),
//! for customizer UIs (design doc §7.4).

use crate::ast::{self, AstNode, Expr, Stmt, first_token};
use crate::{SyntaxKind, TextRange};

/// A numeric literal: `4mm`, `-2.5`, `45deg`.
#[derive(Clone, Debug, PartialEq)]
pub struct NumLit {
    /// The number without its unit, sign included (`-2.5` of `-2.5mm`):
    /// what an edit replaces, so the unit is kept as written.
    pub range: TextRange,
    /// The value in its own unit.
    pub value: f64,
    /// The unit suffix as written (`""` for a bare number).
    pub unit: String,
    /// One unit in the base unit of its dimension (mm, degrees, N, N·mm, g
    /// or degC).
    pub base: f64,
    /// `length`, `angle`, `number`, `force`, `torque`, `mass` or
    /// `temperature`.
    pub dim: &'static str,
}

/// An expression in a param statement.
#[derive(Clone, Debug, PartialEq)]
pub struct ParamValue {
    pub range: TextRange,
    pub text: String,
    /// Set when the expression is a plain number literal.
    pub num: Option<NumLit>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParamInfo {
    pub name: String,
    pub name_range: TextRange,
    /// The `##` lines directly above, without their `##`.
    pub doc: Option<String>,
    /// The whole `param` statement.
    pub stmt: TextRange,
    pub value: ParamValue,
    pub min: Option<ParamValue>,
    pub max: Option<ParamValue>,
    pub step: Option<ParamValue>,
    /// The elements of `options: [...]`.
    pub options: Option<Vec<ParamValue>>,
}

/// A unit suffix: (one unit in mm or degrees, dimension).
pub fn unit(suffix: &str) -> Option<(f64, &'static str)> {
    Some(match suffix {
        "" => (1.0, "number"),
        "mm" => (1.0, "length"),
        "cm" => (10.0, "length"),
        "m" => (1000.0, "length"),
        "in" => (25.4, "length"),
        "deg" => (1.0, "angle"),
        "rad" => (180.0 / std::f64::consts::PI, "angle"),
        "turn" => (360.0, "angle"),
        "N" => (1.0, "force"),
        "kN" => (1000.0, "force"),
        "Nm" => (1000.0, "torque"),
        "g" => (1.0, "mass"),
        "kg" => (1000.0, "mass"),
        "degC" => (1.0, "temperature"),
        _ => return None,
    })
}

/// Split a NUMBER token into its numeric part and unit suffix.
pub fn split_number(text: &str) -> (&str, &str) {
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
        i += 1;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        if j < b.len() && b[j].is_ascii_digit() {
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            i = j;
        }
    }
    (&text[..i], &text[i..])
}

fn num_lit(e: &Expr) -> Option<NumLit> {
    let (neg, lit, start) = match e {
        Expr::Literal(l) => (false, l.clone(), None),
        Expr::Prefix(p) => {
            let op = p.op()?;
            if op.kind() != SyntaxKind::MINUS {
                return None;
            }
            match p.operand()? {
                Expr::Literal(l) => (true, l, Some(op.text_range().start())),
                _ => return None,
            }
        }
        Expr::Paren(p) => return num_lit(&p.expr()?),
        _ => return None,
    };
    let tok = lit.token()?;
    if tok.kind() != SyntaxKind::NUMBER {
        return None;
    }
    let (n, suffix) = split_number(tok.text());
    let v: f64 = n.parse().ok()?;
    let (base, dim) = unit(suffix)?;
    let from = start.unwrap_or(tok.text_range().start());
    let to = tok.text_range().start() + crate::TextSize::from(n.len() as u32);
    Some(NumLit {
        range: TextRange::new(from, to),
        value: if neg { -v } else { v },
        unit: suffix.to_string(),
        base,
        dim,
    })
}

fn value(src: &str, e: &Expr) -> ParamValue {
    let range = crate::ast::first_token(e.syntax())
        .zip(crate::ast::last_token(e.syntax()))
        .map(|(a, b)| TextRange::new(a.text_range().start(), b.text_range().end()))
        .unwrap_or(e.syntax().text_range());
    ParamValue {
        range,
        text: src[range].to_string(),
        num: num_lit(e),
    }
}

/// The `##` doc comment directly above the line at `at` (spec §2).
fn doc_above(src: &str, at: usize) -> Option<String> {
    let mut start = src[..at].rfind('\n').map_or(0, |i| i + 1);
    let mut lines = Vec::new();
    while start > 0 {
        let prev = src[..start - 1].rfind('\n').map_or(0, |i| i + 1);
        let line = src[prev..start - 1].trim();
        let Some(rest) = line.strip_prefix("##") else {
            break;
        };
        lines.push(
            rest.strip_prefix(' ')
                .unwrap_or(rest)
                .trim_end()
                .to_string(),
        );
        start = prev;
    }
    if lines.is_empty() {
        return None;
    }
    lines.reverse();
    Some(lines.join("\n"))
}

/// Every top-level `param` of a parsed file, in order.
pub fn params(file: &ast::SourceFile) -> Vec<ParamInfo> {
    let src = file.syntax().to_string();
    let mut out = Vec::new();
    for s in file.stmts() {
        let Stmt::Param(p) = s else { continue };
        let (Some(name), Some(v)) = (p.name(), p.value()) else {
            continue;
        };
        let Some(first) = first_token(p.syntax()) else {
            continue;
        };
        let end = crate::ast::last_token(p.syntax())
            .map_or(first.text_range().end(), |t| t.text_range().end());
        let mut info = ParamInfo {
            name: name.text().to_string(),
            name_range: name.text_range(),
            doc: doc_above(&src, usize::from(first.text_range().start())),
            stmt: TextRange::new(first.text_range().start(), end),
            value: value(&src, &v),
            min: None,
            max: None,
            step: None,
            options: None,
        };
        for l in p.labels() {
            let (Some(n), Some(e)) = (l.name(), l.value()) else {
                continue;
            };
            match n.text() {
                "min" => info.min = Some(value(&src, &e)),
                "max" => info.max = Some(value(&src, &e)),
                "step" => info.step = Some(value(&src, &e)),
                "options" => {
                    if let Expr::List(list) = &e {
                        info.options = Some(list.elements().map(|x| value(&src, &x)).collect());
                    }
                }
                _ => {}
            }
        }
        out.push(info);
    }
    out
}

/// [`params`] of a source text.
pub fn params_of(src: &str) -> Vec<ParamInfo> {
    params(&crate::parse(src).tree())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params_with_docs_and_labels() {
        let src = "makeshift 0.1\n\n## Wall thickness\n## of the bracket\nparam wall = 4mm min: 2mm max: 0.5in step: 0.5\n\n# not a doc\nparam screw = m4 options: [m3, m4]\nparam tilt = -15deg\nparam n = 2 * 3\n";
        let ps = params_of(src);
        assert_eq!(ps.len(), 4);
        let w = &ps[0];
        assert_eq!(w.name, "wall");
        assert_eq!(w.doc.as_deref(), Some("Wall thickness\nof the bracket"));
        let n = w.value.num.as_ref().unwrap();
        assert_eq!((n.value, n.unit.as_str(), n.dim), (4.0, "mm", "length"));
        assert_eq!(&src[n.range], "4");
        let max = w.max.as_ref().unwrap().num.as_ref().unwrap();
        assert_eq!((max.value, max.base), (0.5, 25.4));
        assert_eq!(w.step.as_ref().unwrap().num.as_ref().unwrap().dim, "number");
        let s = &ps[1];
        assert_eq!(s.doc, None);
        assert_eq!(s.value.text, "m4");
        assert!(s.value.num.is_none());
        let opts: Vec<&str> = s
            .options
            .as_ref()
            .unwrap()
            .iter()
            .map(|o| o.text.as_str())
            .collect();
        assert_eq!(opts, ["m3", "m4"]);
        let t = ps[2].value.num.as_ref().unwrap();
        assert_eq!((t.value, &src[t.range]), (-15.0, "-15"));
        assert_eq!(ps[3].value.text, "2 * 3");
        assert!(ps[3].value.num.is_none());
    }

    #[test]
    fn split_numbers() {
        assert_eq!(split_number("1e-3mm"), ("1e-3", "mm"));
        assert_eq!(split_number("2.5in"), ("2.5", "in"));
        assert_eq!(split_number("12"), ("12", ""));
        assert_eq!(split_number("3e"), ("3", "e"));
    }
}
