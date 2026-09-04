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

The grammar parses 106 of the 108 programs in `../tests/*.lt`. The two
exceptions are not grammar gaps: `test_repl.lt` is annotated REPL-session
documentation rather than a single program, and `test_needs_annotation.lt`
uses an untyped lambda parameter (`Lambda(x)`), which is a parse error in Lift
itself.

## Editor setup (Neovim example)

With `nvim-treesitter`, register the parser and point it at this directory, then
copy `queries/highlights.scm` into your runtime queries for the `lift` filetype
(`.lt`). See the nvim-treesitter docs for adding a custom parser.
