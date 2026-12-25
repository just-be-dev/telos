-- Neovim 0.11+. Put the telos-lsp binary on PATH before starting the editor.
vim.filetype.add({ extension = { telos = "telos" } })
vim.lsp.config("telos", {
  cmd = { "telos-lsp" },
  filetypes = { "telos" },
  root_markers = { ".git" },
})
vim.lsp.enable("telos")

-- Debugging, with the telos command on PATH and no plugin: :TelosBreak sets a breakpoint and :TelosDebug starts
-- (docs/debugging.md). F9 and F5 do the same in a Telos file, unless you use them already.
local folder = vim.fs.dirname(debug.getinfo(1, "S").source:sub(2))
local debugger
local function telos_debug()
  debugger = debugger or dofile(folder .. "/debug.lua")
  return debugger
end
vim.api.nvim_create_user_command("TelosBreak", function() telos_debug().toggle() end, { desc = "Set or remove a breakpoint" })
vim.api.nvim_create_user_command("TelosDebug", function(o) telos_debug().command(o.args) end, {
  nargs = "?",
  complete = "file",
  desc = "Debug this Telos file, or a run that the devtools saved",
})
vim.api.nvim_create_autocmd("FileType", {
  pattern = "telos",
  callback = function(event)
    for key, command in pairs({ ["<F9>"] = "TelosBreak", ["<F5>"] = "TelosDebug" }) do
      if vim.fn.maparg(key, "n") == "" then vim.keymap.set("n", key, "<Cmd>" .. command .. "<CR>", { buffer = event.buf }) end
    end
  end,
})

-- With nvim-dap (https://github.com/mfussenegger/nvim-dap), its own commands work for Telos too.
local found, dap = pcall(require, "dap")
if found then
  dap.adapters.telos = { type = "executable", command = "telos", args = { "debug", "--dap" } }
  dap.configurations.telos = {
    { type = "telos", request = "launch", name = "This Telos file", program = "${file}" },
  }
end
