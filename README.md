# lift-lang

I intended `Lift` to give me an excuse to mess around with the Cranelift compiler backend and parser generators. The project now includes both a tree-walking interpreter and a **Cranelift JIT compiler** with native x86-64 code generation. The parser-generator approach (LALRPOP) makes it easier to add LSP support and enables the JIT compilation backend.

## The Language

Lift consists of expressions and type definitions. Technically a type definition is a special expression. Function definitions count as expressions also, with the special form of `function NAME(args-list): return-type` as a way to assign the function to a named variable of type Function. 

```Scala
function cube(input: Int): Int {
    input * input * input
};
```

Or for special single expression functions:
```scala
function cube(input: Int): Int = input * input * input;
```

(Semicolons serve as expression separators, not terminators.)

Type definitions and function definitions evaluate to the unit type while updating their scope with their definition.

```scala
type Age = Int;
type Html = Str;
```

Type definitions create aliases to existing types. 

This does the same as the special function definition form:
```scala
let cube = lambda(input: Int): Int {
    input * input * input
};
```

As with other expression languages like Rust or Ruby, lists of expressions make up function bodies and blocks after conditionals.  The last expression in a list provides the return value, no explicit return required.

```scala
function microblog_post_html(headline: Str, content: Str, author: Str): Str {
    let heading = '<h1>' + headline + '</h1>';
    heading + '<p>' + content + '</p>'
};
```

## Interpreter, Compiler, and REPL

Lift supports two execution modes:

### Tree-Walking Interpreter
The interpreter supports the full language (primitives, collections, functions, methods, control flow, etc.).

Run the interpreter:
```bash
cargo run -- tests/test_else_if.lt
# or with release build for faster execution
cargo run --release -- tests/test_else_if.lt
```

### Cranelift JIT Compiler ⚡
The JIT compiler provides native x86-64 code generation for most language features (85%+ coverage). Expected 10-50x performance improvement for arithmetic and 5-20x for function calls.

Run the compiler:
```bash
cargo run -- --compile tests/test_else_if.lt
```

Compare interpreter vs compiler:
```bash
# Run same file with both modes
cargo run -- tests/test_file.lt           # Interpreter
cargo run -- --compile tests/test_file.lt # Compiler
```

### REPL
The REPL works with the interpreter (compiler mode not available in REPL yet). Use `\` to continue expressions across lines. Use Ctrl-D to clear buffer and Ctrl-C to quit.

```bash
cargo run  # Starts REPL
```

### Type Checking
The type checking step is fully implemented for all expression types, with strict checking suitable for compilation and type inference from literals.

## Installation

```bash
git clone <repo-url> lift-lang && cd lift-lang
./install.sh        # binaries + auto-detected editor support
```

This puts `lift-lang` and `lift-lsp` on your `PATH` and wires up VS Code and
Neovim. For just the binaries: `cargo install --path .`. Full per-editor
instructions (incl. Helix/Zed) are in **[INSTALL.md](INSTALL.md)**.

## Editor Support (LSP)

Lift ships a Language Server (`lift-lsp`) that reuses the parser and semantic
analyzer to provide **live diagnostics** (syntax + type errors, with precise
source spans) and **completion** (keywords, in-scope symbols, and built-in
methods after `.`). Because it speaks LSP over stdio, any LSP-capable editor can
use it.

- **VS Code**: [`editors/vscode/`](editors/vscode/README.md) — a client
  extension plus a TextMate grammar for highlighting.
- **Neovim**: [`editors/nvim/`](editors/nvim/README.md) — a drop-in plugin.
- **Helix / Zed and other tree-sitter editors**:
  [`tree-sitter-lift/`](tree-sitter-lift/README.md) — the canonical tree-sitter
  grammar and highlight queries. Point the editor's LSP config at `lift-lsp`.

```bash
cargo test --test lsp_tests   # drive the server in-process: diagnostics, completion, hover, definition
```

## Documentation

- **[Syntax Reference (BNF)](docs/SYNTAX.md)** - Formal syntax specification in Backus-Naur Form
- **[Language Guide (CLAUDE.md)](CLAUDE.md)** - Comprehensive development guide with examples
- **[Documentation Index](docs/README.md)** - Complete documentation overview





