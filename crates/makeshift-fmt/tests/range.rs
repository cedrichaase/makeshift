//! Range formatting (spec §13 "format the touched statements only").

use std::path::PathBuf;

use makeshift_fmt::{format, format_ranges, format_ranges_text};
use makeshift_syntax::{TextRange, TextSize};

fn corpus() -> Vec<(PathBuf, String)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "shift"))
        .collect();
    files.sort();
    files
        .into_iter()
        .map(|p| (p.clone(), std::fs::read_to_string(&p).unwrap()))
        .collect()
}

fn r(src: &str, needle: &str) -> TextRange {
    let at = src.find(needle).unwrap_or_else(|| panic!("{needle}"));
    TextRange::at(
        TextSize::from(at as u32),
        TextSize::from(needle.len() as u32),
    )
}

#[test]
fn formats_only_the_touched_statement() {
    let src = "makeshift 0.1\n\nparam  w=4mm\nbody b\n  box size:(w,w,w)   at:(0,0,0)\n  fillet b.top.edges r:1\n";
    let out = format_ranges_text(src, &[r(src, "box")]).unwrap();
    assert_eq!(
        out,
        "makeshift 0.1\n\nparam  w=4mm\nbody b\n  box size: (w, w, w) at: (0, 0, 0)\n  fillet b.top.edges r:1\n"
    );
}

#[test]
fn label_order_and_continuations() {
    // labels are sorted; a long command breaks onto continuation lines,
    // indented from where the statement stands (here a non-canonical 4)
    let src = "body b\n    hole m3 style: insert on: b.top at: [(-20, 15), (20, 15), (-20, -15), (20, -15), (-20, 15), (20, 15)]\n    box size: (1,1,1)\n";
    let out = format_ranges_text(src, &[r(src, "hole")]).unwrap();
    assert_eq!(
        out,
        "body b\n    hole m3\n        at: [(-20, 15), (20, 15), (-20, -15), (20, -15), (-20, 15), (20, 15)]\n        on: b.top\n        style: insert\n    box size: (1,1,1)\n"
    );
}

#[test]
fn block_headers_and_else_lines_are_their_own_units() {
    let src = "if  true\n  a=1\nelse  if false\n  a=2\nelse\n  a =3\n";
    let out = format_ranges_text(src, &[r(src, "a=2")]).unwrap();
    assert_eq!(
        out,
        "if  true\n  a=1\nelse  if false\n  a = 2\nelse\n  a =3\n"
    );
    let out = format_ranges_text(src, &[r(src, "else  if")]).unwrap();
    assert_eq!(out, "if  true\n  a=1\nelse if false\n  a=2\nelse\n  a =3\n");
    let empty = TextRange::empty(TextSize::from(src.find("a =3").unwrap() as u32 + 2));
    let out = format_ranges_text(src, &[empty]).unwrap();
    assert!(out.ends_with("  a = 3\n"), "{out}");
}

#[test]
fn trailing_comments_move_with_their_line() {
    let src = "x=1 #one\ny=2 #two\n";
    let out = format_ranges_text(src, &[r(src, "x=1")]).unwrap();
    assert_eq!(out, "x = 1  # one\ny=2 #two\n");
}

#[test]
fn syntax_errors_are_refused() {
    assert!(format_ranges("x = (1,\n", &[TextRange::empty(0.into())]).is_err());
}

/// Mangle every simple head of a canonical file; formatting one head's range
/// restores just that head, formatting all restores the file.
#[test]
fn corpus_round_trip() {
    for (path, canonical) in corpus() {
        // the canonical file needs no edits at all
        let whole = TextRange::up_to(TextSize::from(canonical.len() as u32));
        assert_eq!(
            format_ranges(&canonical, &[whole]).unwrap(),
            vec![],
            "{}",
            path.display()
        );

        let mut mangled = String::new();
        let mut heads: Vec<(String, String)> = Vec::new(); // (canonical line, mangled line)
        for line in canonical.split_inclusive('\n') {
            let simple = !line.contains('"') && !line.contains('#') && line.contains(" = ");
            if simple {
                let m = line.replacen(" = ", "  =   ", 1).replace(", ", " ,  ");
                heads.push((line.to_string(), m.clone()));
                mangled.push_str(&m);
            } else {
                mangled.push_str(line);
            }
        }
        if heads.is_empty() {
            continue;
        }
        assert_eq!(format(&mangled).unwrap(), canonical, "{}", path.display());
        // one head
        let (want, bad) = &heads[heads.len() / 2];
        let at = mangled.find(bad.as_str()).unwrap();
        let range = TextRange::empty(TextSize::from((at + bad.len() / 2) as u32));
        let out = format_ranges_text(&mangled, &[range]).unwrap();
        assert_eq!(
            out,
            mangled.replacen(bad.as_str(), want, 1),
            "{}: only the touched line changes",
            path.display()
        );
        // all of them
        let whole = TextRange::up_to(TextSize::from(mangled.len() as u32));
        assert_eq!(
            format_ranges_text(&mangled, &[whole]).unwrap(),
            canonical,
            "{}",
            path.display()
        );
    }
}
