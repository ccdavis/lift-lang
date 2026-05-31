# Lift for VS Code

Language support for [Lift](../../README.md): syntax highlighting, live
diagnostics (syntax + type errors), and completion.

## How it works

- **Highlighting** comes from a TextMate grammar (`syntaxes/lift.tmLanguage.json`)
  plus LSP-provided information. (VS Code does not consume tree-sitter grammars
  for classic highlighting; the `tree-sitter-lift` grammar in this repo serves
  Neovim/Helix/Zed and other tree-sitter editors.)
- **Diagnostics & completion** come from the `lift-lsp` language server, which
  reuses the Lift compiler's parser and semantic analyzer.

## Setup

1. Build the language server from the repo root:

   ```bash
   cargo build --features lsp --bin lift-lsp
   ```

2. Make it discoverable, either by putting it on your `PATH`, or by setting
   `lift.server.path` to the built binary, e.g.
   `"<repo>/target/debug/lift-lsp"`.

3. Build the extension and launch the Extension Development Host:

   ```bash
   cd editors/vscode
   npm install
   npm run compile
   ```

   Then press <kbd>F5</kbd> in VS Code (with this folder open) and open a `.lt`
   file in the new window.

## Settings

| Setting             | Default    | Description                              |
| ------------------- | ---------- | ---------------------------------------- |
| `lift.server.path`  | `lift-lsp` | Path to the `lift-lsp` executable.       |
| `lift.trace.server` | `off`      | Trace LSP traffic (`messages`/`verbose`). |
