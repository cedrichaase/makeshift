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
    Feature "hole": ["at", "on", "depth", "style", "fit"],
    Feature "push": ["by"],
    Feature "mirror": ["plane", "keep"],
    Feature "join": [],
    Feature "subtract": [],
    Feature "intersect": [],
    Feature "move": ["by"],
    Feature "rotate": ["by", "axis", "angle"],
    Feature "scale": ["by"],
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
/// relative order (spec §12.5).
pub fn canonical_order<S: AsRef<str>>(labels: &[S], order: &[&str]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..labels.len()).collect();
    idx.sort_by_key(|&i| {
        order
            .iter()
            .position(|o| *o == labels[i].as_ref())
            .unwrap_or(usize::MAX)
    });
    idx
}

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
