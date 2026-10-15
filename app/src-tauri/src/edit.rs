//! Text-only editor services (spec §13), on the syntax tree, no kernel:
//! rename, delete a statement, delete dependants, range formatting of
//! GUI-written edits, and the params for the customizer. Offsets in and out
//! are UTF-16 (CodeMirror positions). Also freehand shape recognition,
//! which needs no kernel either.

use makeshift_syntax::{TextRange, TextSize};
use serde::Serialize;

/// Byte ↔ UTF-16 offsets of one source text.
pub struct Offsets {
    /// UTF-16 offset per byte offset (len + 1 entries); `None` for ASCII.
    to16: Option<Vec<u32>>,
}

impl Offsets {
    pub fn new(src: &str) -> Self {
        if src.is_ascii() {
            return Offsets { to16: None };
        }
        let mut map = vec![0u32; src.len() + 1];
        let mut u = 0u32;
        for (b, ch) in src.char_indices() {
            for i in 0..ch.len_utf8() {
                map[b + i] = u;
            }
            u += ch.len_utf16() as u32;
        }
        map[src.len()] = u;
        Offsets { to16: Some(map) }
    }

    pub fn utf16(&self, byte: TextSize) -> u32 {
        let b = u32::from(byte);
        match &self.to16 {
            None => b,
            Some(m) => m[(b as usize).min(m.len() - 1)],
        }
    }

    /// The byte offset of a UTF-16 offset (rounded down to a char boundary).
    pub fn byte(&self, u: u32) -> TextSize {
        match &self.to16 {
            None => TextSize::from(u),
            Some(m) => {
                let i = m.partition_point(|&x| x < u).min(m.len() - 1);
                TextSize::from(i as u32)
            }
        }
    }

    fn range16(&self, r: TextRange) -> (u32, u32) {
        (self.utf16(r.start()), self.utf16(r.end()))
    }
}

/// A text change in UTF-16 offsets, as CodeMirror takes it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Change {
    pub from: u32,
    pub to: u32,
    pub insert: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct EditResult {
    pub ok: bool,
    pub changes: Vec<Change>,
    /// Why nothing can be done, for the status bar.
    pub message: Option<String>,
    /// The symbol's old name (rename), or the names a deletion unbinds.
    pub names: Vec<String>,
    /// First lines of the removed statements.
    pub statements: Vec<String>,
}

fn refused(msg: String) -> EditResult {
    EditResult { message: Some(msg), ..Default::default() }
}

/// The name a rename at `offset` would change, or why there is none.
pub fn rename_target(source: &str, offset: u32) -> EditResult {
    let pos = Offsets::new(source);
    match makeshift_syntax::names::rename_target(source, pos.byte(offset)) {
        Ok(name) => EditResult { ok: true, names: vec![name], ..Default::default() },
        Err(e) => refused(e),
    }
}

/// Rename the symbol at `offset` (spec §13: a language-server rename).
pub fn rename(source: &str, offset: u32, new_name: &str) -> EditResult {
    let pos = Offsets::new(source);
    match makeshift_syntax::names::rename(source, pos.byte(offset), new_name) {
        Ok(r) => EditResult {
            ok: true,
            changes: r
                .ranges
                .iter()
                .map(|&x| {
                    let (from, to) = pos.range16(x);
                    Change { from, to, insert: r.new.clone() }
                })
                .collect(),
            names: vec![r.old],
            ..Default::default()
        },
        Err(e) => refused(e),
    }
}

fn removal(source: &str, r: Result<makeshift_syntax::stmt_edit::Removal, String>) -> EditResult {
    let pos = Offsets::new(source);
    match r {
        Ok(r) => EditResult {
            ok: true,
            changes: r
                .ranges
                .iter()
                .map(|&x| {
                    let (from, to) = pos.range16(x);
                    Change { from, to, insert: String::new() }
                })
                .collect(),
            names: r.names,
            statements: r.statements,
            message: None,
        },
        Err(e) => refused(e),
    }
}

/// Delete the statement at `offset` (spec §13 "Delete a feature").
pub fn delete_statement(source: &str, offset: u32) -> EditResult {
    let pos = Offsets::new(source);
    removal(source, makeshift_syntax::stmt_edit::delete_statement(source, pos.byte(offset)))
}

/// Remove every statement that uses `name` unbound, transitively.
pub fn delete_dependants(source: &str, name: &str) -> EditResult {
    removal(source, makeshift_syntax::stmt_edit::dependants(source, name))
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct NameUse {
    pub name: String,
    pub from: u32,
    pub to: u32,
}

/// Uses of `names` that are bound nowhere (references to deleted bindings).
pub fn unresolved_uses(source: &str, names: &[String]) -> Vec<NameUse> {
    let pos = Offsets::new(source);
    makeshift_syntax::stmt_edit::unresolved_uses(source, names)
        .into_iter()
        .map(|(name, r)| {
            let (from, to) = pos.range16(r);
            NameUse { name, from, to }
        })
        .collect()
}

/// The changes that format the statements touching `ranges` (UTF-16
/// `[from, to]` pairs); empty when the file does not parse or is already
/// canonical there.
pub fn format_touched(source: &str, ranges: &[[u32; 2]]) -> Vec<Change> {
    let pos = Offsets::new(source);
    let ranges: Vec<TextRange> = ranges
        .iter()
        .map(|&[a, b]| {
            let (a, b) = (pos.byte(a.min(b)), pos.byte(a.max(b)));
            TextRange::new(a, b)
        })
        .collect();
    match makeshift_fmt::format_ranges(source, &ranges) {
        Ok(edits) => edits
            .into_iter()
            .map(|e| {
                let (from, to) = pos.range16(e.range);
                Change { from, to, insert: e.text }
            })
            .collect(),
        Err(_) => Vec::new(),
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct NumLit {
    /// The number without its unit (UTF-16 span): what an edit replaces.
    pub from: u32,
    pub to: u32,
    pub value: f64,
    pub unit: String,
    /// One unit in mm (length) or degrees (angle); 1 for plain numbers.
    pub base: f64,
    pub dim: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ParamValue {
    pub from: u32,
    pub to: u32,
    pub text: String,
    pub num: Option<NumLit>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ParamRow {
    pub name: String,
    pub doc: Option<String>,
    /// The whole statement.
    pub from: u32,
    pub to: u32,
    pub value: ParamValue,
    pub min: Option<ParamValue>,
    pub max: Option<ParamValue>,
    pub step: Option<ParamValue>,
    pub options: Option<Vec<ParamValue>>,
}

/// Top-level params with their doc comments and labels (customizer, design
/// doc §7.4).
pub fn params(source: &str) -> Vec<ParamRow> {
    let pos = Offsets::new(source);
    let value = |v: &makeshift_syntax::params::ParamValue| {
        let (from, to) = pos.range16(v.range);
        ParamValue {
            from,
            to,
            text: v.text.clone(),
            num: v.num.as_ref().map(|n| {
                let (from, to) = pos.range16(n.range);
                NumLit { from, to, value: n.value, unit: n.unit.clone(), base: n.base, dim: n.dim.into() }
            }),
        }
    };
    makeshift_syntax::params::params_of(source)
        .iter()
        .map(|p| {
            let (from, to) = pos.range16(p.stmt);
            ParamRow {
                name: p.name.clone(),
                doc: p.doc.clone(),
                from,
                to,
                value: value(&p.value),
                min: p.min.as_ref().map(value),
                max: p.max.as_ref().map(value),
                step: p.step.as_ref().map(value),
                options: p.options.as_ref().map(|o| o.iter().map(value).collect()),
            }
        })
        .collect()
}

/// One verified intent for the Simplify panel (ADR 0003): what the
/// viewport-written literals probably mean, as an edit (UTF-16 offsets).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct IntentRow {
    pub id: String,
    pub kind: String,
    /// `exact` (same shape) or `near-miss` (changes it slightly).
    pub class: String,
    pub score: f64,
    pub title: String,
    pub detail: String,
    /// The rewritten statement as it will read.
    pub code: String,
    pub changes: Vec<Change>,
    /// The source the intent is about, for highlighting.
    pub covers: Vec<[u32; 2]>,
    /// Alternatives for the same source share a group.
    pub group: Option<String>,
    /// Near misses: how far the furthest drawn point moves (mm), and the
    /// volume change (mm³).
    pub moved: Option<f64>,
    pub volume_change: Option<f64>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct IntentsResult {
    pub intents: Vec<IntentRow>,
    /// Why there are none (the source does not evaluate, no kernel).
    pub message: Option<String>,
    /// A render came in meanwhile: the result was dropped.
    pub stale: bool,
}

/// One verified remedy for the Fix panel (spec §16.6): a rewrite that fixes
/// a design-rule finding of a `make`, as an edit (UTF-16 offsets).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct RemedyRow {
    /// `kind@line`: `thicken@16`.
    pub id: String,
    /// The rule it fixes: `fdm/overhang`.
    pub rule: String,
    /// `thicken`, `orient`, `thickness`, …
    pub kind: String,
    /// The body the finding is about.
    pub body: String,
    pub title: String,
    pub detail: String,
    /// The main rewritten statement as it will read.
    pub code: String,
    pub changes: Vec<Change>,
    /// The source it is about, for highlighting.
    pub covers: Vec<[u32; 2]>,
    /// Whether accepting it changes the geometry.
    pub geometry: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct RemediesResult {
    /// By finding, the best remedy of each first.
    pub remedies: Vec<RemedyRow>,
    /// Why there are none (the source does not evaluate, no kernel).
    pub message: Option<String>,
    /// A render came in meanwhile: the result was dropped.
    pub stale: bool,
}

/// A byte-range edit as a UTF-16 change for the frontend.
pub fn utf16_change(pos: &Offsets, range: TextRange, insert: &str) -> Change {
    let (from, to) = pos.range16(range);
    Change { from, to, insert: insert.to_string() }
}

/// A byte range as UTF-16 `[from, to]`.
pub fn utf16_span(pos: &Offsets, range: TextRange) -> [u32; 2] {
    let (from, to) = pos.range16(range);
    [from, to]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(src: &str, changes: &[Change]) -> String {
        // UTF-16 based, like CodeMirror
        let mut u: Vec<u16> = src.encode_utf16().collect();
        let mut cs = changes.to_vec();
        cs.sort_by_key(|c| std::cmp::Reverse(c.from));
        for c in cs {
            u.splice(c.from as usize..c.to as usize, c.insert.encode_utf16());
        }
        String::from_utf16(&u).unwrap()
    }

    #[test]
    fn offsets_round_trip() {
        let s = "# ü😀\nx = 1\n";
        let p = Offsets::new(s);
        let x = s.find('x').unwrap();
        let u = p.utf16(TextSize::from(x as u32));
        assert_eq!(u, 6); // '#', ' ', 'ü', 😀 (2), '\n'
        assert_eq!(p.byte(u), TextSize::from(x as u32));
    }

    #[test]
    fn rename_with_non_ascii_comments() {
        let s = "# größe 😀\nwall = 2\nbody b\n  box size: (wall, wall, wall)\n";
        let at = s.encode_utf16().count() as u32 - 5; // inside the last `wall`
        let r = rename(s, at, "t");
        assert!(r.ok, "{:?}", r.message);
        assert_eq!(apply(s, &r.changes), "# größe 😀\nt = 2\nbody b\n  box size: (t, t, t)\n");
        assert_eq!(r.names, vec!["wall".to_string()]);
        let bad = rename(s, at, "body");
        assert!(!bad.ok && bad.message.unwrap().contains("keyword"));
    }

    #[test]
    fn delete_then_dependants() {
        let s = "body b\n  l = box size: (1, 1, 1)\n  fillet l.top.edges r: 0.2\n  box size: (2, 2, 2)\n";
        let d = delete_statement(s, s.find("l = box").unwrap() as u32);
        assert!(d.ok);
        let s2 = apply(s, &d.changes);
        assert_eq!(unresolved_uses(&s2, &d.names).len(), 1);
        let dd = delete_dependants(&s2, "l");
        assert_eq!(apply(&s2, &dd.changes), "body b\n  box size: (2, 2, 2)\n");
    }

    #[test]
    fn format_touched_changes_only_that_statement() {
        let s = "# ü\nbody b\n  box   size:(1,2,3)\n  box   size:(1,2,3)\n";
        let at = s.encode_utf16().count() as u32 - 3;
        let ch = format_touched(s, &[[at, at]]);
        assert_eq!(apply(s, &ch), "# ü\nbody b\n  box   size:(1,2,3)\n  box size: (1, 2, 3)\n");
        assert!(format_touched("x = (", &[[0, 1]]).is_empty());
    }

    #[test]
    fn params_rows() {
        let s = "## Wall 😀\nparam wall = 4mm min: 2mm max: 8mm\n";
        let p = params(s);
        assert_eq!(p[0].doc.as_deref(), Some("Wall 😀"));
        let n = p[0].value.num.as_ref().unwrap();
        let u: Vec<u16> = s.encode_utf16().collect();
        assert_eq!(String::from_utf16(&u[n.from as usize..n.to as usize]).unwrap(), "4");
        assert_eq!(n.unit, "mm");
    }
}

/// One way to write a stroke drawn with the Freehand tool (ADR 0005).
#[derive(Debug, Clone, Serialize)]
pub struct FreehandRow {
    pub kind: &'static str,
    pub title: String,
    pub score: f64,
    /// One statement per line, line names fresh in `source`.
    pub statements: Vec<String>,
    /// The shape to preview, in sketch coordinates.
    pub outline: Vec<[f64; 2]>,
    pub closed: bool,
}

/// What a stroke (sketch coordinates, mm) could be written as, best first.
pub fn freehand(points: &[[f64; 2]], grid: f64, source: &str) -> Vec<FreehandRow> {
    let o = makeshift_freehand::Options { grid };
    makeshift_freehand::recognize(points, &o)
        .into_iter()
        .map(|c| {
            let (outline, closed) = c.outline();
            FreehandRow {
                kind: c.kind,
                statements: c.statements(source),
                title: c.title,
                score: c.score,
                outline,
                closed,
            }
        })
        .collect()
}
