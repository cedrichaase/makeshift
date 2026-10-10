//! A small Wadler/Prettier-style document IR and printer.
//!
//! Groups are printed flat when their content (and whatever follows on the
//! same line) fits in the width, otherwise broken. Outer groups break
//! first. Trailing comments are [`Doc::LineSuffix`]es: they are deferred to
//! the end of the current line and do not count towards the width.

#[derive(Debug, Clone)]
pub enum Doc {
    Text(String),
    /// A space when flat, a line break when broken.
    Line,
    /// Nothing when flat, a line break when broken.
    SoftLine,
    /// Always a line break; forces enclosing groups to break.
    HardLine,
    Concat(Vec<Doc>),
    /// Increases the indentation of line breaks inside by `n`.
    Indent(usize, Box<Doc>),
    Group {
        doc: Box<Doc>,
        /// Whether the group may break because of the width. Groups that
        /// are not breakable only break when forced (by comments).
        breakable: bool,
        /// The group contains a hard line break or a `BreakParent`.
        forced: bool,
    },
    /// Text depending on the mode of the enclosing group.
    IfBreak {
        broken: &'static str,
        flat: &'static str,
    },
    /// Text appended at the end of the current line (a trailing comment).
    LineSuffix(String),
    /// Forces all enclosing groups to break.
    BreakParent,
}

pub fn text(s: impl Into<String>) -> Doc {
    Doc::Text(s.into())
}

pub fn concat(parts: Vec<Doc>) -> Doc {
    Doc::Concat(parts)
}

pub fn indent(n: usize, doc: Doc) -> Doc {
    Doc::Indent(n, Box::new(doc))
}

pub fn group(doc: Doc, breakable: bool) -> Doc {
    let forced = doc.forces_break();
    Doc::Group {
        doc: Box::new(doc),
        breakable,
        forced,
    }
}

impl Doc {
    fn forces_break(&self) -> bool {
        match self {
            Doc::HardLine | Doc::BreakParent => true,
            Doc::Group { forced, .. } => *forced,
            Doc::Concat(parts) => parts.iter().any(Doc::forces_break),
            Doc::Indent(_, d) => d.forces_break(),
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Flat,
    Break,
}

/// Prints `doc` starting at column `base` (the caller writes the first
/// line's indentation). Returns the text without a trailing newline.
pub fn print(doc: &Doc, base: usize, width: usize) -> String {
    let mut p = Printer {
        out: String::new(),
        col: base,
        pending_indent: None,
        suffix: Vec::new(),
    };
    let mut cmds: Vec<(usize, Mode, &Doc)> = vec![(base, Mode::Break, doc)];
    while let Some((ind, mode, doc)) = cmds.pop() {
        match doc {
            Doc::Text(s) => p.write(s),
            Doc::Concat(parts) => {
                for d in parts.iter().rev() {
                    cmds.push((ind, mode, d));
                }
            }
            Doc::Indent(n, d) => cmds.push((ind + n, mode, d)),
            Doc::Group {
                doc,
                breakable,
                forced,
            } => {
                let flat = mode == Mode::Flat
                    || !breakable
                    || fits(doc, &cmds, width as isize - p.col as isize);
                let m = if !*forced && flat {
                    Mode::Flat
                } else {
                    Mode::Break
                };
                cmds.push((ind, m, doc));
            }
            Doc::Line => match mode {
                Mode::Flat => p.write(" "),
                Mode::Break => p.newline(ind),
            },
            Doc::SoftLine => {
                if mode == Mode::Break {
                    p.newline(ind);
                }
            }
            Doc::HardLine => p.newline(ind),
            Doc::IfBreak { broken, flat } => {
                p.write(if mode == Mode::Break { broken } else { flat })
            }
            Doc::LineSuffix(s) => p.suffix.push(s.clone()),
            Doc::BreakParent => {}
        }
    }
    p.flush_suffix();
    p.out
}

/// Whether `next` printed flat, followed by the remaining commands up to
/// their first line break, fits in `rem` columns.
fn fits(next: &Doc, rest: &[(usize, Mode, &Doc)], mut rem: isize) -> bool {
    let mut stack: Vec<(Mode, &Doc)> = vec![(Mode::Flat, next)];
    let mut rest_idx = rest.len();
    loop {
        if rem < 0 {
            return false;
        }
        let (mode, doc) = match stack.pop() {
            Some(x) => x,
            None => {
                if rest_idx == 0 {
                    return true;
                }
                rest_idx -= 1;
                (rest[rest_idx].1, rest[rest_idx].2)
            }
        };
        match doc {
            Doc::Text(s) => rem -= s.chars().count() as isize,
            Doc::Concat(parts) => {
                for d in parts.iter().rev() {
                    stack.push((mode, d));
                }
            }
            Doc::Indent(_, d) => stack.push((mode, d)),
            Doc::Group { doc, forced, .. } => {
                stack.push((if *forced { Mode::Break } else { mode }, doc));
            }
            Doc::Line => match mode {
                Mode::Flat => rem -= 1,
                Mode::Break => return true,
            },
            Doc::SoftLine => {
                if mode == Mode::Break {
                    return true;
                }
            }
            Doc::HardLine => return true,
            Doc::IfBreak { broken, flat } => {
                rem -= if mode == Mode::Break {
                    broken.len()
                } else {
                    flat.len()
                } as isize;
            }
            Doc::LineSuffix(_) | Doc::BreakParent => {}
        }
    }
}

struct Printer {
    out: String,
    col: usize,
    /// Indentation to write before the next text on a new line.
    pending_indent: Option<usize>,
    suffix: Vec<String>,
}

impl Printer {
    fn write(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        if let Some(n) = self.pending_indent.take() {
            self.out.extend(std::iter::repeat_n(' ', n));
        }
        self.out.push_str(s);
        self.col += s.chars().count();
    }

    fn flush_suffix(&mut self) {
        if self.suffix.is_empty() {
            return;
        }
        let trimmed = self.out.trim_end_matches(' ').len();
        self.out.truncate(trimmed);
        let line_empty = self.out.is_empty() || self.out.ends_with('\n');
        if line_empty {
            if let Some(n) = self.pending_indent.take() {
                self.out.extend(std::iter::repeat_n(' ', n));
            }
        } else {
            self.out.push_str("  ");
        }
        let joined = std::mem::take(&mut self.suffix).join("  ");
        self.out.push_str(&joined);
    }

    fn newline(&mut self, ind: usize) {
        self.flush_suffix();
        let trimmed = self.out.trim_end_matches(' ').len();
        self.out.truncate(trimmed);
        self.out.push('\n');
        self.pending_indent = Some(ind);
        self.col = ind;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: &[&str]) -> Doc {
        let mut inner = vec![Doc::SoftLine];
        for (i, it) in items.iter().enumerate() {
            if i > 0 {
                inner.push(text(","));
                inner.push(Doc::Line);
            }
            inner.push(text(*it));
        }
        inner.push(Doc::IfBreak {
            broken: ",",
            flat: "",
        });
        group(
            concat(vec![
                text("["),
                indent(2, concat(inner)),
                Doc::SoftLine,
                text("]"),
            ]),
            true,
        )
    }

    #[test]
    fn flat_when_it_fits() {
        assert_eq!(print(&list(&["1", "2"]), 0, 100), "[1, 2]");
    }

    #[test]
    fn breaks_when_too_long() {
        assert_eq!(
            print(&list(&["aaaa", "bbbb"]), 0, 8),
            "[\n  aaaa,\n  bbbb,\n]"
        );
    }

    #[test]
    fn line_suffix_is_deferred() {
        let d = concat(vec![text("x"), Doc::LineSuffix("# c".into()), text(" = 1")]);
        assert_eq!(print(&d, 0, 100), "x = 1  # c");
    }
}
