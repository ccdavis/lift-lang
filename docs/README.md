# Lift documentation

The documents below describe the code as it is now. Anything dated, or that
reports a status, plan or benchmark from an earlier point in the project,
lives in [`history/`](history/README.md) and is not maintained.

## Language

- **[SEMANTICS.md](SEMANTICS.md)** — the authoritative language rules:
  arithmetic, evaluation order, named arguments, `Unit`, closures, structs,
  equality, strings, indexing, maps, shadowing, aliases, recursion, errors.
  Every rule is pinned by tests that run under both backends.
- **[SYNTAX.md](SYNTAX.md)** — the grammar in BNF, tokens and escapes,
  reserved words, operator precedence, a complete worked example.
- **[MUTABILITY_GUIDE.md](MUTABILITY_GUIDE.md)** — `let` vs `let var` and the
  `:=` assignment expression.
- **[PARAMETER_SEMANTICS.md](PARAMETER_SEMANTICS.md)** — immutable parameters
  and the `cpy` modifier; what each backend does with them.
- **[USER_DEFINED_TYPE_METHODS.md](USER_DEFINED_TYPE_METHODS.md)** — defining
  methods on type aliases, structs and built-in types; how method lookup
  resolves through alias chains.
- **[COLLECTION_TYPE_ALIAS_METHODS.md](COLLECTION_TYPE_ALIAS_METHODS.md)** —
  methods on aliases of `List` and `Map`, and where the alias is lost.
- **[HIGHER_ORDER_FUNCTIONS.md](HIGHER_ORDER_FUNCTIONS.md)** — `Fn` types,
  lambdas, functions as values, captures, and how the JIT implements them.

## Deferred designs

- **[GENERICS_DESIGN.md](GENERICS_DESIGN.md)** — recommended syntax,
  inference rules, and front-end monomorphization plan for user-defined
  generic functions and nominal types. This is a design note, not implemented
  language syntax.

## Tooling

- **[LSP.md](LSP.md)** — the language server: pipeline, isolation, snapshot
  and index, completion rules, tests, editor wiring.
- **[../INSTALL.md](../INSTALL.md)** — installing the binaries and editor support.
- **[../CLAUDE.md](../CLAUDE.md)** — the developer guide: commands,
  architecture of the front end, interpreter, JIT, runtime and server,
  language reference, changelog, known limitations, test layout.
- **[../README.md](../README.md)** — project overview.

## Examples

- [`examples/repl_session.lt.txt`](examples/repl_session.lt.txt) — an
  annotated REPL transcript (not a runnable program).
- [`../examples/mandelbrot/`](../examples/mandelbrot/README.md) — Mandelbrot
  renderers in Lift, Python, Ruby, C and Go, with the benchmark scripts and
  the most recent measured results.
- [`../tests/`](../tests/README.md) — the program corpus run under both
  backends; `tests/README.md` lists what each program covers.

## Archive

- [`history/`](history/README.md) — status reports, implementation plans,
  design notes and benchmark logs from earlier stages. They describe
  superseded designs and are kept only as a record.
