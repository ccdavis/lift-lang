# The Lift language server (`lift-lsp`)

`lift-lsp` is a Language Server Protocol server for Lift. It lives in
`src/lsp/` behind the `lsp` Cargo feature (on by default) with its binary at
`src/bin/lift_lsp.rs`, speaks LSP over stdio, and is built on
[`tower-lsp`](https://github.com/ebkalderon/tower-lsp) 0.20. It reuses the
compiler's parser and semantic analyzer directly, so a diagnostic in the
editor is exactly the error `lift-lang` would print.

```bash
cargo build --bin lift-lsp        # target/debug/lift-lsp
cargo install --path .            # lift-lsp next to lift-lang in ~/.cargo/bin
cargo test --test lsp_tests       # end-to-end tests over an in-memory transport
```

## Capabilities

Declared in `Backend::initialize` (`src/lsp/backend.rs`):

| Capability | Provided as |
|---|---|
| Text synchronisation | `FULL`: each change carries the whole document |
| Diagnostics | `publishDiagnostics` after every revision, in version order |
| Completion | trigger character `.`; keywords, symbols, members |
| Hover | the definition under the cursor, as a ```lift code block |
| Go to definition | the identifier that introduced the name |
| Document symbols | a nested outline of definitions |

Not provided: references, rename, formatting, semantic tokens, workspace
symbols or multi-file awareness (each document is analysed on its own).

## How a document is analysed

1. **Parse.** `grammar::ProgramParser` parses the text. Every AST node
   carries a byte-range `Span`; parse errors carry the offending token's
   range (`CompileError::from_parse_error`).
2. **Prepare.** `Expr::prepare` runs the single-pass semantic analysis
   (name resolution and type checking), the same call the CLI makes. It
   returns every error it found, in source order, each with a span.
3. **Diagnostics.** Each `CompileError` becomes one LSP `Diagnostic` with
   severity `Error`, source `lift`, and message `Kind: text` (for example
   `Type check Error: type annotation mismatch for 'x': expected Int, got
   Str`). A parse failure yields a single diagnostic.
4. **Positions.** Lift spans are byte offsets; LSP positions are
   `(line, UTF-16 code unit)`. `src/lsp/conversions.rs` converts between
   them through a `ropey::Rope`, clamping offsets past the end of the text
   and positions past the end of a line, and snapping an offset inside a
   multi-byte character to that character's start.
5. **Snapshot.** Alongside the diagnostics, `analysis::analyze` builds a
   `Snapshot`: the completion items the symbol table implies, and an `Index`
   of definitions and references. The snapshot is produced whenever the text
   *parsed*, even if type checking then failed — a partially prepared symbol
   table still knows every symbol resolved before the first error, which is
   what completion wants.

### Isolation

`analyze_isolated` runs steps 1–5 on a dedicated thread with a 64 MB stack
(`ANALYSIS_STACK_SIZE`, the same size the CLI gives programs) and catches
panics. The serve task calls it through `tokio::task::spawn_blocking`, so the
event loop never blocks on analysis, a deeply nested expression that would
overflow the default 8 MB stack is analysed normally, and a panic anywhere in
the front end becomes an "internal error" diagnostic instead of killing the
server. `tests/lsp_tests.rs::a_deeply_nested_expression_does_not_kill_the_server`
pins this.

### Versions, generations and ordering

`Backend` keeps open documents in a `DashMap<Url, Document>`. A `Document`
holds the current text (`Rope`), its client-supplied `version`, a
`generation` number that changes each time the URI is opened, the last good
`snapshot` together with the text it was built from (`snapshot_rope`), a
`pending` revision, and an `analyzing` flag.

`did_open`/`did_change` store the new text and version immediately, then set
`pending`. If no analysis loop is running for the document the request
becomes one: it takes `pending`, analyses it off-task, and, when done,
applies the result only if the document is still open in the same
generation at the same version — otherwise a newer revision has superseded
it and the result is dropped. The loop repeats until nothing is pending. A
burst of edits is therefore analysed once, at its final state; at most one
analysis runs per document; and diagnostics are published in version order
without holding a lock across an `.await`. The generation guard exists
because clients restart at version 1 when a file is closed and reopened.
`did_close` removes the document and publishes an empty diagnostic list.

### Snapshot lag

The snapshot deliberately lags the text. A buffer in the middle of an edit
usually does not parse (`foo.` while reaching for a method), and re-deriving
symbols from unparseable text would leave nothing but built-ins. So a
revision that fails to parse keeps the previous snapshot, and completion,
hover and go-to-definition read that snapshot — with positions converted
against `snapshot_rope`, the text the snapshot's spans refer to — while the
completion *filter* reads the live text. Until a document has parsed once,
the snapshot is `Snapshot::builtins_only()`.

## The index (`src/lsp/index.rs`)

The symbol table cannot be kept by the server: it holds `Rc<str>` and is
neither `Send` nor `Sync`, while `tower-lsp` requires the backend to be
both. The `Index` is plain owned data built from the prepared AST:

- **Definitions** — `let`/`let var` bindings, parameters (including a
  method's implicit `self`), functions, methods (`Type.name`) and types —
  each with its name, kind, the type rendered in Lift syntax, the span of
  the identifier and the span of the whole definition.
- **References** — because `prepare` writes the resolved `(scope, slot)`
  into every `Variable`, `Call`, `MethodCall` and `Assign` node, a use maps
  to its definition through that index alone; no table lookup happens at
  request time. Type names are not slot-resolved by the front end, so
  references to types are matched by name, and the identifiers inside a type
  annotation are located by searching the text of the enclosing node.

Hover renders the definition the way it would be written: `let var n: Int`,
`cpy x: Int`, `function f(a: Int): Str`, `type P = struct(name: Str)`.
Go-to-definition jumps to the defining identifier and returns nothing for a
synthesised name (a method's `self`). Document symbols are nested by scope
(the `let`s inside a function body are children of the function) with kinds
`Variable`, `Function`, `Method`, `Struct` (a `struct(` type) or `Class` (an
alias), and `detail` set to the type text.

## Completion (`src/lsp/completion.rs`)

Completion never parses and never touches the symbol table on the request
path. When a snapshot is built, the table is projected into two prebuilt
lists — identifiers (keywords, every named symbol, the user's type names)
and members (built-in methods from `BuiltinMethod::ALL` plus user-defined
methods, each tagged with its owning type) — and a map from variable name to
the type names its methods are looked up under. A request reads up to 512
bytes before the cursor, determines the partial identifier being typed and
whether it follows a `.`, and filters one of the two lists by prefix.

Member completion looks at the receiver. If it is an identifier whose type
the snapshot knows, or a string, list or map literal, only the methods of
that type are offered: built-ins whose owner matches, and user methods
declared on the type or on any alias name it goes by. An unknown receiver (a
call result, a field, a chain) still gets every method. `1..` is recognised
as a range, not a member access.

Known limitation: identifier completion is scope-blind. The symbol table
lists symbols from every scope and receiver types are keyed by name alone, so
a shadowed name reports whichever binding the table lists first.

## Testing

- `tests/lsp_tests.rs` starts the real `Backend` through `LspService` and
  `Server` over an in-memory transport, exchanging the same
  `Content-Length`-framed JSON-RPC an editor would. The input side is
  scripted: each message is released only once the output contains what the
  previous one must have produced, because the server handles messages
  concurrently and drops its outgoing queue when the input ends. The tests
  cover an editing session (diagnostics for a broken and then fixed file,
  completion, hover, definition, document symbols), crash isolation on a
  pathological document, and version-ordered diagnostics. They need the
  `lsp` feature, which is on by default.
- Unit tests next to the code cover position conversion, the
  diagnostics of specific programs, completion contexts and filtering, the
  index, and the backend's version/generation/close bookkeeping.

There is no shell smoke script any more (`scripts/lsp_smoke.sh` was replaced
by the tests above). To poke the server by hand, run `target/debug/lift-lsp`
and write LSP messages to its stdin; it logs `lift-lsp initialized` to the
client after `initialized`.

## Editor wiring

- **VS Code** (`editors/vscode/`): `src/extension.ts` creates a
  `vscode-languageclient` `LanguageClient` for the `lift` language id that
  launches the executable named by the `lift.server.path` setting (default
  `lift-lsp`, resolved on `PATH`) with stdio transport, and shows an error
  message if it cannot be started. Highlighting comes from the TextMate
  grammar in `syntaxes/`. Build with `npm install && npm run compile`, or
  package and install with `./install.sh --vscode`.
- **Neovim** (`editors/nvim/`): `ftplugin/lift.lua` calls
  `vim.lsp.start({ name = "lift-lsp", cmd = { exepath("lift-lsp") }, root_dir
  = nearest .git or cwd })` for every Lift buffer (Neovim 0.8+) and warns once
  if the binary is not on `PATH`; highlighting comes from the tree-sitter
  grammar compiled by `./install.sh --neovim`.
- **Helix**: a `[language-server.lift-lsp]` entry with `command = "lift-lsp"`
  and a `[[language]]` entry for file type `lt`; see `INSTALL.md`.
- **Zed** and others: any client that can launch a stdio server works; point
  it at `lift-lsp`.

## Dependency note

`tower-lsp` 0.20 is no longer maintained upstream. It works, and the surface
used here is small (`LanguageServer`, `LspService`, `Server`, `Client`), so it
stays for now. Candidates if it has to go: `tower-lsp-server` (a maintained
fork, near drop-in), `async-lsp` (tower-based, actively developed) and
`lsp-server` (rust-analyzer's synchronous transport, which would replace the
Tokio runtime as well). See the note at the top of `src/lsp/mod.rs`.
