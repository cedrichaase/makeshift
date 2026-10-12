//! The `constrain` statements of a sketch block, and which of them are GUI
//! locks (spec §13, design doc §5.6): `l.length == v`, `horizontal(l)`,
//! `vertical(l)`, `l.angle == v`, `perpendicular(a, b)` and
//! `corner(a, b) == v`, with plain names for the lines. Kernel-independent
//! and purely syntactic.

use makeshift_syntax::ast::{self, Arg, AstNode, Expr};
use makeshift_syntax::{SyntaxKind, TextRange};

use crate::eval::{Lit, parse_number, trim};
use crate::value::Dim;

/// One `constrain` statement of a sketch block.
#[derive(Clone, Debug, PartialEq)]
pub struct Constraint {
    /// The statement, `constrain` to the end of its expression.
    pub range: TextRange,
    /// The lock it is, if it has one of the fixed forms.
    pub lock: Option<Lock>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockKind {
    Length,
    Horizontal,
    Vertical,
    Angle,
    Perpendicular,
    Corner,
}

impl LockKind {
    pub fn as_str(self) -> &'static str {
        match self {
            LockKind::Length => "length",
            LockKind::Horizontal => "horizontal",
            LockKind::Vertical => "vertical",
            LockKind::Angle => "angle",
            LockKind::Perpendicular => "perpendicular",
            LockKind::Corner => "corner",
        }
    }
}

/// A lock: its kind, the lines it names, and its value.
#[derive(Clone, Debug, PartialEq)]
pub struct Lock {
    pub kind: LockKind,
    /// One line (length, angle, horizontal, vertical) or two.
    pub lines: Vec<String>,
    /// The right-hand side when it is a literal: digits range, value (mm
    /// for a length, degrees for an angle) and value per unit.
    pub value: Option<(TextRange, f64, f64)>,
    /// The right-hand side is an expression (`== depth`): the label is
    /// read-only and the lock can't be removed from the viewport.
    pub driven: bool,
}

/// Every `constrain` statement in `block`, in source order.
pub fn constraints(block: &ast::Block) -> Vec<Constraint> {
    block
        .syntax()
        .descendants()
        .filter(|n| n.kind() == SyntaxKind::CONSTRAIN_STMT)
        .filter_map(ast::Constrain::cast)
        .map(|c| Constraint {
            range: trim(c.syntax()),
            lock: c.expr().and_then(|e| lock_of(&e)),
        })
        .collect()
}

fn name(e: &Expr) -> Option<String> {
    match e {
        Expr::NameRef(n) => Some(n.ident()?.text().to_string()),
        _ => None,
    }
}

/// Positional plain-name arguments of a call to `callee`, or None.
fn call_names(e: &Expr) -> Option<(String, Vec<String>)> {
    let Expr::Call(c) = e else { return None };
    let callee = name(&c.callee()?)?;
    let mut out = Vec::new();
    for a in c.arg_list()?.args() {
        match a {
            Arg::Positional(e) => out.push(name(&e)?),
            Arg::Labelled(_) => return None,
        }
    }
    Some((callee, out))
}

fn lock_of(e: &Expr) -> Option<Lock> {
    let lock = |kind, lines: Vec<String>| Lock {
        kind,
        lines,
        value: None,
        driven: false,
    };
    match e {
        Expr::Call(_) => {
            let (f, args) = call_names(e)?;
            match (f.as_str(), args.len()) {
                ("horizontal", 1) => Some(lock(LockKind::Horizontal, args)),
                ("vertical", 1) => Some(lock(LockKind::Vertical, args)),
                ("perpendicular", 2) => Some(lock(LockKind::Perpendicular, args)),
                _ => None,
            }
        }
        Expr::Bin(b) if b.op().is_some_and(|o| o.kind() == SyntaxKind::EQ2) => {
            let (lhs, rhs) = (b.lhs()?, b.rhs()?);
            let (kind, lines) = match &lhs {
                Expr::Member(m) => {
                    let line = name(&m.receiver()?)?;
                    match m.name()?.text() {
                        "length" => (LockKind::Length, vec![line]),
                        "angle" => (LockKind::Angle, vec![line]),
                        _ => return None,
                    }
                }
                Expr::Call(_) => match call_names(&lhs)? {
                    (f, args) if f == "corner" && args.len() == 2 => (LockKind::Corner, args),
                    _ => return None,
                },
                _ => return None,
            };
            let value = if kind == LockKind::Length {
                match Lit::of(&rhs) {
                    Some(Lit::Num {
                        range,
                        value,
                        unit_mm,
                        ..
                    }) => Some((range, value, unit_mm)),
                    _ => None,
                }
            } else {
                angle_value(&rhs)
            };
            Some(Lock {
                kind,
                lines,
                driven: value.is_none(),
                value,
            })
        }
        _ => None,
    }
}

/// An angle literal: digits range (sign included), degrees, degrees per unit.
pub(crate) fn angle_value(e: &Expr) -> Option<(TextRange, f64, f64)> {
    match e {
        Expr::Literal(l) => {
            let t = l.token()?;
            if t.kind() != SyntaxKind::NUMBER {
                return None;
            }
            let n = parse_number(t.text())?;
            if n.dim != Dim::ANGLE {
                return None;
            }
            let text = t.text();
            let digits = text.find(|c: char| c.is_ascii_alphabetic() && c != 'e' && c != 'E')?;
            let value: f64 = text[..digits].parse().ok()?;
            let per = match &text[digits..] {
                "deg" => 1.0,
                "turn" => 360.0,
                _ => 180.0 / std::f64::consts::PI,
            };
            Some((
                TextRange::at(t.text_range().start(), (digits as u32).into()),
                value * per,
                per,
            ))
        }
        Expr::Prefix(p) if p.op()?.text() == "-" => {
            let (r, v, per) = angle_value(&p.operand()?)?;
            Some((
                TextRange::new(p.op()?.text_range().start(), r.end()),
                -v,
                per,
            ))
        }
        Expr::Paren(p) => angle_value(&p.expr()?),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn locks(src: &str) -> Vec<Constraint> {
        let p = makeshift_syntax::parse(src);
        let sk = p
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Sketch::cast)
            .unwrap();
        constraints(&sk.block().unwrap())
    }

    #[test]
    fn recognises_the_lock_forms() {
        let src = "sketch s on: xy\n  l1 = line from: (0, 0) to: ~(30, 0)\n  l2 = line from: l1.end to: ~(30, 20)\n  constrain l1.length == 30\n  constrain horizontal(l1)\n  constrain perpendicular(l1, l2)\n  constrain corner(l1, l2) == 90deg\n  constrain l2.angle == -45deg\n  constrain l2.length == w\n  constrain tangent(l1, l2)\n  constrain parallel(a: l1, b: l2)\n";
        let c = locks(src);
        assert_eq!(c.len(), 8);
        assert_eq!(&src[c[0].range], "constrain l1.length == 30");
        let l = c[0].lock.as_ref().unwrap();
        assert_eq!(
            (l.kind, l.lines.clone(), l.driven),
            (LockKind::Length, vec!["l1".to_string()], false)
        );
        let (r, v, per) = l.value.unwrap();
        assert_eq!((&src[r], v, per), ("30", 30.0, 1.0));
        assert_eq!(c[1].lock.as_ref().unwrap().kind, LockKind::Horizontal);
        assert_eq!(c[2].lock.as_ref().unwrap().lines, vec!["l1", "l2"]);
        let corner = c[3].lock.as_ref().unwrap();
        assert_eq!(corner.kind, LockKind::Corner);
        assert!((corner.value.unwrap().1 - 90.0).abs() < 1e-9);
        let angle = c[4].lock.as_ref().unwrap();
        assert_eq!(&src[angle.value.unwrap().0], "-45");
        assert!((angle.value.unwrap().1 + 45.0).abs() < 1e-9);
        assert!(c[5].lock.as_ref().unwrap().driven);
        assert!(c[6].lock.is_none() && c[7].lock.is_none());
    }
}
