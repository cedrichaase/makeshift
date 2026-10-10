//! Every file in `examples/` parses without errors and round-trips
//! losslessly.

use std::path::PathBuf;

use makeshift_syntax::ast::{AstNode, Stmt};
use makeshift_syntax::{SyntaxKind, parse};

fn corpus() -> Vec<(PathBuf, String)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "shift"))
        .collect();
    files.sort();
    assert!(files.len() >= 12, "corpus not found in {}", dir.display());
    files
        .into_iter()
        .map(|p| (p.clone(), std::fs::read_to_string(&p).unwrap()))
        .collect()
}

#[test]
fn corpus_parses_without_errors() {
    for (path, src) in corpus() {
        let parse = parse(&src);
        assert!(
            parse.errors().is_empty(),
            "{}: {:#?}",
            path.display(),
            parse.errors()
        );
    }
}

#[test]
fn corpus_round_trips_losslessly() {
    for (path, src) in corpus() {
        assert_eq!(parse(&src).syntax().to_string(), src, "{}", path.display());
    }
}

#[test]
fn corpus_has_no_error_nodes() {
    for (path, src) in corpus() {
        let root = parse(&src).syntax();
        let bad = root.descendants().find(|n| n.kind() == SyntaxKind::ERROR);
        assert!(bad.is_none(), "{}: {bad:?}", path.display());
    }
}

#[test]
fn corpus_statement_structure() {
    // Spot checks on the typed AST.
    let (_, src) = corpus()
        .into_iter()
        .find(|(p, _)| p.ends_with("03_shelf_bracket.shift"))
        .unwrap();
    let file = parse(&src).tree();
    let stmts: Vec<_> = file.stmts().collect();
    assert!(matches!(stmts[0], Stmt::Header(_)));
    let body = stmts.iter().find_map(|s| match s {
        Stmt::Body(b) => Some(b.clone()),
        _ => None,
    });
    let body = body.unwrap();
    assert_eq!(body.name().unwrap().text(), "bracket");
    let hole = body
        .block()
        .unwrap()
        .stmts()
        .find_map(|s| match s {
            Stmt::Command(c) if c.head().unwrap().text() == "hole" => Some(c),
            _ => None,
        })
        .unwrap();
    let labels: Vec<_> = hole
        .labels()
        .map(|l| l.name().unwrap().text().to_string())
        .collect();
    assert_eq!(
        labels,
        ["at", "on", "style"],
        "continuation labels belong to the command"
    );
    assert_eq!(hole.subject().unwrap().syntax().text().to_string(), "screw");
}
