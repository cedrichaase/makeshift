//! Randomised round-trip test: generate messy but valid programs, then
//! check that formatting succeeds, is idempotent, keeps every comment and
//! keeps the code (up to label order, commas and literal normalisation).

use makeshift_syntax::SyntaxKind;

/// xorshift64*: small, deterministic, no dependencies.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

const NAMES: &[&str] = &["a", "b", "wall", "plate", "r", "foot", "x_1", "screw"];
const COMMANDS: &[&str] = &[
    "circle", "rect", "hole", "extrude", "fillet", "frob", "cylinder",
];
const LABELS: &[&str] = &[
    "at", "d", "r", "size", "anchor", "on", "by", "depth", "zz", "style",
];
const NUMBERS: &[&str] = &[
    "1", "2.50mm", "0.5", "1e-3", "45deg", "007", "1.0in", "12", "0.25turn",
];

struct Gen {
    rng: Rng,
    comment_id: usize,
}

impl Gen {
    fn sp(&mut self) -> &'static str {
        ["", " ", "  "][self.rng.below(3)]
    }

    /// At least one space (between words).
    fn ws(&mut self) -> &'static str {
        [" ", "  ", " "][self.rng.below(3)]
    }

    fn comment(&mut self) -> String {
        self.comment_id += 1;
        let sep = if self.rng.chance(50) { " " } else { "" };
        format!("#{sep}c{}", self.comment_id)
    }

    fn expr(&mut self, depth: usize) -> String {
        let leaf = depth == 0 || self.rng.chance(35);
        if leaf {
            return match self.rng.below(4) {
                0 => self.rng.pick(NUMBERS).to_string(),
                1 => "\"s{a}\\u{41}\"".to_string(),
                _ => self.rng.pick(NAMES).to_string(),
            };
        }
        let d = depth - 1;
        match self.rng.below(9) {
            0 => {
                let op = self.rng.pick(&["+", "-", "*", "/", "^", "..", "==", "and"]);
                let (l, r) = (self.expr(d), self.expr(d));
                let (s1, s2) = if op == "and" {
                    (self.ws(), self.ws())
                } else {
                    (self.sp(), self.sp())
                };
                // Keep operands simple enough that precedence does not need parens.
                format!("({l}{s1}{op}{s2}{r})")
            }
            1 => format!("-{}{}", self.sp(), self.atom(d)),
            2 => {
                let n = self.rng.below(4);
                let items: Vec<String> = (0..n).map(|_| self.expr(d)).collect();
                self.seq("[", "]", items)
            }
            3 => {
                let n = 2 + self.rng.below(3);
                let items: Vec<String> = (0..n).map(|_| self.expr(d)).collect();
                self.seq("(", ")", items)
            }
            4 => {
                let callee = self.rng.pick(&["grid", "f", "edge", "lerp"]);
                let n = self.rng.below(3);
                let mut items: Vec<String> = (0..n).map(|_| self.expr(d)).collect();
                for _ in 0..self.rng.below(3) {
                    let l = self.rng.pick(&["count", "pitch", "at", "t", "a"]);
                    if items.iter().any(|i| i.starts_with(&format!("{l}:"))) {
                        continue;
                    }
                    items.push(format!("{l}:{}{}", self.ws(), self.expr(d)));
                }
                let args = self.seq("(", ")", items);
                format!("{callee}{args}")
            }
            5 => format!("{}.{}", self.atom(d), self.rng.pick(&["top", "side", "x"])),
            6 => format!(
                "if {} then {} else {}",
                self.atom(d),
                self.atom(d),
                self.atom(d)
            ),
            7 => format!("~{}", self.atom(d)),
            _ => {
                // A long list, to exercise breaking.
                let items: Vec<String> = (0..8 + self.rng.below(8))
                    .map(|i| format!("(item_{i}, {i}mm)"))
                    .collect();
                self.seq("[", "]", items)
            }
        }
    }

    fn atom(&mut self, depth: usize) -> String {
        let e = self.expr(depth);
        if e.starts_with('(') || e.starts_with('[') || !e.contains(' ') {
            e
        } else {
            format!("({e})")
        }
    }

    /// A bracketed sequence, sometimes split over lines with comments.
    fn seq(&mut self, open: &str, close: &str, items: Vec<String>) -> String {
        let multiline = self.rng.chance(20) && !items.is_empty();
        let mut out = String::from(open);
        for (i, it) in items.iter().enumerate() {
            if multiline {
                out.push('\n');
                if self.rng.chance(30) {
                    out.push_str(&format!("   {}\n", self.comment()));
                }
                out.push_str(&" ".repeat(1 + self.rng.below(6)));
            } else {
                out.push_str(self.sp());
            }
            out.push_str(it);
            if i + 1 < items.len() || (open == "(" && items.len() == 1) || self.rng.chance(20) {
                out.push(',');
                if multiline && self.rng.chance(30) {
                    out.push_str(&format!("  {}", self.comment()));
                }
            }
        }
        if multiline {
            out.push('\n');
        }
        out.push_str(close);
        out
    }

    fn labels(&mut self, ind: usize, allow_continuation: bool) -> String {
        let mut used = Vec::new();
        let mut out = String::new();
        for _ in 0..self.rng.below(4) {
            let l = self.rng.pick(LABELS);
            if used.contains(&l) {
                continue;
            }
            used.push(l);
            let v = self.expr(2);
            if allow_continuation && self.rng.chance(25) {
                out.push('\n');
                if self.rng.chance(20) {
                    out.push_str(&format!("{}{}\n", " ".repeat(ind + 4), self.comment()));
                }
                out.push_str(&" ".repeat(ind + 2 + self.rng.below(5)));
            } else {
                out.push_str(self.ws());
            }
            out.push_str(&format!("{l}:{}{v}", self.sp()));
        }
        out
    }

    fn stmts(&mut self, ind: usize, depth: usize, out: &mut String) {
        for _ in 0..1 + self.rng.below(5) {
            if self.rng.chance(15) {
                out.push('\n');
            }
            if self.rng.chance(20) {
                out.push_str(&format!("{}{}\n", " ".repeat(ind), self.comment()));
            }
            let pad = " ".repeat(ind);
            let line = match self.rng.below(if depth > 0 { 10 } else { 7 }) {
                0 => format!(
                    "param {}{}={}{}{}",
                    self.rng.pick(NAMES),
                    self.sp(),
                    self.sp(),
                    self.expr(2),
                    self.labels(ind, true)
                ),
                1 | 2 => format!(
                    "{}{}={}{}",
                    self.rng.pick(NAMES),
                    self.sp(),
                    self.sp(),
                    self.expr(3)
                ),
                3 | 4 => {
                    let cmd = self.rng.pick(COMMANDS);
                    let subject = if self.rng.chance(50) {
                        format!(" {}", self.rng.pick(NAMES))
                    } else {
                        String::new()
                    };
                    let bind = if self.rng.chance(40) {
                        format!("{} = ", self.rng.pick(NAMES))
                    } else {
                        String::new()
                    };
                    format!("{bind}{cmd}{subject}{}", self.labels(ind, true))
                }
                5 => format!("export {}{}", self.atom(1), self.labels(ind, true)),
                6 => format!("constrain {} == {}", self.atom(1), self.atom(1)),
                7 => {
                    let kw = self.rng.pick(&["sketch s", "body b", "sketch on: xy"]);
                    out.push_str(&format!("{pad}{kw}"));
                    if self.rng.chance(30) {
                        out.push_str(&format!("  {}", self.comment()));
                    }
                    out.push('\n');
                    let inner = ind + 2 + self.rng.below(3);
                    self.stmts(inner, depth - 1, out);
                    continue;
                }
                8 => {
                    out.push_str(&format!("{pad}if {}\n", self.atom(1)));
                    self.stmts(ind + 2, depth - 1, out);
                    if self.rng.chance(50) {
                        out.push_str(&format!("{pad}else\n"));
                        self.stmts(ind + 2, depth - 1, out);
                    }
                    continue;
                }
                _ => {
                    out.push_str(&format!("{pad}for i in 0..{}\n", self.rng.below(5)));
                    self.stmts(ind + 4, depth - 1, out);
                    continue;
                }
            };
            out.push_str(&pad);
            out.push_str(&line);
            if self.rng.chance(25) {
                out.push_str(&format!("{}{}", self.ws(), self.comment()));
            }
            out.push('\n');
        }
    }
}

/// Code tokens as a sorted multiset, with literals normalised and commas
/// dropped (the formatter may add or remove trailing commas and reorder
/// labels).
fn code_bag(src: &str) -> Vec<String> {
    let mut v: Vec<String> = makeshift_syntax::parse(src)
        .syntax()
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| {
            !t.kind().is_trivia() && !matches!(t.kind(), SyntaxKind::NEWLINE | SyntaxKind::COMMA)
        })
        .filter(|t| {
            t.kind() != SyntaxKind::MAKESHIFT_KW
                && t.parent()
                    .is_none_or(|p| p.kind() != SyntaxKind::HEADER_STMT)
        })
        .map(|t| match t.kind() {
            SyntaxKind::NUMBER => makeshift_fmt::normalize_number(t.text()),
            SyntaxKind::STRING => makeshift_fmt::normalize_string(t.text()),
            _ => t.text().to_string(),
        })
        .collect();
    v.sort();
    v
}

fn comments(src: &str) -> Vec<String> {
    let mut v: Vec<String> = makeshift_syntax::parse(src)
        .syntax()
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| t.kind() == SyntaxKind::COMMENT)
        .map(|t| makeshift_fmt::normalize_comment(t.text()))
        .collect();
    v.sort();
    v
}

#[test]
fn random_programs_round_trip() {
    let mut generated = 0;
    let mut parsed = 0;
    for seed in 1..=400u64 {
        let mut g = Gen {
            rng: Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15)),
            comment_id: 0,
        };
        let mut src = String::new();
        g.stmts(0, 3, &mut src);
        generated += 1;
        let parse = makeshift_syntax::parse(&src);
        assert_eq!(parse.syntax().to_string(), src, "seed {seed}: not lossless");
        if !parse.errors().is_empty() {
            continue;
        }
        parsed += 1;
        let out = match makeshift_fmt::format(&src) {
            Ok(o) => o,
            Err(e) => panic!("seed {seed}: {e}\n{src}"),
        };
        let again = makeshift_fmt::format(&out).unwrap();
        assert_eq!(
            out, again,
            "seed {seed}: not idempotent\ninput:\n{src}\nfirst:\n{out}"
        );
        assert_eq!(
            comments(&out),
            comments(&src),
            "seed {seed}: comments changed\n{src}\n{out}"
        );
        assert_eq!(
            code_bag(&out),
            code_bag(&src),
            "seed {seed}: code changed\n{src}\n{out}"
        );
        for line in out.lines() {
            assert!(!line.ends_with(' '), "seed {seed}: trailing whitespace");
            assert!(!line.contains('\t'));
        }
    }
    if std::env::var_os("FUZZ_SAMPLE").is_some() {
        let mut g = Gen {
            rng: Rng(7u64.wrapping_mul(0x9e37_79b9_7f4a_7c15)),
            comment_id: 0,
        };
        let mut src = String::new();
        g.stmts(0, 2, &mut src);
        eprintln!(
            "{parsed}/{generated} parsed\n--- sample ---\n{src}--- formatted ---\n{}",
            makeshift_fmt::format(&src).unwrap()
        );
    }
    // The generator should mostly produce valid programs.
    assert!(
        parsed * 10 >= generated * 9,
        "only {parsed}/{generated} generated programs parsed"
    );
}
