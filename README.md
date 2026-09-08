# lift-lang

I intended `Lift` to give me an excuse to mess around with the Cranelift
compiler backend and parser generators. The project now has a tree-walking
interpreter, a **Cranelift JIT compiler** that turns the same programs into
native code, and a **language server** for editors. The parser is generated
by LALRPOP from `src/grammar.lalrpop`; the same front end (parser plus a
single-pass type checker) feeds all three.

## The language

Sets, compile-time integer constraints, collection traversal and immutable
builders are described in [Sets and constraints](docs/SETS_AND_CONSTRAINTS.md).
For example, `type Digit = Int in (0..9)` declares a checked integer domain;
`x in Digit` tests membership and `Digit difference 5..9` is a set expression.
[Enums and exhaustive matching](docs/ENUMS.md) describes nominal variants with
payloads.

Lift is made of expressions. Type definitions and function definitions are
expressions too: they evaluate to `Unit` and add their definition to the
enclosing scope. A function body is a block, and a block's value is its last
expression, so no `return` is needed.

```lift
function cube(input: Int): Int {
    input * input * input
};
output(cube(input: 3))
```

```
27
```

Semicolons *separate* expressions; they do not terminate them. Calls name
their arguments (`cube(input: 3)`), and the checker rejects unknown, missing
or duplicated names.

Anonymous functions use the `Lambda` keyword and are values: they can be
bound with `let`, passed to and returned from functions, and they capture the
immutable bindings around them.

```lift
let cube = Lambda(value: Int): Int {
    value * value * value
};
function apply(f: Fn(value: Int): Int, value: Int): Int { f(value: value) };
output(apply(f: cube, value: 4))
```

```
64
```

Type definitions create aliases (`type Age = Int`) and structs
(`type Point = struct(x: Int, y: Int)`); methods can be defined on either, on
the built-in types, and are called with dot syntax or as a plain function
with `self:` — the two forms are interchangeable.

Nominal enums may carry data, and `match` is checked for exact exhaustiveness:

```lift
type Result = enum(Ok(value: Int), Error(message: Str));
let result = Result.Ok(value: 42);
output(match result { Ok(n) => n, Error(message) => 0 })
```

```lift
type Html = Str;
function Html.tag(name: Str): Html { '<' + name + '>' + self + '</' + name + '>' };

function post(headline: Str, content: Str): Html {
    let heading: Html = headline;
    let body: Html = content;
    heading.tag(name: 'h1') + tag(self: body, name: 'p')
};
output(post(headline: 'Lift', content: 'Two backends, one semantics.'))
```

```
'<h1>Lift</h1><p>Two backends, one semantics.</p>'
```

Strings are printed in quotes by `output`. Variables are immutable unless
declared with `let var`; parameters are immutable unless marked `cpy`. The
full rules — evaluation order, numeric mixing, equality, what `Unit` may do,
what closures may capture — are pinned in **[docs/SEMANTICS.md](docs/SEMANTICS.md)**
and the grammar is written out in **[docs/SYNTAX.md](docs/SYNTAX.md)**.

## Interpreter, compiler and REPL

`lift-lang` runs a program with the interpreter by default and with the JIT
under `--compile`. Both go through the same parser and type checker, run on a
64 MB stack, and are required to agree: every program in `tests/*.lt` is run
under both by `scripts/validate_compiler.sh`, which CI executes.

```bash
cargo run -- examples/mandelbrot/mandelbrot_recursive.lt             # tree-walking interpreter
cargo run -- --compile examples/mandelbrot/mandelbrot_recursive.lt   # Cranelift JIT, native x86-64
cargo run --release -- --compile examples/mandelbrot/mandelbrot_large.lt
cargo run                                       # REPL (interpreter)
```

The interpreter evaluates a `Value` tree with lexically chained call frames
and stops runaway recursion at a call depth of 2000. The JIT compiles each
function once, reference-counts every heap value under an explicit
ownership rule, and links against a small Rust runtime (strings, lists, maps
ordered by key, structs, closures). A runtime error in either backend exits
with status 1; a type error exits 2 and a parse error 3, each with a
`line, col` position.

The REPL uses the interpreter. A line ending in `\`, or an unfinished
statement, continues on the next line; history is kept in `~/.lift_history`.

## Installation

```bash
git clone <repo-url> lift-lang && cd lift-lang
./install.sh        # lift-lang + lift-lsp binaries, plus VS Code / Neovim support if their tools are present
```

For just the binaries: `cargo install --path .` (installs both). Per-editor
instructions, including Helix and Zed, are in **[INSTALL.md](INSTALL.md)**.

## Editor support

`lift-lsp` is a language server built on the same parser and checker, so its
diagnostics are exactly the CLI's. It provides:

- **diagnostics** — syntax, name and type errors with precise ranges, kept in
  version order while you type;
- **completion** — keywords, symbols, and after `.` the methods of the
  receiver's type (built-in and user-defined, alias-aware);
- **hover** — the definition of the name under the cursor in Lift syntax;
- **go-to-definition** for variables, parameters, functions, methods and types;
- **document symbols** — an outline of definitions, nested by scope.

Analysis runs on an isolated thread so a pathological file cannot take the
server down. See **[docs/LSP.md](docs/LSP.md)** for how it works.

- **VS Code**: [`editors/vscode/`](editors/vscode/README.md) — client
  extension plus a TextMate grammar for highlighting.
- **Neovim**: [`editors/nvim/`](editors/nvim/README.md) — drop-in plugin
  (LSP + tree-sitter highlighting).
- **Helix, Zed and other tree-sitter editors**:
  [`tree-sitter-lift/`](tree-sitter-lift/README.md) — the tree-sitter grammar
  and highlight queries; point the editor's LSP config at `lift-lsp`.

```bash
cargo test --test lsp_tests   # drives the server over an in-memory LSP transport
```

## Development

```bash
cargo test                                   # unit, integration and LSP tests
scripts/validate_compiler.sh                 # interpreter / JIT agreement on the corpus
cargo fmt --all --check && cargo clippy --all-targets -- -D warnings
cargo build --no-default-features            # interpreter + JIT only
```

CI (`.github/workflows/ci.yml`) runs all of the above plus a valgrind leak
check of compiled programs. [CLAUDE.md](CLAUDE.md) is the working guide to
the code base: commands, architecture, language reference, changelog and
known limitations.

## Documentation

- [docs/SEMANTICS.md](docs/SEMANTICS.md) — the language rules, decided and tested.
- [docs/SYNTAX.md](docs/SYNTAX.md) — the grammar in BNF, tokens, precedence.
- [docs/LSP.md](docs/LSP.md) — the language server.
- [docs/README.md](docs/README.md) — index of all living documents (guides on
  mutability, parameters, methods, higher-order functions) and the archive of
  historical reports.
- [CLAUDE.md](CLAUDE.md) — developer guide.
