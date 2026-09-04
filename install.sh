#!/usr/bin/env bash
#
# Install Lift: the `lift-lang` + `lift-lsp` binaries, and editor support for
# VS Code and Neovim. Each step is independent and idempotent (safe to re-run).
#
#   ./install.sh                 # binaries + auto-detected editors
#   ./install.sh --bins          # just the cargo binaries
#   ./install.sh --vscode        # just the VS Code extension
#   ./install.sh --neovim        # just the Neovim plugin
#   ./install.sh --neovim --no-link   # build the nvim parser but don't symlink
#   ./install.sh --help
#
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$REPO_ROOT"

DO_BINS=0 DO_VSCODE=0 DO_NEOVIM=0 NO_LINK=0 EXPLICIT=0

usage() {
  cat <<'EOF'
Install Lift: the lift-lang + lift-lsp binaries, and editor support.

  ./install.sh                    binaries + auto-detected editors (default)
  ./install.sh --bins             just the cargo binaries
  ./install.sh --vscode           just the VS Code extension
  ./install.sh --neovim           just the Neovim plugin
  ./install.sh --neovim --no-link build the nvim parser but don't symlink it
  ./install.sh --help
EOF
  exit "${1:-0}"
}

while [ $# -gt 0 ]; do
  case "$1" in
    --bins)    DO_BINS=1; EXPLICIT=1 ;;
    --vscode)  DO_VSCODE=1; EXPLICIT=1 ;;
    --neovim)  DO_NEOVIM=1; EXPLICIT=1 ;;
    --all)     DO_BINS=1; DO_VSCODE=1; DO_NEOVIM=1; EXPLICIT=1 ;;
    --no-link) NO_LINK=1 ;;
    -h|--help) usage 0 ;;
    *) echo "unknown option: $1" >&2; usage 1 ;;
  esac
  shift
done

# No explicit target → do everything, auto-skipping editors whose tooling is
# absent.
if [ "$EXPLICIT" -eq 0 ]; then
  DO_BINS=1; DO_VSCODE=1; DO_NEOVIM=1
fi

info() { printf '\033[1;34m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33mwarning:\033[0m %s\n' "$*" >&2; }
have() { command -v "$1" >/dev/null 2>&1; }

# ---------------------------------------------------------------------------
install_bins() {
  info "Installing binaries (lift-lang, lift-lsp) via cargo install…"
  if ! have cargo; then
    # Return 0, not 1: under `set -e` a non-zero return here would abort the
    # whole script and skip the editor steps, which are independent of cargo.
    warn "cargo not found — install Rust from https://rustup.rs and re-run. Skipping binaries."
    return 0
  fi
  # `lsp` is a default feature, so this installs both binaries to ~/.cargo/bin.
  cargo install --path . --locked
  case ":$PATH:" in
    *":$HOME/.cargo/bin:"*) ;;
    *) warn "\$HOME/.cargo/bin is not on your PATH — add it so lift-lang/lift-lsp are found." ;;
  esac
}

# ---------------------------------------------------------------------------
install_vscode() {
  info "Building and installing the VS Code extension…"
  if ! have npm || ! have npx; then
    warn "npm/npx not found — skipping VS Code. (Install Node.js to enable.)"
    return 0
  fi
  (
    cd editors/vscode
    [ -d node_modules ] || npm install
    npm run compile
    npx vsce package --skip-license --allow-missing-repository -o lift-lang.vsix
    if have code; then
      code --install-extension lift-lang.vsix --force
      info "VS Code extension installed. Reload VS Code and open a .lt file."
    else
      warn "the 'code' CLI was not found. Install the packaged extension manually:"
      warn "  code --install-extension $REPO_ROOT/editors/vscode/lift-lang.vsix"
    fi
  )
}

# ---------------------------------------------------------------------------
install_neovim() {
  info "Building the Neovim plugin (tree-sitter parser + queries)…"
  local nvim_dir="$REPO_ROOT/editors/nvim"
  local cc="${CC:-cc}"
  if ! have "$cc"; then
    warn "no C compiler ('$cc') — skipping Neovim parser build."
    return 0
  fi
  mkdir -p "$nvim_dir/parser" "$nvim_dir/queries/lift"
  "$cc" -O2 -fPIC -shared \
    -I "$REPO_ROOT/tree-sitter-lift/src" \
    "$REPO_ROOT/tree-sitter-lift/src/parser.c" \
    -o "$nvim_dir/parser/lift.so"
  cp "$REPO_ROOT/tree-sitter-lift/queries/highlights.scm" \
     "$nvim_dir/queries/lift/highlights.scm"
  info "Built $nvim_dir/parser/lift.so"

  if [ "$NO_LINK" -eq 1 ]; then
    info "Skipping symlink (--no-link). Add this to your Neovim config:"
    info "  vim.opt.runtimepath:append('$nvim_dir')"
    return 0
  fi

  local pack="${XDG_DATA_HOME:-$HOME/.local/share}/nvim/site/pack/lift/start"
  mkdir -p "$pack"
  ln -sfn "$nvim_dir" "$pack/lift"
  info "Linked the plugin into $pack/lift — open a .lt file in Neovim."
}

# ---------------------------------------------------------------------------
# Each step is independent: a failure in one is reported and the rest still run.
STATUS=0
if [ "$DO_BINS" -eq 1 ];   then install_bins   || { warn "binaries step failed";  STATUS=1; }; fi
if [ "$DO_VSCODE" -eq 1 ]; then install_vscode || { warn "VS Code step failed";   STATUS=1; }; fi
if [ "$DO_NEOVIM" -eq 1 ]; then install_neovim || { warn "Neovim step failed";    STATUS=1; }; fi
info "Done."
exit "$STATUS"
