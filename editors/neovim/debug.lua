-- The debugger in Neovim: `telos debug --dap` does the work (docs/debugging.md), and this shows it in a window beside
-- the program. It needs no plugin. telos.lua loads it for :TelosDebug and :TelosBreak.
local M = {}

local api = vim.api
local marks = api.nvim_create_namespace("telos.breakpoints")
local here = api.nvim_create_namespace("telos.here")
local paint = api.nvim_create_namespace("telos.panel")

api.nvim_set_hl(0, "TelosBreak", { link = "DiagnosticError", default = true })
api.nvim_set_hl(0, "TelosArrow", { link = "DiagnosticWarn", default = true })
api.nvim_set_hl(0, "TelosHere", { link = "Visual", default = true })

local KEYS = {
  "n next  s into  o out  c go on",
  "N back  C back to a breakpoint  Enter opens",
  "e ask  a answer  p pause  r again  q quit",
}

---The session that runs now. There is one at a time.
local session

local function tell(text, level)
  vim.notify(text, level or vim.log.levels.INFO, { title = "Telos" })
end

local OVER = "The run is over. r starts it again."

-- Breakpoints --------------------------------------------------------------------------------------------------------

---The lines with a breakpoint in a buffer. They move with the text.
local function breakpoints(buf)
  local lines = {}
  for _, m in ipairs(api.nvim_buf_get_extmarks(buf, marks, 0, -1, {})) do
    lines[#lines + 1] = m[2] + 1
  end
  return lines
end

local function mark(buf, line)
  api.nvim_buf_set_extmark(buf, marks, line - 1, 0, { sign_text = "●", sign_hl_group = "TelosBreak", priority = 30 })
end

---Set the breakpoint of the line under the cursor, or take it away.
function M.toggle()
  local buf, line = api.nvim_get_current_buf(), api.nvim_win_get_cursor(0)[1]
  local there = api.nvim_buf_get_extmarks(buf, marks, { line - 1, 0 }, { line - 1, -1 }, {})
  if #there > 0 then
    for _, m in ipairs(there) do api.nvim_buf_del_extmark(buf, marks, m[1]) end
  else
    mark(buf, line)
  end
  if session and session.ready then session:send_breakpoints(buf) end
end

-- The session --------------------------------------------------------------------------------------------------------

local Session = {}
Session.__index = Session

function Session:request(command, arguments, answered)
  if self.over then return end
  self.seq = self.seq + 1
  self.waiting[self.seq] = answered or function() end
  local text = vim.json.encode({
    seq = self.seq,
    type = "request",
    command = command,
    arguments = arguments or vim.empty_dict(),
  })
  self.process:write(("Content-Length: %d\r\n\r\n%s"):format(#text, text))
end

---Take the messages out of what has come so far.
function Session:read(chunk)
  self.input = self.input .. chunk
  while true do
    local _, stop, length = self.input:find("^Content%-Length: (%d+)\r\n\r\n")
    if not stop or #self.input < stop + tonumber(length) then return end
    local message = vim.json.decode(self.input:sub(stop + 1, stop + length), { luanil = { object = true } })
    self.input = self.input:sub(stop + length + 1)
    self.heard = true
    if message.type == "response" then
      local answered = self.waiting[message.request_seq]
      self.waiting[message.request_seq] = nil
      if answered then answered(message.success, message.body or {}, message.message) end
    elseif message.type == "event" then
      local handle = Session["on_" .. message.event]
      if handle then handle(self, message.body or {}) end
    end
  end
end

function Session:say(text)
  for line in vim.gsplit(vim.trim(text), "\n") do self.said[#self.said + 1] = line end
end

function Session:send_breakpoints(buf, done)
  local name = api.nvim_buf_get_name(buf)
  local lines, wanted = breakpoints(buf), {}
  for i, line in ipairs(lines) do wanted[i] = { line = line } end
  local source = self.numbers[buf] and { sourceReference = self.numbers[buf] } or { path = name }
  self:request("setBreakpoints", { source = source, breakpoints = wanted }, function(ok, body)
    if ok and self.numbers[buf] == nil and vim.bo[buf].modified then
      self:say(vim.fs.basename(name) .. " has changes that aren't saved. The run doesn't have them.")
    end
    -- One on a line where nothing runs moves to the next that does.
    if ok and not vim.bo[buf].modified then
      api.nvim_buf_clear_namespace(buf, marks, 0, -1)
      local seen = {}
      for i, b in ipairs(body.breakpoints or {}) do
        local line = b.verified and b.line or lines[i]
        if not seen[line] and line <= api.nvim_buf_line_count(buf) then mark(buf, line) end
        seen[line] = true
      end
    end
    if done then done() end
  end)
end

function Session:on_initialized()
  local bufs = vim.tbl_filter(function(buf)
    return api.nvim_buf_is_loaded(buf) and api.nvim_buf_get_name(buf) ~= "" and #breakpoints(buf) > 0
  end, api.nvim_list_bufs())
  local left = #bufs
  local function begin()
    self.ready = true
    self:request("configurationDone")
  end
  if left == 0 then return begin() end
  for _, buf in ipairs(bufs) do
    self:send_breakpoints(buf, function()
      left = left - 1
      if left == 0 then begin() end
    end)
  end
end

function Session:on_output(body)
  -- The panel has the key for it.
  if vim.startswith(body.output, "Type the answer here") then return end
  self:say(body.output)
  self:draw()
end

local REASONS = { breakpoint = "At a breakpoint", step = "After a step", pause = "Paused" }

function Session:on_stopped(body)
  self.running = false
  self.status = body.description or REASONS[body.reason] or body.reason
  if body.text then self.status = self.status .. ": " .. body.text end
  self.question = nil
  self.thread = body.threadId
  self:look()
end

function Session:on_continued()
  self.running = true
  self.question = nil
end

---Ask for the calls, the tasks and the values where the run stands.
function Session:look()
  self.opened = {}
  self:request("threads", nil, function(_, body) self.threads = body.threads or {} end)
  self:request("stackTrace", { threadId = self.thread }, function(ok, body)
    self.frames = ok and body.stackFrames or {}
    self:choose(1)
  end)
end

---Look at one of the calls.
function Session:choose(i)
  self.frame = i
  local frame = self.frames[i]
  self.scopes = {}
  if not frame then return self:looked() end
  self:show(frame)
  self:request("scopes", { frameId = frame.id }, function(_, body)
    local scopes = body.scopes or {}
    if #scopes == 0 then return self:looked() end
    for _, scope in ipairs(scopes) do
      self:request("variables", { variablesReference = scope.variablesReference }, function(_, inside)
        self.scopes[scope.name] = inside.variables or {}
        if scope == scopes[#scopes] then self:looked() end
      end)
    end
  end)
end

---All of the stop is there to see, so what the run asks can be asked now.
function Session:looked()
  self:draw()
  if self.question and not self.asked then self:ask() end
end

---The buffer that has a source, opened if it isn't yet.
function Session:buffer(source, use)
  if source.path then return use(vim.fn.bufadd(source.path)) end
  local number = source.sourceReference
  if self.sources[number] then return use(self.sources[number]) end
  self:request("source", { source = source, sourceReference = number }, function(ok, body)
    if not ok then return end
    local buf = api.nvim_create_buf(false, true)
    api.nvim_buf_set_lines(buf, 0, -1, false, vim.split(body.content, "\n"))
    api.nvim_buf_set_name(buf, ("telos://%d/%s"):format(buf, source.name))
    vim.bo[buf].modifiable = false
    vim.bo[buf].filetype = "telos"
    self.sources[number], self.numbers[buf] = buf, number
    use(buf)
  end)
end

---Go to where a call stands, in the window of the program.
function Session:show(frame)
  self:clear()
  if not frame.source then return end
  self:buffer(frame.source, function(buf)
    vim.fn.bufload(buf)
    vim.bo[buf].buflisted = true
    if not api.nvim_win_is_valid(self.window) then
      self.window = api.nvim_open_win(buf, false, { split = "left", win = self.panel_window })
    end
    if api.nvim_win_get_buf(self.window) ~= buf then api.nvim_win_set_buf(self.window, buf) end
    local line = math.min(frame.line, api.nvim_buf_line_count(buf))
    self.shown = buf
    api.nvim_buf_set_extmark(buf, here, line - 1, 0, {
      sign_text = "▶",
      sign_hl_group = "TelosArrow",
      line_hl_group = "TelosHere",
      priority = 40,
    })
    api.nvim_win_set_cursor(self.window, { line, math.max(frame.column - 1, 0) })
    api.nvim_win_call(self.window, function() vim.cmd("normal! zv") end)
  end)
end

function Session:clear()
  if self.shown and api.nvim_buf_is_valid(self.shown) then api.nvim_buf_clear_namespace(self.shown, here, 0, -1) end
end

function Session:move(command)
  if self.over then return tell(OVER) end
  if self.running then return tell("The run goes on. p pauses it.") end
  if self.question and command ~= "stepBack" and command ~= "reverseContinue" then return self:ask() end
  self.running = true
  self:request(command, { threadId = self.thread }, function(ok, _, why)
    if ok then return end
    self.running = false
    tell(why or command, vim.log.levels.WARN)
  end)
end

-- What the run asks its host.
function Session:on_telosAsks(body)
  self.question, self.asked = body.question, false
end

function Session:ask(again)
  local question = self.question
  if not question then return tell("The run asks nothing now.") end
  self.asked = true
  vim.schedule(function()
    vim.cmd("redraw")
    vim.ui.input({ prompt = question .. " = ", default = again }, function(answer)
      if not answer or answer == "" or self.question ~= question then return end
      self:request("telosAnswer", { answer = answer }, function(ok, _, why)
        if ok then return end
        tell(why, vim.log.levels.WARN)
        self:ask(answer)
      end)
    end)
  end)
end

---A value, or one of the words that look at the run, such as `why sum`.
function Session:evaluate(text)
  local frame = self.frames[self.frame]
  local arguments = { expression = text, context = "repl", frameId = frame and frame.id }
  self:say("> " .. text)
  self:request("evaluate", arguments, function(ok, body, why)
    self:say(ok and body.result or why)
    self:draw()
  end)
end

function Session:on_terminated()
  self:clear()
  self.ended = true
  self.status = "The run is over"
  self.frames, self.scopes, self.threads, self.question = {}, {}, {}, nil
  self:draw()
  self:request("disconnect")
  self.over = true
end

function Session:close()
  if session == self then session = nil end
  self:clear()
  if not self.over then
    self:request("disconnect")
    self.over = true
  end
  self.process:write(nil)
  if self.panel and api.nvim_buf_is_valid(self.panel) then api.nvim_buf_delete(self.panel, { force = true }) end
end

-- The panel ----------------------------------------------------------------------------------------------------------

function Session:draw()
  if not self.panel or not api.nvim_buf_is_valid(self.panel) then return end
  local lines, colors, act = {}, {}, {}
  local function put(text, color, on_enter)
    lines[#lines + 1] = text:gsub("\n", " ")
    if color then colors[#lines] = color end
    act[#lines] = on_enter
  end
  local function values(list, indent)
    for _, v in ipairs(list) do
      local inside = self.opened[v.evaluateName or ""]
      local has_parts = v.variablesReference > 0
      put(("%s%s %s = %s"):format(indent, has_parts and (inside and "▾" or "▸") or " ", v.name, v.value), nil, has_parts and function()
        if inside then
          self.opened[v.evaluateName] = nil
          return self:draw()
        end
        self:request("variables", { variablesReference = v.variablesReference }, function(_, body)
          self.opened[v.evaluateName] = body.variables or {}
          self:draw()
        end)
      end)
      if inside then values(inside, indent .. "  ") end
    end
  end

  put(self.status, "Title")
  for _, keys in ipairs(KEYS) do put(keys, "Comment") end
  if #(self.scopes.Locals or {}) > 0 then
    put("")
    put("Values", "Statement")
    values(self.scopes.Locals, "")
  end
  if #self.frames > 0 then
    put("")
    put("Calls", "Statement")
    for i, f in ipairs(self.frames) do
      local place = f.source and ("  %s:%d"):format(f.source.name, f.line) or ""
      put((i == self.frame and "› " or "  ") .. f.name .. place, nil, function() self:choose(i) end)
    end
  end
  if #(self.scopes.Handlers or {}) > 0 then
    put("")
    put("Answered by", "Statement")
    for _, h in ipairs(self.scopes.Handlers) do put(("  %s  %s"):format(h.name, h.value)) end
  end
  if #self.threads > 1 then
    put("")
    put("Tasks", "Statement")
    for _, t in ipairs(self.threads) do
      put((t.id == self.thread and "› " or "  ") .. t.name, nil, function()
        self.thread = t.id
        self:look()
      end)
    end
  end
  if #self.said > 0 then
    put("")
    put("Said", "Statement")
    for i = math.max(1, #self.said - 200), #self.said do put("  " .. self.said[i]) end
  end

  vim.bo[self.panel].modifiable = true
  api.nvim_buf_set_lines(self.panel, 0, -1, false, lines)
  vim.bo[self.panel].modifiable = false
  api.nvim_buf_clear_namespace(self.panel, paint, 0, -1)
  for line, color in pairs(colors) do
    api.nvim_buf_set_extmark(self.panel, paint, line - 1, 0, { end_row = line, hl_group = color })
  end
  self.act = act
end

function Session:open_panel()
  self.window = api.nvim_get_current_win()
  self.panel = api.nvim_create_buf(false, true)
  api.nvim_buf_set_name(self.panel, ("telos://debug/%d"):format(self.panel))
  vim.bo[self.panel].filetype = "telosdebug"
  vim.bo[self.panel].bufhidden = "wipe"
  local wide = vim.o.columns >= 110
  self.panel_window = api.nvim_open_win(self.panel, true, {
    split = wide and "right" or "below",
    win = self.window,
    width = wide and math.min(70, math.floor(vim.o.columns * 0.45)) or nil,
    height = not wide and math.floor(vim.o.lines * 0.4) or nil,
  })
  local look = vim.wo[self.panel_window]
  look.number, look.relativenumber, look.signcolumn, look.wrap = false, false, "no", false

  local function key(lhs, what, does)
    vim.keymap.set("n", lhs, does, { buffer = self.panel, nowait = true, desc = "Telos: " .. what })
  end
  for lhs, command in pairs({ n = "next", s = "stepIn", o = "stepOut", c = "continue", N = "stepBack", C = "reverseContinue" }) do
    key(lhs, command, function() self:move(command) end)
  end
  key("p", "pause", function()
    if self.over then return tell(OVER) end
    self:request("pause", { threadId = self.thread or 1 })
  end)
  key("a", "answer what the run asks", function() self:ask() end)
  key("e", "ask for a value, or type help", function()
    if self.over then return tell(OVER) end
    vim.ui.input({ prompt = "telos> " }, function(text)
      if text and text ~= "" then self:evaluate(text) end
    end)
  end)
  key("<CR>", "open a value, a call or a task", function()
    local does = self.act[api.nvim_win_get_cursor(0)[1]]
    if does then does() end
  end)
  key("r", "start again", function()
    self:close()
    api.nvim_win_call(self.window, function() M.start(self.launch) end)
  end)
  key("q", "quit", function() self:close() end)
  api.nvim_create_autocmd("BufWipeout", {
    buffer = self.panel,
    callback = function() vim.schedule(function() if session == self then self:close() end end) end,
  })
end

-- Start --------------------------------------------------------------------------------------------------------------

---Debug what `launch` says, as in docs/debugging.md: a program or a recording to replay.
function M.start(launch)
  if session then session:close() end
  local command = vim.g.telos_command or "telos"
  local s = setmetatable({
    launch = launch,
    seq = 0,
    waiting = {},
    input = "",
    said = {},
    opened = {},
    frames = {},
    scopes = {},
    threads = {},
    sources = {},
    numbers = {},
    act = {},
    status = "The run goes",
    running = true,
  }, Session)
  local started, process = pcall(vim.system, { command, "debug", "--dap" }, {
    stdin = true,
    stdout = vim.schedule_wrap(function(_, chunk) if chunk then s:read(chunk) end end),
  }, vim.schedule_wrap(function()
    if not s.heard then
      s:close()
      tell(command .. " doesn't know how to debug from an editor yet. Get a newer one, or set vim.g.telos_command.", vim.log.levels.ERROR)
    elseif not s.over then
      s:on_terminated()
    end
  end))
  if not started then
    return tell(command .. " isn't there. Put it on your PATH, or set vim.g.telos_command to where it is.", vim.log.levels.ERROR)
  end
  s.process = process
  session = s
  s:request("initialize", { adapterID = "telos", clientID = "neovim" })
  local arguments = vim.tbl_extend("force", launch, { askInEvent = true })
  s:request("launch", arguments, function(ok, _, why)
    if ok then
      s:open_panel()
      s:draw()
    else
      session = nil
      s:request("disconnect")
      s.over = true
      tell(why, vim.log.levels.ERROR)
    end
  end)
end

---:TelosDebug, with a recording or without.
function M.command(recording)
  local file = api.nvim_buf_get_name(0)
  local options = vim.b.telos_debug or vim.g.telos_debug or {}
  if recording ~= "" then return M.start(vim.tbl_extend("force", options, { replay = vim.fn.fnamemodify(recording, ":p") })) end
  if file:match("%.telos%-run%.json$") then return M.start({ replay = file }) end
  if vim.bo.modified then vim.cmd("write") end
  M.start(vim.tbl_extend("keep", options, { program = file }))
end

return M
