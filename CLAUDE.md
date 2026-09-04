# CLAUDE.md

Guidance for Claude Code (claude.ai/code) when working in this repository.
Lift is a small statically typed, expression-based language with a
tree-walking interpreter, a Cranelift JIT compiler and a language server, all
in one Rust crate. The language rules both backends implement are pinned in
`docs/SEMANTICS.md`; the grammar is `src/grammar.lalrpop`. When a document
and the code disagree, the code wins — fix the document.

## Development commands

```bash
cargo build                      # debug build: target/debug/lift-lang and lift-lsp
cargo build --release
cargo run                        # REPL (interpreter)
cargo run -- prog.lt             # run a program with the interpreter
cargo run -- --compile prog.lt   # run it with the JIT (-c also works)
cargo build --no-default-features   # interpreter + JIT only, no language server
cargo build --bin lift-lsp       # the language server (the `lsp` feature is on by default)
cargo install --path .           # installs lift-lang and lift-lsp into ~/.cargo/bin

cargo test                       # unit tests, integration tests, LSP transport tests
cargo test --test typecheck_tests         # one test binary (also interpreter_tests, strings_tests, jit_cli_tests, lsp_tests)
cargo test name_substring        # one test or a group

scripts/validate_compiler.sh              # every tests/*.lt under both backends; they must agree
scripts/validate_compiler.sh tests/x.lt   # one program
UPDATE_EXPECTED=1 scripts/validate_compiler.sh   # (re)write tests/expected/NAME.out from the interpreter

cargo fmt --all --check                          # as CI runs it
cargo clippy --all-targets -- -D warnings        # as CI runs it

scripts/valgrind_check.sh tests/test_refcount_basic.lt   # leak check of the JIT (release build)
LIFT_BINARY=target/release/lift-lang scripts/valgrind_check.sh FILE.lt
scripts/benchmark_mandelbrot.sh             # Python / Ruby / interpreter / JIT, progress on stderr
scripts/benchmark_mandelbrot_500.sh [RUNS]  # C / Go / JIT / interpreter / Python at 1000x1000
```

CI (`.github/workflows/ci.yml`) runs, on stable Rust: `cargo fmt --all
--check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`,
`scripts/validate_compiler.sh`, `cargo build --no-default-features`, and
valgrind (via `scripts/valgrind_check.sh`) on three compiled programs,
requiring zero errors and zero bytes definitely lost. The toolchain is pinned
to `stable` with `rustfmt` and `clippy` in `rust-toolchain.toml`;
`Cargo.toml` states `rust-version = "1.85"`.

## Architecture

Pipeline: **parser → single-pass checker → interpreter or JIT**. The language
server runs the first two stages on editor buffers.

### Front end

- `src/grammar.lalrpop` — the LALRPOP grammar. `build.rs` generates the
  parser at build time (`lalrpop` is a build dependency; only `lalrpop-util`
  is needed at run time). Every node records its byte range as `Span(l, r)`.
- `src/syntax.rs` — the AST (`Expr`), the type language (`DataType`: `Unit`,
  `Range`, `Str`, `Int`, `Flt`, `Bool`, `Map`, `List`, `Struct`, `TypeRef`,
  `Fn`, plus `Unsolved` during checking), literals, and `BuiltinMethod::ALL`,
  the single table of built-in methods (completion reads it too). `Span::eq`
  is deliberately always true; compare spans with `same_range`.
- `src/semantic/` — `analyze` (reached through `Expr::prepare`) walks the
  program **once**: it creates scopes, declares symbols, binds every
  `Variable`/`Call`/`MethodCall`/`Assign` to a symbol index `(scope, slot)`,
  and infers and checks types in the same visit. Checked types are written
  back into the symbol table and into `Let`/`ListLiteral`/`MapLiteral` nodes
  for the backends. Errors are `CompileError` values with a kind (`Parse`,
  `Structure`, `Name`, `TypeCheck`, `Codegen`), a span and a message; they are
  collected per statement (a failing statement is reported, the next one is
  still checked) and a use of a symbol whose definition failed produces a
  *silent* error so one mistake is reported once. `display_with_source`
  renders `Kind: line L, col C: message`. Type aliases resolve through
  `resolve_type` (any depth; a cycle is an error); methods are looked up
  through `method_namespace` (alias names first, then the built-in namespace
  of the underlying type).
- `src/symboltable.rs` — nested scopes, symbol types and indices, the
  built-in method signatures (`add_builtins`), and `checkpoint`/`rollback` so
  the REPL can discard a statement that failed analysis.

### Interpreter (`src/interpreter.rs`, `src/value.rs`)

Runtime values are `Value`s: `Int`, `Flt`, `Bool`, `Str(Rc<str>)`,
`List(Rc<Vec<Value>>)`, `Map(Rc<BTreeMap<KeyData, Value>>)` (entries in key
order), `Struct(Rc<StructValue>)` (fields in a `RefCell`, so field assignment
is visible through every binding that shares the struct), `Range(i64, i64)`,
`Fn(Rc<Closure>)` and `Unit`. Each scope entry (a block, or a call for its
parameters and locals) creates a `Frame` with one slot per symbol, chained to
the frame of the *lexically* enclosing scope — a call's frame is chained to
the closure's defining environment, not the caller's — which gives lexical
scoping, recursion and closures without name lookups at run time. A failure
is a `RuntimeError` carrying the span of the failing expression. Calls are
limited to `CALL_DEPTH_LIMIT = 2000` deep; past that the call is a runtime
error ("call depth limit of 2000 exceeded") instead of a stack overflow.
`Interpreter` keeps the program frame alive between `run` calls so REPL
statements see earlier definitions. `write_stdout` ends the program quietly
on a closed pipe.

### JIT compiler (`src/compiler.rs`, `src/cranelift/`, `src/runtime/`)

`JITCompiler` sets up a Cranelift `JITModule`, registers the runtime
functions, compiles the analysed program with `CodeGenerator` and runs the
generated `main` on the same thread; the runtime's thread-local pools are
emptied afterwards.

- `src/cranelift/codegen.rs` documents the **ownership invariant** the whole
  backend follows. Every heap value (`Str`, `List`, `Map`, `Range`, structs,
  `Fn` closures) is reference counted. Compiling an expression yields an
  `Operand` that records whether the value is *owned* (a +1 reference the
  holder must release or hand over: results of calls, runtime `_new`/method
  functions, index and field reads, closure materialisation) or *borrowed*
  (belongs to a variable, parameter or capture slot; string literals are
  immortal and borrowed). Consumers act on that: `let`, assignment,
  collection/struct stores and captures retain a borrowed value and take an
  owned one as is; `output`, operators, built-in methods, `len`, indexing and
  discarded statement values release an owned value when done. Arguments are
  passed borrowed and never released by the callee; a `cpy` heap parameter is
  retained at entry and released at exit. Blocks, `if` and function bodies
  always yield an owned value, so returning a local, a parameter or a capture
  is safe.
- Variable slots are keyed by **symbol index** `(scope, slot)`, so shadowing
  and per-scope types just work; a block releases the heap variables it
  declared on every path out, including each iteration of a loop body.
- Functions (named or anonymous, at any nesting depth) are compiled once
  each, keyed by the lambda's scope id. Captured outer variables are hidden
  trailing parameters on direct calls; a function used as a value becomes a
  heap `LiftClosure` (refcount, thunk pointer, captures) and indirect calls go
  through a per-function thunk that unpacks the captures. The `compile_*`
  methods are split by topic (`expressions`, `functions`, `collections`,
  `structs`, `variables`); `runtime.rs` lists the callable runtime functions.
- Runtime library (`src/runtime/`, **single-threaded**): every heap struct is
  `repr(C)` with `refcount: i64` first; strings are laid out
  `[refcount: i64][len: i64][bytes...][NUL]` and JIT code holds the pointer to
  `bytes`, so the 16-byte header sits just before it. String literals come
  from an immortal, thread-local, deduplicating pool (refcount `i64::MIN`,
  retain/release no-ops) freed after the run. Maps are `BTreeMap`s keyed by
  `MapKey` (Int, Bool or the string's *content*), so display and
  `keys()`/`values()` are in key order with no sort step. Struct values hold
  fields by declaration index and share an interned `LiftStructType`
  descriptor whose address codegen embeds. Collection elements carry a type
  tag (`TYPE_INT` … `TYPE_CLOSURE`). `runtime_error` flushes stdout, prints
  `Runtime error: message` and exits 1 — never a panic across the FFI
  boundary — so JIT runtime errors carry no source position. `checked_range`
  and `char_substring` are shared with the interpreter so both backends fail
  on exactly the same `substring`/`slice` calls.

### Language server (`src/lsp/`, feature `lsp`, binary `src/bin/lift_lsp.rs`)

`lift-lsp` speaks LSP over stdio using `tower-lsp` 0.20 (unmaintained
upstream; `src/lsp/mod.rs` lists replacements). `analysis` runs the CLI
pipeline (parse, `prepare`) on an isolated 64 MB thread with panics caught,
producing diagnostics plus a `Snapshot` (completion items and a
definition/reference `Index`) for every revision that parsed. `backend`
keeps open documents in a `DashMap` (a `ropey::Rope`, version, open
generation, last good snapshot) and runs one analysis loop per document, so
diagnostics arrive in version order and stale results are dropped.
Capabilities: full-document sync, diagnostics, completion (trigger `.`),
hover, go-to-definition, document symbols. Details in `docs/LSP.md`.

### Command line (`src/main.rs`)

`lift-lang [--compile|-c] [FILE]`; no file starts the REPL. Exit status: 0
success, 1 runtime error (also an unreadable file or a JIT compilation
failure), 2 type/name/structure error (also a usage error), 3 parse error.
Errors print `Kind: line L, col C: message` on stderr. Programs run on a
64 MB stack in both modes. The interpreter prints the program's final value
after any output; the JIT only for `Int`, `Flt`, `Bool` and `Unit` (see Known
limitations). The REPL parses one statement at a time, continues a line
ending in `\` or an unfinished statement, keeps history in `~/.lift_history`,
and rolls the symbol table back when a statement fails.

## Language design principles

- **Everything is an expression.** Blocks, `if` and function bodies yield
  their last expression. `while`, `output`, assignment, `let` and definitions
  are `Unit`, which cannot be bound, passed, stored or returned.
- **Semicolons separate, they do not terminate.** A trailing `;` makes a
  block's value `Unit`.
- **Static types, inferred where possible.** Annotate empty collections and
  anything else inference cannot see. `Int` and `Flt` mix only in operators.
- **Named arguments.** Calls to named functions and methods spell parameter
  names; unknown, duplicate and missing names are errors.
- **Immutable by default.** `let var` and `cpy` opt in to reassignment.
- **Two backends, one semantics.** `scripts/validate_compiler.sh` enforces it.

## Language reference

### Types

`Int` (signed 64-bit, wrapping), `Flt` (f64), `Bool`, `Str` (UTF-8, counted
in characters), `Unit`, `Range`, `List of T`, `Map of K to V` (K is `Int`,
`Str` or `Bool`), `Fn(T1, T2): R`, struct types and aliases.

```lift
type Age = Int;                       // alias: same as Int, but its own method namespace
type Names = List of Str;
type Point = struct(x: Int, y: Int);  // nominal: a different struct with the same fields is another type
let r: Range = 1..10;
let f: Fn(Int): Int = Lambda(x: Int): Int { x + 1 };
```

### Variables and assignment

```lift
let x = 5;               // immutable, inferred Int
let y: Flt = 2.5;
let var count = 0;       // mutable
count := count + 1;      // assignment: Unit; only on `let var`
```

A `let` in a nested block shadows for the rest of that block; a second `let`
of the same name in the same scope is an error.

### Functions, lambdas and calls

```lift
function add(a: Int, b: Int): Int { a + b };
add(b: 2, a: 1);                          // arguments by name, any order

function bump(cpy n: Int): Int { n := n + 1; n };   // cpy: the binding is mutable inside

function add_one(x: Int): Int { x + 1 };
let twice = Lambda(f: Fn(Int): Int, v: Int): Int { f(x: f(x: v)) };
twice(f: add_one, v: 1)                   // a named function is a value too
```

Arguments are evaluated in source order. Calls through an `Fn`-typed value
are positional: the names written are ignored (`f(x: 1)` and `f(n: 1)` are the
same call). A call target is always a name — `xs[0](...)` does not parse.
A closure may capture only immutable bindings and parameters; capturing a
`let var` is a compile error. Nested `function` and `type` definitions are
allowed inside any block. A function whose body has no value must be declared
`: Unit`.

### Methods and UFCS

```lift
function Str.shout(): Str { self.upper() + '!' };   // `self` is implicit; declaring it is an error
'hi'.shout();          // method syntax
shout(self: 'hi');     // the same call in UFCS form
type Point = struct(x: Int, y: Int);
function Point.sum(): Int { self.x + self.y };      // methods on structs and aliases too
Point(x: 1, y: 2).sum()
```

Methods can be defined on `Int`, `Flt`, `Bool`, `Str`, `List`, `Map`,
`Range`, structs and aliases. A method on an alias is found on values typed
with the alias, including results of built-ins that return the alias (a
`List of Name` yields `Name` from `first()`). Method names cannot be reserved
words (`len`, `of`, `to`, …).

### Built-in methods (`BuiltinMethod::ALL`)

| Receiver | Method | Returns |
|---|---|---|
| `Str` | `upper()`, `lower()`, `trim()` | `Str` |
| `Str` | `substring(start: Int, end: Int)` | `Str` (character indices, `0 <= start <= end <= len`) |
| `Str` | `replace(old: Str, new: Str)` | `Str` |
| `Str` | `split(delimiter: Str)` | `List of Str` |
| `Str` | `contains(substring: Str)`, `starts_with(prefix: Str)`, `ends_with(suffix: Str)`, `is_empty()` | `Bool` |
| `List of T` | `first()`, `last()` | `T` (runtime error on an empty list) |
| `List of T` | `contains(item: T)`, `is_empty()` | `Bool` |
| `List of T` | `slice(start: Int, end: Int)`, `reverse()` | `List of T` |
| `List of Str` | `join(separator: Str)` | `Str` |
| `Map of K to V` | `keys()` / `values()` | `List of K` / `List of V`, in key order |
| `Map of K to V` | `contains_key(key: K)`, `is_empty()` | `Bool` |

`len(x)` works on `Str` (characters), `List` and `Map`. `output(a, b, …)`
prints its arguments separated by single spaces, strings in single quotes.

### Collections, structs, indexing

```lift
type Point = struct(x: Int, y: Int);
let xs = [1, 2, 3];  let empty: List of Int = [];
let m = #{'b': 2, 'a': 1};                 // printed and iterated in key order: {'a':1,'b':2}
output(xs[0], m['a'], [[1, 2], [3]][0][1]);   // out-of-range index or missing key: runtime error
let var p = Point(x: 1, y: 2);             // struct literal looks like a call
p.x := 10;                                 // field assignment needs a `let var` binding
let q = p;                                 // q and p are the same struct (reference semantics)
output(q, m)
```

Collections are immutable values: every method returns a new value and there
is no push, append, set or `+` on lists or maps.

### Control flow

```lift
let x = 3;  let ready = true;  let var i = 0;  let n = 2;
let sign = if x > 0 { 'pos' } else if x = 0 { 'zero' } else { 'neg' };   // an expression
if ready { output('go') };        // no else: the branch must be Unit, the if is Unit
while i < n { i := i + 1 };       // Unit; no break/continue
output(sign, i)
```

`if`, `while`, `let`, `output`, `len`, `Lambda`, blocks and definitions are
statement-level forms: to use one as an operand, parenthesise it
(`1 + (if c { 1 } else { 2 })`, `i < (len(xs))`).

### Operators and precedence (lowest to highest)

| Level | Operators | Notes |
|---|---|---|
| 1 | `:=` | `name := e`, `name.field := e` |
| 2 | `or` | left-assoc, short-circuit |
| 3 | `and` | left-assoc, short-circuit |
| 4 | `not` | prefix; binds looser than comparison: `not 1 = 1` is `not (1 = 1)` |
| 5 | `=` `<>` | structural equality, any type (both sides the same type) |
| 6 | `<` `<=` `>` `>=` | `Int`/`Flt` only |
| 7 | `..` | range; operands are arithmetic expressions |
| 8 | `+` `-` | left-assoc; `+` also concatenates `Str` |
| 9 | `*` `/` | left-assoc; integer `/` truncates; division by zero is a runtime error |
| 10 | unary `-` | |
| 11 | `[i]`, `.field`, `.method(...)` | postfix |

### Strings and comments

String literals use single quotes and accept exactly the escapes `\'`, `\\`,
`\n`, `\t`; any other backslash sequence is a parse error. Strings are stored
without their quotes and compared by content; `output` adds the quotes back.
Comments are `// line` and `/* block */`.

## Semantics

`docs/SEMANTICS.md` is the authoritative list of decisions, each pinned by
tests that run in both modes. In brief: integer arithmetic wraps; division
by zero, bad indices, missing keys and bad `substring`/`slice` bounds are
runtime errors; `and`/`or` short-circuit; arguments are evaluated in source
order and bound by name; `Int`/`Flt` never convert implicitly outside
operators; `Unit` cannot be bound, passed or stored; `if` without `else` is
`Unit`; closures capture only immutable bindings; structs are shared and
nominal; `cpy` does not deep-copy; `=` is structural; ordering is numeric
only; strings count characters; maps iterate in key order; aliases are
distinct names for method lookup only; the interpreter bounds call depth.

## Changelog

### 2026-09-04 — fix/review-2026-09

**Front end.** Every AST node carries a span and every error (parse errors
included) has a position; the parser rejects unknown string escapes and
out-of-range literals with a positioned message; `Range`, `Unit` and `Fn`
became nameable types; `output` and `len` became reserved words; the
unimplemented type forms (`0 to 100`, enum tuples, `Set of`), `return` and
`match` were removed from the grammar and AST. The type checker was rewritten
as a single pass that resolves names and infers types together, enforces
the rules in `docs/SEMANTICS.md` (named-argument checking, `Unit`
discipline, `if`-without-`else`, immutable captures, nominal structs, alias
chains and cycles, `self` implicit in methods) and accumulates one error per
failing statement instead of stopping at the first.

**Interpreter.** Runtime values are a real `Value` type instead of `Expr`
nodes; each scope runs in a `Frame` chained to its lexical parent, which
makes closures, recursion and the REPL's persistent state fall out of one
mechanism. Runtime errors are positioned; recursion is bounded by
`CALL_DEPTH_LIMIT`; struct values are shared `Rc`s with interior mutability.

**JIT.** Codegen was rebuilt around an explicit ownership invariant
(`Operand` owned/borrowed) so retain/release is decided by the consumer of a
value, not by pattern-matching on expression shapes; the per-function
context (`FnCtx`) was rewritten around it; variables live in slots keyed by
symbol index; closures and nested functions capture correctly at any depth
and block scoping matches the interpreter; runtime failures go through
`runtime_error` (flush, message, exit 1) instead of panicking across the FFI
boundary. The interpreter/JIT agreement script now fails on
any disagreement and can record expected outputs.

**Runtime.** Strings are stored without quotes with a `[refcount][len]`
header, so length is O(1) and comparison is by content; `len`, `substring`
and `split` count characters; `substring`/`slice` share one bounds check with
the interpreter; equality is structural for every type; maps became
`BTreeMap`s ordered by key value; struct fields are addressed by index through
interned type descriptors; the immortal literal pool and struct descriptors are
released after each run; output formatting (spacing, struct rendering) matches
the interpreter byte for byte, and a closed stdout pipe ends the program
quietly.

**LSP and editors.** Analysis runs on an isolated 64 MB thread with panics
turned into diagnostics; results are tagged with document version and open
generation so stale analyses are dropped and diagnostics arrive in order;
completion is typed (members filtered by the receiver's type and alias names);
hover, go-to-definition and document symbols were added on a thread-safe
index; the shell smoke script was replaced by `tests/lsp_tests.rs`, which
drives the server over an in-memory transport. The tree-sitter and TextMate
grammars dropped the removed syntax (`Set`, `return`, enum and range types)
and gained `Range`; the highlight query was reordered so the identifier
fallback comes first for every consumer; the Neovim plugin checks for 0.8
and reports a missing server or parser instead of failing silently.

**Tests, CI, repository.** `tests/interpreter_tests.rs`, `strings_tests.rs`,
`typecheck_tests.rs` and `jit_cli_tests.rs` pin the semantic decisions in both
backends; CI runs fmt, clippy `-D warnings`, the test suite, the corpus
agreement script, an interpreter-only build and valgrind; `Cargo.toml` gained
metadata, `rust-version`, `default-run` and a proper build-dependency split;
the generated parser is lint-clean; dead code, stale scripts and duplicated
helpers were removed.

### Earlier

- 2026-07-25 — Type checker refactor and LSP bug fixes.
- 2026-05-31 — Language server, tree-sitter grammar, VS Code and Neovim integration, `install.sh`.
- 2026-05-09/10 — Higher-order functions and closures in the JIT (`Fn` types, `LiftClosure`); reference-count fixes; immortal string pool; runtime split into `src/runtime/`; struct names preserved in `DataType`; Mandelbrot benchmarks against C, Go and Python.
- 2026-03-07 — Reference counting in the JIT runtime; interpreter robustness fixes.
- 2025-10-31 — Documentation reorganised; formal syntax reference added.
- 2025-10-15 — Interpreter optimisation; Mandelbrot examples; let-rebinding-in-loop fix.
- 2025-10-11 — Structs (definition, literals, field access and assignment, methods); semantic analysis and codegen split into modules.
- 2025-10-06 → 10-10 — Cranelift JIT: control flow, variables, strings and `output`, lists and maps, built-in methods, `len`.
- 2025-10-04 — Built-in string/list/map methods; method syntax with implicit `self` and UFCS; user methods on type aliases.
- 2025-08-04 — List and map indexing; `not`; `if` chains as typed expressions.
- 2025-07-28 — `Range` values; type aliases; better inference; REPL fixes.
- Earlier, undated — `let var` and `:=`; `cpy` parameters; `len()`; `else if`; negative literals; comments; list and map literals; else-less `if`.

## Known limitations

- No `for` loops, `break`/`continue`, `match`, `return`, or modules/imports;
  a program is one file. `while` has type `Unit`.
- Closures cannot capture `let var` bindings; copy into a `let` first.
- Method names cannot be reserved words such as `len`, `of`, `to`, `output`;
  statement-level forms (`if`, `while`, `let`, `output`, `len`, `Lambda`,
  blocks, definitions) must be parenthesised to appear as operands.
- Call targets are names only; no positional call syntax for named
  functions; calls through `Fn` values are positional and ignore the names.
- `output` prints strings quoted with no formatting control; no string
  interpolation; no exponent float literals; identifiers are ASCII.
- Collections have no mutation methods and no `+`; the only ways to make a
  list are literals, `slice`, `reverse`, `split`, `keys` and `values`.
  Strings cannot be indexed or ordered. Empty collection literals need a type
  annotation. Map keys cannot be `Flt`.
- Struct field assignment requires the binding to be `let var`, even though
  the struct itself is shared.
- The interpreter refuses calls deeper than 2000; the JIT has no depth limit
  and very deep recursion overflows the 64 MB stack.
- JIT runtime errors have no line/column. The JIT does not print a
  heap-typed final program value (a program ending in `[1, 2]` prints it
  under the interpreter only), and it cannot `output` an `Fn` value, which the
  interpreter prints as `<fn(Int): Int>`.
- In the REPL, `type` definitions do not survive to the next statement (a
  struct or alias defined on one line is unknown on the next); variables and
  functions do.
- The runtime is single-threaded (non-atomic refcounts, thread-local pools).
- `tower-lsp` is unmaintained; the server uses full-document sync, identifier
  completion is scope-blind (a shadowed name reports the first binding), and
  hover/definition answer from the last revision that parsed.

## Testing

- `tests/integration_tests.rs` — end-to-end programs and hand-built ASTs
  through the interpreter.
- `tests/interpreter_tests.rs` — frames, closures, argument order, and the
  runtime rules of `docs/SEMANTICS.md`.
- `tests/strings_tests.rs` — string and collection semantics, both backends.
- `tests/typecheck_tests.rs` — table-driven accept/reject cases for every
  checker rule, pinning error kind, message and exact span.
- `tests/jit_cli_tests.rs` — programs run through the built binary under
  both backends where exit status or exact stdout matters.
- `tests/lsp_tests.rs` — the language server over an in-memory LSP transport.
- `tests/*.lt` — the program corpus, run under both backends by
  `scripts/validate_compiler.sh`; a program whose name contains `error` must
  fail with the same status in both. **`tests/README.md` is the
  authoritative list of corpus programs**; do not duplicate it here.

Unit tests live next to the code they test in `src/**`.
