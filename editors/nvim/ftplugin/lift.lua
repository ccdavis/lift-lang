-- Per-buffer setup for Lift files, loaded automatically once this plugin is on
-- the runtimepath. Attaches the language server (diagnostics + completion) and
-- turns on tree-sitter highlighting.

-- 1. Language server. `lift-lsp` is expected on PATH (see the repo install.sh
--    or `cargo install --path .`). vim.lsp.start de-duplicates by name+root,
--    so re-entering a Lift buffer reuses the existing client.
local server = vim.fn.exepath("lift-lsp")
if server ~= "" then
  local root = (vim.fs.root and vim.fs.root(0, { ".git" })) or vim.fn.getcwd()
  vim.lsp.start({
    name = "lift-lsp",
    cmd = { server },
    root_dir = root,
  })
else
  vim.notify_once(
    "lift.nvim: `lift-lsp` not found on PATH. Run the repo's ./install.sh "
      .. "or `cargo install --path .`.",
    vim.log.levels.WARN
  )
end

-- 2. Tree-sitter highlighting. No-op (pcall) if the `lift` parser isn't present,
--    e.g. the user skipped `./install.sh --neovim`.
pcall(vim.treesitter.start)
