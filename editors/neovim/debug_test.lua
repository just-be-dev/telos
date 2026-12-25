-- Run from the repository root with telos on PATH: a session in a real Neovim, with the keys of the panel.
dofile("editors/neovim/telos.lua")
vim.cmd("filetype on")

local folder = vim.fn.tempname()
vim.fn.mkdir(folder, "p")
local file = folder .. "/shop.telos"
vim.fn.writefile({
  "effect Prices = Of(name: String) -> Int",
  "",
  "// A discount from 100 on.",
  "fn discount(cents: Int) -> Int {",
  "    cents > 100 ? { return cents - 10 }",
  "    cents",
  "}",
  "",
  "fn main() {",
  '    let cart = { owner: "Ada", lines: ["desk", "lamp"] }',
  "    mut sum = 0",
  "    for name in cart.lines { sum = discount(sum + Prices.Of(name)) }",
  "    sum",
  "}",
}, file)

local answers, asked, told = {}, {}, {}
vim.ui.input = function(options, use)
  asked[#asked + 1] = options.prompt
  use(table.remove(answers, 1))
end
vim.notify = function(text) told[#told + 1] = text end

local here = vim.api.nvim_create_namespace("telos.here")
local program = vim.api.nvim_get_current_win()
local function panel() return table.concat(vim.api.nvim_buf_get_lines(0, 0, -1, false), "\n") end
local function press(keys) vim.api.nvim_feedkeys(vim.keycode(keys), "xt", false) end

---Wait until the run stands at `line` and the panel shows `text`.
local function at(line, text)
  local ok = vim.wait(5000, function()
    local buf = vim.api.nvim_win_get_buf(program)
    local mark = vim.api.nvim_buf_get_extmarks(buf, here, 0, -1, {})[1]
    return mark and mark[2] + 1 == line and panel():find(text, 1, true) ~= nil
  end, 10)
  assert(ok, ("expected line %d with %s, but the panel says\n%s"):format(line, text, panel()))
end

vim.cmd("edit " .. vim.fn.fnameescape(file))
assert(vim.fn.maparg("<F5>", "n") ~= "", "F5 in a Telos file")

-- Line 4 has nothing to run, so the breakpoint moves to 5. A wrong answer is asked for again.
vim.api.nvim_win_set_cursor(0, { 4, 0 })
vim.cmd("TelosBreak")
answers = { '"x"', "80", "50" }
vim.cmd("TelosDebug")
at(5, "cents = 80")
assert(told[1]:find("Expected Int", 1, true), vim.inspect(told))
assert(vim.deep_equal(asked, { 'Prices.Of("desk") = ', 'Prices.Of("desk") = ' }), vim.inspect(asked))
press("c")
at(5, "cents = 130")

-- Back, without being asked again.
press("N")
at(12, "sum = 80")
press("C")
at(5, "cents = 80")
answers = { "why cents" }
press("e")
at(12, "came with this call")
assert(#asked == 4, vim.inspect(asked))

-- A value opens, and a call shows its own.
at(12, "▸ cart = ")
vim.fn.search("cart =")
press("<CR>")
at(12, 'owner = "Ada"')
press("c")
at(5, "Values\n  cents = 80")
vim.fn.search("  main")
press("<CR>")
at(12, "sum = 0")

-- To the end, and out.
press("c")
at(5, "cents = 130")
press("c")
at(13, "returns 120")
press("c")
assert(vim.wait(5000, function() return panel():find("The run is over", 1, true) end, 10), panel())
told = {}
press("e")
press("p")
local over = "The run is over. r starts it again."
assert(vim.deep_equal(told, { over, over }), vim.inspect(told))
press("q")
assert(#vim.api.nvim_list_wins() == 1 and #vim.api.nvim_buf_get_extmarks(0, here, 0, -1, {}) == 0, "the panel stays")

-- What can't start says why.
vim.g.telos_command = "no-such-telos"
vim.cmd("TelosDebug")
assert(told[#told]:find("isn't there", 1, true), told[#told])
print("Telos Neovim debugging passed")
vim.cmd("qall!")
