# Installing Lift

This installs two binaries and (optionally) editor integration:

- **`lift-lang`** — the interpreter / JIT runner and REPL.
- **`lift-lsp`** — the language server (diagnostics + completion) for any
  LSP-capable editor.

## Prerequisites

- **Rust** (`cargo`) — https://rustup.rs. Required.
- **A C compiler** (`cc`/`gcc`/`clang`) — only for the Neovim tree-sitter parser.
- **Node.js** (`npm`/`npx`) — only for building the VS Code extension.

## Quickstart

```bash
git clone <repo-url> lift-lang
cd lift-lang
./install.sh
```

`./install.sh` installs the binaries and auto-detects/sets up VS Code and
Neovim, skipping any whose tooling is missing. Run targeted steps with
`--bins`, `--vscode`, or `--neovim` (see `./install.sh --help`).

Make sure Cargo's bin dir is on your `PATH`:

```bash
export PATH="$HOME/.cargo/bin:$PATH"   # add to your shell rc
```

## Binaries only

```bash
cargo install --path .        # installs lift-lang AND lift-lsp
```

The language server is a default feature, so both binaries are built. For an
interpreter/JIT-only build, use `cargo build --no-default-features`.

```bash
lift-lang tests/test_else_if.lt          # run a program
lift-lang --compile tests/test_else_if.lt # JIT
lift-lang                                 # REPL
```

## VS Code

```bash
./install.sh --vscode
```

This builds the extension, packages a `.vsix`, and installs it via the `code`
CLI. Reload VS Code and open a `.lt` file — you'll get highlighting, error
squiggles, and completion. The server is found via the `lift.server.path`
setting (default `lift-lsp`, resolved on `PATH`).

If you don't have the `code` CLI, the script prints the `.vsix` path; install it
from VS Code's Extensions view (⋯ → "Install from VSIX…").

## Neovim

```bash
./install.sh --neovim
```

This compiles `tree-sitter-lift` into `editors/nvim/parser/lift.so`, copies the
highlight queries, and symlinks the drop-in plugin into
`~/.local/share/nvim/site/pack/lift/start/lift`. Open a `.lt` file — the plugin
detects the filetype, starts `lift-lsp`, and enables tree-sitter highlighting.
No `nvim-treesitter` or extra Lua required.

Use `--neovim --no-link` to build the parser without touching your nvim
directory; it prints the `runtimepath` line to add yourself. See
[`editors/nvim/README.md`](editors/nvim/README.md) for plugin-manager setup and
an `nvim-treesitter` fallback (if the prebuilt parser's ABI doesn't match your
Neovim).

## Helix

Helix isn't auto-configured. Add to `~/.config/helix/languages.toml`:

```toml
[language-server.lift-lsp]
command = "lift-lsp"

[[language]]
name = "lift"
scope = "source.lift"
file-types = ["lt"]
comment-tokens = ["//"]
language-servers = ["lift-lsp"]

[[grammar]]
name = "lift"
source = { path = "/absolute/path/to/lift-lang/tree-sitter-lift" }
```

Then build the grammar and install the queries:

```bash
hx --grammar build
mkdir -p ~/.config/helix/runtime/queries/lift
cp tree-sitter-lift/queries/highlights.scm ~/.config/helix/runtime/queries/lift/
```

## Zed

Zed support is not packaged yet. Zed consumes the same `tree-sitter-lift`
grammar and the `lift-lsp` binary; wrap them in a Zed extension following
https://zed.dev/docs/extensions/languages.

## Uninstall

```bash
cargo uninstall lift-lang                       # removes both binaries
code --uninstall-extension lift-lang.lift-lang  # VS Code
rm ~/.local/share/nvim/site/pack/lift/start/lift # Neovim symlink
```
