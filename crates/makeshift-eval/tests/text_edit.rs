//! What editing a `text` from the viewport rewrites (design doc §5.8): its
//! string, `font:`, `size:` and `at:` literals, or why it can't; and every
//! bundled font laying out.

use makeshift_eval::sketch::{Props, TextLits};
use makeshift_eval::{Options, SketchEntity, evaluate, text};
use makeshift_kernel::OcctKernel;

fn texts(entities: &str) -> (String, Vec<SketchEntity>) {
    let src = format!(
        "makeshift 0.1\n\nparam name = \"MAKESHIFT\"\nparam s = 5mm\n\nsketch sk on: xy\n{entities}"
    );
    let mut k = OcctKernel::new();
    let o = evaluate(&mut k, &src, &Options::default()).unwrap_or_else(|f| panic!("{f}\n{src}"));
    let es = o.sketches[0]
        .entities
        .iter()
        .filter(|e| e.kind == "text")
        .cloned()
        .collect();
    (src, es)
}

fn lits(e: &SketchEntity) -> &TextLits {
    e.text.as_ref().expect("a text").as_ref().expect("editable")
}

#[test]
fn literals_of_a_plain_text() {
    let (src, es) = texts("  t = text \"Hi {{1}}\" at: (4, -2) size: 8\n");
    let l = lits(&es[0]);
    assert_eq!(&src[l.string.clone().unwrap()], "\"Hi {{1}}\"");
    assert_eq!(l.font, Ok(None));
    assert_eq!(&src[l.size.clone().unwrap().0], "8");
    let (x, y) = l.at.clone().unwrap().unwrap();
    assert_eq!((&src[x.0], &src[y.0]), ("4", "-2"));
    // a missing label goes after the last one
    assert_eq!(
        &src[..usize::from(l.insert_at)],
        &src[..src.find("size: 8").unwrap() + 7]
    );
    let Props::Text {
        string,
        at,
        size,
        font,
        bounds,
    } = &es[0].props
    else {
        panic!()
    };
    assert_eq!(
        (string.as_str(), *at, *size, *font),
        ("Hi {1}", [4.0, -2.0], 8.0, "Inter")
    );
    assert!(bounds.0[0] >= 4.0 && bounds.1[1] > -2.0 + 7.0);
    assert!(!es[0].glyphs.is_empty() && es[0].glyphs.iter().all(|g| g.len() > 2));
    assert!(es[0].path.is_empty());
}

#[test]
fn written_font_and_missing_at() {
    let (src, es) = texts("  text \"x\" size: 3mm font: \"inter  bold\"\n");
    let l = lits(&es[0]);
    assert_eq!(&src[l.font.clone().unwrap().unwrap()], "\"inter  bold\"");
    assert_eq!(l.at, Ok(None));
    // the bundled name, not the one written
    assert!(matches!(
        es[0].props,
        Props::Text {
            font: "Inter Bold",
            ..
        }
    ));
}

#[test]
fn computed_values_say_why() {
    let (_, es) = texts(
        "  text name size: s at: (1, 2)\n  text \"{name}!\" size: 4 font: \"Pa\" + \"cifico\" at: (0, 10 + 1)\n",
    );
    let a = lits(&es[0]);
    assert!(
        a.string
            .as_ref()
            .unwrap_err()
            .contains("string is computed")
    );
    assert!(a.size.as_ref().unwrap_err().contains("`size:` is computed"));
    assert!(a.at.is_ok());
    let b = lits(&es[1]);
    // an interpolated string is computed too
    assert!(b.string.is_err());
    assert!(b.font.as_ref().unwrap_err().contains("`font:` is computed"));
    assert!(b.at.as_ref().unwrap_err().contains("`at:` is computed"));
    assert!(b.size.is_ok());
}

#[test]
fn a_broadcast_text_is_changed_in_code() {
    let (_, es) = texts("  text \"A\" size: 4 at: [(0, 0), (10, 0)]\n");
    assert_eq!(es.len(), 2);
    assert!(
        es[0]
            .text
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap_err()
            .contains("list")
    );
}

#[test]
fn every_bundled_font_lays_out() {
    let names: Vec<&str> = text::font_names().collect();
    assert_eq!(names.len(), 8);
    for f in names {
        let (_, es) = texts(&format!("  text \"Ag 08\" size: 6 font: \"{f}\"\n"));
        let Props::Text { font, bounds, .. } = &es[0].props else {
            panic!()
        };
        assert_eq!(*font, f);
        assert!(bounds.1[1] - bounds.0[1] > 5.0, "{f}: {bounds:?}");
        assert!(text::font_data(&f.to_lowercase()).is_some());
        assert_eq!(text::canonical_font(&format!("{f} regular")), Some(f));
    }
}
