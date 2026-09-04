# Lift for VS Code

Language support for [Lift](../../README.md): syntax highlighting, live
diagnostics (syntax, name and type errors), completion, hover,
go-to-definition and the document outline.

## How it works

- **Highlighting** comes from a TextMate grammar (`syntaxes/lift.tmLanguage.json`).
  (VS Code does not consume tree-sitter grammars for classic highlighting;
  the `tree-sitter-lift` grammar in this repo serves Neovim/Helix/Zed and
  other tree-sitter editors.)
- **Everything else** comes from the `lift-lsp` language server, which the
  extension starts over stdio (`src/extension.ts`, using
  `vscode-languageclient`). The server reuses the Lift compiler's parser and
  semantic analyzer, so what it underlines is exactly what `lift-lang` would
  reject. How it works internally is described in
  [`docs/LSP.md`](../../docs/LSP.md).

## Setup

The repo's installer builds, packages and installs the extension:

```bash
./install.sh --vscode      # from the repo root
```

To develop the extension instead:

1. Build the language server from the repo root (the `lsp` feature is on by
   default):

   ```bash
   cargo build --bin lift-lsp
   ```

2. Make it discoverable, either by putting it on your `PATH`
   (`cargo install --path .`), or by setting `lift.server.path` to the built
   binary, e.g. `"<repo>/target/debug/lift-lsp"`.

3. Build the extension and launch the Extension Development Host:

   ```bash
   cd editors/vscode
   npm install
   npm run compile
   ```

   Then press <kbd>F5</kbd> in VS Code (with this folder open) and open a `.lt`
   file in the new window.

If the server cannot be started, the extension shows an error message naming
the path it tried.

## Settings

| Setting             | Default    | Description                              |
| ------------------- | ---------- | ---------------------------------------- |
| `lift.server.path`  | `lift-lsp` | Path to the `lift-lsp` executable.       |
| `lift.trace.server` | `off`      | Trace LSP traffic (`messages`/`verbose`). |

## Testing the server

The server itself is tested without an editor:

```bash
cargo test --test lsp_tests     # from the repo root
```
