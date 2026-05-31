#!/usr/bin/env python3
"""One-shot: add `span` to AST struct-literal fixtures in src/compiler.rs.

The span work added a `span` field to several `Expr` variants and to `Param`.
The big `#[cfg(test)]` suite in compiler.rs builds those nodes by hand, so each
construction now needs `span: crate::syntax::Span::NONE,`.

We brace-match from each target `Expr::X {` / `Param {` opener to its closing
`}`, skipping braces inside strings/char-literals and `//` `/* */` comments,
and insert the field just before the close (unless a `span:` is already there).
Edits are applied end-to-start so earlier offsets stay valid.
"""
import re
import sys

PATH = "src/compiler.rs"
TARGETS = [
    "Expr::Variable",
    "Expr::Let",
    "Expr::Call",
    "Expr::MethodCall",
    "Expr::Assign",
    "Expr::DefineFunction",
    "Expr::DefineType",
    "Expr::Index",
    "Param",
]
INSERT = "span: crate::syntax::Span::NONE,"

src = open(PATH).read()


def find_matching_brace(s, open_idx):
    """Given index of '{', return index of matching '}', skipping strings/comments."""
    depth = 0
    i = open_idx
    n = len(s)
    while i < n:
        c = s[i]
        # line comment
        if c == "/" and i + 1 < n and s[i + 1] == "/":
            j = s.find("\n", i)
            i = n if j == -1 else j
            continue
        # block comment
        if c == "/" and i + 1 < n and s[i + 1] == "*":
            j = s.find("*/", i + 2)
            i = n if j == -1 else j + 2
            continue
        # string literal
        if c == '"':
            i += 1
            while i < n:
                if s[i] == "\\":
                    i += 2
                    continue
                if s[i] == '"':
                    break
                i += 1
            i += 1
            continue
        # char literal (e.g. '{' ) — must not be confused with lifetimes, but
        # our fixtures have none; handle simple 'x' and '\x'
        if c == "'" and i + 2 < n and (s[i + 2] == "'" or (s[i + 1] == "\\" and i + 3 < n and s[i + 3] == "'")):
            i += 1
            while i < n and s[i] != "'":
                if s[i] == "\\":
                    i += 1
                i += 1
            i += 1
            continue
        if c == "{":
            depth += 1
        elif c == "}":
            depth -= 1
            if depth == 0:
                return i
        i += 1
    raise ValueError("unbalanced braces from %d" % open_idx)


# Collect opener positions for each target. Match `Target` followed by optional
# space then `{`, but for `Param` avoid matching the type position in patterns —
# in compiler.rs tests every `Param {` is a construction, so this is safe.
edits = []  # (close_idx, indent)
for target in TARGETS:
    for m in re.finditer(re.escape(target) + r"\s*\{", src):
        brace_open = src.index("{", m.start() + len(target))
        close = find_matching_brace(src, brace_open)
        body = src[brace_open + 1 : close]
        if "span:" in body:
            continue
        # indentation of the closing brace's line
        line_start = src.rfind("\n", 0, close) + 1
        indent = src[line_start:close]
        if indent.strip() != "":
            indent = ""  # closing brace not at line start; fall back to inline
        edits.append((close, indent))

# Dedup (nested targets can produce same close only once per opener; fine) and
# apply end-to-start.
edits.sort(key=lambda e: e[0], reverse=True)
applied = 0
for close, indent in edits:
    if indent:
        insertion = INSERT + "\n" + indent
        src = src[:close] + insertion + src[close:]
    else:
        src = src[:close] + " " + INSERT + " " + src[close:]
    applied += 1

open(PATH, "w").write(src)
print(f"applied {applied} span insertions to {PATH}")
