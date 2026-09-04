# Documentation index

Where to look, by question. Only living documents are listed; dated reports
are in [`history/`](history/README.md).

| I want to… | Read |
|---|---|
| know what a construct *means* (evaluation order, `Unit`, captures, equality, errors) | [SEMANTICS.md](SEMANTICS.md) |
| know what *parses* (grammar, tokens, escapes, precedence, reserved words) | [SYNTAX.md](SYNTAX.md) |
| see the language at a glance, with the built-in method table | [../CLAUDE.md](../CLAUDE.md) § Language reference |
| understand `let` / `let var` / `:=` | [MUTABILITY_GUIDE.md](MUTABILITY_GUIDE.md) |
| understand parameters and `cpy` | [PARAMETER_SEMANTICS.md](PARAMETER_SEMANTICS.md) |
| define methods on my own types or on built-ins | [USER_DEFINED_TYPE_METHODS.md](USER_DEFINED_TYPE_METHODS.md), [COLLECTION_TYPE_ALIAS_METHODS.md](COLLECTION_TYPE_ALIAS_METHODS.md) |
| pass functions around | [HIGHER_ORDER_FUNCTIONS.md](HIGHER_ORDER_FUNCTIONS.md) |
| install the tools or set up an editor | [../INSTALL.md](../INSTALL.md), [../editors/vscode/README.md](../editors/vscode/README.md), [../editors/nvim/README.md](../editors/nvim/README.md), [../tree-sitter-lift/README.md](../tree-sitter-lift/README.md) |
| understand or change the language server | [LSP.md](LSP.md) |
| build, test, or change the compiler, interpreter or runtime | [../CLAUDE.md](../CLAUDE.md) § Development commands, § Architecture |
| know what changed recently, and what does not work yet | [../CLAUDE.md](../CLAUDE.md) § Changelog, § Known limitations |
| see what the test programs cover | [../tests/README.md](../tests/README.md) |
| see benchmark numbers | [../examples/mandelbrot/BENCHMARK_RESULTS.md](../examples/mandelbrot/BENCHMARK_RESULTS.md) |

## Keeping documents honest

- The code is the reference. When behaviour changes, update
  `SEMANTICS.md` first (it is the contract both backends and the tests
  follow), then `SYNTAX.md` if the grammar moved, then the guide that
  discusses the feature, then the changelog and known limitations in
  `CLAUDE.md`.
- Every Lift snippet in a living document should run; show the output it
  actually produces.
- A document that stops being maintained moves to `history/` with `git mv`
  rather than being edited into vagueness.
