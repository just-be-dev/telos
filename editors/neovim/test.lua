-- Run from the repository root with telos-lsp on PATH.
dofile("editors/neovim/telos.lua")
vim.cmd("filetype on")
vim.cmd("edit " .. vim.fn.fnameescape(vim.fn.tempname() .. ".telos"))
local buf = vim.api.nvim_get_current_buf()
assert(vim.bo[buf].filetype == "telos", "file type detection")
vim.api.nvim_buf_set_lines(buf, 0, -1, false, { "fn main() { missing }" })

local function wait(test, message)
  assert(vim.wait(5000, test, 20), message)
end
wait(function()
  local d = vim.diagnostic.get(buf)[1]
  return d and d.code == "unknown-name" and d.col == 12
end, "expected unknown-name diagnostic")

vim.api.nvim_buf_set_lines(buf, 0, -1, false, {
  "effect Die = | Roll -> Int",
  "fn roll() { Die.Roll }",
  "fn main() { roll() }",
})
wait(function() return #vim.diagnostic.get(buf) == 0 end, "stale diagnostics after edit")

local client = assert(vim.lsp.get_clients({ bufnr = buf, name = "telos" })[1])
local function request(method)
  local response = assert(client:request_sync("textDocument/" .. method, {
    textDocument = { uri = vim.uri_from_bufnr(buf) },
    position = { line = 2, character = 13 },
  }, 3000, buf))
  return assert(response.result, vim.inspect(response.err))
end
assert(request("hover").contents.value == "roll: fn() -> Int requires { Die }")
local location = request("definition")
assert(location.uri == vim.uri_from_bufnr(buf))
assert(location.range.start.line == 1 and location.range.start.character == 3)
client:stop()
wait(function() return client:is_stopped() end, "server shutdown")
print("Telos Neovim check passed")
