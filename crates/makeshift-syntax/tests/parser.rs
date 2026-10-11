//! Parser tests: tree shapes for valid input, and errors (message, span,
//! recovery) for invalid input.

use makeshift_syntax::ast::{AstNode, Expr, Stmt};
use makeshift_syntax::{SyntaxKind, parse};

/// `(message, spanned text)` for each error.
fn errors(src: &str) -> Vec<(String, String)> {
    let p = parse(src);
    assert_eq!(p.syntax().to_string(), src, "lossless even with errors");
    p.errors()
        .iter()
        .map(|e| (e.message.clone(), src[e.range].to_string()))
        .collect()
}

fn assert_ok(src: &str) {
    let p = parse(src);
    assert!(
        p.errors().is_empty(),
        "{src}\n{:#?}\n{}",
        p.errors(),
        p.debug_tree()
    );
    assert_eq!(p.syntax().to_string(), src);
}

/// The single statement of `src`.
fn stmt(src: &str) -> Stmt {
    assert_ok(src);
    parse(src).tree().stmts().next().unwrap()
}

/// Parenthesised rendering of an expression's tree, for precedence tests.
fn shape(e: &Expr) -> String {
    match e {
        Expr::Bin(b) => format!(
            "({} {} {})",
            shape(&b.lhs().unwrap()),
            b.op().unwrap().text(),
            shape(&b.rhs().unwrap())
        ),
        Expr::Prefix(p) => {
            let op = p.op().unwrap();
            let sep = if op.kind() == SyntaxKind::NOT_KW {
                " "
            } else {
                ""
            };
            format!("({}{sep}{})", op.text(), shape(&p.operand().unwrap()))
        }
        Expr::If(i) => format!(
            "(if {} then {} else {})",
            shape(&i.condition().unwrap()),
            shape(&i.then_branch().unwrap()),
            shape(&i.else_branch().unwrap())
        ),
        Expr::Call(c) => {
            let args: Vec<_> = c
                .arg_list()
                .unwrap()
                .args()
                .map(|a| a.syntax().text().to_string())
                .collect();
            format!("{}({})", shape(&c.callee().unwrap()), args.join(", "))
        }
        Expr::Member(m) => format!(
            "{}.{}",
            shape(&m.receiver().unwrap()),
            m.name().unwrap().text()
        ),
        Expr::Index(i) => format!(
            "{}[{}]",
            shape(&i.base().unwrap()),
            shape(&i.index().unwrap())
        ),
        Expr::Tuple(t) => format!(
            "tuple[{}]",
            t.elements()
                .map(|e| shape(&e))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Expr::List(l) => format!(
            "list[{}]",
            l.elements()
                .map(|e| shape(&e))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Expr::Paren(p) => format!("paren[{}]", shape(&p.expr().unwrap())),
        other => other.syntax().text().to_string(),
    }
}

fn expr_shape(src: &str) -> String {
    let full = format!("x = {src}\n");
    match stmt(&full) {
        Stmt::Binding(b) => shape(&b.value().expect("expression binding")),
        other => panic!("not a binding: {other:?}"),
    }
}

// ------------------------------------------------------------- valid input --

#[test]
fn precedence() {
    assert_eq!(expr_shape("a + b * c"), "(a + (b * c))");
    assert_eq!(expr_shape("a - b - c"), "((a - b) - c)");
    assert_eq!(expr_shape("-a ^ 2"), "(-(a ^ 2))");
    assert_eq!(expr_shape("2 ^ 3 ^ 2"), "(2 ^ (3 ^ 2))");
    assert_eq!(expr_shape("2^-1"), "(2 ^ (-1))");
    assert_eq!(expr_shape("not a and b or c"), "(((not a) and b) or c)");
    assert_eq!(expr_shape("a + 1 < b * 2"), "((a + 1) < (b * 2))");
    assert_eq!(expr_shape("0..n + 1"), "(0 .. (n + 1))");
    assert_eq!(expr_shape("-3..=3"), "((-3) ..= 3)");
    assert_eq!(
        expr_shape("if a then 1 else 2 + 3"),
        "(if a then 1 else (2 + 3))"
    );
    assert_eq!(expr_shape("a.b(c)[0].d"), "a.b(c)[0].d");
    assert_eq!(expr_shape("~(30, 0.4)"), "(~tuple[30, 0.4])");
    assert_eq!(expr_shape("[1, 2,]"), "list[1, 2]");
    assert_eq!(expr_shape("(a)"), "paren[a]");
    assert_eq!(expr_shape("(a,)"), "tuple[a]");
    assert_eq!(
        expr_shape("grid(count: (2, 2), pitch: 26)"),
        "grid(count: (2, 2), pitch: 26)"
    );
    assert_eq!(expr_shape("a % b / c"), "((a % b) / c)");
}

#[test]
fn commands_and_subjects() {
    let Stmt::Command(c) = stmt("hole m3 at: (0, 0) on: post.top\n") else {
        panic!()
    };
    assert_eq!(c.head().unwrap().text(), "hole");
    assert_eq!(c.subject().unwrap().syntax().text(), "m3");
    assert_eq!(c.labels().count(), 2);

    let Stmt::Command(c) = stmt("text \"Z\" at: (0, 0)\n") else {
        panic!()
    };
    assert_eq!(c.subject().unwrap().syntax().text(), "\"Z\"");

    let Stmt::Command(c) = stmt("cut usb depth: through\n") else {
        panic!()
    };
    assert_eq!(
        c.labels().next().unwrap().value().unwrap().syntax().text(),
        "through"
    );

    let Stmt::Command(c) = stmt("shell thickness: wall open: b.top\n") else {
        panic!()
    };
    assert!(c.subject().is_none());

    // A subject that is an expression starting with a name.
    let Stmt::Command(c) = stmt("fillet edge(a, b) + c.edges r: 3\n") else {
        panic!()
    };
    assert_eq!(c.subject().unwrap().syntax().text(), "edge(a, b) + c.edges");
}

#[test]
fn bindings() {
    let Stmt::Binding(b) = stmt("c = circle at: (0, 0) d: 5\n") else {
        panic!()
    };
    assert_eq!(b.command().unwrap().head().unwrap().text(), "circle");
    let Stmt::Binding(b) = stmt("inside = cut pocket depth: 2\n") else {
        panic!()
    };
    assert_eq!(
        b.command().unwrap().subject().unwrap().syntax().text(),
        "pocket"
    );
    let Stmt::Binding(b) = stmt("gap = wall / 2\n") else {
        panic!()
    };
    assert!(b.command().is_none() && b.value().is_some());
    // A bare name is resolved semantically; syntactically it is a value.
    let Stmt::Binding(b) = stmt("c = foo\n") else {
        panic!()
    };
    assert!(b.value().is_some());
}

#[test]
fn continuation_lines_and_blocks() {
    let src = "hole m3\n    at: [(1, 2), (3, 4)]\n    on: plate.end\n    style: insert\n";
    let Stmt::Command(c) = stmt(src) else {
        panic!()
    };
    assert_eq!(c.labels().count(), 3);

    let src = "standoff at: (1, 2)\n    h: 3\n  extra\n";
    let Stmt::Command(c) = stmt(src) else {
        panic!()
    };
    assert_eq!(c.labels().count(), 2);
    assert_eq!(c.block().unwrap().stmts().count(), 1);

    // `x = cmd` with only continuation labels is a command binding.
    let src = "pts = polyline\n    points: [(0, 0), (1, 1)]\n    closed: true\n";
    let Stmt::Binding(b) = stmt(src) else {
        panic!()
    };
    assert_eq!(b.command().unwrap().labels().count(), 2);

    let src = "sketch s\n    on: xz\n  rect at: (0, 0)\n";
    let Stmt::Sketch(s) = stmt(src) else { panic!() };
    assert_eq!(s.labels().count(), 1);
    assert_eq!(s.block().unwrap().stmts().count(), 1);
}

#[test]
fn compound_statements() {
    let src = "if a\n  x = 1\nelse if b\n  x = 2\nelse\n  x = 3\n";
    let Stmt::If(i) = stmt(src) else { panic!() };
    let elses: Vec<_> = i.else_clauses().collect();
    assert_eq!(elses.len(), 2);
    assert!(elses[0].condition().is_some());
    assert!(elses[1].condition().is_none());

    let Stmt::For(f) = stmt("for i in -3..=3\n  slot from: (i, 0) to: (i, 1) w: 2\n") else {
        panic!()
    };
    assert_eq!(f.var().unwrap().text(), "i");

    let Stmt::Def(d) = stmt("def lerp a: number b: number t: number = a + (b - a) * t\n") else {
        panic!()
    };
    assert!(d.is_function());
    assert_eq!(d.params().count(), 3);
    assert_eq!(d.expr().unwrap().syntax().text(), "a + (b - a) * t");

    let Stmt::Def(d) = stmt("def standoff at: vec2 h: 6mm\n  post = cylinder d: 7 h: h\n") else {
        panic!()
    };
    assert!(!d.is_function());
    assert!(d.block().is_some());

    let Stmt::Sketch(s) = stmt("sketch on: plate.end\n  circle d: 3\n") else {
        panic!()
    };
    assert!(s.name().is_none());

    assert!(matches!(
        stmt("constrain a.length == 30\n"),
        Stmt::Constrain(_)
    ));
    assert!(matches!(
        stmt("assert w >= 1mm message: \"thin\"\n"),
        Stmt::Assert(_)
    ));
    assert!(matches!(
        stmt("export [a, b] file: \"x.3mf\"\n"),
        Stmt::Export(_)
    ));
    assert!(matches!(stmt("makeshift 0.1\n"), Stmt::Header(_)));
    assert!(matches!(
        stmt("param w = 2mm min: 1mm max: 4mm\n"),
        Stmt::Param(_)
    ));
}

#[test]
fn layout_edge_cases() {
    assert_ok("");
    assert_ok("\n\n");
    assert_ok("# only a comment");
    assert_ok("x = 1"); // no trailing newline
    assert_ok("x = 1\r\ny = 2\r\n");
    assert_ok("body b\n  x = 1\n\n\n  # trailing comment\n\ny = 2\n");
    assert_ok("body b\n  if a\n    x = 1\n# dedent two levels\ny = 2\n");
    assert_ok("x = [\n  1,  # one\n  # two\n  2,\n]\n");
    assert_ok("body b\n  sketch s\n    circle d: 1\n  cut s depth: 1\n");
}

// ----------------------------------------------------------- invalid input --

#[test]
fn subject_starting_with_minus() {
    let errs = errors("body b\n  move -5\n  x = 1\n");
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert_eq!(errs[0].0, "a command subject cannot start with `-`");
    assert_eq!(errs[0].1, "-5");
    let help = parse("move -5\n").errors()[0].help.clone().unwrap();
    assert!(help.contains("move by: -5"), "{help}");

    let errs = errors("move (1, 2, 3)\nrotate [1]\n");
    assert_eq!(errs.len(), 2, "{errs:?}");
    assert_eq!(errs[1].0, "a command subject cannot start with `[`");

    let errs = errors("box(size: 1)\n");
    assert!(errs[0].0.contains("call syntax"), "{errs:?}");
}

#[test]
fn chained_comparison() {
    let errs = errors("assert a < b < c\nx = 1 == 2 == 3\n");
    assert_eq!(errs.len(), 2, "{errs:?}");
    assert_eq!(
        errs[0],
        ("comparisons cannot be chained".into(), "<".into())
    );
    assert_eq!(
        errs[1],
        ("comparisons cannot be chained".into(), "==".into())
    );
    let src = "assert a < b < c\n";
    assert_eq!(parse(src).errors()[0].range.start(), 13.into());
}

#[test]
fn missing_block() {
    let errs = errors("sketch s\nbody b\nexport b\n");
    assert_eq!(errs.len(), 2, "{errs:?}");
    assert_eq!(
        errs[0],
        (
            "expected an indented block after `sketch`".into(),
            "sketch s".into()
        )
    );
    assert_eq!(
        errs[1],
        (
            "expected an indented block after `body`".into(),
            "body b".into()
        )
    );

    let errs = errors("for i in 0..3\nif a\n  x = 1\nelse\n");
    assert_eq!(errs.len(), 2, "{errs:?}");
    assert_eq!(errs[0].1, "for i in 0..3");
    assert_eq!(errs[1].1, "else");
}

#[test]
fn keywords_as_label_names() {
    // `through` is a keyword (`depth: through`), but `through:` is a label.
    let Stmt::Command(c) = stmt("arc from: (0, 0) through: (5, 5) to: (10, 0)\n") else {
        panic!()
    };
    let names: Vec<_> = c
        .labels()
        .map(|l| l.name().unwrap().text().to_string())
        .collect();
    assert_eq!(names, ["from", "through", "to"]);
    for l in c.labels() {
        assert_eq!(l.name().unwrap().kind(), SyntaxKind::IDENT);
    }
    // The keyword still works as a value next to it, and on continuation
    // lines, in bindings and in call arguments.
    stmt("cut s depth: through through: 1\n");
    stmt("a = arc from: p\n    through: q\n    to: r\n");
    stmt("x = f(through: 1, if: 2)\n");
    // A label with no value before a keyword label.
    let errs = errors("arc from: through: (1, 2)\n");
    assert_eq!(
        errs,
        [("label `from:` has no value".into(), "from:".into())]
    );
    // `def` parameters cannot be keywords: the body could not name them.
    let errs = errors("def f through: 1\n  x = 1\n");
    assert_eq!(
        errs,
        [(
            "a parameter cannot be named `through`: it is a keyword".into(),
            "through".into()
        )]
    );
    stmt("def f at: grid(through: 1)\n  x = 1\n");
}

#[test]
fn label_without_value() {
    let errs = errors("fillet e r:\ncircle at: d: 3\nx = f(a: , b: 1)\n");
    assert_eq!(errs.len(), 3, "{errs:?}");
    assert_eq!(errs[0], ("label `r:` has no value".into(), "r:".into()));
    assert_eq!(errs[1], ("label `at:` has no value".into(), "at:".into()));
    assert_eq!(errs[2], ("label `a:` has no value".into(), "a:".into()));
}

#[test]
fn bad_unit() {
    let errs = errors("param w = 3mmm\nparam h = 2xyz\n");
    assert_eq!(errs.len(), 2, "{errs:?}");
    assert_eq!(errs[0], ("unknown unit `mmm`".into(), "mmm".into()));
    assert_eq!(errs[1], ("unknown unit `xyz`".into(), "xyz".into()));
    let help = parse("x = 3mmm\n").errors()[0].help.clone().unwrap();
    assert!(help.contains("did you mean `mm`"), "{help}");
}

#[test]
fn tab_indentation() {
    let errs = errors("body b\n\tx = 1\n\ty = 2\nz = 3 +\n");
    assert_eq!(errs.len(), 3, "{errs:?}");
    assert_eq!(errs[0], ("tab in indentation".into(), "\t".into()));
    assert_eq!(errs[1], ("tab in indentation".into(), "\t".into()));
    assert_eq!(errs[2].0, "expected an expression, found end of line");
}

#[test]
fn unclosed_bracket() {
    let src = "x = (1, 2\nparam y = [3\nbody b\n  z = f(1\n  w = 2 +\n";
    let errs = errors(src);
    assert_eq!(errs.len(), 4, "{errs:?}");
    assert_eq!(errs[0], ("unclosed `(`".into(), "(".into()));
    assert_eq!(parse(src).errors()[0].range.start(), 4.into());
    assert_eq!(errs[1], ("unclosed `[`".into(), "[".into()));
    assert_eq!(errs[2], ("unclosed `(`".into(), "(".into()));
    assert_eq!(errs[3].0, "expected an expression, found end of line");

    // Unclosed at the end of the file.
    let errs = errors("x = [1, 2,\n  3\n");
    assert_eq!(errs, vec![("unclosed `[`".into(), "[".into())]);
}

#[test]
fn stray_tokens_and_recovery() {
    let errs = errors("hole m3 m4 at: 1\nparam = 3\nx = )\n+ 1\nfoo: 3\nelse\n  y = 1\n");
    let msgs: Vec<_> = errs.iter().map(|e| e.0.as_str()).collect();
    assert_eq!(
        msgs,
        [
            "unexpected `m4`",
            "expected a parameter name, found `=`",
            "expected an expression, found `)`",
            "expected a statement, found `+`",
            "a line cannot start with a label",
            "`else` without a matching `if`",
        ]
    );
}

#[test]
fn indentation_errors() {
    let errs = errors("x = 1\n  y = 2\nbody b\n    a = 1\n  c = 2\n");
    let msgs: Vec<_> = errs.iter().map(|e| e.0.as_str()).collect();
    assert_eq!(
        msgs,
        [
            "unexpected indentation",
            "indentation does not match any enclosing block"
        ]
    );
}

#[test]
fn continuation_line_not_indented() {
    let errs = errors("hole m3\nat: 1\nx = 1 +\n");
    assert_eq!(errs.len(), 2, "{errs:?}");
    assert_eq!(
        errs[0],
        ("continuation line is not indented".into(), "at".into())
    );
    assert_eq!(errs[1].0, "expected an expression, found end of line");
}

#[test]
fn misc_errors() {
    let msgs = |src: &str| errors(src).into_iter().map(|e| e.0).collect::<Vec<_>>();
    assert_eq!(msgs("x = .5\n"), ["a number cannot start with `.`"]);
    assert_eq!(msgs("x = \"abc\n"), ["unterminated string"]);
    assert_eq!(msgs("x = a ! b\n"), ["unexpected character `!`"]);
    assert_eq!(
        msgs("x = if a then b\n"),
        ["expected `else` in the `if` expression, found end of line"]
    );
    assert_eq!(msgs("circle d: 1 d: 2\n"), ["duplicate label `d:`"]);
    assert_eq!(
        msgs("x = 1\nmakeshift 0.1\n"),
        ["the `makeshift` version header must be the first statement"]
    );
    assert_eq!(
        msgs("def f a: 1 = a\n  x = 1\n"),
        ["a `def ... = expr` function cannot also have a block"]
    );
    assert_eq!(msgs("x = 1..2..3\n"), ["ranges cannot be chained"]);
    assert_eq!(msgs("x = [1 2]\n"), ["expected `,` or `]`, found `2`"]);
}

#[test]
fn error_nodes_contain_skipped_tokens() {
    let p = parse("hole m3 m4 at: 1\n");
    let err = p
        .syntax()
        .descendants()
        .find(|n| n.kind() == SyntaxKind::ERROR)
        .unwrap();
    assert_eq!(err.text().to_string(), "m4 at: 1");
}
