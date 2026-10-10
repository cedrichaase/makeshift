#!/usr/bin/env python3
"""Prototype syntax checker for the makeshift language (spec v0.1).

Throwaway tooling: it validates that the grammar in docs/language/spec.md §3 is
parseable as specified and that example files follow the canonical layout
rules that can be checked without a full formatter (§12: indentation, line
width, label order, header). The real parser/formatter will be written in Rust
on a lossless syntax tree.

Usage: python3 -I tools/shiftcheck.py FILE... [--dump]
"""

import re
import sys
from dataclasses import dataclass, field

KEYWORDS = {
    "makeshift", "param", "sketch", "body", "def", "for", "in", "if", "else",
    "then", "constrain", "assert", "export", "and", "or", "not", "true",
    "false", "none", "through",
}
LITERAL_KEYWORDS = {"true", "false", "none", "through"}
UNITS = ("mm", "cm", "m", "in", "deg", "rad", "turn")
OPERATORS = ["..=", "..", "==", "!=", "<=", ">=", "+", "-", "*", "/", "%", "^",
             "<", ">", "=", ":", ",", ".", "~", "(", ")", "[", "]"]
MAX_WIDTH = 100

# Canonical label order (spec §6-§11). Used to check formatter rule §12.5.
SIGNATURES = {
    "param": ["min", "max", "step", "options"],
    "sketch": ["on"],
    "export": ["file", "rotate", "move", "on_bed"],
    "assert": ["message"],
    "point": ["at", "construction"],
    "line": ["from", "to", "construction"],
    "arc": ["from", "to", "through", "r", "at", "start", "end", "construction"],
    "circle": ["at", "d", "r", "construction"],
    "rect": ["at", "size", "anchor", "round", "angle", "construction"],
    "slot": ["from", "to", "w", "construction"],
    "polygon": ["sides", "at", "d", "across", "angle", "construction"],
    "polyline": ["points", "closed", "round", "construction"],
    "text": ["at", "size", "font", "align", "valign", "construction"],
    "offset": ["by"],
    "extrude": ["by", "symmetric", "draft"],
    "cut": ["depth", "draft"],
    "revolve": ["axis", "angle"],
    "box": ["size", "at", "anchor"],
    "cylinder": ["d", "r", "h", "at", "axis", "anchor"],
    "sphere": ["d", "r", "at"],
    "fillet": ["r"],
    "chamfer": ["d"],
    "shell": ["thickness", "open"],
    "hole": ["at", "on", "depth", "style", "fit"],
    "push": ["by"],
    "mirror": ["plane", "keep"],
    "move": ["by"],
    "rotate": ["by", "axis", "angle"],
    "grid": ["count", "pitch", "at"],
    "polar": ["count", "r", "start"],
    "symmetric": ["about"],
    "str": ["digits"],
}


class CheckError(Exception):
    def __init__(self, line, col, msg):
        super().__init__(f"{line}:{col}: {msg}")
        self.line, self.col, self.msg = line, col, msg


@dataclass
class Tok:
    kind: str  # IDENT KW NUM STR OP
    text: str
    line: int
    col: int

    def __repr__(self):
        return f"{self.kind}:{self.text}"


@dataclass
class Line:
    indent: int
    toks: list
    lineno: int


# ---------------------------------------------------------------- lexer ----

NUM_RE = re.compile(r"\d+(\.\d+)?([eE][+-]?\d+)?")
IDENT_RE = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")


def lex(src, warnings):
    """Split into logical lines (bracketed newlines joined), with indentation."""
    lines, cur, depth, start_indent, start_line = [], [], 0, 0, 0
    for lineno, raw in enumerate(src.split("\n"), 1):
        if raw != raw.rstrip():
            warnings.append(f"{lineno}: trailing whitespace")
        if len(raw) > MAX_WIDTH:
            warnings.append(f"{lineno}: line longer than {MAX_WIDTH} columns ({len(raw)})")
        i = 0
        if depth == 0:
            while i < len(raw) and raw[i] == " ":
                i += 1
            if i < len(raw) and raw[i] == "\t":
                raise CheckError(lineno, i + 1, "tab in indentation")
            start_indent, start_line = i, lineno
        while i < len(raw):
            c = raw[i]
            if c == " ":
                i += 1
            elif c == "\t":
                raise CheckError(lineno, i + 1, "tab character")
            elif c == "#":
                break
            elif c == '"':
                j = i + 1
                while j < len(raw) and raw[j] != '"':
                    j += 2 if raw[j] == "\\" else 1
                if j >= len(raw):
                    raise CheckError(lineno, i + 1, "unterminated string")
                cur.append(Tok("STR", raw[i:j + 1], lineno, i + 1))
                i = j + 1
            elif c.isdigit():
                m = NUM_RE.match(raw, i)
                j = m.end()
                im = IDENT_RE.match(raw, j)
                if im:
                    if im.group() not in UNITS:
                        raise CheckError(lineno, j + 1, f"unknown unit suffix '{im.group()}'")
                    j = im.end()
                cur.append(Tok("NUM", raw[i:j], lineno, i + 1))
                i = j
            elif c.isalpha() or c == "_":
                m = IDENT_RE.match(raw, i)
                w = m.group()
                cur.append(Tok("KW" if w in KEYWORDS else "IDENT", w, lineno, i + 1))
                i = m.end()
            else:
                for op in OPERATORS:
                    if raw.startswith(op, i):
                        break
                else:
                    raise CheckError(lineno, i + 1, f"unexpected character '{c}'")
                if op in "([":
                    depth += 1
                elif op in ")]":
                    depth -= 1
                    if depth < 0:
                        raise CheckError(lineno, i + 1, f"unbalanced '{op}'")
                cur.append(Tok("OP", op, lineno, i + 1))
                i += len(op)
        if depth == 0 and cur:
            lines.append(Line(start_indent, cur, start_line))
            cur = []
    if depth:
        raise CheckError(start_line, 1, "unclosed bracket at end of file")
    return lines


# --------------------------------------------------------------- parser ----

@dataclass
class Node:
    kind: str
    head: str = ""
    lineno: int = 0
    labels: list = field(default_factory=list)
    children: list = field(default_factory=list)
    detail: str = ""


class LineParser:
    """Parses the tokens of one logical line (plus continuation lines)."""

    def __init__(self, toks, lineno):
        self.t, self.i, self.lineno = toks, 0, lineno

    # helpers
    def peek(self, k=0):
        j = self.i + k
        return self.t[j] if j < len(self.t) else None

    def at(self, kind, text=None, k=0):
        p = self.peek(k)
        return p is not None and p.kind == kind and (text is None or p.text == text)

    def at_op(self, text, k=0):
        return self.at("OP", text, k)

    def at_label(self):
        return self.at("IDENT") and self.at_op(":", 1)

    def err(self, msg):
        p = self.peek()
        if p is None:
            last = self.t[-1]
            raise CheckError(last.line, last.col + len(last.text), msg)
        raise CheckError(p.line, p.col, msg)

    def next(self):
        p = self.peek()
        if p is None:
            self.err("unexpected end of line")
        self.i += 1
        return p

    def expect_op(self, text):
        if not self.at_op(text):
            self.err(f"expected '{text}'")
        return self.next()

    def expect_ident(self):
        if not self.at("IDENT"):
            self.err("expected identifier")
        return self.next().text

    def done(self):
        return self.i >= len(self.t)

    def expect_end(self):
        if not self.done():
            self.err(f"unexpected '{self.peek().text}'")

    # labels
    def labels(self):
        out = []
        while self.at_label():
            name = self.next().text
            self.next()  # ':'
            if self.done() or self.at_label():
                self.err(f"label '{name}:' has no value")
            self.expr()
            out.append(name)
        return out

    def starts_subject(self):
        p = self.peek()
        if p is None or self.at_label():
            return False
        return p.kind in ("IDENT", "NUM", "STR") or (p.kind == "KW" and p.text in LITERAL_KEYWORDS)

    # expressions (spec §3.4)
    def expr(self):
        if self.at("KW", "if"):
            self.next()
            self.expr()
            if not self.at("KW", "then"):
                self.err("expected 'then' in if-expression")
            self.next()
            self.expr()
            if not self.at("KW", "else"):
                self.err("expected 'else' in if-expression")
            self.next()
            self.expr()
            return
        self.or_expr()

    def or_expr(self):
        self.and_expr()
        while self.at("KW", "or"):
            self.next()
            self.and_expr()

    def and_expr(self):
        self.not_expr()
        while self.at("KW", "and"):
            self.next()
            self.not_expr()

    def not_expr(self):
        if self.at("KW", "not"):
            self.next()
            self.not_expr()
            return
        self.cmp_expr()

    def cmp_expr(self):
        self.range_expr()
        if any(self.at_op(o) for o in ("==", "!=", "<", "<=", ">", ">=")):
            self.next()
            self.range_expr()
            if any(self.at_op(o) for o in ("==", "!=", "<", "<=", ">", ">=")):
                self.err("comparisons cannot be chained")

    def range_expr(self):
        self.add_expr()
        if self.at_op("..") or self.at_op("..="):
            self.next()
            self.add_expr()

    def add_expr(self):
        self.mul_expr()
        while self.at_op("+") or self.at_op("-"):
            self.next()
            self.mul_expr()

    def mul_expr(self):
        self.unary()
        while self.at_op("*") or self.at_op("/") or self.at_op("%"):
            self.next()
            self.unary()

    def unary(self):
        if self.at_op("-") or self.at_op("+") or self.at_op("~"):
            self.next()
            self.unary()
            return
        self.power()

    def power(self):
        self.postfix()
        if self.at_op("^"):
            self.next()
            self.unary()  # right-assoc, allows 2^-1

    def postfix(self):
        name = self.primary()
        while True:
            if self.at_op("("):
                self.call_args(name)
                name = None
            elif self.at_op("."):
                self.next()
                self.expect_ident()
                name = None
            elif self.at_op("["):
                self.next()
                self.expr()
                self.expect_op("]")
                name = None
            else:
                return

    def call_args(self, fname):
        self.expect_op("(")
        labels = []
        while not self.at_op(")"):
            if self.at_label():
                labels.append(self.next().text)
                self.next()
            self.expr()
            if not self.at_op(","):
                break
            self.next()
        self.expect_op(")")
        if fname:
            check_label_order(fname, labels, self.lineno, self.warnings)

    def primary(self):
        p = self.peek()
        if p is None:
            self.err("expected expression")
        if p.kind in ("NUM", "STR"):
            self.next()
            return None
        if p.kind == "KW" and p.text in LITERAL_KEYWORDS:
            self.next()
            return None
        if p.kind == "IDENT":
            if self.at_op(":", 1):
                self.err(f"unexpected label '{p.text}:' where a value was expected")
            self.next()
            return p.text
        if self.at_op("("):
            self.next()
            self.expr()
            while self.at_op(","):  # tuple
                self.next()
                if self.at_op(")"):
                    break
                self.expr()
            self.expect_op(")")
            return None
        if self.at_op("["):
            self.next()
            while not self.at_op("]"):
                self.expr()
                if not self.at_op(","):
                    break
                self.next()
            self.expect_op("]")
            return None
        self.err(f"expected expression, found '{p.text}'")


def check_label_order(head, labels, lineno, warnings):
    seen = set()
    for l in labels:
        if l in seen:
            raise CheckError(lineno, 1, f"duplicate label '{l}:' in '{head}'")
        seen.add(l)
    sig = SIGNATURES.get(head)
    if not sig:
        return
    known = [l for l in labels if l in sig]
    if known != sorted(known, key=sig.index):
        want = " ".join(l + ":" for l in sorted(known, key=sig.index))
        warnings.append(f"{lineno}: labels of '{head}' not in canonical order (want {want})")
    unknown = [l for l in labels if l not in sig]
    if unknown:
        warnings.append(f"{lineno}: unknown label(s) for '{head}': {', '.join(unknown)}")


COMPOUND = {"sketch", "body", "def", "for", "if", "else"}


class FileParser:
    def __init__(self, lines, warnings):
        self.lines, self.warnings = lines, warnings
        self.pos = 0

    def parse(self):
        if not self.lines or not (self.lines[0].toks[0].text == "makeshift"):
            self.warnings.append("1: missing 'makeshift <version>' header (formatter adds it)")
        return self.block(0)

    def block(self, indent):
        out = []
        while self.pos < len(self.lines):
            ln = self.lines[self.pos]
            if ln.indent < indent:
                break
            if ln.indent > indent:
                raise CheckError(ln.lineno, ln.indent + 1, "unexpected indentation")
            out.append(self.statement(ln))
        return out

    def take_continuations(self, ln, lp):
        """Absorb deeper lines that start with `label:` (spec §3.3)."""
        labels = []
        while self.pos < len(self.lines):
            nxt = self.lines[self.pos]
            t = nxt.toks
            if nxt.indent <= ln.indent or not (t[0].kind == "IDENT" and len(t) > 1 and t[1].text == ":"):
                break
            if nxt.indent != ln.indent + 4:
                self.warnings.append(f"{nxt.lineno}: continuation lines are indented +4")
            cp = LineParser(t, nxt.lineno)
            cp.warnings = self.warnings
            labels += cp.labels()
            cp.expect_end()
            self.pos += 1
        return labels

    def child_block(self, ln, required):
        if self.pos < len(self.lines) and self.lines[self.pos].indent > ln.indent:
            ind = self.lines[self.pos].indent
            if ind != ln.indent + 2:
                self.warnings.append(f"{self.lines[self.pos].lineno}: blocks are indented +2")
            return self.block(ind)
        if required:
            raise CheckError(ln.lineno, ln.indent + 1, "expected an indented block")
        return []

    def statement(self, ln):
        self.pos += 1
        lp = LineParser(ln.toks, ln.lineno)
        lp.warnings = self.warnings
        first = lp.peek()
        node = Node("stmt", first.text, ln.lineno)

        if first.kind == "KW":
            kw = lp.next().text
            node.kind = kw
            if kw == "makeshift":
                if not lp.at("NUM"):
                    lp.err("expected version number")
                lp.next()
            elif kw == "param":
                node.head = lp.expect_ident()
                lp.expect_op("=")
                lp.expr()
                node.labels = lp.labels()
                check_label_order("param", node.labels, ln.lineno, self.warnings)
            elif kw == "sketch":
                if lp.at("IDENT") and not lp.at_label():
                    node.head = lp.next().text
                node.labels = lp.labels()
            elif kw == "body":
                node.head = lp.expect_ident()
                node.labels = lp.labels()
            elif kw == "def":
                node.head = lp.expect_ident()
                node.labels = lp.labels()  # param decls share label syntax
                if lp.at_op("="):
                    lp.next()
                    lp.expr()
                    node.kind = "def_fn"
            elif kw == "for":
                node.head = lp.expect_ident()
                if not lp.at("KW", "in"):
                    lp.err("expected 'in'")
                lp.next()
                lp.expr()
            elif kw == "if":
                lp.expr()
            elif kw == "else":
                if lp.at("KW", "if"):
                    lp.next()
                    lp.expr()
            elif kw in ("constrain",):
                lp.expr()
            elif kw in ("assert", "export"):
                lp.expr()
                node.labels = lp.labels()
            else:
                lp.err(f"'{kw}' cannot start a statement")
            lp.expect_end()
            node.labels += self.take_continuations(ln, lp)
            if kw in ("sketch", "export", "assert"):
                check_label_order(kw, node.labels, ln.lineno, self.warnings)
            if node.kind == "def_fn":
                if self.pos < len(self.lines) and self.lines[self.pos].indent > ln.indent:
                    raise CheckError(ln.lineno, 1, "a '= expr' function cannot also have a block")
            elif kw in COMPOUND:
                node.children = self.child_block(ln, required=True)
            return node

        if first.kind != "IDENT":
            lp.err(f"a statement cannot start with '{first.text}'")

        # binding or command
        if lp.at_op("=", 1):
            node.kind = "binding"
            node.detail = lp.next().text
            lp.next()  # '='
            if lp.at("IDENT") and self._subject_follows(lp):
                node.kind = "binding_cmd"
                self.command(lp, node)
            else:
                lp.expr()
                lp.expect_end()
                return node
        else:
            node.kind = "command"
            self.command(lp, node)
        node.labels += self.take_continuations(ln, lp)
        check_label_order(node.head, node.labels, ln.lineno, self.warnings)
        node.children = self.child_block(ln, required=False)
        return node

    @staticmethod
    def _subject_follows(lp):
        p = lp.peek(1)
        if p is None:
            return True  # bare name: `c = circle` (resolved semantically)
        if p.kind in ("IDENT", "NUM", "STR"):
            return True
        return p.kind == "KW" and p.text in LITERAL_KEYWORDS

    def command(self, lp, node):
        node.head = lp.expect_ident()
        if lp.at_op("(") or lp.at_op("[") or lp.at_op("-") or lp.at_op("~"):
            lp.err("a command subject cannot start with '(', '[', '-' or '~' (spec §3.2); use a label")
        if lp.starts_subject():
            lp.expr()
            node.detail = "subject"
        node.labels = lp.labels()
        lp.expect_end()


def check(path, dump=False):
    warnings = []
    src = open(path, encoding="utf-8").read()
    if not src.endswith("\n") or src.endswith("\n\n"):
        warnings.append("EOF: file must end with exactly one newline")
    try:
        tree = FileParser(lex(src, warnings), warnings).parse()
    except CheckError as e:
        print(f"{path}:{e}")
        return False
    for w in warnings:
        print(f"{path}:{w} [style]")
    if dump:
        def show(nodes, d=0):
            for n in nodes:
                print("  " * d + f"{n.lineno:>3} {n.kind} {n.head} {' '.join(l + ':' for l in n.labels)}")
                show(n.children, d + 1)
        show(tree)
    return not warnings


def main(argv):
    dump = "--dump" in argv
    files = [a for a in argv if a != "--dump"]
    if not files:
        print(__doc__)
        return 2
    ok = all([check(f, dump) for f in files])
    print("ok" if ok else "problems found", f"({len(files)} files)")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
