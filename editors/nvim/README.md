# Lift for Neovim

A self-contained drop-in plugin: filetype detection for `.lt`, the `lift-lsp`
language server (diagnostics, completion, hover, go-to-definition, document
symbols), and tree-sitter highlighting. It needs **no** `nvim-treesitter` and
**no** extra Lua config.

## Requirements

- **Neovim 0.8 or newer.** The plugin uses `vim.lsp.start` and
  `vim.treesitter.start`, both added in 0.8. On older versions it warns once
  and skips the language server and highlighting (filetype detection still
  works).
- `lift-lsp` on your `PATH` (see below).
- A C compiler, if you build the tree-sitter parser with `./install.sh --neovim`.

## Install

The easiest path is the repo's installer, which builds the tree-sitter parser
and symlinks this directory into your Neovim start-pack:

```bash
./install.sh --neovim          # from the repo root
```

That produces `parser/lift.so` and `queries/lift/highlights.scm` here, and links
this folder to
`${XDG_DATA_HOME:-~/.local/share}/nvim/site/pack/lift/start/lift`.

Make sure `lift-lsp` is on your `PATH` (`cargo install --path .` or
`./install.sh --bins`). If it is not found, the plugin says so once when you
open a `.lt` file.

### Manual / plugin-manager

Point your runtimepath at this directory. With **lazy.nvim**:

```lua
{ dir = "/path/to/lift-lang/editors/nvim", ft = "lift" }
```

You still need the parser built once (`./install.sh --neovim`, which fills in
`parser/lift.so` and `queries/lift/highlights.scm`).

## What the plugin does

`ftdetect/lift.lua` maps the `.lt` extension to the `lift` filetype.
`ftplugin/lift.lua` runs for each Lift buffer: it starts (or reuses) an LSP
client named `lift-lsp` with the root at the nearest `.git` directory (or the
current directory), and calls `vim.treesitter.start()` for highlighting,
reporting once if the parser is missing or built against another tree-sitter
ABI. The server's behaviour is documented in [`docs/LSP.md`](../../docs/LSP.md).

## nvim-treesitter fallback

If the prebuilt `parser/lift.so` doesn't match your Neovim's tree-sitter ABI,
register the grammar with nvim-treesitter instead and run `:TSInstall lift`:

```lua
local parsers = require("nvim-treesitter.parsers").get_parser_configs()
parsers.lift = {
  install_info = {
    url = "/path/to/lift-lang/tree-sitter-lift", -- or the GitHub URL + location
    files = { "src/parser.c" },
  },
  filetype = "lift",
}
```

Then copy `tree-sitter-lift/queries/highlights.scm` to
`queries/lift/highlights.scm` on your runtimepath (the installer already does
this here).

## Testing the server

The language server is tested without an editor: `cargo test --test lsp_tests`
from the repo root drives it over an in-memory LSP transport.
