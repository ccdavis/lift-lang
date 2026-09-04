-- Per-buffer setup for Lift files, loaded automatically once this plugin is on
-- the runtimepath. Attaches the language server (diagnostics, completion,
-- hover, go-to-definition, document symbols) and turns on tree-sitter
-- highlighting.
--
-- Requires Neovim 0.8 or newer: `vim.lsp.start` and `vim.treesitter.start`
-- both arrived in 0.8 (see README.md).

local notify = vim.notify_once or vim.notify

-- 1. Language server. `lift-lsp` is expected on PATH (see the repo install.sh
--    or `cargo install --path .`). vim.lsp.start de-duplicates by name+root,
--    so re-entering a Lift buffer reuses the existing client.
if vim.fn.has("nvim-0.8") == 1 then
  local server = vim.fn.exepath("lift-lsp")
  if server ~= "" then
    local root = (vim.fs and vim.fs.root and vim.fs.root(0, { ".git" })) or vim.fn.getcwd()
    vim.lsp.start({
      name = "lift-lsp",
      cmd = { server },
      root_dir = root,
    })
  else
    notify(
      "lift.nvim: `lift-lsp` not found on PATH. Run the repo's ./install.sh "
        .. "or `cargo install --path .`.",
      vim.log.levels.WARN
    )
  end
else
  notify(
    "lift.nvim: the language server needs Neovim 0.8 or newer (vim.lsp.start); "
      .. "skipping it.",
    vim.log.levels.WARN
  )
end

-- 2. Tree-sitter highlighting. This fails when the `lift` parser is missing
--    (e.g. `./install.sh --neovim` was skipped) or was built against another
--    tree-sitter ABI; say so once rather than leave the buffer unhighlighted
--    without a word.
if vim.treesitter and vim.treesitter.start then
  local ok, err = pcall(vim.treesitter.start)
  if not ok then
    notify(
      "lift.nvim: tree-sitter highlighting is off: " .. tostring(err)
        .. "\nRun ./install.sh --neovim to build the parser (see editors/nvim/README.md).",
      vim.log.levels.WARN
    )
  end
else
  notify(
    "lift.nvim: tree-sitter highlighting needs Neovim 0.8 or newer (vim.treesitter.start).",
    vim.log.levels.WARN
  )
end
