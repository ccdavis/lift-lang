# tree-sitter-lift

A [tree-sitter](https://tree-sitter.github.io) grammar for the
[Lift](../README.md) language. This is the canonical grammar for tree-sitter
based editors (Neovim, Helix, Zed, …) and provides syntax highlighting via
`queries/highlights.scm`.

> VS Code does **not** use tree-sitter for classic highlighting — it uses a
> TextMate grammar (see `editors/vscode/`) plus LSP semantic information. This
> grammar is for the wider ecosystem.

## Develop

```bash
npm install            # installs tree-sitter-cli
npm run generate       # regenerate src/parser.c from grammar.js
npm run parse -- ../tests/test_lists_simple.lt   # parse a file
npm run test           # run corpus tests (tests added under test/corpus/)
```

## Coverage

The grammar parses 106 of the 107 programs in `../tests/*.lt` (checked by
compiling `src/parser.c` to a shared library and parsing every file with the
tree-sitter Python bindings, looking for `ERROR`/`MISSING` nodes). The one
exception is not a grammar gap: `test_needs_annotation_error.lt` uses an
untyped lambda parameter (`Lambda(x)`), which is a parse error in Lift itself.
(The annotated REPL transcript that used to live in `tests/` is now
`../docs/examples/repl_session.lt.txt` and is not a program.)

## Highlight query order

`queries/highlights.scm` starts with the generic `(identifier) @variable` and
puts the specific rules after it. Every consumer keeps the *last* pattern that
captures a node — tree-sitter-highlight (the `tree-sitter highlight` CLI, used
by Zed-style integrations), Helix ("the last matching pattern (and the
innermost node) wins") and Neovim/nvim-treesitter ("matches in the bottom will
override queries that are above of them") — so the fallback must come first.
One file therefore serves all of them; there is no Neovim-specific copy.

## Editor setup (Neovim example)

With `nvim-treesitter`, register the parser and point it at this directory, then
copy `queries/highlights.scm` into your runtime queries for the `lift` filetype
(`.lt`). See the nvim-treesitter docs for adding a custom parser.
