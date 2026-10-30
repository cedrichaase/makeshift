//! Targeted formatter tests: messy input → canonical output (spec §12).
//! Every case is also checked for idempotence.

use makeshift_fmt::{FormatError, format};

const H: &str = "makeshift 0.1\n\n";

/// Formats `input`, checks idempotence, and returns the output.
fn fmt(input: &str) -> String {
    let out = format(input).unwrap_or_else(|e| panic!("{e:?}\ninput:\n{input}"));
    let again = format(&out).unwrap();
    assert_eq!(
        out, again,
        "not idempotent\nfirst:\n{out}\nsecond:\n{again}"
    );
    out
}

/// Asserts that `input` (without header) formats to `want` (without header).
#[track_caller]
fn check(input: &str, want: &str) {
    let out = fmt(&format!("{H}{input}"));
    assert_eq!(out, format!("{H}{want}"), "\ninput:\n{input}\ngot:\n{out}");
}

// ------------------------------------------------------------ intent §16 --

#[test]
fn for_links_go_last() {
    check(
        "body b\n  fillet e for: shelf r: 2\n  shelf = load 80N duty: cyclic dir: -z on: f\n",
        "body b\n  fillet e r: 2 for: shelf\n  shelf = load 80N on: f dir: -z duty: cyclic\n",
    );
    // after unknown labels too, and on keyword statements and macro calls
    check(
        "param w = 5 for: b.shelf max: 8 min: 2\nexport b for: printer file: \"b.3mf\"\nstandoff for: x h: 3\n",
        "param w = 5 min: 2 max: 8 for: b.shelf\nexport b file: \"b.3mf\" for: printer\nstandoff h: 3 for: x\n",
    );
    check(
        "make b material: petg with: printer for: [shelf, printer]\n",
        "make b with: printer material: petg for: [shelf, printer]\n",
    );
    check(
        "temperature max: 60degC min: -20degC\n",
        "temperature min: -20degC max: 60degC\n",
    );
    // a value binding takes `for:` too (§16.2), and `make` orders the
    // phase 2 labels
    check(
        "t = cutter.thickness   for:   cutter\n",
        "t = cutter.thickness for: cutter\n",
    );
    check(
        "make b rotate: (90, 0, 0) layer: 0.2 with: printer\n",
        "make b with: printer layer: 0.2 rotate: (90, 0, 0)\n",
    );
}

// ---------------------------------------------------------------- spacing --

#[test]
fn spacing() {
    check("x=a+b*c\n", "x = a + b * c\n");
    check("x = a^2 + b ^ 2\n", "x = a^2 + b^2\n");
    check("for i in 0 .. 4\n  y = i\n", "for i in 0..4\n  y = i\n");
    check("x = 0 ..= n\n", "x = 0..=n\n");
    check("x = - a + ~ ( 1 , 2 )\n", "x = -a + ~(1, 2)\n");
    check("x = not  a and b or c\n", "x = not a and b or c\n");
    check("x = f ( a , b: 1 )\n", "x = f(a, b: 1)\n");
    check("x = [ 1,2 , 3 ]\n", "x = [1, 2, 3]\n");
    check("x = a . b [ 0 ]\n", "x = a.b[0]\n");
    check("x = if a then  b else c\n", "x = if a then b else c\n");
    check("circle at:(0,0) d :3\n", "circle at: (0, 0) d: 3\n");
    check("constrain   a.length==30\n", "constrain a.length == 30\n");
    check("x = a!=b\n", "x = a != b\n");
}

#[test]
fn trailing_commas_and_tuples() {
    check("x = [1, 2,]\n", "x = [1, 2]\n");
    check("x = (1, 2,)\n", "x = (1, 2)\n");
    check("x = (1,)\n", "x = (1,)\n");
    check("x = f(a, b,)\n", "x = f(a, b)\n");
    check("x = []\n", "x = []\n");
    check("x = (a)\n", "x = (a)\n");
}

// ------------------------------------------------------------ label order --

#[test]
fn label_reordering() {
    check(
        "rect anchor: top size: (1, 2) at: (0, 0)\n",
        "rect at: (0, 0) size: (1, 2) anchor: top\n",
    );
    // Unknown labels keep their relative order after the known ones.
    check(
        "circle zz: 1 d: 3 yy: 2 at: (0, 0)\n",
        "circle at: (0, 0) d: 3 zz: 1 yy: 2\n",
    );
    // Commands without a signature keep their order.
    check("frobnicate b: 1 a: 2\n", "frobnicate b: 1 a: 2\n");
    // Keyword statements.
    check(
        "param w = 2mm max: 4mm min: 1mm\n",
        "param w = 2mm min: 1mm max: 4mm\n",
    );
    check(
        "export b on_bed: false file: \"b.stl\"\n",
        "export b file: \"b.stl\" on_bed: false\n",
    );
    check(
        "sketch s on: xy\n  circle d: 1\n",
        "sketch s on: xy\n  circle d: 1\n",
    );
    // Bindings.
    check("c = cylinder h: 5 d: 3\n", "c = cylinder d: 3 h: 5\n");
    // Call arguments.
    check(
        "x = grid(pitch: 20, count: (2, 2))\n",
        "x = grid(count: (2, 2), pitch: 20)\n",
    );
    // Positional arguments before labelled ones stay first.
    check(
        "constrain symmetric(a, b, about: l)\n",
        "constrain symmetric(a, b, about: l)\n",
    );
}

#[test]
fn keyword_label_names() {
    // `through:` is a label even though `through` is a keyword; it sorts
    // into the `arc` signature order.
    check(
        "arc to: (10, 0) through :(5,5) from: (0, 0)\n",
        "arc from: (0, 0) to: (10, 0) through: (5, 5)\n",
    );
    check(
        "a = arc through: q from: p to: r\n",
        "a = arc from: p to: r through: q\n",
    );
}

#[test]
fn label_order_from_defs() {
    let input = "\
def standoff at: vec2 h: 6mm screw: m3
  post = cylinder d: 7 h: h
body b
  standoff screw: m4 h: 3 at: (1, 1)
  s = standoff screw: m4 at: (2, 2)
x = lerp(t: 0.5, a: 1, b: 2)
";
    let want = "\
def standoff at: vec2 h: 6mm screw: m3
  post = cylinder d: 7 h: h

body b
  standoff at: (1, 1) h: 3 screw: m4
  s = standoff at: (2, 2) screw: m4

x = lerp(a: 1, b: 2, t: 0.5)
";
    check(input, want);
    // The def's own parameter declarations are never sorted.
    check("def f b: 1 a: 2 = a + b\n", "def f b: 1 a: 2 = a + b\n");
    // Function defs keep their parameters on the first line.
    check(
        "def f a: [1,  # one\n  2] b: 3 = a\n",
        "def f a: [\n  1,  # one\n  2,\n] b: 3 = a\n",
    );
}

// ---------------------------------------------------------- line breaking --

#[test]
fn long_commands_break_labels() {
    let input = "body b\n  hole screw at: [(-width / 4, leg - 12), (width / 4, leg - 12)] on: l.side(upright.left) style: countersink\n";
    let want = "\
body b
  hole screw
      at: [(-width / 4, leg - 12), (width / 4, leg - 12)]
      on: l.side(upright.left)
      style: countersink
";
    check(input, want);
    // Continuation lines that fit on one line are joined.
    check(
        "hole m3\n    at: (0, 0)\n  on: top\n",
        "hole m3 at: (0, 0) on: top\n",
    );
}

#[test]
fn exactly_100_columns_fits() {
    let pad = "a".repeat(100 - "x = f(".len() - ")".len());
    let line = format!("x = f({pad})\n");
    assert_eq!(line.len(), 101);
    check(&line, &line);
    let pad = "a".repeat(100 - "circle d: ".len());
    check(&format!("circle d: {pad}\n"), &format!("circle d: {pad}\n"));
    let pad = "a".repeat(101 - "circle d: ".len());
    check(
        &format!("circle d: {pad}\n"),
        &format!("circle\n    d: {pad}\n"),
    );
}

#[test]
fn long_lists_break_elements() {
    let input = "sketch half on: xz\n  polyline closed: true points: [(top_d / 2, h), (top_d / 2 + t, h), (spout_d / 2 + t, spout_h), (spout_d / 2 + t, 0), (spout_d / 2, 0), (spout_d / 2, spout_h)]\n";
    let want = "\
sketch half on: xz
  polyline
      points: [
        (top_d / 2, h),
        (top_d / 2 + t, h),
        (spout_d / 2 + t, spout_h),
        (spout_d / 2 + t, 0),
        (spout_d / 2, 0),
        (spout_d / 2, spout_h),
      ]
      closed: true
";
    check(input, want);

    // A list in a binding breaks relative to the binding's line.
    let items: Vec<String> = (0..12).map(|i| format!("(item_{i}, {i})")).collect();
    let input = format!("pts = [{}]\n", items.join(", "));
    let want = format!(
        "pts = [\n{}]\n",
        items
            .iter()
            .map(|i| format!("  {i},\n"))
            .collect::<String>()
    );
    check(&input, &want);

    // Nested: the inner list breaks only if it is still too long.
    let (a, b) = ("a".repeat(40), "b".repeat(40));
    let input = format!("pts = [{a}, [p0, p1, p2, p3], {b}]\n");
    check(
        &input,
        &format!("pts = [\n  {a},\n  [p0, p1, p2, p3],\n  {b},\n]\n"),
    );

    // Call arguments do not break for width (only lists and tuples do).
    let args: Vec<String> = (0..30).map(|i| format!("arg{i}")).collect();
    let line = format!("x = f({})\n", args.join(", "));
    check(&line, &line);
}

// --------------------------------------------------------------- comments --

#[test]
fn comments_are_preserved() {
    check("x = 1 # note\n", "x = 1  # note\n");
    check("x = 1     #note\n", "x = 1  # note\n");
    check(
        "#plain\n##doc\nparam a = 1\n",
        "# plain\n## doc\nparam a = 1\n",
    );
    check(
        "body b\n  # first\n  x = 1  # trailing\n\n\n  # second\n    # misindented\n  y = 2\n",
        "body b\n  # first\n  x = 1  # trailing\n\n  # second\n  # misindented\n  y = 2\n",
    );
}

#[test]
fn comments_at_block_ends() {
    let input = "\
body b
  sketch s
    circle d: 1
      # end of sketch
  # end of body
# before export
export b
";
    let want = "\
body b
  sketch s
    circle d: 1
    # end of sketch
  # end of body

# before export
export b
";
    check(input, want);
    check(
        "if a\n  x = 1\n# before else\nelse\n  x = 2\n",
        "if a\n  x = 1\n# before else\nelse\n  x = 2\n",
    );
    check("x = 1\n\n# end of file\n", "x = 1\n\n# end of file\n");
}

#[test]
fn comments_move_with_labels() {
    // A trailing comment on the last line stays at the end of the statement.
    check(
        "param w = 4mm max: 8mm min: 2mm  # wall\n",
        "param w = 4mm min: 2mm max: 8mm  # wall\n",
    );
    // A comment on a continuation line travels with its label (here to the
    // end, so the statement fits on one line again).
    let input = "hole m3\n    on: top  # face\n    at: (0, 0)\n";
    check(input, "hole m3 at: (0, 0) on: top  # face\n");
    let input = "hole m3\n    on: top  # face\n    style: insert\n    at: (0, 0)\n";
    check(
        input,
        "hole m3\n    at: (0, 0)\n    on: top  # face\n    style: insert\n",
    );
    let input = "hole m3\n    # where\n    on: top\n    at: (0, 0)\n";
    let want = "hole m3\n    at: (0, 0)\n    # where\n    on: top\n";
    check(input, want);
    // A comment after the head forces continuation lines.
    check(
        "hole m3  # head\n    at: (0, 0)\n",
        "hole m3  # head\n    at: (0, 0)\n",
    );
}

#[test]
fn comments_inside_brackets() {
    let input = "pts = [\n  (1, 2),  # first\n  # second\n  (3, 4)\n]\n";
    let want = "pts = [\n  (1, 2),  # first\n  # second\n  (3, 4),\n]\n";
    check(input, want);
    let input = "x = grid(count: (2, 2),  # count\n  pitch: 20)\n";
    let want = "x = grid(\n  count: (2, 2),  # count\n  pitch: 20,\n)\n";
    check(input, want);
    let input = "x = [  # list\n  1, 2]\n";
    let want = "x = [  # list\n  1,\n  2,\n]\n";
    check(input, want);
    let input = "x = [\n  1,\n  # dangling\n]\n";
    let want = "x = [\n  1,\n  # dangling\n]\n";
    check(input, want);
    // A comment in the middle of an expression moves to the end of its line.
    let input = "x = (a +  # why\n  b)\n";
    let want = "x = (a + b)  # why\n";
    check(input, want);
}

// ------------------------------------------------------------ blank lines --

#[test]
fn blank_lines() {
    // Runs collapse to one; none right after a block opener.
    check(
        "body b\n\n\n  x = 1\n\n\n\n  y = 2\n",
        "body b\n  x = 1\n\n  y = 2\n",
    );
    // Exactly one around top-level sketch, body and def blocks.
    check(
        "param a = 1\nsketch s\n  circle d: 1\nbody b\n  x = 1\n\n\n\nexport b\n",
        "param a = 1\n\nsketch s\n  circle d: 1\n\nbody b\n  x = 1\n\nexport b\n",
    );
    // The blank line goes before a block's leading comments.
    check(
        "x = 1\n# the body\nbody b\n  y = 2\n",
        "x = 1\n\n# the body\nbody b\n  y = 2\n",
    );
    // Other top-level statements keep zero or one blank line.
    check("a = 1\nb = 2\n\n\nc = 3\n", "a = 1\nb = 2\n\nc = 3\n");
    // Nested blocks are not spaced.
    check(
        "body b\n  sketch s\n    circle d: 1\n  cut s depth: 1\n",
        "body b\n  sketch s\n    circle d: 1\n  cut s depth: 1\n",
    );
    // No blank line before `else`.
    check(
        "if a\n  x = 1\n\nelse\n  x = 2\n",
        "if a\n  x = 1\nelse\n  x = 2\n",
    );
    // Function defs are one-liners and are not spaced.
    check(
        "a = 1\ndef f x: 1 = x\nb = 2\n",
        "a = 1\ndef f x: 1 = x\nb = 2\n",
    );
}

#[test]
fn indentation_is_normalised() {
    check(
        "body b\n    x = 1\n    for i in 0..2\n          y = i\n    hole m3\n          at: 1\n        on: 2\n",
        "body b\n  x = 1\n  for i in 0..2\n    y = i\n  hole m3 at: 1 on: 2\n",
    );
}

// ---------------------------------------------------------------- literals --

#[test]
fn numbers() {
    check("x = 2.50mm + 1.0 + 007 + 0.0\n", "x = 2.5mm + 1 + 7 + 0\n");
    check(
        "x = 1e-3 + 1e7 + 1.5e-7 + 12.5e-1\n",
        "x = 0.001 + 1e7 + 1.5e-7 + 1.25\n",
    );
    check(
        "x = 1in + 25.40mm + 0.250turn\n",
        "x = 1in + 25.4mm + 0.25turn\n",
    );
}

#[test]
fn strings() {
    check("x = \"a\\u{42}c\"\n", "x = \"aBc\"\n");
    check(
        "x = \"q\\\"q\\\\ {w}x{d} {{lit}}\"\n",
        "x = \"q\\\"q\\\\ {w}x{d} {{lit}}\"\n",
    );
}

// ----------------------------------------------------------------- header --

#[test]
fn header() {
    assert_eq!(fmt(""), "makeshift 0.1\n");
    assert_eq!(fmt("\n\n\n"), "makeshift 0.1\n");
    assert_eq!(fmt("x = 1"), "makeshift 0.1\n\nx = 1\n");
    assert_eq!(fmt("# hi\n"), "makeshift 0.1\n\n# hi\n");
    assert_eq!(
        fmt("makeshift 0.1\nx = 1\n\n\n"),
        "makeshift 0.1\n\nx = 1\n"
    );
    assert_eq!(
        fmt("makeshift   0.1  # v\n\n\nx = 1\n"),
        "makeshift 0.1  # v\n\nx = 1\n"
    );
    // Comments above the header move below it.
    assert_eq!(
        fmt("# top\nmakeshift 0.1\nx = 1\n"),
        "makeshift 0.1\n\n# top\nx = 1\n"
    );
    // The version is kept as written.
    assert_eq!(fmt("makeshift 0.10\n"), "makeshift 0.10\n");
    // CRLF input becomes LF.
    assert_eq!(
        fmt("makeshift 0.1\r\n\r\nx = 1\r\n"),
        "makeshift 0.1\n\nx = 1\n"
    );
}

#[test]
fn custom_options() {
    let opts = makeshift_fmt::Options {
        width: 20,
        version: "0.2".into(),
    };
    let out = makeshift_fmt::format_with("circle at: (0, 0) d: 30\n", &opts).unwrap();
    assert_eq!(out, "makeshift 0.2\n\ncircle\n    at: (0, 0)\n    d: 30\n");
}

// ----------------------------------------------------------------- errors --

#[test]
fn refuses_syntax_errors() {
    for bad in [
        "move -5\n",
        "x = (1, 2\n",
        "body b\n\tx = 1\n",
        "param w = 3mmm\n",
        "sketch s\n",
    ] {
        match format(bad) {
            Err(FormatError::Syntax(errs)) => assert!(!errs.is_empty()),
            other => panic!("{bad:?}: {other:?}"),
        }
    }
}

// ------------------------------------------------------ reference §7.2 --

#[test]
fn reference_labels_in_signature_order() {
    check(
        "body b\n  box size: (1, 1, 1)\n  reference \"x.step\" except: [b.top] tol: 0.1mm move: (1, 2, 3) rotate: (0, 0, 90deg) product: \"Mount\" solid: 2\n",
        "body b\n  box size: (1, 1, 1)\n  reference \"x.step\"\n      solid: 2\n      product: \"Mount\"\n      rotate: (0, 0, 90deg)\n      move: (1, 2, 3)\n      tol: 0.1mm\n      except: [b.top]\n",
    );
    // several references in one body, and a plain one
    check(
        "body b\n  box size: (1,1,1)\n  reference   \"a.step\"\n  reference \"b.step\" tol: 0.2mm solid: 1\n",
        "body b\n  box size: (1, 1, 1)\n  reference \"a.step\"\n  reference \"b.step\" solid: 1 tol: 0.2mm\n",
    );
}
