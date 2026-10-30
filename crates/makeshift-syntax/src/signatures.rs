//! Canonical label order of the built-in commands, keyword statements and
//! standard-library functions (spec §6–§11).
//!
//! The formatter sorts labels into this order (§12.5); the language server
//! uses it for completion and signature help.

/// A label signature: the name and its labels in canonical order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Signature {
    pub name: &'static str,
    /// What the name is, for documentation and tooling.
    pub kind: SignatureKind,
    pub labels: &'static [&'static str],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignatureKind {
    /// A keyword statement (`param`, `sketch`, `export`, `assert`).
    Statement,
    /// A sketch entity (§6.3).
    Entity,
    /// A body feature (§7.1).
    Feature,
    /// A standard-library function (§10.1).
    Function,
    /// A requirement command (§16.1).
    Requirement,
    /// A process target command (§16.3).
    Process,
}

use SignatureKind::*;

macro_rules! sigs {
    ($($kind:ident $name:literal: [$($label:literal),* $(,)?]),* $(,)?) => {
        &[$(Signature { name: $name, kind: $kind, labels: &[$($label),*] }),*]
    };
}

/// All built-in signatures.
pub static SIGNATURES: &[Signature] = sigs![
    // keyword statements (§5, §11)
    Statement "param": ["min", "max", "step", "options"],
    Statement "sketch": ["on"],
    Statement "export": ["file", "rotate", "move", "on_bed"],
    Statement "assert": ["message"],
    // sketch entities (§6.3)
    Entity "point": ["at", "construction"],
    Entity "line": ["from", "to", "construction"],
    Entity "arc": ["from", "to", "through", "r", "at", "start", "end", "construction"],
    Entity "circle": ["at", "d", "r", "construction"],
    Entity "teardrop": ["at", "d", "r", "tip", "angle", "cap", "construction"],
    Entity "rect": ["at", "size", "anchor", "round", "angle", "construction"],
    Entity "slot": ["from", "to", "w", "construction"],
    Entity "polygon": ["sides", "at", "d", "across", "angle", "construction"],
    Entity "polyline": ["points", "closed", "round", "construction"],
    Entity "text": ["at", "size", "font", "align", "valign", "construction"],
    Entity "svg": ["at", "w", "h", "anchor", "angle", "construction"],
    Entity "offset": ["by", "construction"],
    // body features (§7.1)
    Feature "extrude": ["by", "symmetric", "draft"],
    Feature "cut": ["depth", "draft"],
    Feature "revolve": ["axis", "angle"],
    Feature "box": ["size", "at", "anchor"],
    Feature "cylinder": ["d", "r", "h", "at", "axis", "anchor"],
    Feature "sphere": ["d", "r", "at"],
    Feature "fillet": ["r"],
    Feature "chamfer": ["d"],
    Feature "shell": ["thickness", "open"],
    Feature "hole": ["at", "on", "depth", "style", "fit", "tip"],
    Feature "push": ["by"],
    Feature "pocket": ["pattern", "cell", "rib", "depth", "margin", "round", "angle"],
    Feature "dogbone": ["d"],
    Feature "gusset": ["size", "thickness", "count"],
    Feature "mirror": ["plane", "keep"],
    Feature "join": [],
    Feature "subtract": [],
    Feature "intersect": [],
    Feature "move": ["by"],
    Feature "rotate": ["by", "axis", "angle"],
    Feature "scale": ["by"],
    // reference model, no geometric effect (§7.2)
    Statement "reference": ["solid", "product", "rotate", "move", "tol", "except"],
    // manufacturing intent (§16)
    Statement "require": [],
    Statement "bear": ["on"],
    Statement "make": [
        "with", "material", "stock", "finish", "perimeters", "infill", "layer", "rotate",
    ],
    Requirement "environment": [],
    Requirement "temperature": ["min", "max"],
    Requirement "chemical": [],
    Requirement "contact": [],
    Requirement "load": ["on", "dir", "held", "duty"],
    Requirement "flex": ["on", "kind"],
    Requirement "accuracy": ["on", "tol"],
    Requirement "finish": ["on"],
    Requirement "weight": ["max"],
    Requirement "cost": [],
    Requirement "quantity": [],
    Process "fdm": [
        "via", "nozzle", "enclosure", "hardened_nozzle", "materials", "hole_fit", "press_fit",
        "xy_tolerance", "bed", "max_bridge",
    ],
    Process "laser": ["via", "stock", "kerf", "xy_tolerance", "bed"],
    Process "resin": [
        "via", "materials", "layer", "hole_fit", "press_fit", "clearance", "xy_tolerance", "bed",
    ],
    Process "cnc_router": ["via", "stock", "tool", "flute", "xy_tolerance", "bed"],
    Process "sls": ["via", "materials", "xy_tolerance", "bed"],
    Process "mjf": ["via", "materials", "xy_tolerance", "bed"],
    Process "service": ["via", "materials", "stock"],
    // standard library (§6.5, §9, §10.1)
    Function "grid": ["count", "pitch", "at"],
    Function "polar": ["count", "r", "start"],
    Function "symmetric": ["about"],
    Function "str": ["digits"],
    Function "lerp": ["a", "b", "t"],
];

/// Looks up a built-in signature by name.
pub fn signature(name: &str) -> Option<&'static Signature> {
    SIGNATURES.iter().find(|s| s.name == name)
}

/// Returns the indices of `labels` in canonical order: labels found in
/// `order` first (in that order), then unknown labels in their original
/// relative order, then `for:`, which every statement accepts (spec §12.5,
/// §16.2).
pub fn canonical_order<S: AsRef<str>>(labels: &[S], order: &[&str]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..labels.len()).collect();
    idx.sort_by_key(|&i| {
        let l = labels[i].as_ref();
        if l == FOR_LABEL {
            return (2, 0);
        }
        match order.iter().position(|o| *o == l) {
            Some(p) => (0, p),
            None => (1, 0),
        }
    });
    idx
}

/// The label that links a statement to the requirements or targets it is
/// for (spec §16.2). Every statement accepts it.
pub const FOR_LABEL: &str = "for";

/// Which bare words a label (or the subject, `None`) of a command takes as
/// values, besides bound names (spec §16.1). Elsewhere these words are
/// ordinary, unbound names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Words {
    Fixed(&'static [&'static str]),
    /// A material id of the bundled table (`pla`, `petg`, ...).
    Materials,
    /// A laser stock id of the bundled table (`plywood_6mm`, ...).
    Stock,
}

/// The words `cmd` takes in `label` (`None`: its subject).
pub fn words(cmd: &str, label: Option<&str>) -> Option<Words> {
    use Words::*;
    Some(match (cmd, label) {
        ("environment", None) => Fixed(&["indoor", "outdoor", "wet", "submerged"]),
        ("chemical", None) => Fixed(&["oil", "fuel", "ipa", "acetone", "water", "cleaner"]),
        ("contact", None) => Fixed(&["food", "skin", "potable_water"]),
        ("load", Some("duty")) => Fixed(&["static", "cyclic", "impact"]),
        ("flex", Some("kind")) => Fixed(&["snap", "hinge", "spring"]),
        ("finish", None) => Fixed(&["visible", "smooth"]),
        ("cost", None) => Fixed(&["low", "any"]),
        ("pocket", Some("pattern")) => Fixed(&["hex", "grid", "tri"]),
        ("fdm" | "resin" | "sls" | "mjf" | "service", Some("materials"))
        | ("make", Some("material" | "finish")) => Materials,
        ("laser" | "cnc_router" | "service", Some("stock")) | ("make", Some("stock")) => Stock,
        _ => return None,
    })
}

/// Process names: a target command, and in an expression the process's
/// name as a symbol (`if target.process == fdm`, spec §16.3).
/// `service` is a target command too, but its process comes from its
/// profile (§16.8).
pub const PROCESSES: &[&str] = &["fdm", "laser", "resin", "cnc_router", "sls", "mjf"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup() {
        assert_eq!(
            signature("rect").unwrap().labels[..3],
            ["at", "size", "anchor"]
        );
        assert!(signature("nope").is_none());
    }

    #[test]
    fn ordering_is_stable_for_unknown_labels() {
        let labels = ["zz", "anchor", "yy", "at"];
        let order = canonical_order(&labels, signature("rect").unwrap().labels);
        let sorted: Vec<_> = order.iter().map(|&i| labels[i]).collect();
        assert_eq!(sorted, ["at", "anchor", "zz", "yy"]);
    }

    #[test]
    fn no_duplicates() {
        for s in SIGNATURES {
            assert_eq!(
                SIGNATURES.iter().filter(|t| t.name == s.name).count(),
                1,
                "{}",
                s.name
            );
            for l in s.labels {
                assert_eq!(
                    s.labels.iter().filter(|m| *m == l).count(),
                    1,
                    "{}: {l}",
                    s.name
                );
            }
        }
    }
}
