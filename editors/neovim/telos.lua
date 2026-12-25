-- Neovim 0.11+. Put the telos-lsp binary on PATH before starting the editor.
vim.filetype.add({ extension = { telos = "telos" } })
vim.lsp.config("telos", {
  cmd = { "telos-lsp" },
  filetypes = { "telos" },
  root_markers = { ".git" },
})
vim.lsp.enable("telos")

-- Debugging, with nvim-dap (https://github.com/mfussenegger/nvim-dap) if you have it, and the telos command on PATH.
-- docs/debugging.md says what else a configuration can hold.
local found, dap = pcall(require, "dap")
if found then
  dap.adapters.telos = { type = "executable", command = "telos", args = { "debug", "--dap" } }
  dap.configurations.telos = {
    { type = "telos", request = "launch", name = "This Telos file", program = "${file}" },
  }
end
