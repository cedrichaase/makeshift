// `.shift` syntax highlighting as a CodeMirror StreamLanguage.
//
// Deliberately a lexer-level highlighter (spec §2): keywords, numbers with
// units, strings, comments, labels (`name:`), bindings (`name =`), feature and
// entity commands, and `.member` references. Structure-aware features (folding
// by indentation, diagnostics, go-to-definition) should come from the real
// parser in `crates/makeshift-syntax` via a language server, not from a second
// grammar here.

import { HighlightStyle, StreamLanguage, syntaxHighlighting, type StreamParser } from "@codemirror/language";
import { tags as t } from "@lezer/highlight";

export const KEYWORDS = new Set([
  "makeshift", "param", "sketch", "body", "def", "for", "in", "if", "else", "then",
  "constrain", "assert", "export", "and", "or", "not", "through",
]);
const ATOMS = new Set(["true", "false", "none"]);
// Feature, primitive and sketch-entity commands (spec §6.3, §7.1).
export const COMMANDS = new Set([
  "extrude", "cut", "revolve", "box", "cylinder", "sphere", "fillet", "chamfer", "shell", "hole",
  "push", "mirror", "join", "subtract", "intersect", "move", "rotate", "scale", "pocket", "dogbone",
  "gusset", "teardrop",
  "rect", "circle", "line", "arc", "slot", "polygon", "text", "point", "path", "svg", "offset", "polyline",
]);
const UNIT = /^(mm|cm|m|in|deg|rad|turn)\b/;

interface State {
  inString: boolean;
}

export const shiftParser: StreamParser<State> = {
  name: "shift",
  startState: () => ({ inString: false }),
  token(stream, state) {
    if (state.inString) {
      return readString(stream, state);
    }
    if (stream.eatSpace()) return null;

    if (stream.match("##")) {
      stream.skipToEnd();
      return "docComment";
    }
    if (stream.peek() === "#") {
      stream.skipToEnd();
      return "comment";
    }
    if (stream.peek() === '"') {
      stream.next();
      state.inString = true;
      return readString(stream, state);
    }
    // Unit suffix right after a number (`20mm`): tokenised separately so it
    // can be coloured on its own.
    if (stream.match(/^\d+(\.\d+)?([eE][+-]?\d+)?/)) {
      return "number";
    }
    if (/\d/.test(stream.string.charAt(stream.pos - 1) || "") && stream.match(UNIT)) {
      return "unit";
    }
    if (stream.match(/^[A-Za-z_][A-Za-z0-9_]*/)) {
      const word = stream.current();
      const prev = stream.string.charAt(stream.start - 1);
      if (prev === ".") return "propertyName";
      if (stream.peek() === ":" && stream.string.charAt(stream.pos + 1) !== ":") return "labelName";
      if (KEYWORDS.has(word)) return "keyword";
      if (ATOMS.has(word)) return "atom";
      if (COMMANDS.has(word)) return "command";
      if (/^\s*=(?!=)/.test(stream.string.slice(stream.pos))) return "definition";
      return "variableName";
    }
    if (stream.match(/^(\.\.=|\.\.|==|!=|<=|>=|[-+*/%^<>=~])/)) return "operator";
    if (stream.match(/^[()[\],:.]/)) return "punctuation";
    stream.next();
    return null;
  },
  languageData: {
    commentTokens: { line: "#" },
  },
  tokenTable: {
    docComment: t.docComment,
    unit: t.unit,
    labelName: t.labelName,
    command: t.function(t.variableName),
    definition: t.definition(t.variableName),
    propertyName: t.propertyName,
    punctuation: t.punctuation,
  },
};

function readString(stream: Parameters<StreamParser<State>["token"]>[0], state: State): string {
  while (!stream.eol()) {
    const ch = stream.next();
    if (ch === "\\") {
      stream.next();
    } else if (ch === '"') {
      state.inString = false;
      break;
    }
  }
  // Strings do not span lines in the spec; recover at end of line.
  if (stream.eol()) state.inString = false;
  return "string";
}

export const shiftLanguage = StreamLanguage.define(shiftParser);

export const shiftHighlight = syntaxHighlighting(
  HighlightStyle.define([
    { tag: t.keyword, color: "#c792ea" },
    { tag: t.function(t.variableName), color: "#82aaff" },
    { tag: t.labelName, color: "#89ddff" },
    { tag: t.number, color: "#f78c6c" },
    { tag: t.unit, color: "#d9a07a", fontStyle: "italic" },
    { tag: t.string, color: "#c3e88d" },
    { tag: t.comment, color: "#6b7385", fontStyle: "italic" },
    { tag: t.docComment, color: "#8fa0b8", fontStyle: "italic" },
    { tag: t.atom, color: "#ff5370" },
    { tag: t.definition(t.variableName), color: "#ffcb6b" },
    { tag: t.propertyName, color: "#b2ccd6" },
    { tag: t.operator, color: "#89ddff" },
  ]),
);
