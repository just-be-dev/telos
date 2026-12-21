-- Neovim 0.11+. Put the telos-lsp binary on PATH before starting the editor.
vim.filetype.add({ extension = { telos = "telos" } })
vim.lsp.config("telos", {
  cmd = { "telos-lsp" },
  filetypes = { "telos" },
  root_markers = { ".git" },
})
vim.lsp.enable("telos")
