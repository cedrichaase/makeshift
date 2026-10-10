//! The corpus is canonical: `fmt(file) == file` for every example, and
//! formatting is idempotent.

use std::path::PathBuf;

fn corpus() -> Vec<(PathBuf, String)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "shift"))
        .collect();
    files.sort();
    assert!(files.len() >= 12);
    files
        .into_iter()
        .map(|p| (p.clone(), std::fs::read_to_string(&p).unwrap()))
        .collect()
}

/// A readable line diff for assertion messages.
fn diff(want: &str, got: &str) -> String {
    let mut out = String::new();
    let (w, g): (Vec<_>, Vec<_>) = (want.lines().collect(), got.lines().collect());
    for i in 0..w.len().max(g.len()) {
        let (a, b) = (w.get(i).copied(), g.get(i).copied());
        if a != b {
            out.push_str(&format!("line {}:\n  want: {a:?}\n  got:  {b:?}\n", i + 1));
        }
    }
    out
}

#[test]
fn corpus_is_canonical() {
    let mut failures = Vec::new();
    for (path, src) in corpus() {
        let out =
            makeshift_fmt::format(&src).unwrap_or_else(|e| panic!("{}: {e:?}", path.display()));
        if out != src {
            failures.push(format!("{}\n{}", path.display(), diff(&src, &out)));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn corpus_formatting_is_idempotent() {
    for (path, src) in corpus() {
        let once = makeshift_fmt::format(&src).unwrap();
        let twice = makeshift_fmt::format(&once).unwrap();
        assert_eq!(once, twice, "{}", path.display());
    }
}

/// Mangling the layout of each corpus file (indentation of continuation
/// lines aside) and reformatting gives back the original.
#[test]
fn corpus_survives_whitespace_mangling() {
    for (path, src) in corpus() {
        let mut mangled = String::new();
        for line in src.lines() {
            let trimmed = line.trim_start();
            let indent = &line[..line.len() - trimmed.len()];
            // Collapse every run of spaces outside strings and comments to
            // one, remove spaces after `(`/`[` and before `,`, add spaces in
            // places where the formatter must remove them.
            let mut out = String::new();
            let mut in_str = false;
            let mut chars = trimmed.chars().peekable();
            while let Some(c) = chars.next() {
                if c == '"' {
                    in_str = !in_str;
                }
                if !in_str && c == '#' {
                    out.push('#');
                    out.extend(chars.by_ref());
                    break;
                }
                out.push(c);
                if !in_str && (c == '(' || c == '[') {
                    out.push(' ');
                }
                if !in_str && c == ',' {
                    // drop the space after commas
                    while chars.peek() == Some(&' ') {
                        chars.next();
                    }
                }
            }
            mangled.push_str(indent);
            mangled.push_str(out.trim_end());
            mangled.push_str("   \n");
        }
        let mangled = format!("\n\n{mangled}\n\n\n");
        let out = makeshift_fmt::format(&mangled)
            .unwrap_or_else(|e| panic!("{}: {e:?}\n{mangled}", path.display()));
        assert!(out == src, "{}\n{}", path.display(), diff(&src, &out));
    }
}

/// Significant tokens (no trivia, no line breaks) of a source text.
fn code_tokens(src: &str) -> Vec<String> {
    use makeshift_syntax::SyntaxKind;
    makeshift_syntax::parse(src)
        .syntax()
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| !t.kind().is_trivia() && t.kind() != SyntaxKind::NEWLINE)
        .map(|t| t.text().to_string())
        .collect()
}

fn comment_texts(src: &str) -> Vec<String> {
    let mut v: Vec<String> = makeshift_syntax::parse(src)
        .syntax()
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| t.kind() == makeshift_syntax::SyntaxKind::COMMENT)
        .map(|t| makeshift_fmt::normalize_comment(t.text()))
        .collect();
    v.sort();
    v
}

/// Comments on every line, in every position: formatting must succeed,
/// keep every comment, not change the code, and be idempotent.
#[test]
fn corpus_with_comments_everywhere() {
    for (path, src) in corpus() {
        let mut variants = Vec::new();
        // A trailing comment at the end of every code line.
        let mut v = String::new();
        for (i, line) in src.lines().enumerate() {
            v.push_str(line);
            if !line.trim().is_empty() && !line.contains('#') {
                v.push_str(&format!("  # t{i}"));
            }
            v.push('\n');
        }
        variants.push(v);
        // An own-line comment before every line, at that line's indentation.
        let mut v = String::new();
        for (i, line) in src.lines().enumerate() {
            let indent = line.len() - line.trim_start().len();
            v.push_str(&format!("{}# o{i}\n{line}\n", " ".repeat(indent)));
        }
        variants.push(v);

        let canonical = makeshift_fmt::format(&src).unwrap();
        for v in variants {
            let out = makeshift_fmt::format(&v)
                .unwrap_or_else(|e| panic!("{}: {e}\n{v}", path.display()));
            assert_eq!(
                comment_texts(&out),
                comment_texts(&v),
                "{}: comments lost\n{out}",
                path.display()
            );
            assert_eq!(
                code_tokens(&out),
                code_tokens(&canonical),
                "{}: code changed\n{out}",
                path.display()
            );
            assert_eq!(
                makeshift_fmt::format(&out).unwrap(),
                out,
                "{}: not idempotent",
                path.display()
            );
        }
    }
}
