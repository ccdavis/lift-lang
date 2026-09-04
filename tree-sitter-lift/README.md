# tree-sitter-lift

A [tree-sitter](https://tree-sitter.github.io) grammar for the
[Lift](../README.md) language. This is the canonical grammar for tree-sitter
based editors (Neovim, Helix, Zed, …) and provides syntax highlighting via
`queries/highlights.scm`. It is a separate hand-written grammar
(`grammar.js`); the language's real parser is the LALRPOP grammar in
`../src/grammar.lalrpop`, and the two must be kept in step by hand.

> VS Code does **not** use tree-sitter for classic highlighting — it uses a
> TextMate grammar (see `editors/vscode/`). This grammar is for the wider
> ecosystem. Neither grammar is used by `lift-lsp`, which runs the compiler's
> own parser.

## Develop

```bash
npm install            # installs tree-sitter-cli
npm run generate       # regenerate src/parser.c from grammar.js
npm run parse -- ../examples/mandelbrot/mandelbrot_recursive.lt   # parse a file
npm run test           # runs `tree-sitter test` (no corpus tests exist yet; add them under test/corpus/)
```

## Coverage

At commit `86c0f41` (2026-09-04) the grammar parses 106 of the 107 programs
in `../tests/*.lt` without `ERROR` or `MISSING` nodes. The one exception is
not a grammar gap: `test_needs_annotation_error.lt` uses an untyped lambda
parameter (`Lambda(x)`), which is a parse error in Lift itself. The check
compiles `src/parser.c` to a shared library and parses every file with the
tree-sitter Python bindings, looking for error nodes; re-run it after changing
either grammar or the corpus. (The annotated REPL transcript that used to
live in `tests/` is now `../docs/examples/repl_session.lt.txt` and is not a
program.)

## Highlight query order

`queries/highlights.scm` starts with the generic `(identifier) @variable` and
puts the specific rules after it. Every consumer keeps the *last* pattern that
captures a node — tree-sitter-highlight (the `tree-sitter highlight` CLI, used
by Zed-style integrations), Helix ("the last matching pattern (and the
innermost node) wins") and Neovim/nvim-treesitter ("matches in the bottom will
override queries that are above of them") — so the fallback must come first.
One file therefore serves all of them; there is no Neovim-specific copy.

## Editor setup

- **Neovim**: `../editors/nvim/` is a drop-in plugin; `../install.sh --neovim`
  compiles this grammar into it and copies the queries. See that README for
  the `nvim-treesitter` alternative.
- **Helix / Zed**: see [`../INSTALL.md`](../INSTALL.md).
