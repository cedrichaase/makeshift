//! Recorded strokes (ADR 0005): each `strokes/*.json` is a stroke as the
//! app's ⧉ copies it (`{"grid": 1, "points": [[x, y], …]}`) plus `"want"`,
//! the kind that must come first. Add one for every miss reported from a
//! real drawing.

use std::path::Path;

use makeshift_freehand::{Options, P2, recognize};
use serde_json::Value;

#[test]
fn recorded_strokes_are_recognised() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/strokes");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no strokes in {}", dir.display());
    let mut misses = Vec::new();
    for f in &files {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(f).unwrap()).unwrap();
        let want = v["want"].as_str().expect("`want`");
        let grid = v["grid"].as_f64().unwrap_or(1.0);
        let points: Vec<P2> = v["points"]
            .as_array()
            .expect("`points`")
            .iter()
            .map(|p| [p[0].as_f64().unwrap(), p[1].as_f64().unwrap()])
            .collect();
        let got = recognize(&points, &Options { grid });
        if got.first().map(|c| c.kind) != Some(want) {
            let titles: Vec<&str> = got.iter().take(3).map(|c| c.title.as_str()).collect();
            misses.push(format!("{}: want {want}, got {titles:?}", f.display()));
        }
    }
    assert!(misses.is_empty(), "{}", misses.join("\n"));
}
